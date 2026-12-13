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

use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File, Metadata};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path};

use nix::errno::Errno;
use nix::fcntl::{OFlag, openat};
use nix::sys::stat::{Mode, mkdirat, umask};
use nix::unistd::getuid;

use crate::config::Config;

/// Profile, downloads and journal.
pub const PRIVATE: u32 = 0o700;
/// The run directory.
pub const RUN: u32 = 0o755;
/// What no file the daemon or its children create may allow: anything for group and others.
const NOT_SHARED: u32 = 0o077;
/// A file in a private directory.
const PRIVATE_FILE: u32 = 0o600;
const LOCAL_FILE_FLAGS: i32 = nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK | nix::libc::O_NOCTTY;

fn owned_file(meta: &Metadata) -> bool {
    meta.is_file() && meta.uid() == getuid().as_raw() && meta.nlink() == 1
}

/// From now on, files and directories this process and its children create are this user's
/// alone, whatever mode the code that creates them asks for.
pub fn private_by_default() {
    umask(Mode::S_IRWXG | Mode::S_IRWXO);
}

/// A kernel-held lease on a desktop session. The file is never unlinked: competing
/// launchers always contend on the same inode, even after a crash.
pub fn lock_session(dir: &Path) -> io::Result<File> {
    let path = dir.join("daemon.lock");
    let invalid = || io::Error::new(io::ErrorKind::PermissionDenied, "invalid profile lock file");
    match fs::symlink_metadata(&path) {
        Ok(meta) if !owned_file(&meta) => return Err(invalid()),
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(PRIVATE_FILE)
        .custom_flags(LOCAL_FILE_FLAGS)
        .open(path)?;
    if !owned_file(&file.metadata()?) {
        return Err(invalid());
    }
    file.try_lock().map_err(|error| {
        io::Error::other(format!("cannot lock session {}: {error}", dir.display()))
    })?;
    Ok(file)
}

/// The caller already holds the desktop profile leases. Each workspace gets
/// private sockets, downloads, journal and trace. The default keeps the
/// profile's original paths. Server run-directory permissions are unchanged.
pub fn prepare_workspace(config: &Config) -> io::Result<()> {
    let workspace = if config.managed() {
        let (data, run) = config.profile_roots();
        let id = config.initial_workspace();
        if config.run_dir != id.run_dir(run) || config.data_dir != id.data_dir(data) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "workspace paths are not scoped",
            ));
        }
        private_descendant(run, &config.run_dir)?;
        Some(private_descendant(data, &config.data_dir)?)
    } else {
        None
    };
    for dir in [
        config.profile_dir(),
        config.downloads_dir(),
        config.journal_dir(),
        config.trace_dir(),
    ] {
        if let Some(root) = &workspace {
            let name = dir.file_name().ok_or_else(invalid_path)?;
            private_child(root, name)?;
        } else {
            own(&dir, PRIVATE)?;
        }
    }
    let journal = config.journal_dir();
    tighten_files(&journal).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "cannot make the files in {} private: {error}",
                journal.display()
            ),
        )
    })
}

/// Walk from the already-private profile root one directory at a time.
/// Recursive mkdir or checking just the leaf would follow a symlink at
/// workspaces/, ws/ or the workspace id and could chmod another profile.
fn private_descendant(root: &Path, target: &Path) -> io::Result<File> {
    let mut parent = File::options()
        .read(true)
        .custom_flags(nix::libc::O_DIRECTORY | nix::libc::O_NOFOLLOW)
        .open(root)?;
    let meta = parent.metadata()?;
    if meta.uid() != getuid().as_raw() || meta.mode() & NOT_SHARED != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "workspace root is not private",
        ));
    }
    for part in target
        .strip_prefix(root)
        .map_err(|_| invalid_path())?
        .components()
    {
        let Component::Normal(name) = part else {
            return Err(invalid_path());
        };
        parent = private_child(&parent, name)?;
    }
    Ok(parent)
}

fn invalid_path() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "invalid workspace path")
}

fn private_child(parent: &File, name: &OsStr) -> io::Result<File> {
    match mkdirat(parent, name, Mode::S_IRWXU) {
        Ok(()) | Err(Errno::EEXIST) => {}
        Err(error) => return Err(error.into()),
    }
    let flags = OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC | OFlag::O_RDONLY;
    let child = File::from(openat(parent, name, flags, Mode::empty())?);
    let found = child.metadata()?;
    if found.uid() != getuid().as_raw() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "workspace directory has another owner",
        ));
    }
    if found.mode() & 0o7777 != PRIVATE {
        child.set_permissions(fs::Permissions::from_mode(PRIVATE))?;
    }
    Ok(child)
}

/// Makes the files directly in `dir` that belong to this user 0600 where they allow more.
fn tighten_files(dir: &Path) -> io::Result<()> {
    let invalid = || io::Error::new(io::ErrorKind::PermissionDenied, "invalid journal file");
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let found = entry.metadata()?;
        if !owned_file(&found) {
            // These names are opened when loading a journal or reserving refs.
            // A FIFO here could otherwise stall every workspace on the daemon.
            if entry.file_name().to_str().is_some_and(|name| {
                matches!(name, "counters.json" | "counters.json.new")
                    || name
                        .strip_suffix(".jsonl")
                        .is_some_and(|stem| stem.parse::<u64>().is_ok())
            }) {
                return Err(invalid());
            }
            continue;
        }
        if found.mode() & NOT_SHARED != 0 {
            let file = File::options()
                .read(true)
                .custom_flags(LOCAL_FILE_FLAGS)
                .open(entry.path())?;
            let opened = file.metadata()?;
            if !owned_file(&opened) || (found.dev(), found.ino()) != (opened.dev(), opened.ino()) {
                return Err(invalid());
            }
            file.set_permissions(fs::Permissions::from_mode(PRIVATE_FILE))?;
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
    use nb_api::workspace::WorkspaceId;

    fn native_profile(temp: &Scratch) -> Config {
        let data = temp.0.join("data");
        let run = temp.0.join("run");
        own(&data, PRIVATE).unwrap();
        own(&run, PRIVATE).unwrap();
        Config::from_lookup(|name| match name {
            "BUDEUL_BROWSER_DESKTOP" | "BUDEUL_BROWSER_DESKTOP_NATIVE" => Some("1".into()),
            "BUDEUL_BROWSER_DESKTOP_WORKSPACE" => Some("chat".into()),
            "BUDEUL_BROWSER_DATA_DIR" => Some(data.to_str().unwrap().into()),
            "BUDEUL_BROWSER_RUN_DIR" => Some(run.to_str().unwrap().into()),
            _ => None,
        })
        .unwrap()
    }

    #[test]
    fn starting_a_named_workspace_only_prepares_its_own_private_tree() {
        let temp = Scratch::new();
        let profile = native_profile(&temp);
        assert!(
            prepare_workspace(&profile).is_err(),
            "named id at the default path"
        );
        let default = profile.workspace(&WorkspaceId::default(), None).unwrap();
        let named = profile.into_initial_workspace();
        let data = default.data_dir.join("workspaces");
        let run = default.run_dir.join("ws");
        for path in [&data, &run] {
            fs::create_dir(path).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        prepare_workspace(&named).unwrap();
        for dir in [
            data,
            run,
            named.data_dir.clone(),
            named.run_dir.clone(),
            named.profile_dir(),
            named.downloads_dir(),
            named.trace_dir(),
            named.journal_dir(),
        ] {
            assert_eq!(mode(&dir), PRIVATE, "{dir:?}");
        }
        let record = named.journal_dir().join("42.jsonl");
        fs::write(&record, b"{}").unwrap();
        fs::set_permissions(&record, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!default.journal_dir().exists());
        prepare_workspace(&default).unwrap();
        assert!(default.journal_dir().is_dir());
        assert_eq!(mode(&record), 0o644);
        prepare_workspace(&named).unwrap();
        assert_eq!(mode(&record), PRIVATE_FILE);
        assert_eq!(fs::read(record).unwrap(), b"{}");
    }

    #[test]
    fn rejects_workspace_symlinks_without_touching_their_targets() {
        for component in [
            "data/workspaces",
            "data/workspaces/chat",
            "data/workspaces/chat/profile",
            "data/workspaces/chat/downloads",
            "data/workspaces/chat/trace",
            "data/workspaces/chat/journal",
            "run/ws",
            "run/ws/chat",
        ] {
            let temp = Scratch::new();
            let config = native_profile(&temp).into_initial_workspace();
            let link = temp.0.join(component);
            let outside = temp.0.join("another-profile");
            fs::create_dir(&outside).unwrap();
            fs::set_permissions(&outside, fs::Permissions::from_mode(0o755)).unwrap();
            let keep = outside.join("keep");
            fs::write(&keep, b"untouched").unwrap();
            fs::set_permissions(&keep, fs::Permissions::from_mode(0o644)).unwrap();
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            assert!(prepare_workspace(&config).is_err(), "{component}");
            assert_eq!(fs::read_link(link).unwrap(), outside);
            assert_eq!(mode(&outside), 0o755);
            assert_eq!(mode(&keep), 0o644);
            assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
        }
    }

    #[test]
    fn a_profile_lock_or_workspace_journal_cannot_be_a_pipe_or_an_alias() {
        let temp = Scratch::new();
        let profile = native_profile(&temp);
        let lock = profile.data_dir.join("daemon.lock");
        let config = profile.into_initial_workspace();
        prepare_workspace(&config).unwrap();
        let other = temp.0.join("other");
        fs::write(&other, b"untouched").unwrap();
        fs::set_permissions(&other, fs::Permissions::from_mode(0o644)).unwrap();
        for path in [
            &lock,
            &config.journal_dir().join("counters.json"),
            &config.journal_dir().join("counters.json.new"),
            &config.journal_dir().join("123456.jsonl"),
        ] {
            let rejected = || {
                if path == &lock {
                    lock_session(path.parent().unwrap()).is_err()
                } else {
                    prepare_workspace(&config).is_err()
                }
            };
            nix::unistd::mkfifo(path, Mode::S_IRUSR | Mode::S_IWUSR).unwrap();
            assert!(rejected(), "FIFO at {path:?}");
            fs::remove_file(path).unwrap();
            std::os::unix::fs::symlink(&other, path).unwrap();
            assert!(rejected(), "symlink at {path:?}");
            fs::remove_file(path).unwrap();
            fs::hard_link(&other, path).unwrap();
            assert!(rejected(), "hard link at {path:?}");
            fs::remove_file(path).unwrap();
            assert_eq!(mode(&other), 0o644);
            assert_eq!(fs::read(&other).unwrap(), b"untouched");
        }
        prepare_workspace(&config).unwrap();
        assert!(lock_session(lock.parent().unwrap()).is_ok());
    }

    #[test]
    fn server_workspace_preserves_the_public_run_directory() {
        let temp = Scratch::new();
        let run = temp.0.join("run");
        let config = Config::from_lookup(|name| match name {
            "BUDEUL_BROWSER_RUN_DIR" => Some(run.to_str().unwrap().into()),
            "BUDEUL_BROWSER_DATA_DIR" => Some(temp.0.join("data").to_str().unwrap().into()),
            _ => None,
        })
        .unwrap();
        own(&run, RUN).unwrap();
        prepare_workspace(&config).unwrap();
        assert_eq!(mode(&run), RUN);
        assert_eq!(mode(&config.journal_dir()), PRIVATE);
    }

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
