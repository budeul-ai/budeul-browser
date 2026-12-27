//! Owner-only lifecycle operations. The caller owns the profile's session
//! lease or runs in its actor. The same selection rules apply in either case.
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{Catalog, WorkspaceId, WorkspaceSpec, invalid};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Workspace(WorkspaceId),
    Closed,
    Profile,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub target: Target,
    #[serde(default)]
    pub confirm: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Item {
    pub workspace: WorkspaceId,
    pub name: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Report {
    pub target: Target,
    pub workspaces: Vec<Item>,
    pub count: usize,
    pub deleted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// Serialize desktop catalog writers with the daemon, including when only a
/// sibling workspace is running. Recheck the inode after a competing writer.
pub fn lock_catalog(dir: &Path) -> io::Result<File> {
    let path = dir.join("catalog.lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(&path)?;
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.uid() != nix::unistd::Uid::effective().as_raw()
        || meta.mode() & 0o077 != 0
        || meta.nlink() != 1
    {
        return Err(invalid("expected a private catalog lock"));
    }
    file.lock()?;
    let current = fs::symlink_metadata(path)?;
    if meta.dev() != current.dev() || meta.ino() != current.ino() {
        return Err(invalid("catalog changed while acquiring its lock"));
    }
    Ok(file)
}

fn directory(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
        Ok(meta)
            if !meta.is_dir()
                || meta.mode() & 0o077 != 0
                || meta.uid() != nix::unistd::Uid::effective().as_raw() =>
        {
            Err(invalid("expected a private directory, not a link"))
        }
        Ok(meta) => Ok(Some(meta)),
    }
}

// A review identifies the profile incarnation and the exact set of closed
// registrations. No token, external thread id or private path goes on the wire.
fn review(
    data: &Path,
    catalog: &Catalog,
    request: &Request,
    items: &[&WorkspaceSpec],
    paths: &[PathBuf],
) -> io::Result<Report> {
    let root = directory(data)?.ok_or_else(|| invalid("profile does not exist"))?;
    let mut hash = Sha256::new();
    hash.update(root.dev().to_be_bytes());
    hash.update(root.ino().to_be_bytes());
    hash.update(serde_json::to_vec(&(catalog, &request.target, items)).map_err(io::Error::other)?);
    for path in paths {
        if let Some(meta) = directory(path)? {
            hash.update([1]);
            hash.update(meta.dev().to_be_bytes());
            hash.update(meta.ino().to_be_bytes());
            hash.update(meta.ctime().to_be_bytes());
            hash.update(meta.ctime_nsec().to_be_bytes());
        } else {
            hash.update([0]);
        }
    }
    let token = format!("{:x}", hash.finalize());
    if let Some(expected) = &request.confirm
        && *expected != token
    {
        return Err(invalid("deletion selection changed; preview again"));
    }
    let workspaces: Vec<_> = items
        .iter()
        .filter(|w| !catalog.public_search || !w.id.is_default())
        .map(|w| Item {
            workspace: w.id.clone(),
            name: w.name.clone(),
        })
        .collect();
    Ok(Report {
        target: request.target.clone(),
        count: workspaces.len(),
        workspaces,
        deleted: request.confirm.is_some(),
        confirm: request.confirm.is_none().then_some(token),
    })
}

/// The desktop owner holds the profile's exclusive directory and daemon locks.
pub fn review_profile(data: &Path, run: &Path, request: &Request) -> io::Result<Report> {
    if request.target != Target::Profile {
        return Err(invalid("expected profile deletion"));
    }
    let catalog = Catalog::read(data)?;
    let rows = catalog.workspaces.iter().collect::<Vec<_>>();
    review(
        data,
        &catalog,
        request,
        &rows,
        &[data.to_owned(), run.to_owned()],
    )
}

/// The catalog commit is short. Keep the profile directory pinned while
/// removing potentially large download and trace trees outside the actor.
#[must_use]
pub struct Change {
    report: Report,
    paths: Vec<PathBuf>,
    _directory: File,
}

impl Change {
    pub fn finish(self) -> io::Result<Report> {
        let mut error = None;
        for path in self.paths {
            if let Err(e) = fs::remove_dir_all(path)
                && e.kind() != io::ErrorKind::NotFound
            {
                error.get_or_insert(e);
            }
        }
        if let Some(e) = error {
            return Err(io::Error::other(format!(
                "workspace registration removed but storage cleanup failed: {e}"
            )));
        }
        Ok(self.report)
    }
}

/// The manager serializes opens against this operation. A slot remains active
/// through its final drain, even after it has stopped accepting agent calls.
pub fn workspaces(
    data: &Path,
    run: &Path,
    request: &Request,
    active: impl Fn(&WorkspaceId) -> bool,
) -> io::Result<Change> {
    let hold = File::open(data)?;
    hold.try_lock_shared()
        .map_err(|_| io::Error::other("profile operation in progress"))?;
    let _lock = lock_catalog(data)?;
    let mut catalog = Catalog::read(data)?;
    let rows = match &request.target {
        Target::Profile => return Err(invalid("profile deletion requires the desktop owner")),
        Target::Workspace(id) => {
            if id.is_default() {
                return Err(invalid("the default workspace cannot be deleted"));
            }
            let spec = catalog
                .get(id)
                .ok_or_else(|| invalid("unknown workspace"))?;
            if active(id) {
                return Err(invalid("close the workspace before deleting it"));
            }
            vec![spec]
        }
        Target::Closed => catalog
            .workspaces
            .iter()
            .filter(|w| !w.id.is_default() && !active(&w.id))
            .collect(),
    };
    let mut paths = Vec::with_capacity(rows.len() * 2);
    if !rows.is_empty() {
        directory(&data.join("workspaces"))?;
        directory(&run.join("ws"))?;
    }
    for spec in &rows {
        paths.push(spec.id.data_dir(data));
        paths.push(spec.id.run_dir(run));
    }
    let report = review(data, &catalog, request, &rows, &paths)?;
    if !report.deleted || rows.is_empty() {
        return Ok(Change {
            report,
            paths: Vec::new(),
            _directory: hold,
        });
    }
    // Atomically revoke *all* registrations before removing any files. A
    // crash or partial disk failure cannot attach old data to a new thread.
    catalog
        .retired
        .extend(report.workspaces.iter().map(|w| w.workspace.clone()));
    catalog
        .workspaces
        .retain(|w| !catalog.retired.contains(&w.id));
    catalog.write(data)?;
    Ok(Change {
        report,
        paths,
        _directory: hold,
    })
}
