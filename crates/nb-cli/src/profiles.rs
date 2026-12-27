//! Desktop profile paths, shared by the launcher and CLI. A profile's id is independent of
//! which Chromium window currently has focus.
use std::env;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use nb_api::workspace::deletion::lock_catalog;

mod removal;
use nb_api::workspace::{Catalog, WorkspaceId, WorkspaceSpec};
use nix::unistd::Uid;
pub use removal::{Owner, Removal};

pub const DEFAULT: &str = "default";
const SERVER_RUN_DIR: &str = "/run/budeul-browser";

fn valid(id: &str) -> bool {
    id.parse::<WorkspaceId>().is_ok()
}

pub fn data_root() -> io::Result<PathBuf> {
    let home = || env::var_os("HOME").map(PathBuf::from);
    let base = env::var_os("BUDEUL_BROWSER_DESKTOP_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            if cfg!(target_os = "macos") {
                home().map(|dir| dir.join("Library/Application Support/Budeul Browser"))
            } else {
                env::var_os("XDG_DATA_HOME")
                    .map(PathBuf::from)
                    .filter(|dir| dir.is_absolute())
                    .or_else(|| home().map(|dir| dir.join(".local/share")))
                    .map(|dir| dir.join("budeul-browser"))
            }
        });
    base.filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("an absolute desktop data directory is required"))
}

fn check_private(path: &Path) -> io::Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || meta.uid() != Uid::effective().as_raw() || meta.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "{} must be a private directory owned by the current user",
                path.display()
            ),
        ));
    }
    Ok(meta)
}

// A socket can be absent before startup, after shutdown, or after the
// native app's single-use handshake. Never follow a replacement symlink.
pub fn check_socket(path: &Path) -> io::Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    if !meta.file_type().is_socket()
        || meta.uid() != Uid::effective().as_raw()
        || meta.mode() & 0o077 != 0
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "expected a private socket owned by the current user",
        ));
    }
    Ok(())
}

/// Lock and log files live under already checked private directories. Check
/// the opened file before locking or truncating it, including on a restart.
pub fn private_file(path: &Path, create: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .create(create)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.uid() != Uid::effective().as_raw()
        || meta.mode() & 0o077 != 0
        || meta.nlink() != 1
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "expected a private file owned by the current user",
        ));
    }
    Ok(file)
}

fn private_dir(path: &Path) -> io::Result<()> {
    DirBuilder::new().mode(0o700).recursive(true).create(path)?;
    check_private(path).map(|_| ())
}

pub struct Profile {
    pub data: PathBuf,
}

pub struct WorkspacePaths {
    pub profile_data: PathBuf,
    pub data: PathBuf,
    pub run: PathBuf,
}

impl WorkspacePaths {
    pub fn socket(&self, name: &str) -> io::Result<PathBuf> {
        let path = self.run.join(name);
        check_socket(&path)?;
        Ok(path)
    }
}

impl Profile {
    fn named(id: &str) -> io::Result<Self> {
        if !valid(id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "use 1–40 lowercase letters (a-z), digits, dashes or underscores, starting with a letter or digit",
            ));
        }
        Ok(Self {
            data: data_root()?.join("profiles").join(id),
        })
    }

    pub fn existing(id: &str) -> io::Result<Self> {
        let profile = Self::named(id)?;
        let base = data_root()?;
        check_private(&base)?;
        check_private(&base.join("profiles"))?;
        check_private(&profile.data)
            .map_err(|e| io::Error::new(e.kind(), format!("profile {id}: {e}")))?;
        Ok(profile)
    }

    pub fn create(id: &str, agent_instance_id: Option<String>) -> io::Result<Self> {
        Self::create_kind(id, agent_instance_id, false)
    }

    pub fn create_kind(
        id: &str,
        agent_instance_id: Option<String>,
        public_search: bool,
    ) -> io::Result<Self> {
        if public_search && id == DEFAULT {
            return Err(io::Error::other("default cannot be a public profile"));
        }
        let profile = Self::named(id)?;
        let catalog = Catalog {
            public_search,
            agent_instance_id,
            storage_id: if id == DEFAULT {
                None
            } else {
                Some(
                    nb_api::new_call_id("p")
                        .map_err(io::Error::other)?
                        .as_str()
                        .parse()
                        .map_err(io::Error::other)?,
                )
            },
            ..Catalog::default()
        };
        catalog.validate()?;
        let base = data_root()?;
        private_dir(&base)?;
        let all = base.join("profiles");
        private_dir(&all)?;
        // Serialize instance ownership checks across profiles in this home.
        // The lock is never held while a browser starts, runs or shuts down.
        let _guard = lock_catalog(&base)?;
        if profile.data.try_exists()? || profile.data.is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("profile {id} already exists"),
            ));
        }
        if let Some(instance) = &catalog.agent_instance_id {
            for other in list()? {
                let existing = Self::existing(&other)?;
                if Catalog::read(&existing.data)?.agent_instance_id.as_ref() == Some(instance) {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "agent instance already belongs to a profile",
                    ));
                }
            }
        }
        // Discovery must never see a profile before its owner is registered.
        let tmp = all.join(format!(
            ".new-{}",
            nb_api::new_call_id("profile")
                .map_err(io::Error::other)?
                .as_str()
        ));
        DirBuilder::new().mode(0o700).create(&tmp)?;
        catalog
            .write(&tmp)
            .and_then(|()| fs::rename(&tmp, &profile.data))
            .inspect_err(|_| {
                let _ = fs::remove_dir_all(&tmp);
            })?;
        Ok(profile)
    }

    pub fn open_default() -> io::Result<Self> {
        match Self::existing(DEFAULT) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            other => return other,
        }
        match Self::create(DEFAULT, None) {
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Self::existing(DEFAULT),
            result => result,
        }
    }

    /// Pin this directory while starting a daemon or changing a registration.
    /// Deletion never waits on a launch or closes a profile to get the lease.
    pub fn pin(&self) -> io::Result<File> {
        self.lease(false)
    }

    fn lease(&self, exclusive: bool) -> io::Result<File> {
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_DIRECTORY | nix::libc::O_NOFOLLOW)
            .open(&self.data)?;
        if exclusive {
            dir.try_lock()
        } else {
            dir.try_lock_shared()
        }
        .map_err(|_| io::Error::other("profile operation in progress"))?;
        self.verify_directory(&dir)?;
        Ok(dir)
    }

    fn verify_directory(&self, dir: &File) -> io::Result<()> {
        let actual = check_private(&self.data)?;
        let opened = dir.metadata()?;
        if actual.dev() != opened.dev() || actual.ino() != opened.ino() {
            return Err(io::Error::other("profile changed during operation"));
        }
        Ok(())
    }

    /// Creating a workspace allocates no tabs, sockets
    /// or per-workspace storage. `Catalog::write` atomically publishes the change.
    pub fn create_workspace(&self, spec: WorkspaceSpec) -> io::Result<Option<String>> {
        let _dir = self.pin()?;
        let _guard = lock_catalog(&self.data)?;
        let mut catalog = Catalog::read(&self.data)?;
        self.paths(&spec)?;
        catalog.workspaces.push(spec);
        catalog.write(&self.data)?;
        Ok(catalog.agent_instance_id)
    }

    /// Idempotently bind an opaque platform thread to a local workspace. The
    /// first caller chooses the label. Retries return the same registration.
    pub fn ensure_workspace(
        &self,
        thread_id: String,
        name: Option<String>,
    ) -> io::Result<(WorkspaceSpec, Option<String>)> {
        let _dir = self.pin()?;
        let _guard = lock_catalog(&self.data)?;
        let mut catalog = Catalog::read(&self.data)?;
        let (spec, created) = catalog.ensure(thread_id, name)?;
        self.paths(&spec)?;
        if created {
            catalog.write(&self.data)?;
        }
        Ok((spec, catalog.agent_instance_id))
    }

    fn run_parent() -> PathBuf {
        Path::new("/tmp").join(format!("budeul-browser-{}", Uid::effective()))
    }

    /// Use the directory's filesystem identity to keep socket paths below `sockaddr_un` limits
    /// even for long home paths, and keep separate desktop installations/test homes disjoint.
    pub fn run_dir(&self) -> io::Result<PathBuf> {
        let meta = check_private(&self.data)?;
        let parent = Self::run_parent();
        let dir = parent.join(format!("{:x}-{:x}", meta.dev(), meta.ino()));
        for path in [&parent, &dir] {
            match check_private(path) {
                Err(err) if err.kind() == io::ErrorKind::NotFound => break,
                result => {
                    result?;
                }
            }
        }
        Ok(dir)
    }

    pub fn prepare_run_dir(&self) -> io::Result<PathBuf> {
        private_dir(&Self::run_parent())?;
        let path = self.run_dir()?;
        private_dir(&path)?;
        Ok(path)
    }

    /// Resolve a user-supplied id only if it is registered in this profile.
    pub fn workspace(&self, id: &WorkspaceId) -> io::Result<WorkspacePaths> {
        let catalog = Catalog::read(&self.data)?;
        let spec = catalog.get(id).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("unknown workspace {id} in this profile"),
            )
        })?;
        self.paths(spec)
    }

    /// Read-only discovery of a catalog entry, also when it has never run.
    pub fn paths(&self, spec: &WorkspaceSpec) -> io::Result<WorkspacePaths> {
        let parent = self.run_dir()?;
        let data = spec.id.data_dir(&self.data);
        let run = spec.id.run_dir(&parent);
        if !spec.id.is_default() {
            for path in [
                &self.data.join("workspaces"),
                &data,
                &parent.join("ws"),
                &run,
            ] {
                match check_private(path) {
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                    result => {
                        result?;
                    }
                }
            }
        }
        Ok(WorkspacePaths {
            profile_data: self.data.clone(),
            data,
            run,
        })
    }
}

pub fn list() -> io::Result<Vec<String>> {
    let base = data_root()?;
    let profiles_dir = base.join("profiles");
    let entries = match check_private(&base)
        .and_then(|_| check_private(&profiles_dir))
        .and_then(|_| fs::read_dir(&profiles_dir))
    {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut profiles = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(id) = name.to_str()
            && valid(id)
            && entry.file_type()?.is_dir()
        {
            profiles.push(id.to_owned());
        }
    }
    profiles.sort();
    Ok(profiles)
}

pub fn default_run_dir() -> io::Result<PathBuf> {
    let server = PathBuf::from(SERVER_RUN_DIR);
    let desktop = env::var_os("BUDEUL_BROWSER_DESKTOP_HOME").is_some();
    if !desktop && (server.join("agent.sock").exists() || data_root().is_err()) {
        return Ok(server);
    }
    match Profile::existing(DEFAULT).and_then(|profile| profile.run_dir()) {
        Err(err) if !desktop && err.kind() == io::ErrorKind::NotFound => Ok(server),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::os::unix::net::UnixListener;

    use super::*;

    #[test]
    fn host_discovery_does_not_follow_links_or_create_an_endpoint() -> io::Result<()> {
        let dir = Path::new("/tmp").join(format!("nb-host-{}", std::process::id()));
        DirBuilder::new().mode(0o700).create(&dir)?;
        let socket = dir.join("native.sock");
        check_socket(&socket)?;
        assert!(!socket.exists());
        let listener = UnixListener::bind(&socket)?;
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
        check_socket(&socket)?;
        let link = dir.join("link");
        symlink(&socket, &link)?;
        assert!(check_socket(&link).is_err());
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o660))?;
        assert!(check_socket(&socket).is_err());
        drop(listener);
        fs::remove_file(&socket)?;
        fs::write(&socket, "other file")?;
        assert!(check_socket(&socket).is_err());
        assert_eq!(fs::read_to_string(&socket)?, "other file");
        fs::remove_dir_all(dir)
    }

    #[test]
    fn ids_are_single_path_components() {
        for id in ["Work", "../work", "", ".", "a/b", "-work", "a\nb", "a b"] {
            assert!(!valid(id));
        }
        for id in ["work-1", "personal", "a_2", DEFAULT] {
            assert!(valid(id));
        }
    }
}
