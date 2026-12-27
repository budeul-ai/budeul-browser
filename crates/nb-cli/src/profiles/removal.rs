//! Bind owner operations to a directory, even across a same-name recreation.
use std::fs::{self, File};
use std::io;
use std::path::PathBuf;

use super::{Profile, data_root, private_file};
use nb_api::workspace::WorkspaceId;
use nb_api::workspace::deletion::{self, Report, Request, Target, lock_catalog};

pub enum Removal {
    Local(Report),
    Manager(PathBuf),
}

pub struct Owner {
    id: WorkspaceId,
    profile: Profile,
    directory: File,
}

impl Owner {
    pub fn bind(id: WorkspaceId) -> io::Result<Self> {
        let profile = Profile::existing(id.as_str())?;
        let directory = profile.pin()?;
        directory.unlock()?;
        Ok(Self {
            id,
            profile,
            directory,
        })
    }

    #[must_use]
    pub fn id(&self) -> &WorkspaceId {
        &self.id
    }

    pub fn verify(&self) -> io::Result<()> {
        self.profile.verify_directory(&self.directory)
    }

    /// Only a stopped desktop profile can be removed in its entirety.
    /// For an active profile, the actor must choose closed workspaces.
    pub fn remove(&self, request: &Request) -> io::Result<Removal> {
        let whole = request.target == Target::Profile;
        if whole && self.id.is_default() {
            return Err(io::Error::other("the default profile cannot be deleted"));
        }
        let _dir = self.profile.lease(whole)?;
        self.verify()?;
        let data = &self.profile.data;
        if whole
            && !data.join("workspaces.json").try_exists()?
            && !data.join("daemon.lock").try_exists()?
        {
            return Err(io::Error::other("unrecognized profile directory"));
        }
        let run = self.profile.run_dir()?;
        let launch_guard = if run.try_exists()? {
            let launch = private_file(&run.join("launcher.lock"), true)?;
            launch
                .try_lock()
                .map_err(|_| io::Error::other("profile operation in progress"))?;
            Some(launch)
        } else {
            None
        };
        let daemon = private_file(&data.join("daemon.lock"), true)?;
        match daemon.try_lock() {
            Ok(()) => (),
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
            Err(std::fs::TryLockError::WouldBlock) if !whole => return Ok(Removal::Manager(run)),
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(io::Error::other(
                    "close all workspaces before deleting this profile",
                ));
            }
        }
        if !whole {
            let change = deletion::workspaces(data, &run, request, |_| false)?;
            drop(daemon);
            drop(launch_guard);
            return change.finish().map(Removal::Local);
        }
        let root = data_root()?;
        let guard = lock_catalog(&root)?;
        let _catalog = lock_catalog(data)?;
        let report = deletion::review_profile(data, &run, request)?;
        if report.deleted {
            // Unpublish atomically before releasing the short ownership lock.
            // Any new profile at this ID has a different Electron storage key.
            let hidden = root.join("profiles").join(format!(
                ".{}",
                nb_api::new_call_id("deleted").map_err(io::Error::other)?
            ));
            fs::rename(data, &hidden)?;
            drop(guard);
            let sockets = fs::remove_dir_all(&run);
            fs::remove_dir_all(&hidden).map_err(|err| {
                io::Error::other(format!("profile removed but storage cleanup failed: {err}"))
            })?;
            if let Err(err) = sockets
                && err.kind() != io::ErrorKind::NotFound
            {
                return Err(io::Error::other(format!(
                    "profile removed but run directory cleanup failed: {err}"
                )));
            }
        }
        Ok(Removal::Local(report))
    }
}
