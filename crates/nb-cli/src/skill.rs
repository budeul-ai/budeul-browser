//! The installed entry point is independent of the CLI version. The longer
//! guide travels with the executable, including in offline desktop archives.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use nix::errno::Errno;
use nix::fcntl::{AtFlags, OFlag, openat, renameat};
use nix::sys::stat::{Mode, fstat, fstatat, mkdirat};
use nix::unistd::{AccessFlags, Uid, UnlinkatFlags, faccessat, linkat, unlinkat};
use serde::Serialize;
use serde_json::json;

use crate::args::{Global, SkillCommand, SkillTarget};
use crate::output::{self, BOLD, DIM};
use crate::{Exit, Failure, print};

const NAME: &str = "budeul-browser";
const FILE: &str = "SKILL.md";
const SKILL: &[u8] = include_bytes!("../../../skills/budeul-browser/SKILL.md");
// v0.1.1 and v0.1.2 shipped the same launcher. Only exact released
// bytes identify a managed file. A size match alone never does.
const PREVIOUS: &[&[u8]] = &[
    include_bytes!("../compat/skill-v0.1.txt"),
    include_bytes!("../compat/skill-v0.2.0.txt"),
];
const GUIDE: &str = include_str!("../../../skills/budeul-browser/guide.md");
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Missing,
    Installed,
    Outdated,
    Conflict,
}

#[derive(Serialize)]
struct Report {
    target: &'static str,
    path: PathBuf,
    status: Status,
    changed: bool,
}

pub(crate) fn run(command: Option<SkillCommand>, global: &Global) -> Result<Exit, Failure> {
    let json = global.json;
    let Some(command) = command else {
        if json {
            print(&json!({"version": VERSION, "guide": GUIDE}).to_string())?;
        } else {
            print(&format!("budeul-browser {VERSION}\n\n{GUIDE}"))?;
        }
        return Ok(Exit::Ok);
    };
    let (options, desired) = match command {
        SkillCommand::Install(opts) => (opts, Some(Status::Installed)),
        SkillCommand::Uninstall(opts) => (opts, Some(Status::Missing)),
        SkillCommand::Status(opts) => (opts, None),
    };
    let bases: &[(&str, &str)] = match options.target {
        SkillTarget::All => &[("codex", ".agents"), ("claude", ".claude")],
        SkillTarget::Codex => &[("codex", ".agents")],
        SkillTarget::Claude => &[("claude", ".claude")],
    };
    let root = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && (!json || p.to_str().is_some()))
        .ok_or_else(|| {
            Failure::usage("skill management requires an absolute HOME (UTF-8 for JSON)")
        })?;
    let home = File::options()
        .read(true)
        .custom_flags(nix::libc::O_DIRECTORY | nix::libc::O_NOFOLLOW)
        .open(&root)
        .map_err(|e| file_error(&root, &e))?;

    // Lock the one directory shared by all targets before preflight. With
    // per-target locks a parallel uninstall can split a two-target install.
    // Status and uninstall must work without creating a lock file.
    home.lock().map_err(|e| file_error(&root, &e))?;
    // Preflight every selected location before modifying any of them. A
    // conflict in Claude's directory must not remove the user's Codex skill.
    let mut reports = Vec::new();
    for &(target, base) in bases {
        let path = root.join(base).join("skills").join(NAME).join(FILE);
        let (status, _) = visit(&home, base, desired, false).map_err(|e| file_error(&path, &e))?;
        reports.push(Report {
            target,
            path,
            status,
            changed: false,
        });
    }
    if let Some(want) = desired
        && reports.iter().all(|r| r.status != Status::Conflict)
    {
        for (report, &(_, base)) in reports.iter_mut().zip(bases) {
            if report.status != want {
                (report.status, report.changed) =
                    visit(&home, base, desired, true).map_err(|e| file_error(&report.path, &e))?;
            }
        }
    }
    drop(home);
    report(&reports, desired, global)
}

fn file_error(path: &Path, error: &io::Error) -> Failure {
    Failure(Exit::ToolFailed, format!("{}: {error}", path.display()))
}

fn report(reports: &[Report], desired: Option<Status>, global: &Global) -> Result<Exit, Failure> {
    if global.json {
        print(&json!({"version": VERSION, "targets": reports}).to_string())?;
    } else {
        for r in reports {
            let label = match r.status {
                Status::Conflict => "conflict (preserved)",
                Status::Outdated => "outdated (run budeul-browser skill install)",
                Status::Installed if r.changed => "installed",
                Status::Installed if desired.is_none() => "installed",
                Status::Installed => "already installed",
                Status::Missing if r.changed => "removed",
                Status::Missing => "not installed",
            };
            if global.styled() {
                let tone = match r.status {
                    Status::Installed => output::GOOD,
                    Status::Missing if r.changed => DIM,
                    Status::Missing | Status::Outdated => output::WARN,
                    Status::Conflict => output::BAD,
                };
                let path = r.path.to_string_lossy();
                print(&format!(
                    "{tone}●{tone:#} {BOLD}{:<7}{BOLD:#} {tone}{label}{tone:#}\n  {DIM}{}{DIM:#}",
                    r.target,
                    nb_api::PageText(&path)
                ))?;
            } else {
                print(&format!("{}: {label}  {}", r.target, r.path.display()))?;
            }
        }
    }
    if reports.iter().any(|r| r.status == Status::Conflict) {
        return Err(Failure(
            Exit::ToolFailed,
            "Check the conflicting path or select another target with --target. \
             Custom files and links are preserved."
                .into(),
        ));
    }
    if reports
        .iter()
        .any(|r| r.status != desired.unwrap_or(Status::Installed))
    {
        return Ok(Exit::ToolFailed);
    }
    if !global.json && desired == Some(Status::Installed) {
        print(
            "In a new agent session, ask for budeul-browser. Run `budeul-browser skill` for examples.",
        )?;
    }
    Ok(Exit::Ok)
}

// Use directory descriptors for each component so neither a symlinked
// directory nor a replaced path can redirect a write outside the chosen root.
fn directory(parent: &File, name: &str, installing: bool, apply: bool) -> io::Result<File> {
    let flags = OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    let open = || openat(parent, name, flags, Mode::empty());
    let mut fd = open();
    if installing && matches!(fd, Err(Errno::ENOENT)) {
        writable(parent)?;
        if !apply {
            return Err(io::ErrorKind::NotFound.into());
        }
        match mkdirat(parent, name, Mode::S_IRWXU) {
            Ok(()) | Err(Errno::EEXIST) => {}
            Err(error) => return Err(error.into()),
        }
        fd = open();
    }
    let dir = File::from(fd?);
    let meta = dir.metadata()?;
    if meta.uid() != Uid::effective().as_raw() || meta.mode() & 0o002 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(dir)
}

fn writable(dir: &File) -> io::Result<()> {
    if dir.metadata()?.mode() & 0o200 == 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    faccessat(
        dir,
        ".",
        AccessFlags::W_OK | AccessFlags::X_OK,
        AtFlags::empty(),
    )?;
    Ok(())
}

fn visit(
    home: &File,
    base: &str,
    desired: Option<Status>,
    apply: bool,
) -> io::Result<(Status, bool)> {
    let installing = desired == Some(Status::Installed);
    let child = |parent: &File, name: &str| directory(parent, name, installing, apply);
    let locate = || -> io::Result<_> {
        let parent = child(&child(home, base)?, "skills")?;
        let dir = child(&parent, NAME)?;
        let status = inspect(&dir)?;
        if desired.is_some_and(|want| status != want) && status != Status::Conflict {
            writable(&dir)?;
            if !installing {
                writable(&parent)?;
            }
        }
        Ok((parent, dir, status))
    };
    let (parent, dir, status) = match locate() {
        Ok(location) => location,
        Err(e) if e.kind() == io::ErrorKind::NotFound && !(installing && apply) => {
            return Ok((Status::Missing, false));
        }
        Err(e)
            if matches!(
                e.raw_os_error(),
                Some(nix::libc::ENOTDIR | nix::libc::ELOOP)
            ) || e.kind() == io::ErrorKind::PermissionDenied =>
        {
            return Ok((Status::Conflict, false));
        }
        Err(e) => return Err(e),
    };
    if !apply {
        return Ok((status, false));
    }
    match (status, desired) {
        (Status::Missing | Status::Outdated, Some(Status::Installed)) => {
            install(&dir, status)?;
            Ok((Status::Installed, true))
        }
        (Status::Installed | Status::Outdated, Some(Status::Missing)) => {
            unlinkat(&dir, FILE, UnlinkatFlags::NoRemoveDir)?;
            match unlinkat(&parent, NAME, UnlinkatFlags::RemoveDir) {
                Ok(()) | Err(Errno::ENOTEMPTY | Errno::EEXIST) => {}
                Err(error) => return Err(error.into()),
            }
            Ok((Status::Missing, true))
        }
        _ => Ok((status, false)),
    }
}

fn inspect(dir: &File) -> io::Result<Status> {
    let flags = OFlag::O_RDONLY
        | OFlag::O_CLOEXEC
        | OFlag::O_NOFOLLOW
        | OFlag::O_NONBLOCK
        | OFlag::O_NOCTTY;
    let mut file = match openat(dir, FILE, flags, Mode::empty()) {
        Ok(fd) => File::from(fd),
        Err(Errno::ENOENT) => return Ok(Status::Missing),
        Err(Errno::ELOOP | Errno::EACCES | Errno::ENXIO) => return Ok(Status::Conflict),
        Err(error) => return Err(error.into()),
    };
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.uid() != Uid::effective().as_raw()
        || meta.nlink() != 1
        || (meta.len() != SKILL.len() as u64
            && !PREVIOUS.iter().any(|old| meta.len() == old.len() as u64))
    {
        return Ok(Status::Conflict);
    }
    let mut bytes = Vec::new();
    (&mut file).take(meta.len() + 1).read_to_end(&mut bytes)?;
    let opened = fstat(&file)?;
    let current = fstatat(dir, FILE, AtFlags::AT_SYMLINK_NOFOLLOW)?;
    if current.st_ino != opened.st_ino || current.st_dev != opened.st_dev || opened.st_nlink != 1 {
        return Ok(Status::Conflict);
    }
    Ok(if bytes == SKILL {
        Status::Installed
    } else if PREVIOUS.contains(&bytes.as_slice()) {
        Status::Outdated
    } else {
        Status::Conflict
    })
}

fn install(dir: &File, prior: Status) -> io::Result<()> {
    let id = nb_api::new_call_id("skill").map_err(io::Error::other)?;
    let temp = format!(".{}.tmp", id.as_str());
    let flags = OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_CLOEXEC;
    let mut file = File::from(openat(
        dir,
        temp.as_str(),
        flags,
        Mode::S_IRUSR | Mode::S_IWUSR,
    )?);
    let result = (|| -> io::Result<()> {
        file.write_all(SKILL)?;
        file.sync_all()?;
        if prior == Status::Outdated {
            // The home lock serializes CLI writers. Recheck after staging
            // so edits made while the new file was syncing are preserved.
            if inspect(dir)? != Status::Outdated {
                return Err(io::Error::other("skill changed while preparing the update"));
            }
            renameat(dir, temp.as_str(), dir, FILE)?;
        } else {
            // A new installation must never replace an existing path.
            linkat(dir, temp.as_str(), dir, FILE, AtFlags::empty())?;
        }
        Ok(())
    })();
    if prior != Status::Outdated || result.is_err() {
        unlinkat(dir, temp.as_str(), UnlinkatFlags::NoRemoveDir)?;
    }
    result
}
