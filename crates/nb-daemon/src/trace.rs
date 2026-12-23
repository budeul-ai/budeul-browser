//! The trace (design §11): what each `act` did, with a picture of the screen as it began and
//! as it ended, kept on the volume for whoever has to find out later what happened.
//!
//! One directory per hour under the trace directory; in it, for each `act`:
//!
//! ```text
//! <key>.json          one line of JSON, a `TraceRecord`
//! <key>-before.jpg    the screen as the call got its turn
//! <key>-after.jpg     the screen as it ended
//! human.jsonl         one line per time a person had the browser: only when, who and how
//!                     it ended
//! ```
//!
//! `<key>` is the fingerprint of the call's id, which may itself hold characters a file name
//! should not. Nothing here is on a call's path: the call hands over its result and the
//! pictures that are still being taken ([`Trace::act`] never waits). Each act waits for its
//! own pictures in a task of its own, so a picture that is slow to come holds up its own
//! record and nothing else; one task has the files written, in the order they are ready, on
//! a thread that may block. A lookup of a call whose record is still on its way waits for
//! that record, so a trace that was handed over is found by a lookup that comes after it.
//!
//! An hour is removed once it is older than [`KEEP_HOURS`], and the oldest hours go first
//! when everything together passes [`MAX_BYTES`]. A record is one bounded line: every text
//! in it that a page or a caller chose is cut ([`TEXT_BYTES`]), and the lines count towards
//! the size like the pictures. Over its size the trace leaves the pictures out and says so
//! in the record; an hour that passes the size by [`HOUR_ALLOWANCE`] with lines alone is
//! given up like an old one.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, DirBuilder, OpenOptions};
use std::future::Future;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use nb_api::CallId;
use nb_api::control::{HumanSpan, PictureSkipped, TRACE_AFTER, TRACE_BEFORE, TraceRecord};
use nb_driver::Picture;
use serde::Deserialize;
use tokio::sync::{Semaphore, mpsc, oneshot, watch};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::{Instant, timeout_at};

use crate::calls::workers::Workers;
use crate::journal::fingerprint;

/// The most the trace takes on the volume.
pub const MAX_BYTES: u64 = 1024 * 1024 * 1024;
/// For how many hours a trace is kept: seven days.
pub const KEEP_HOURS: u64 = 7 * 24;
/// How far the lines of one hour may take the trace past [`MAX_BYTES`] before that hour is
/// given up.
pub const HOUR_ALLOWANCE: u64 = 64 * 1024 * 1024;
/// The most bytes of one text in a record (an address, a title in an error, a caller's
/// name): the rest is cut. A page can make its address two megabytes long.
pub const TEXT_BYTES: usize = 2048;
/// A record line longer than this after that cut has its texts cut again, to
/// [`SHORT_TEXT_BYTES`].
const LINE_BYTES: usize = 64 * 1024;
const SHORT_TEXT_BYTES: usize = 256;
/// Jobs for the files that wait for their turn; whoever hands one over waits for room.
const QUEUE: usize = 32;
/// The most acts whose pictures are waited for at one time. One more is written without
/// its pictures, and its record says so.
const WAITING: usize = 32;
const MS_PER_HOUR: u64 = 3_600_000;
const HUMAN_FILE: &str = "human.jsonl";

/// What an `act` hands over when its response is made.
pub struct ActTrace {
    /// Without the names of the pictures: they are added for those that could be taken.
    pub record: TraceRecord,
    pub before: Option<Picture>,
    pub after: Option<Picture>,
}

enum Job {
    Stop,
    Act {
        record: Box<TraceRecord>,
        before: Option<Vec<u8>>,
        after: Option<Vec<u8>>,
        /// Told when the record is on the disk.
        wrote: oneshot::Sender<()>,
    },
    Human(HumanSpan),
    Find {
        call: CallId,
        /// The name of a picture, or `None` for the record.
        picture: Option<String>,
        found: oneshot::Sender<io::Result<Option<Vec<u8>>>>,
    },
}

#[derive(Clone)]
pub struct Trace {
    jobs: mpsc::Sender<Job>,
    writer: AbortHandle,
    producers: Workers,
    stopping: watch::Sender<bool>,
    /// Room for the acts whose pictures are waited for.
    waiting: Arc<Semaphore>,
    /// The acts that were handed over and are not on the disk yet, by their call: a number
    /// that tells one hand-over from the next of the same id, and what says it is written.
    on_their_way: Arc<Mutex<OnTheirWay>>,
}

#[derive(Default)]
struct OnTheirWay {
    next: u64,
    acts: HashMap<CallId, (u64, watch::Receiver<bool>)>,
}

impl Trace {
    /// The trace in `dir`, which exists and is the daemon's alone. Needs a Tokio runtime.
    pub fn open(dir: PathBuf) -> Self {
        let (jobs, queue) = mpsc::channel(QUEUE);
        let writer = tokio::spawn(run(Store::new(dir), queue)).abort_handle();
        Self {
            jobs,
            writer,
            producers: Workers::new(),
            stopping: watch::channel(false).0,
            waiting: Arc::new(Semaphore::new(WAITING)),
            on_their_way: Arc::default(),
        }
    }

    /// The browser is gone. Save records without any outstanding pictures,
    /// then flush the file queue before another workspace generation starts.
    pub async fn drain(&self, deadline: Instant) {
        self.stopping.send_replace(true);
        self.producers.drain(deadline).await;
        let flushed = timeout_at(deadline, async {
            let _ = self.jobs.send(Job::Stop).await;
            self.jobs.closed().await;
        })
        .await;
        if flushed.is_err() {
            tracing::warn!("the workspace trace did not finish before shutdown");
            self.writer.abort();
            self.jobs.closed().await;
        }
    }

    /// Hands over the trace of an `act`. Never waits.
    pub fn act(&self, act: ActTrace) {
        let ActTrace {
            record,
            before,
            after,
        } = act;
        let expected = (before.is_some(), after.is_some());
        self.write_when_pictured(record, expected, picture(before), picture(after));
    }

    /// Writes `record` once its pictures are there, in a task of its own: a picture that is
    /// slow to come holds up this record and no other, no lookup of another call, and no
    /// record of a person's time. `expected` says which pictures were asked for.
    fn write_when_pictured(
        &self,
        mut record: TraceRecord,
        expected: (bool, bool),
        before: impl Future<Output = Option<Vec<u8>>> + Send + 'static,
        after: impl Future<Output = Option<Vec<u8>>> + Send + 'static,
    ) {
        if *self.stopping.borrow() {
            return;
        }
        let call = record.call_id.clone();
        let (written, is_written) = watch::channel(false);
        let number = {
            let mut on_their_way = self
                .on_their_way
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            on_their_way.next += 1;
            let number = on_their_way.next;
            on_their_way.acts.insert(call.clone(), (number, is_written));
            number
        };
        let room = Arc::clone(&self.waiting).try_acquire_owned().ok();
        let trace = self.clone();
        self.producers.spawn(async move {
            let (before, after) = if room.is_some() {
                tokio::join!(trace.until_stop(before), trace.until_stop(after))
            } else {
                tracing::warn!("the trace is behind; one act is written without its pictures");
                (None, None)
            };
            drop(room);
            // A picture that was asked for and did not come is said in the record.
            for (name, missing) in [
                (TRACE_BEFORE, expected.0 && before.is_none()),
                (TRACE_AFTER, expected.1 && after.is_none()),
            ] {
                if missing {
                    let skipped = record.screenshots_skipped.entry(name.to_owned());
                    skipped.or_insert(PictureSkipped::NotTaken);
                }
            }
            let (wrote, done) = oneshot::channel();
            let job = Job::Act {
                record: Box::new(record),
                before,
                after,
                wrote,
            };
            if trace.jobs.send(job).await.is_ok() {
                // An error says the store went away with the job; nobody waits for it then.
                let _ = done.await;
            }
            let mut on_their_way = trace
                .on_their_way
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if on_their_way
                .acts
                .get(&call)
                .is_some_and(|(known, _)| *known == number)
            {
                on_their_way.acts.remove(&call);
            }
            drop(on_their_way);
            let _ = written.send(true);
        });
    }

    async fn until_stop(&self, picture: impl Future<Output = Option<Vec<u8>>>) -> Option<Vec<u8>> {
        let mut stop = self.stopping.subscribe();
        tokio::select! {
            biased;
            ready = picture => ready,
            _ = stop.wait_for(|s| *s) => None,
        }
    }

    /// Hands over the time a person had the browser. Never waits, and is never dropped: it
    /// is the only record of that time.
    pub fn human(&self, span: HumanSpan) {
        let jobs = self.jobs.clone();
        self.producers.spawn(async move {
            if jobs.send(Job::Human(span)).await.is_err() {
                tracing::warn!("the trace is not being written any more");
            }
        });
    }

    /// The record of the last `act` under this id as its line of JSON, or `None`.
    pub async fn record(&self, call: &CallId) -> io::Result<Option<Vec<u8>>> {
        self.find(call, None).await
    }

    /// A picture of that `act` by its name ([`TRACE_BEFORE`], [`TRACE_AFTER`]), or `None`.
    pub async fn picture(&self, call: &CallId, name: &str) -> io::Result<Option<Vec<u8>>> {
        self.find(call, Some(name.to_owned())).await
    }

    async fn find(&self, call: &CallId, picture: Option<String>) -> io::Result<Option<Vec<u8>>> {
        // An act of this call that was handed over is on the disk first.
        let on_its_way = {
            let on_their_way = self
                .on_their_way
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            on_their_way
                .acts
                .get(call)
                .map(|(_, written)| written.clone())
        };
        if let Some(mut written) = on_its_way {
            // An error says its task is gone, and with it the wait.
            let _ = written.wait_for(|written| *written).await;
        }
        let (found, answer) = oneshot::channel();
        let job = Job::Find {
            call: call.clone(),
            picture,
            found,
        };
        let gone = || io::Error::other("the trace is not being written any more");
        self.jobs.send(job).await.map_err(|_| gone())?;
        answer.await.map_err(|_| gone())?
    }
}

/// Takes the jobs one after the other, so that what was ready first is on the disk first,
/// and does the work with files on a thread that may block. No job waits for a browser.
async fn run(store: Store, mut queue: mpsc::Receiver<Job>) {
    let store = Arc::new(Mutex::new(store));
    // If shutdown expires while the blocking thread pool is busy, dropping
    // the set cancels a queued file operation that has not started yet.
    let mut writing = JoinSet::new();
    while let Some(job) = queue.recv().await {
        let store = Arc::clone(&store);
        match job {
            Job::Stop => return,
            Job::Act {
                record,
                before,
                after,
                wrote,
            } => writing.spawn_blocking(move || {
                let mut store = store.lock().unwrap_or_else(PoisonError::into_inner);
                let call = record.call_id.clone();
                if let Err(error) = store.put(*record, before.as_deref(), after.as_deref()) {
                    tracing::warn!(%error, call_id = call.as_str(), "cannot write a trace");
                }
                // Nobody looks for it when the task that waited is gone.
                let _ = wrote.send(());
            }),
            Job::Human(span) => writing.spawn_blocking(move || {
                let mut store = store.lock().unwrap_or_else(PoisonError::into_inner);
                if let Err(error) = store.human(&span) {
                    tracing::warn!(%error, "cannot write a person's time to the trace");
                }
            }),
            Job::Find {
                call,
                picture,
                found,
            } => writing.spawn_blocking(move || {
                let mut store = store.lock().unwrap_or_else(PoisonError::into_inner);
                // Nobody waits any more when the caller hung up.
                let _ = found.send(store.find(&call, picture.as_deref()));
            }),
        };
        if let Some(Err(error)) = writing.join_next().await {
            tracing::error!(%error, "a trace job broke");
        }
    }
}

async fn picture(taken: Option<Picture>) -> Option<Vec<u8>> {
    let base64 = taken?.jpeg_base64().await?;
    let jpeg = decode(&base64);
    if jpeg.is_none() {
        tracing::warn!("the browser sent a picture that is not base64");
    }
    jpeg
}

/// The address visible in a trace or a tab during handoff. A partial or relative
/// address still needs the same treatment, even when it cannot be parsed as a URL.
pub(crate) fn strip_url_suffix(text: &mut String) {
    if let Some(at) = text.find(['?', '#']) {
        text.truncate(at);
    }
}

/// Remove address suffixes from the serialized copy before applying the size limit.
/// Step commands and navigation receipts both use `url`. Diagnostics may quote relative
/// addresses, so remove the remainder from their first delimiter as well.
fn cut_texts(value: &mut serde_json::Value, max: usize) {
    match value {
        serde_json::Value::String(text) => {
            if text.contains("://") {
                strip_url_suffix(text);
            }
            if text.len() > max {
                text.truncate(text.floor_char_boundary(max));
                text.push('…');
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                cut_texts(item, max);
            }
        }
        serde_json::Value::Object(fields) => {
            for (key, field) in fields.iter_mut() {
                if let serde_json::Value::String(text) = field
                    && matches!(
                        key.as_str(),
                        "url" | "url_before" | "url_after" | "action" | "href" | "message"
                    )
                {
                    strip_url_suffix(text);
                }
                cut_texts(field, max);
            }
        }
        _ => {}
    }
}

/// A record as its line: bounded, whatever a page or a caller put into it.
fn line_of(record: &TraceRecord) -> io::Result<Vec<u8>> {
    let mut value = serde_json::to_value(record).map_err(io::Error::other)?;
    cut_texts(&mut value, TEXT_BYTES);
    let mut line = serde_json::to_vec(&value).map_err(io::Error::other)?;
    if line.len() > LINE_BYTES {
        cut_texts(&mut value, SHORT_TEXT_BYTES);
        line = serde_json::to_vec(&value).map_err(io::Error::other)?;
    }
    line.push(b'\n');
    Ok(line)
}

/// Standard base64 with padding, as CDP sends binary data.
fn decode(text: &str) -> Option<Vec<u8>> {
    let text = text.as_bytes();
    let (groups, rest) = text.as_chunks::<4>();
    if !rest.is_empty() {
        return None;
    }
    let mut bytes = Vec::with_capacity(groups.len() * 3);
    for (at, group) in groups.iter().enumerate() {
        let last = at + 1 == groups.len();
        let padding = group.iter().rev().take_while(|byte| **byte == b'=').count();
        if padding > 2 || (padding > 0 && !last) {
            return None;
        }
        let mut bits = 0u32;
        for byte in &group[..4 - padding] {
            let six = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            bits = (bits << 6) | u32::from(six);
        }
        bits <<= 6 * padding;
        let [_, first, second, third] = bits.to_be_bytes();
        bytes.extend_from_slice(&[first, second, third][..3 - padding]);
    }
    Some(bytes)
}

/// The files of the trace.
struct Store {
    dir: PathBuf,
    /// How many bytes each hour's directory holds; read from the disk at the first use.
    hours: Option<BTreeMap<u64, u64>>,
    /// The hour in which pictures were last left out because the trace was full.
    full_in: Option<u64>,
}

/// Only the id of a record: enough to tell whose line a file holds.
#[derive(Deserialize)]
struct Whose {
    call_id: CallId,
}

fn key(call: &CallId) -> String {
    format!("{:016x}", fingerprint(call.as_str().as_bytes()))
}

fn write_private(path: &Path, bytes: &[u8], append: bool) -> io::Result<u64> {
    let mut options = OpenOptions::new();
    options.create(true).mode(0o600);
    if append {
        options.append(true);
    } else {
        options.write(true).truncate(true);
    }
    options.open(path)?.write_all(bytes)?;
    Ok(u64::try_from(bytes.len()).unwrap_or(u64::MAX))
}

impl Store {
    fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            hours: None,
            full_in: None,
        }
    }

    /// The hours on the disk and their sizes, oldest first.
    fn hours(&mut self) -> &mut BTreeMap<u64, u64> {
        let dir = &self.dir;
        self.hours.get_or_insert_with(|| {
            let mut hours = BTreeMap::new();
            let Ok(entries) = fs::read_dir(dir) else {
                return hours;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(hour) = name.to_str().and_then(|name| name.parse::<u64>().ok()) else {
                    continue;
                };
                let bytes = fs::read_dir(entry.path()).map_or(0, |files| {
                    files
                        .flatten()
                        .filter_map(|file| file.metadata().ok())
                        .map(|file| file.len())
                        .sum()
                });
                hours.insert(hour, bytes);
            }
            hours
        })
    }

    /// The directory of `hour`, made if it is not there.
    fn hour_dir(&mut self, hour: u64) -> io::Result<PathBuf> {
        let path = self.dir.join(hour.to_string());
        if let Entry::Vacant(new) = self.hours().entry(hour) {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&path)?;
            new.insert(0);
        }
        Ok(path)
    }

    /// Removes the hours that are too old at `hour`, and the oldest while the trace is over
    /// its size and has an older hour than this one to give up. This hour itself is given
    /// up when its lines alone have taken the trace past its size by [`HOUR_ALLOWANCE`]:
    /// the size holds, whatever is written.
    fn sweep(&mut self, hour: u64) {
        let dir = self.dir.clone();
        let hours = self.hours();
        loop {
            let total: u64 = hours.values().sum();
            let Some((&oldest, _)) = hours.first_key_value() else {
                return;
            };
            let old = oldest + KEEP_HOURS < hour;
            let over = total > MAX_BYTES && oldest < hour;
            let far_over = total > MAX_BYTES + HOUR_ALLOWANCE;
            if !(old || over || far_over) {
                return;
            }
            if far_over && oldest >= hour {
                tracing::warn!(
                    hour = oldest,
                    "the trace is over its size; this hour is given up"
                );
            }
            if let Err(error) = fs::remove_dir_all(dir.join(oldest.to_string())) {
                tracing::warn!(%error, hour = oldest, "cannot remove an old hour of the trace");
            }
            hours.remove(&oldest);
        }
    }

    fn put(
        &mut self,
        mut record: TraceRecord,
        before: Option<&[u8]>,
        after: Option<&[u8]>,
    ) -> io::Result<()> {
        let hour = record.started_at_ms / MS_PER_HOUR;
        self.sweep(hour);
        let dir = self.hour_dir(hour)?;
        let key = key(&record.call_id);
        let mut written = 0;
        // Still over the size with nothing older to give up: the lines go on, the pictures
        // wait for the next hour.
        let full = self.hours().values().sum::<u64>() > MAX_BYTES;
        if full && self.full_in != Some(hour) {
            self.full_in = Some(hour);
            tracing::warn!("the trace is full for this hour; pictures are left out until the next");
        }
        for (name, jpeg) in [(TRACE_BEFORE, before), (TRACE_AFTER, after)] {
            let Some(jpeg) = jpeg else {
                continue;
            };
            if full {
                record
                    .screenshots_skipped
                    .insert(name.to_owned(), PictureSkipped::TraceFull);
                continue;
            }
            written += write_private(&dir.join(format!("{key}-{name}")), jpeg, false)?;
            record.screenshots.push(name.to_owned());
        }
        let line = line_of(&record)?;
        written += write_private(&dir.join(format!("{key}.json")), &line, false)?;
        *self.hours().entry(hour).or_default() += written;
        Ok(())
    }

    fn human(&mut self, span: &HumanSpan) -> io::Result<()> {
        let hour = span.to_ms / MS_PER_HOUR;
        self.sweep(hour);
        let dir = self.hour_dir(hour)?;
        let mut line = serde_json::to_vec(span).map_err(io::Error::other)?;
        line.push(b'\n');
        let written = write_private(&dir.join(HUMAN_FILE), &line, true)?;
        *self.hours().entry(hour).or_default() += written;
        Ok(())
    }

    /// The record of the last `act` under `call`, or one of its pictures.
    fn find(&mut self, call: &CallId, picture: Option<&str>) -> io::Result<Option<Vec<u8>>> {
        if picture.is_some_and(|name| name != TRACE_BEFORE && name != TRACE_AFTER) {
            return Ok(None);
        }
        let key = key(call);
        let dir = self.dir.clone();
        let hours: Vec<u64> = self.hours().keys().rev().copied().collect();
        for hour in hours {
            let dir = dir.join(hour.to_string());
            let line = match fs::read(dir.join(format!("{key}.json"))) {
                Ok(line) => line,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            // Another id with the same fingerprint is another call.
            if !serde_json::from_slice::<Whose>(&line).is_ok_and(|whose| whose.call_id == *call) {
                continue;
            }
            let Some(name) = picture else {
                return Ok(Some(line));
            };
            return match fs::read(dir.join(format!("{key}-{name}"))) {
                Ok(jpeg) => Ok(Some(jpeg)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error),
            };
        }
        Ok(None)
    }
}

/// Reads base64 as the browser sends a picture, for `GET /v1/screenshot`.
pub fn jpeg_of(base64: &str) -> Option<Vec<u8>> {
    decode(base64)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use nb_api::{ApiError, ErrorCode};
    use serde_json::json;

    use super::*;
    use crate::journal::tests::Scratch;

    fn id(text: &str) -> CallId {
        CallId::try_from(text.to_owned()).unwrap()
    }

    fn record(call: &str, started_at_ms: u64) -> TraceRecord {
        TraceRecord {
            call_id: id(call),
            caller: Some("test".to_owned()),
            started_at_ms,
            elapsed_ms: 321,
            url_before: "https://a.example/".to_owned(),
            url_after: "https://a.example/done".to_owned(),
            steps: Vec::new(),
            error: Some(ApiError::new(ErrorCode::Timeout, "too slow")),
            snapshot_id: None,
            screenshots: Vec::new(),
            screenshots_skipped: std::collections::BTreeMap::new(),
        }
    }

    #[test]
    fn reads_base64_as_the_browser_writes_it() {
        assert_eq!(decode("").unwrap(), b"");
        assert_eq!(decode("Zg==").unwrap(), b"f");
        assert_eq!(decode("Zm8=").unwrap(), b"fo");
        assert_eq!(decode("Zm9vYmFy").unwrap(), b"foobar");
        assert_eq!(decode("/+8=").unwrap(), [0xff, 0xef]);
        for not in ["Zg", "Zg=a", "Z===", "Zm9v\n", "=m9v", "Zg==Zg=="] {
            assert_eq!(decode(not), None, "{not}");
        }
    }

    #[test]
    fn an_act_is_found_by_its_id_with_the_pictures_it_has() {
        let scratch = Scratch::new();
        let mut store = Store::new(scratch.0.clone());
        let hour = 490_000;
        let at = hour * MS_PER_HOUR + 5;
        store.put(record("c:1", at), Some(b"JPEG-1"), None).unwrap();
        // Ids that are no file names are ids like any other.
        store.put(record("..", at), None, Some(b"JPEG-2")).unwrap();

        let line = store.find(&id("c:1"), None).unwrap().unwrap();
        assert_eq!(line.last(), Some(&b'\n'));
        let read: TraceRecord = serde_json::from_slice(&line).unwrap();
        assert_eq!(read.screenshots, [TRACE_BEFORE]);
        assert_eq!(read.url_after, "https://a.example/done");
        assert_eq!(
            store.find(&id("c:1"), Some(TRACE_BEFORE)).unwrap().unwrap(),
            b"JPEG-1"
        );
        assert_eq!(store.find(&id("c:1"), Some(TRACE_AFTER)).unwrap(), None);
        assert_eq!(
            store.find(&id(".."), Some(TRACE_AFTER)).unwrap().unwrap(),
            b"JPEG-2"
        );
        assert_eq!(store.find(&id("c:2"), None).unwrap(), None);
        assert_eq!(store.find(&id("c:1"), Some("../x")).unwrap(), None);

        // The directory and the files are the daemon's alone, and a daemon that starts
        // later finds them.
        let dir = scratch.0.join(hour.to_string());
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        for file in fs::read_dir(&dir).unwrap() {
            let mode = file.unwrap().metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let mut later = Store::new(scratch.0.clone());
        assert!(later.find(&id("c:1"), None).unwrap().is_some());
        assert_eq!(later.hours().len(), 1);
    }

    #[test]
    fn old_hours_go_and_a_person_s_time_is_one_line() {
        let scratch = Scratch::new();
        let mut store = Store::new(scratch.0.clone());
        let first = 490_000;
        store
            .put(record("old", first * MS_PER_HOUR), Some(b"x"), None)
            .unwrap();
        let span = HumanSpan {
            from_ms: (first + 1) * MS_PER_HOUR,
            to_ms: (first + 1) * MS_PER_HOUR + 9,
            by: Some("김철수".to_owned()),
            held: true,
            ended: nb_api::control::ControlReason::Release,
        };
        store.human(&span).unwrap();
        store.human(&span).unwrap();
        let lines = fs::read_to_string(scratch.0.join((first + 1).to_string()).join(HUMAN_FILE));
        assert_eq!(lines.unwrap().lines().count(), 2);

        // Exactly the limit later it is still there; an hour later it is gone.
        store
            .put(
                record("new", (first + KEEP_HOURS) * MS_PER_HOUR),
                None,
                None,
            )
            .unwrap();
        assert!(store.find(&id("old"), None).unwrap().is_some());
        store
            .put(
                record("newer", (first + KEEP_HOURS + 1) * MS_PER_HOUR),
                None,
                None,
            )
            .unwrap();
        assert_eq!(store.find(&id("old"), None).unwrap(), None);
        assert!(!scratch.0.join(first.to_string()).exists());
        assert!(store.find(&id("new"), None).unwrap().is_some());
    }

    #[test]
    fn over_its_size_the_trace_gives_up_its_oldest_hour() {
        let scratch = Scratch::new();
        let mut store = Store::new(scratch.0.clone());
        let first = 490_000;
        store
            .put(record("a", first * MS_PER_HOUR), None, None)
            .unwrap();
        store
            .put(record("b", (first + 1) * MS_PER_HOUR), None, None)
            .unwrap();
        // As if the first hour held more than the trace may.
        *store.hours().get_mut(&first).unwrap() = MAX_BYTES + 1;
        store
            .put(record("c", (first + 2) * MS_PER_HOUR), Some(b"x"), None)
            .unwrap();
        assert_eq!(store.find(&id("a"), None).unwrap(), None);
        assert!(store.find(&id("b"), None).unwrap().is_some());
        // With nothing older to give up, the line is written and the pictures are not.
        *store.hours().get_mut(&(first + 2)).unwrap() = MAX_BYTES + 1;
        store
            .put(
                record("d", (first + 2) * MS_PER_HOUR),
                Some(b"x"),
                Some(b"y"),
            )
            .unwrap();
        let line = store.find(&id("d"), None).unwrap().unwrap();
        let read: TraceRecord = serde_json::from_slice(&line).unwrap();
        assert_eq!(read.screenshots, Vec::<String>::new());
        // The record says why they are not there.
        let why: Vec<(&str, PictureSkipped)> = read
            .screenshots_skipped
            .iter()
            .map(|(name, why)| (&**name, *why))
            .collect();
        assert_eq!(
            why,
            [
                (TRACE_AFTER, PictureSkipped::TraceFull),
                (TRACE_BEFORE, PictureSkipped::TraceFull)
            ]
        );
        assert!(store.find(&id("c"), Some(TRACE_BEFORE)).unwrap().is_some());
        // The lines count too. An hour that takes the trace past its size by the allowance
        // with nothing older to give up is given up itself, so the size holds whatever is
        // written in one hour.
        *store.hours().get_mut(&(first + 2)).unwrap() = MAX_BYTES + HOUR_ALLOWANCE + 1;
        store
            .put(record("e", (first + 2) * MS_PER_HOUR), None, None)
            .unwrap();
        assert_eq!(store.find(&id("d"), None).unwrap(), None);
        assert!(store.find(&id("e"), None).unwrap().is_some());
        assert!(store.hours().values().sum::<u64>() < 4096);
    }

    #[test]
    fn trace_removes_address_suffixes_without_changing_the_result() {
        use crate::{control::Control, events::Events, rules::Rules};
        use nb_driver::Policy;
        use nb_guard::{Guard, GuardConfig};
        let events = Events::default();
        let control = Control::new(None, events.clone(), None);
        let rules = Rules::new(
            control,
            Arc::new(Guard::new(GuardConfig::default()).unwrap()),
            events,
        );
        let mut site = crate::rules::tests::pay("trace-form");
        site.facts.url = "https://a.example/order?private=page".to_owned();
        site.target.as_mut().unwrap().href = Some("https://a.example/link#private-link".to_owned());
        let form = site.form.as_mut().unwrap();
        form.action = "https://a.example/post?private=target".to_owned();
        form.values[0].value = "private-hidden".to_owned();
        form.values[0].hidden = true;
        let approval = rules.before_step(&site).unwrap_err().facts.unwrap();
        let mut original = record("trace-form", 490_000 * MS_PER_HOUR);
        original.url_before = "https://a.example/한글?private=before#test".into();
        original.url_after = "https://a.example/done#private-after".into();
        original.steps = serde_json::from_value(json!([
            {
                "step":{"do":"goto","url":"https://a.example/start?private=step"},
                "status":"ok",
                "receipts":[{
                    "type":"navigation","url":"https://a.example/next#private-nav",
                    "within_document":false
                }]
            },
            {
                "step":{"do":"tab","op":"new","url":"https://a.example/more#private-tab"},
                "status":"failed",
                "error":{"code":"timeout","message":"goto https://a.example/more?private=error failed"},
                "approval":approval
            }
        ])).unwrap();
        original.error = Some(ApiError::new(
            ErrorCode::Timeout,
            "could not open /next#private",
        ));
        let line = line_of(&original).unwrap();
        let stored: TraceRecord = serde_json::from_slice(&line).unwrap();
        assert!(!String::from_utf8(line).unwrap().contains("private"));
        assert_eq!(stored.url_before, "https://a.example/한글");
        assert_eq!(stored.url_after, "https://a.example/done");
        assert_eq!(
            json!(stored.steps[0])["step"]["url"],
            "https://a.example/start"
        );
        assert_eq!(
            json!(stored.steps[0])["receipts"][0]["url"],
            "https://a.example/next"
        );
        assert_eq!(
            json!(stored.steps[1])["step"]["url"],
            "https://a.example/more"
        );
        let shown = stored.steps[1].approval.as_ref().unwrap();
        assert_eq!(shown.facts.url, "https://a.example/order");
        assert_eq!(shown.bound.href.as_deref(), Some("https://a.example/link"));
        let sent = shown.bound.form.as_ref().unwrap();
        assert_eq!(sent.action.as_deref(), Some("https://a.example/post"));
        assert_eq!(sent.values[0].value, "<hidden>");
        assert_eq!(
            json!(original.steps[0])["step"]["url"],
            "https://a.example/start?private=step"
        );
        assert_eq!(
            json!(original.steps[1])["approval"]["form"]["action"],
            "https://a.example/post?private=target"
        );
    }

    /// A record is one bounded line. A page can make its address two megabytes long, and a
    /// caller can send a megabyte as its name; neither is written out.
    #[test]
    fn a_record_is_one_bounded_line() {
        let scratch = Scratch::new();
        let mut store = Store::new(scratch.0.clone());
        let mut long = record("long", 490_000 * MS_PER_HOUR);
        long.url_before = format!("https://a.example/?q={}", "가".repeat(1_000_000));
        long.url_after = format!("https://a.example/{}?end=value", "가".repeat(1_000_000));
        long.caller = Some("c".repeat(1_000_000));
        long.error = Some(ApiError::new(ErrorCode::Timeout, "x".repeat(500_000)));
        store.put(long, None, None).unwrap();
        let line = store.find(&id("long"), None).unwrap().unwrap();
        assert!(line.len() < 4 * (TEXT_BYTES + 100), "{} bytes", line.len());
        let read: TraceRecord = serde_json::from_slice(&line).unwrap();
        assert_eq!(read.url_before, "https://a.example/");
        assert!(read.url_after.starts_with("https://a.example/가가"));
        assert!(read.url_after.ends_with('…') && read.url_after.len() <= TEXT_BYTES + 3);
        assert_eq!(read.caller.unwrap().len(), TEXT_BYTES + 3);
        assert_eq!(read.error.unwrap().code, ErrorCode::Timeout);
        // And a record with many long texts is cut once more.
        let mut value = json!({"steps": vec![json!({"text": "y".repeat(3000)}); 100]});
        cut_texts(&mut value, TEXT_BYTES);
        assert!(serde_json::to_vec(&value).unwrap().len() > LINE_BYTES);
        cut_texts(&mut value, SHORT_TEXT_BYTES);
        assert!(serde_json::to_vec(&value).unwrap().len() < LINE_BYTES);
    }

    /// A picture that never comes holds up its own record and nothing else: not the record
    /// of a person's time, not another act, not a lookup. A lookup of the act that waits is
    /// answered once its picture is there.
    #[tokio::test]
    async fn a_slow_picture_holds_up_only_its_own_record() {
        let scratch = Scratch::new();
        let trace = Trace::open(scratch.0.clone());
        let at = 490_000 * MS_PER_HOUR;
        let never = std::future::pending::<Option<Vec<u8>>>;
        trace.write_when_pictured(record("stuck", at), (true, true), never(), never());
        let (comes, late) = oneshot::channel::<Vec<u8>>();
        let late = async move { late.await.ok() };
        let none = std::future::ready(None::<Vec<u8>>);
        trace.write_when_pictured(record("late", at), (true, true), late, none);
        let none = || std::future::ready(None::<Vec<u8>>);
        trace.write_when_pictured(record("quick", at), (false, false), none(), none());
        trace.human(HumanSpan {
            from_ms: at,
            to_ms: at + 9,
            by: None,
            held: true,
            ended: nb_api::control::ControlReason::Release,
        });
        let soon = std::time::Duration::from_secs(5);
        let quick = tokio::time::timeout(soon, trace.record(&id("quick"))).await;
        assert!(quick.unwrap().unwrap().is_some());
        let other = tokio::time::timeout(soon, trace.record(&id("nobody"))).await;
        assert_eq!(other.unwrap().unwrap(), None);
        // The person's time is on the disk although an act before it still waits.
        let human = scratch.0.join("490000").join(HUMAN_FILE);
        for _ in 0..500 {
            if human.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(fs::read_to_string(&human).unwrap().lines().count(), 1);
        // The act whose picture is late: a lookup waits for it, and finds it with the
        // picture that came and a word about the one that did not.
        let looks = tokio::spawn({
            let trace = trace.clone();
            async move { trace.record(&id("late")).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(!looks.is_finished());
        comes.send(b"JPEG".to_vec()).unwrap();
        let line = tokio::time::timeout(soon, looks).await.unwrap().unwrap();
        let read: TraceRecord = serde_json::from_slice(&line.unwrap().unwrap()).unwrap();
        assert_eq!(read.screenshots, [TRACE_BEFORE]);
        assert_eq!(
            read.screenshots_skipped.get(TRACE_AFTER),
            Some(&PictureSkipped::NotTaken)
        );
    }

    #[tokio::test]
    async fn closing_flushes_records_and_human_spans_without_waiting_for_the_browser() {
        let scratch = Scratch::new();
        let trace = Trace::open(scratch.0.clone());
        let at = 490_000 * MS_PER_HOUR;
        let (late, picture) = oneshot::channel();
        trace.write_when_pictured(
            record("closing", at),
            (true, true),
            std::future::ready(Some(b"ready".to_vec())),
            async move { picture.await.ok() },
        );
        trace.human(HumanSpan {
            from_ms: at,
            to_ms: at + 9,
            by: None,
            held: true,
            ended: nb_api::control::ControlReason::Release,
        });
        trace.drain(Instant::now() + crate::DRAIN_GRACE).await;
        assert!(trace.jobs.is_closed());
        assert!(late.send(b"too late".to_vec()).is_err());

        let mut reopened = Store::new(scratch.0.clone());
        let call = id("closing");
        let line = reopened.find(&call, None).unwrap().unwrap();
        let record: TraceRecord = serde_json::from_slice(&line).unwrap();
        assert_eq!(record.screenshots, [TRACE_BEFORE]);
        assert_eq!(
            record.screenshots_skipped.get(TRACE_AFTER),
            Some(&PictureSkipped::NotTaken)
        );
        let human = scratch.0.join("490000").join(HUMAN_FILE);
        assert_eq!(fs::read_to_string(human).unwrap().lines().count(), 1);
    }

    #[test]
    fn a_queued_trace_write_cannot_start_after_the_shutdown_deadline() {
        let scratch = Scratch::new();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        runtime.block_on(async {
            // Occupy the only file worker until the old workspace has closed.
            let (ready, started) = oneshot::channel();
            let (release, blocked) = std::sync::mpsc::channel();
            let busy = tokio::task::spawn_blocking(move || {
                ready.send(()).unwrap();
                let _ = blocked.recv_timeout(std::time::Duration::from_secs(5));
            });
            started.await.unwrap();
            let trace = Trace::open(scratch.0.clone());
            let at = 490_000 * MS_PER_HOUR;
            trace
                .jobs
                .send(Job::Human(HumanSpan {
                    from_ms: at,
                    to_ms: at + 9,
                    by: None,
                    held: true,
                    ended: nb_api::control::ControlReason::Release,
                }))
                .await
                .unwrap();
            // On this single-thread runtime the writer has queued the file
            // operation by the time it yields after taking the message.
            while trace.jobs.capacity() < QUEUE {
                tokio::task::yield_now().await;
            }
            trace.drain(Instant::now()).await;
            release.send(()).unwrap();
            busy.await.unwrap();
        });
        drop(runtime);
        assert!(!scratch.0.join("490000").join(HUMAN_FILE).exists());
    }
}
