//! The daemon's directories: made by the daemon with its modes, or checked when they exist.
//!
//! On the volume, `profile/`, `downloads/` and `journal/` are the daemon user's alone (0700):
//! they hold cookies, downloaded files and what the agent typed. The run directory holds the
//! sockets and the display's cookie: others pass through it to reach `agent.sock`, but only the
//! daemon's user may change what is in it (0755). A directory that exists with a looser mode is
//! made strict; one that belongs to another user is refused, because whoever owns it could put
//! their own `control.sock` there or replace the cookie file.
//!
//! Every file the daemon and its children create is the daemon user's alone (umask 077): the
//! journal and the counters file, the profile, downloads, the display's cookie. The sockets are
//! the exception, and get their modes after they are bound. Journal files an earlier daemon
//! left with a looser mode are made 0600 at start.

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::Path;

use nix::sys::stat::{Mode, umask};
use nix::unistd::getuid;

/// Profile, downloads and journal.
pub const PRIVATE: u32 = 0o700;
/// The run directory.
pub const RUN: u32 = 0o755;
/// What no file the daemon or its children create may allow: anything for group and others.
const NOT_SHARED: u32 = 0o077;
/// A file in a private directory.
const PRIVATE_FILE: u32 = 0o600;

/// From now on, files and directories this process and its children create are this user's
/// alone, whatever mode the code that creates them asks for.
pub fn private_by_default() {
    umask(Mode::S_IRWXG | Mode::S_IRWXO);
}

/// A kernel-held lease on a desktop session. The file is never unlinked: competing
/// launchers always contend on the same inode, even after a crash.
pub fn lock_session(dir: &Path) -> io::Result<fs::File> {
    let file = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("daemon.lock"))?;
    file.try_lock().map_err(|error| {
        io::Error::other(format!("cannot lock session {}: {error}", dir.display()))
    })?;
    Ok(file)
}

/// Makes the files directly in `dir` that belong to this user 0600 where they allow more.
pub fn tighten_files(dir: &Path) -> io::Result<()> {
    let user = getuid().as_raw();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        // Not followed: a link is not the daemon's file to change.
        let found = entry.metadata()?;
        if found.is_file() && found.uid() == user && found.mode() & NOT_SHARED != 0 {
            fs::set_permissions(entry.path(), fs::Permissions::from_mode(PRIVATE_FILE))?;
        }
    }
    Ok(())
}

/// Makes `path` a directory of this user with exactly `mode`, creating it (and its missing
/// parents) if needed.
pub fn own(path: &Path, mode: u32) -> io::Result<()> {
    let shown = path.display();
    let context = |what: &str, error: io::Error| {
        io::Error::new(error.kind(), format!("{what} {shown}: {error}"))
    };
    match DirBuilder::new().recursive(true).mode(mode).create(path) {
        Ok(()) => {}
        Err(error) => return Err(context("cannot create", error)),
    }
    let found = fs::symlink_metadata(path).map_err(|error| context("cannot inspect", error))?;
    if !found.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            format!("{shown} is not a directory"),
        ));
    }
    let user = getuid().as_raw();
    if found.uid() != user {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "{shown} belongs to uid {}, not to the daemon's user (uid {user}); give it to \
                 that user or let the daemon create it",
                found.uid()
            ),
        ));
    }
    if found.mode() & 0o7777 != mode {
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .map_err(|error| context("cannot set the mode of", error))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::tests::Scratch;

    #[test]
    fn profile_lease_survives_second_opener_and_releases_on_drop() {
        let scratch = Scratch::new();
        let first = lock_session(&scratch.0).unwrap();
        assert!(lock_session(&scratch.0).is_err());
        drop(first);
        assert!(lock_session(&scratch.0).is_ok());
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().mode() & 0o7777
    }

    #[test]
    fn creates_a_missing_directory_with_its_mode() {
        let scratch = Scratch::new();
        let journal = scratch.0.join("data/journal");
        own(&journal, PRIVATE).unwrap();
        assert_eq!(mode(&journal), 0o700);
        let run = scratch.0.join("run");
        own(&run, RUN).unwrap();
        assert_eq!(mode(&run), 0o755);
    }

    #[test]
    fn makes_a_looser_directory_strict_and_leaves_a_right_one_alone() {
        let scratch = Scratch::new();
        // As an earlier daemon left the journal (umask 022), and as an emptyDir comes.
        let journal = scratch.0.join("journal");
        fs::create_dir(&journal).unwrap();
        fs::set_permissions(&journal, fs::Permissions::from_mode(0o755)).unwrap();
        own(&journal, PRIVATE).unwrap();
        assert_eq!(mode(&journal), 0o700);
        let run = scratch.0.join("run");
        fs::create_dir(&run).unwrap();
        fs::set_permissions(&run, fs::Permissions::from_mode(0o1777)).unwrap();
        own(&run, RUN).unwrap();
        assert_eq!(mode(&run), 0o755);
        own(&run, RUN).unwrap();
        assert_eq!(mode(&run), 0o755);
    }

    #[test]
    fn files_made_after_the_umask_are_private_and_old_journal_files_are_tightened() {
        let scratch = Scratch::new();
        let old = scratch.0.join("498980.jsonl");
        fs::write(&old, b"{}\n").unwrap();
        fs::set_permissions(&old, fs::Permissions::from_mode(0o644)).unwrap();
        let link = scratch.0.join("link");
        std::os::unix::fs::symlink("/etc/hostname", &link).unwrap();
        let before = umask(Mode::S_IWGRP | Mode::S_IWOTH);
        private_by_default();
        // As the journal and marks.rs create theirs: with the default mode, 0666 before umask.
        let new = scratch.0.join("counters.json");
        fs::write(&new, b"{}").unwrap();
        let made = scratch.0.join("made");
        fs::create_dir(&made).unwrap();
        umask(before);
        assert_eq!(mode(&new), 0o600);
        assert_eq!(mode(&made), 0o700);
        assert_eq!(mode(&old), 0o644);
        tighten_files(&scratch.0).unwrap();
        assert_eq!(mode(&old), 0o600);
        assert_eq!(mode(&made), 0o700, "only files");
    }

    #[test]
    fn refuses_a_file_and_a_directory_of_another_user() {
        let scratch = Scratch::new();
        let file = scratch.0.join("file");
        fs::write(&file, b"").unwrap();
        assert!(own(&file, RUN).is_err());
        // `/` belongs to root; the test runs as another user.
        if getuid().as_raw() != 0 {
            let refused = own(Path::new("/"), RUN).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
            assert!(
                refused.to_string().contains("belongs to uid 0"),
                "{refused}"
            );
        }
    }
}
