//! Desktop profile paths, shared by the launcher and CLI. A profile's id is independent of
//! which Chromium window currently has focus.
use std::env;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

use nix::unistd::Uid;

pub const DEFAULT: &str = "default";
const SERVER_RUN_DIR: &str = "/run/nodeul-browser";

fn valid(id: &str) -> bool {
    (1..=40).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
}

fn data_root() -> io::Result<PathBuf> {
    let home = || env::var_os("HOME").map(PathBuf::from);
    let base = env::var_os("NODEUL_BROWSER_DESKTOP_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            if cfg!(target_os = "macos") {
                home().map(|dir| dir.join("Library/Application Support/Nodeul Browser"))
            } else {
                env::var_os("XDG_DATA_HOME")
                    .map(PathBuf::from)
                    .filter(|dir| dir.is_absolute())
                    .or_else(|| home().map(|dir| dir.join(".local/share")))
                    .map(|dir| dir.join("nodeul-browser"))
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

fn private_dir(path: &Path) -> io::Result<()> {
    DirBuilder::new().mode(0o700).recursive(true).create(path)?;
    check_private(path).map(|_| ())
}

pub struct Profile {
    pub data: PathBuf,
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

    pub fn create(id: &str) -> io::Result<Self> {
        let profile = Self::named(id)?;
        let base = data_root()?;
        private_dir(&base)?;
        private_dir(&base.join("profiles"))?;
        DirBuilder::new()
            .mode(0o700)
            .create(&profile.data)
            .map_err(|e| io::Error::new(e.kind(), format!("create profile {id}: {e}")))?;
        Ok(profile)
    }

    pub fn open_default() -> io::Result<Self> {
        match Self::create(DEFAULT) {
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Self::existing(DEFAULT),
            result => result,
        }
    }

    fn run_parent() -> PathBuf {
        Path::new("/tmp").join(format!("nodeul-browser-{}", Uid::effective()))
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
    let desktop = env::var_os("NODEUL_BROWSER_DESKTOP_HOME").is_some();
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
    use super::*;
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
