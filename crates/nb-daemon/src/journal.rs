//! The call journal (design §4.8): what each `act` did, kept for a day, so that a call that
//! comes again under its `call_id` gets the first result and the browser does not act twice.
//!
//! One append-only file per hour in the journal directory, a line per record:
//!
//! ```text
//! {"t":"start","id":"c-17","args":"9f3a0c55d1e2b477","at":1764812345}
//! {"t":"result","id":"c-17","args":"9f3a0c55d1e2b477","at":1764812347,"body":{"ok":true}}
//! ```
//!
//! `args` is a fingerprint of the call's arguments and `body` the response exactly as it was
//! sent. The start line is on the disk before the call's first step runs, so a call that was
//! cut off by a kill or a power loss is known to have begun. The result line is written and not
//! synced: a result that does not survive leaves a call that began, and that is answered
//! without acting again.
//!
//! A file is removed once it is older than [`KEEP_HOURS`], and the oldest go first when the
//! files together pass [`MAX_BYTES`]. In memory the journal keeps one small entry per call;
//! results are read back from the files.

use std::collections::{HashMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use nb_api::CallId;
use serde::Deserialize;
use serde_json::value::RawValue;

/// How long a call's result answers a repeated call: this many whole hours and the rest of
/// the hour it was written in.
pub const KEEP_HOURS: u64 = 24;
/// The most the journal's files take together. The file being written is never removed.
pub const MAX_BYTES: u64 = 256 * 1024 * 1024;
const SECONDS_PER_HOUR: u64 = 3600;
const EXTENSION: &str = "jsonl";

/// A fingerprint of a call's arguments (FNV-1a, 64 bits): enough to tell a repeated call from
/// another call under the same id. It guards against mistakes, not against forgery.
#[must_use]
pub fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// What the journal knows about a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub args: u64,
    /// The hour of the file that holds the call's last record.
    hour: u64,
    /// Where the response is; `None` for a call that began and has no result.
    result: Option<Span>,
}

#[cfg(test)]
impl Entry {
    fn finished(&self) -> bool {
        self.result.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    offset: u64,
    len: u64,
}

#[derive(Debug)]
struct Segment {
    hour: u64,
    bytes: u64,
}

#[derive(Debug)]
pub struct Journal {
    dir: PathBuf,
    index: HashMap<CallId, Entry>,
    /// The files, oldest first.
    segments: VecDeque<Segment>,
    /// The newest file, open for appending.
    open: Option<File>,
    max_bytes: u64,
}

/// A record as it is read back. `body` is the last field of a result line.
#[derive(Deserialize)]
struct Line<'a> {
    t: &'a str,
    id: CallId,
    args: &'a str,
    #[serde(borrow, default)]
    body: Option<&'a RawValue>,
}

impl Journal {
    /// Reads the journal in `dir`, which exists. `now` is seconds since the Unix epoch, here
    /// and in every other call.
    pub fn open(dir: &Path, now: u64) -> io::Result<Self> {
        let mut hours = Vec::new();
        for file in fs::read_dir(dir)? {
            let path = file?.path();
            let hour = path
                .file_stem()
                .filter(|_| {
                    path.extension()
                        .is_some_and(|extension| extension == EXTENSION)
                })
                .and_then(|stem| stem.to_str()?.parse::<u64>().ok());
            if let Some(hour) = hour {
                hours.push(hour);
            }
        }
        hours.sort_unstable();
        let mut journal = Self {
            dir: dir.to_owned(),
            index: HashMap::new(),
            segments: VecDeque::new(),
            open: None,
            max_bytes: MAX_BYTES,
        };
        for hour in hours {
            if expired(hour, now / SECONDS_PER_HOUR) {
                fs::remove_file(journal.path(hour))?;
                continue;
            }
            let bytes = journal.read_segment(hour)?;
            journal.segments.push_back(Segment { hour, bytes });
        }
        journal.shrink();
        Ok(journal)
    }

    #[must_use]
    pub fn get(&self, id: &CallId) -> Option<Entry> {
        self.index.get(id).copied()
    }

    /// Records that a call begins. It is on the disk when this returns.
    pub fn start(&mut self, id: &CallId, args: u64, now: u64) -> io::Result<()> {
        let line = format!(
            "{{\"t\":\"start\",\"id\":\"{}\",\"args\":\"{args:016x}\",\"at\":{now}}}\n",
            id.as_str()
        );
        let (hour, _) = self.append(now, line.as_bytes(), true)?;
        self.index.insert(
            id.clone(),
            Entry {
                args,
                hour,
                result: None,
            },
        );
        Ok(())
    }

    /// Records a call's response, which is one JSON value without a line break.
    pub fn finish(&mut self, id: &CallId, args: u64, body: &[u8], now: u64) -> io::Result<()> {
        let head = format!(
            "{{\"t\":\"result\",\"id\":\"{}\",\"args\":\"{args:016x}\",\"at\":{now},\"body\":",
            id.as_str()
        );
        let mut line = Vec::with_capacity(head.len() + body.len() + 2);
        line.extend_from_slice(head.as_bytes());
        line.extend_from_slice(body);
        line.extend_from_slice(b"}\n");
        let (hour, at) = self.append(now, &line, false)?;
        let result = Some(Span {
            offset: at + head.len() as u64,
            len: body.len() as u64,
        });
        self.index.insert(id.clone(), Entry { args, hour, result });
        Ok(())
    }

    /// The response of a finished call, as it was sent; `None` for a call without a result.
    pub fn result(&self, entry: &Entry) -> io::Result<Option<Vec<u8>>> {
        let Some(span) = entry.result else {
            return Ok(None);
        };
        let too_long = |_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "a journal record is too long to read",
            )
        };
        let mut body = vec![0; usize::try_from(span.len).map_err(too_long)?];
        let mut file = File::open(self.path(entry.hour))?;
        file.seek(SeekFrom::Start(span.offset))?;
        file.read_exact(&mut body)?;
        Ok(Some(body))
    }

    fn path(&self, hour: u64) -> PathBuf {
        self.dir.join(format!("{hour}.{EXTENSION}"))
    }

    /// Reads one file into the index and returns its size. A line that is not a record, such
    /// as one cut off by a kill, is passed over.
    fn read_segment(&mut self, hour: u64) -> io::Result<u64> {
        let mut reader = BufReader::new(File::open(self.path(hour))?);
        let mut line = Vec::new();
        let mut offset = 0;
        let mut skipped = 0_u32;
        loop {
            line.clear();
            let read = reader.read_until(b'\n', &mut line)? as u64;
            if read == 0 {
                break;
            }
            match record(&line) {
                Some((id, args, body)) => {
                    let result = body.map(|body| Span {
                        offset: offset + body.start as u64,
                        len: body.len() as u64,
                    });
                    self.index.insert(id, Entry { args, hour, result });
                }
                None => skipped += 1,
            }
            offset += read;
        }
        if skipped > 0 {
            tracing::warn!(file = %self.path(hour).display(), lines = skipped, "passed over journal lines that are not records");
        }
        Ok(offset)
    }

    /// Appends a line to the file of `now`'s hour and returns that hour and where the line
    /// begins.
    fn append(&mut self, now: u64, line: &[u8], sync: bool) -> io::Result<(u64, u64)> {
        // A clock that went back keeps writing to the newest file.
        let newest = self.segments.back().map_or(0, |segment| segment.hour);
        let hour = (now / SECONDS_PER_HOUR).max(newest);
        if self.open.is_none() || newest != hour {
            self.open_segment(hour)?;
        }
        let (Some(file), Some(segment)) = (self.open.as_mut(), self.segments.back_mut()) else {
            return Err(io::Error::other("the journal has no file to write to"));
        };
        let written = file
            .write_all(line)
            .and_then(|()| if sync { file.sync_data() } else { Ok(()) });
        if let Err(error) = written {
            // The file may end in half a line now: it is looked at again before the next one.
            self.open = None;
            return Err(error);
        }
        let at = segment.bytes;
        segment.bytes += line.len() as u64;
        self.shrink();
        Ok((hour, at))
    }

    /// Opens the file of `hour` for appending, creating it if this is its first record, and
    /// removes the files that are too old by then.
    fn open_segment(&mut self, hour: u64) -> io::Result<()> {
        self.open = None;
        let path = self.path(hour);
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&path)?;
        let mut bytes = file.metadata()?.len();
        if bytes > 0 {
            // A line cut off by a kill or a failed write must not run into the next one.
            let mut last = [0];
            file.seek(SeekFrom::End(-1))?;
            file.read_exact(&mut last)?;
            if last != *b"\n" {
                file.write_all(b"\n")?;
                bytes += 1;
            }
        }
        match self.segments.back_mut() {
            Some(segment) if segment.hour == hour => segment.bytes = bytes,
            _ => {
                // A new file is only there after a crash once its directory entry is.
                File::open(&self.dir)?.sync_all()?;
                self.segments.push_back(Segment { hour, bytes });
            }
        }
        self.open = Some(file);
        while self
            .segments
            .front()
            .is_some_and(|oldest| expired(oldest.hour, hour))
        {
            self.drop_oldest();
        }
        Ok(())
    }

    /// Removes the oldest files while the journal is over its size.
    fn shrink(&mut self) {
        while self.segments.len() > 1 && self.bytes() > self.max_bytes {
            self.drop_oldest();
        }
    }

    fn bytes(&self) -> u64 {
        self.segments.iter().map(|segment| segment.bytes).sum()
    }

    fn drop_oldest(&mut self) {
        let Some(oldest) = self.segments.pop_front() else {
            return;
        };
        self.index.retain(|_, entry| entry.hour != oldest.hour);
        if self.segments.is_empty() {
            self.open = None;
        }
        if let Err(error) = fs::remove_file(self.path(oldest.hour)) {
            tracing::warn!(%error, file = %self.path(oldest.hour).display(), "cannot remove an old journal file");
        }
    }
}

/// Whether the file of `hour` is too old at `now_hour`.
fn expired(hour: u64, now_hour: u64) -> bool {
    hour + KEEP_HOURS < now_hour
}

/// A line as a record: the call, the fingerprint of its arguments, and for a result where in
/// the line the response is.
fn record(line: &[u8]) -> Option<(CallId, u64, Option<std::ops::Range<usize>>)> {
    let text = std::str::from_utf8(line).ok()?;
    // The last line of a file may have lost its line break to a kill and still be whole.
    let text = text.strip_suffix('\n').unwrap_or(text);
    let parsed: Line<'_> = serde_json::from_str(text).ok()?;
    let args = u64::from_str_radix(parsed.args, 16).ok()?;
    let body = match (parsed.t, parsed.body) {
        ("start", None) => None,
        ("result", Some(body)) => {
            // The response is the last thing in its line.
            let end = text.len().checked_sub(1)?;
            let start = end.checked_sub(body.get().len())?;
            (text.get(start..end)? == body.get()).then_some(())?;
            Some(start..end)
        }
        _ => return None,
    };
    Some((parsed.id, args, body))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    const NOON: u64 = 1_764_849_600;
    const HOUR: u64 = SECONDS_PER_HOUR;

    /// A directory of its own for one test, removed when the test ends.
    pub(crate) struct Scratch(pub PathBuf);

    impl Scratch {
        pub(crate) fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let name = format!(
                "nb-journal-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let dir = std::env::temp_dir().join(name);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn id(text: &str) -> CallId {
        CallId::try_from(text.to_owned()).unwrap()
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_finished_call_gives_back_the_bytes_it_was_given() {
        let scratch = Scratch::new();
        let mut journal = Journal::open(&scratch.0, NOON).unwrap();
        assert_eq!(journal.get(&id("c1")), None);
        journal.start(&id("c1"), 7, NOON).unwrap();
        let started = journal.get(&id("c1")).unwrap();
        assert!(!started.finished());
        assert_eq!(journal.result(&started).unwrap(), None);

        let body =
            r#"{"ok":true,"text":"[act] 1 step \"ok\" } \\ 끝\n","data":{"steps":[]}}"#.as_bytes();
        journal.finish(&id("c1"), 7, body, NOON + 2).unwrap();
        let finished = journal.get(&id("c1")).unwrap();
        assert_eq!((finished.args, finished.finished()), (7, true));
        assert_eq!(journal.result(&finished).unwrap().unwrap(), body);
    }

    #[test]
    fn the_journal_is_the_same_after_it_is_opened_again() {
        let scratch = Scratch::new();
        let mut journal = Journal::open(&scratch.0, NOON).unwrap();
        journal.start(&id("first"), 1, NOON).unwrap();
        journal
            .finish(&id("first"), 1, br#"{"ok":true,"text":"one"}"#, NOON + 1)
            .unwrap();
        journal.start(&id("second"), 2, NOON + 2).unwrap();
        journal
            .finish(
                &id("second"),
                2,
                br#"{"ok":false,"text":"two"}"#,
                NOON + HOUR,
            )
            .unwrap();
        journal.start(&id("cut-off"), 3, NOON + HOUR + 1).unwrap();
        let before: Vec<Option<Entry>> = ["first", "second", "cut-off"]
            .map(|name| journal.get(&id(name)))
            .into();
        drop(journal);

        let journal = Journal::open(&scratch.0, NOON + HOUR + 5).unwrap();
        let after: Vec<Option<Entry>> = ["first", "second", "cut-off"]
            .map(|name| journal.get(&id(name)))
            .into();
        assert_eq!(after, before);
        let second = journal.get(&id("second")).unwrap();
        assert_eq!(
            journal.result(&second).unwrap().unwrap(),
            br#"{"ok":false,"text":"two"}"#
        );
        // The call that began before the daemon stopped is known, and has no result.
        let cut_off = journal.get(&id("cut-off")).unwrap();
        assert_eq!((cut_off.args, cut_off.finished()), (3, false));
    }

    #[test]
    fn a_line_cut_off_by_a_kill_is_passed_over_and_does_not_spoil_the_next() {
        let scratch = Scratch::new();
        let mut journal = Journal::open(&scratch.0, NOON).unwrap();
        journal.start(&id("whole"), 1, NOON).unwrap();
        journal
            .finish(&id("whole"), 1, br#"{"ok":true}"#, NOON)
            .unwrap();
        drop(journal);
        let path = scratch.0.join(format!("{}.jsonl", NOON / HOUR));
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(
            br#"{"t":"result","id":"torn","args":"0000000000000002","at":1,"body":{"ok":tr"#,
        )
        .unwrap();
        drop(file);

        let mut journal = Journal::open(&scratch.0, NOON + 10).unwrap();
        assert!(journal.get(&id("whole")).unwrap().finished());
        assert_eq!(journal.get(&id("torn")), None);
        journal.start(&id("next"), 3, NOON + 10).unwrap();
        journal
            .finish(
                &id("next"),
                3,
                br#"{"ok":true,"text":"after the tear"}"#,
                NOON + 11,
            )
            .unwrap();
        let next = journal.get(&id("next")).unwrap();
        assert_eq!(
            journal.result(&next).unwrap().unwrap(),
            br#"{"ok":true,"text":"after the tear"}"#
        );
        drop(journal);

        let journal = Journal::open(&scratch.0, NOON + 20).unwrap();
        let next = journal.get(&id("next")).unwrap();
        assert_eq!(
            journal.result(&next).unwrap().unwrap(),
            br#"{"ok":true,"text":"after the tear"}"#
        );
        assert_eq!(journal.get(&id("torn")), None);
    }

    #[test]
    fn records_are_dropped_a_day_after_their_hour() {
        let scratch = Scratch::new();
        let mut journal = Journal::open(&scratch.0, NOON).unwrap();
        journal.start(&id("old"), 1, NOON).unwrap();
        journal
            .finish(&id("old"), 1, br#"{"ok":true}"#, NOON)
            .unwrap();
        // Still there through the 24th hour after its own.
        journal
            .start(&id("later"), 2, NOON + 24 * HOUR + 59)
            .unwrap();
        assert!(journal.get(&id("old")).is_some());
        assert_eq!(files(&scratch.0).len(), 2);
        // Gone with the first record of the hour after that.
        journal.start(&id("latest"), 3, NOON + 25 * HOUR).unwrap();
        assert_eq!(journal.get(&id("old")), None);
        assert!(journal.get(&id("later")).is_some());
        assert_eq!(files(&scratch.0).len(), 2);
        drop(journal);

        // And when the daemon starts after a long stop.
        let journal = Journal::open(&scratch.0, NOON + 60 * HOUR).unwrap();
        assert_eq!(journal.get(&id("later")), None);
        assert_eq!(journal.get(&id("latest")), None);
        assert_eq!(files(&scratch.0), Vec::<String>::new());
    }

    #[test]
    fn the_oldest_hours_go_first_when_the_journal_is_over_its_size() {
        let scratch = Scratch::new();
        let mut journal = Journal::open(&scratch.0, NOON).unwrap();
        journal.max_bytes = 600;
        let body = format!(r#"{{"ok":true,"text":"{}"}}"#, "가".repeat(60));
        for hour in 0..4 {
            let name = id(&format!("call-{hour}"));
            journal.start(&name, hour, NOON + hour * HOUR).unwrap();
            journal
                .finish(&name, hour, body.as_bytes(), NOON + hour * HOUR)
                .unwrap();
        }
        assert!(journal.bytes() <= 600, "{}", journal.bytes());
        assert_eq!(journal.get(&id("call-0")), None);
        assert_eq!(journal.get(&id("call-1")), None);
        let newest = journal.get(&id("call-3")).unwrap();
        assert_eq!(journal.result(&newest).unwrap().unwrap(), body.as_bytes());
        assert_eq!(files(&scratch.0).len(), journal.segments.len());
        // One hour alone may be over the size: the file being written stays.
        journal.max_bytes = 10;
        journal.start(&id("big"), 9, NOON + 3 * HOUR).unwrap();
        assert!(journal.get(&id("big")).is_some());
        assert_eq!(files(&scratch.0).len(), 1);
    }

    #[test]
    fn a_clock_that_went_back_keeps_writing_to_the_newest_file() {
        let scratch = Scratch::new();
        let mut journal = Journal::open(&scratch.0, NOON).unwrap();
        journal.start(&id("now"), 1, NOON).unwrap();
        journal.start(&id("earlier"), 2, NOON - 3 * HOUR).unwrap();
        assert_eq!(files(&scratch.0), vec![format!("{}.jsonl", NOON / HOUR)]);
        assert!(journal.get(&id("earlier")).is_some());
    }

    #[test]
    fn other_files_in_the_directory_are_left_alone() {
        let scratch = Scratch::new();
        fs::write(scratch.0.join("counters.json"), b"{}").unwrap();
        fs::write(scratch.0.join("notes.jsonl"), b"not a journal file\n").unwrap();
        let journal = Journal::open(&scratch.0, NOON + 90 * HOUR).unwrap();
        assert_eq!(journal.segments.len(), 0);
        assert_eq!(files(&scratch.0), vec!["counters.json", "notes.jsonl"]);
    }

    #[test]
    fn the_fingerprint_tells_arguments_apart() {
        assert_eq!(fingerprint(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fingerprint(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_ne!(
            fingerprint(br#"{"steps":[{"do":"click","ref":"e4"}]}"#),
            fingerprint(br#"{"steps":[{"do":"click","ref":"e5"}]}"#)
        );
    }
}
