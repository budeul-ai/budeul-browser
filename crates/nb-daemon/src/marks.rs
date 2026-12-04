//! The driver's counters over restarts of the daemon: the next ref, snapshot and tab number.
//!
//! A ref the agent holds from before a restart must not come to name another element after
//! it, so the numbers only grow. The file holds a mark above every number that has left the
//! daemon, and the daemon starts the driver from the marks.
//!
//! The marks are moved before the numbers are given out, not after: a call begins only when
//! every mark is a call's worth of numbers ([`Room`]) ahead, and a call that cannot have that
//! written is refused before it does anything. A call that ends has therefore nothing to
//! write, and a disk that fills up while an `act` runs cannot take the result of the steps
//! that ran. Only a call that used more than the room has its marks moved when it ends.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use nb_driver::Counters;
use serde::{Deserialize, Serialize};

const FILE: &str = "counters.json";
const SCRATCH: &str = "counters.json.new";

/// How far ahead of the numbers in use a mark is kept, and how far it is put when it has to be
/// moved. A restart skips at most `block` numbers, which is why they are small: the numbers
/// are written into every line the model reads.
struct Room {
    /// What a call may use without a write when it ends.
    room: u64,
    block: u64,
}

/// A page with more new elements than this in one call is rare; the refs of one that has them
/// are covered when the call ends.
const REFS: Room = Room {
    room: 2_048,
    block: 4_096,
};
/// A call shows a page once or twice.
const SNAPSHOTS: Room = Room {
    room: 64,
    block: 256,
};
/// A call has at most 20 steps, and each can open a tab.
const TABS: Room = Room {
    room: 32,
    block: 64,
};

impl Room {
    /// Whether `mark` leaves a call its room above `next`.
    fn holds(&self, mark: u64, next: u64) -> bool {
        mark >= next.saturating_add(self.room)
    }

    /// Where the mark goes: a block above `next`, and never down.
    fn ahead(&self, mark: u64, next: u64) -> u64 {
        if self.holds(mark, next) {
            mark
        } else {
            mark.max(next.saturating_add(self.block))
        }
    }
}

/// Whether a call stayed under the marks that [`Marks::cover`] made for it: `before` is what
/// was covered when it began, `after` what the driver gives out next now that it has ended.
#[must_use]
pub fn within(before: Counters, after: Counters) -> bool {
    after.next_ref <= before.next_ref.saturating_add(REFS.room)
        && after.next_snapshot <= before.next_snapshot.saturating_add(SNAPSHOTS.room)
        && after.next_tab <= before.next_tab.saturating_add(TABS.room)
}

/// The file: for each kind of number, a mark above every one that was given out.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    refs: u64,
    snapshots: u64,
    tabs: u64,
}

#[derive(Debug)]
pub struct Marks {
    dir: PathBuf,
    reserved: Counters,
}

impl Marks {
    /// Reads the marks kept in `dir`. Without a file the counters start at one; a file that
    /// cannot be read is an error, because guessing could hand out a ref a second time.
    pub fn open(dir: &Path) -> io::Result<Self> {
        let path = dir.join(FILE);
        let reserved = match fs::read(&path) {
            Ok(bytes) => {
                let stored: Stored = serde_json::from_slice(&bytes).map_err(|error| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "{} is not the counters file this daemon writes ({error}); remove it to count from 1 again",
                            path.display()
                        ),
                    )
                })?;
                Counters {
                    next_ref: stored.refs,
                    next_snapshot: stored.snapshots,
                    next_tab: stored.tabs,
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Counters::default(),
            Err(error) => return Err(error),
        };
        Ok(Self {
            dir: dir.to_owned(),
            reserved,
        })
    }

    /// Where the driver starts counting: above everything a daemon before this one gave out.
    #[must_use]
    pub fn start(&self) -> Counters {
        self.reserved
    }

    /// Makes sure the marks on the disk leave a call its room above `next`, the numbers the
    /// driver gives out next. Before a call begins; an error means that the call must not.
    pub fn cover(&mut self, next: Counters) -> io::Result<()> {
        let reserved = self.reserved;
        let ahead = Counters {
            next_ref: REFS.ahead(reserved.next_ref, next.next_ref),
            next_snapshot: SNAPSHOTS.ahead(reserved.next_snapshot, next.next_snapshot),
            next_tab: TABS.ahead(reserved.next_tab, next.next_tab),
        };
        if ahead != reserved {
            self.write(ahead)?;
            self.reserved = ahead;
        }
        Ok(())
    }

    /// Replaces the file in one step, so that it is the old marks or the new ones, never half.
    fn write(&self, marks: Counters) -> io::Result<()> {
        let stored = Stored {
            refs: marks.next_ref,
            snapshots: marks.next_snapshot,
            tabs: marks.next_tab,
        };
        let scratch = self.dir.join(SCRATCH);
        let mut file = File::create(&scratch)?;
        file.write_all(&serde_json::to_vec(&stored)?)?;
        file.sync_data()?;
        fs::rename(&scratch, self.dir.join(FILE))?;
        File::open(&self.dir)?.sync_all()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::tests::Scratch;

    fn counters(next_ref: u64, next_snapshot: u64, next_tab: u64) -> Counters {
        Counters {
            next_ref,
            next_snapshot,
            next_tab,
        }
    }

    fn on_disk(scratch: &Scratch) -> Counters {
        Marks::open(&scratch.0).unwrap().start()
    }

    #[test]
    fn a_new_volume_counts_from_one_and_has_its_marks_before_the_first_call() {
        let scratch = Scratch::new();
        let mut marks = Marks::open(&scratch.0).unwrap();
        assert_eq!(marks.start(), Counters::default());
        assert!(!scratch.0.join(FILE).exists());
        marks.cover(Counters::default()).unwrap();
        assert_eq!(
            on_disk(&scratch),
            counters(1 + REFS.block, 1 + SNAPSHOTS.block, 1 + TABS.block)
        );
    }

    /// The marks are on the disk before a call uses the numbers under them, so a call that
    /// stays in its room leaves nothing to write, and the next call writes only when the room
    /// has been used up.
    #[test]
    fn a_call_in_its_room_writes_nothing_when_it_ends_or_when_the_next_begins() {
        let scratch = Scratch::new();
        let mut marks = Marks::open(&scratch.0).unwrap();
        let before = counters(38, 3, 2);
        marks.cover(before).unwrap();
        let written = fs::read(scratch.0.join(FILE)).unwrap();
        assert_eq!(
            on_disk(&scratch),
            counters(38 + REFS.block, 3 + SNAPSHOTS.block, 2 + TABS.block)
        );

        let after = counters(38 + REFS.room, 3 + SNAPSHOTS.room, 2 + TABS.room);
        assert!(within(before, after));
        let marked = on_disk(&scratch);
        assert!(
            after.next_ref <= marked.next_ref
                && after.next_snapshot <= marked.next_snapshot
                && after.next_tab <= marked.next_tab
        );
        // The next call still has its room: nothing is written.
        marks.cover(after).unwrap();
        assert_eq!(fs::read(scratch.0.join(FILE)).unwrap(), written);
        assert!(!scratch.0.join(SCRATCH).exists());
        // One number further and it has not.
        marks.cover(counters(after.next_ref + 1, 4, 2)).unwrap();
        assert_eq!(
            on_disk(&scratch),
            counters(
                after.next_ref + 1 + REFS.block,
                marked.next_snapshot,
                marked.next_tab
            )
        );
    }

    #[test]
    fn a_call_that_used_more_than_its_room_is_told_apart() {
        let before = counters(10, 2, 2);
        assert!(within(before, before));
        assert!(!within(before, counters(10 + REFS.room + 1, 2, 2)));
        assert!(!within(before, counters(10, 2 + SNAPSHOTS.room + 1, 2)));
        assert!(!within(before, counters(10, 2, 2 + TABS.room + 1)));
    }

    /// The call is refused, and what the daemon holds is what the disk holds: the next call
    /// tries again.
    #[test]
    fn marks_that_cannot_be_written_are_an_error_before_the_call() {
        let scratch = Scratch::new();
        let mut marks = Marks::open(&scratch.0).unwrap();
        marks.cover(counters(1, 1, 1)).unwrap();
        let marked = on_disk(&scratch);
        // Nothing can be written where the scratch file goes.
        fs::create_dir(scratch.0.join(SCRATCH)).unwrap();
        // A call that has its room needs no write and is not refused.
        marks.cover(counters(2, 1, 1)).unwrap();
        let past = counters(marked.next_ref, 1, 1);
        assert!(marks.cover(past).is_err());
        assert_eq!(on_disk(&scratch), marked);
        fs::remove_dir(scratch.0.join(SCRATCH)).unwrap();
        marks.cover(past).unwrap();
        assert_eq!(on_disk(&scratch).next_ref, marked.next_ref + REFS.block);
    }

    #[test]
    fn a_file_that_is_not_the_counters_is_refused_with_what_to_do() {
        let scratch = Scratch::new();
        fs::write(scratch.0.join(FILE), b"{\"refs\": ").unwrap();
        let error = Marks::open(&scratch.0).unwrap_err().to_string();
        assert!(
            error.contains("counters.json") && error.contains("remove it"),
            "{error}"
        );
    }
}
