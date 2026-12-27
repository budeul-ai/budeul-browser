//! A workspace's stable address and display metadata. A desktop profile owns
//! one private catalog. Neither agent nor thread ids are used as filesystem paths.
use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::num::NonZeroU16;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

pub mod deletion;

const DEFAULT: &str = "default";
const CATALOG: &str = "workspaces.json";
const MAX_BYTES: u64 = 4 * 1024 * 1024;

/// A local, immutable id, unique within a browser profile.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct WorkspaceId(String);

impl Default for WorkspaceId {
    fn default() -> Self {
        Self(DEFAULT.to_owned())
    }
}

impl FromStr for WorkspaceId {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if (1..=40).contains(&value.len())
            && value.as_bytes()[0].is_ascii_alphanumeric()
            && value
                .bytes()
                .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase() || matches!(c, b'-' | b'_'))
        {
            Ok(Self(value.to_owned()))
        } else {
            Err("workspace id must start with a lowercase letter or digit and contain 1–40 lowercase letters, digits, dashes or underscores".to_owned())
        }
    }
}

impl TryFrom<String> for WorkspaceId {
    type Error = String;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl AsRef<str> for WorkspaceId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WorkspaceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl WorkspaceId {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn is_default(&self) -> bool {
        self.0 == DEFAULT
    }

    /// Legacy clients address the default workspace by the profile name alone.
    #[must_use]
    pub fn key(&self, profile: &str) -> String {
        if self.is_default() {
            profile.to_owned()
        } else {
            format!("{profile}/{self}")
        }
    }

    #[must_use]
    pub fn data_dir(&self, profile_data: &Path) -> PathBuf {
        if self.is_default() {
            profile_data.to_owned()
        } else {
            profile_data.join("workspaces").join(&self.0)
        }
    }

    #[must_use]
    pub fn run_dir(&self, profile_run: &Path) -> PathBuf {
        if self.is_default() {
            profile_run.to_owned()
        } else {
            profile_run.join("ws").join(&self.0)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceSpec {
    pub id: WorkspaceId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
}

impl Default for WorkspaceSpec {
    fn default() -> Self {
        Self {
            id: WorkspaceId::default(),
            name: DEFAULT.to_owned(),
            thread_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    /// A fresh Electron session path even if a deleted profile name is reused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_id: Option<WorkspaceId>,
    /// Old socket addresses must never become aliases for new conversations.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub retired: BTreeSet<WorkspaceId>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub public_search: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_instance_id: Option<String>,
    pub workspaces: Vec<WorkspaceSpec>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self {
            storage_id: None,
            retired: BTreeSet::new(),
            public_search: false,
            agent_instance_id: None,
            workspaces: vec![WorkspaceSpec::default()],
        }
    }
}

fn text(value: &str, limit: usize) -> bool {
    !value.is_empty()
        && value.trim() == value
        && value.chars().count() <= limit
        && !value.chars().any(char::is_control)
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

impl Catalog {
    /// Called under the profile's single-writer lock. A retry cannot rename,
    /// reassign, or open a workspace that already belongs to this thread.
    pub fn ensure(
        &mut self,
        thread_id: String,
        name: Option<String>,
    ) -> io::Result<(WorkspaceSpec, bool)> {
        if let Some(spec) = self
            .workspaces
            .iter()
            .find(|w| w.thread_id.as_ref() == Some(&thread_id))
        {
            return Ok((spec.clone(), false));
        }
        let reserved: HashSet<_> = self
            .workspaces
            .iter()
            .map(|w| &w.id)
            .chain(&self.retired)
            .map(WorkspaceId::as_str)
            .collect();
        let id = (1..=reserved.len() + 1)
            .map(|i| format!("thread-{i}"))
            .find(|id| !reserved.contains(id.as_str()))
            .ok_or_else(|| invalid("no available workspace id"))?;
        let name = name.unwrap_or_else(|| id.clone());
        if !text(&thread_id, 256) || !text(&name, 80) {
            return Err(invalid("invalid thread id or workspace name"));
        }
        let spec = WorkspaceSpec {
            id: id.parse().map_err(io::Error::other)?,
            name,
            thread_id: Some(thread_id),
        };
        self.workspaces.push(spec.clone());
        Ok((spec, true))
    }

    #[must_use]
    pub fn get(&self, id: &WorkspaceId) -> Option<&WorkspaceSpec> {
        self.workspaces.iter().find(|s| &s.id == id)
    }

    pub fn validate(&self) -> io::Result<()> {
        if self
            .agent_instance_id
            .as_deref()
            .is_some_and(|v| !text(v, 256))
        {
            return Err(invalid("invalid agent instance id"));
        }
        if self.public_search
            && (self.agent_instance_id.is_some()
                || self.workspaces.len() > 2
                || self
                    .workspaces
                    .iter()
                    .any(|w| w.id.is_default() != w.thread_id.is_none()))
        {
            return Err(invalid(
                "public search requires a separate profile and a single named conversation",
            ));
        }
        let mut ids = HashSet::new();
        let mut threads = HashSet::new();
        for item in &self.workspaces {
            if self.retired.contains(&item.id) {
                return Err(invalid("deleted workspace id is reserved; choose a new id"));
            }
            if !ids.insert(&item.id) {
                return Err(invalid("workspace already exists"));
            }
            if !text(&item.name, 80) {
                return Err(invalid(
                    "workspace name must be 1–80 characters without control characters or surrounding spaces",
                ));
            }
            if let Some(thread) = item.thread_id.as_deref() {
                if !text(thread, 256) {
                    return Err(invalid("invalid thread id"));
                }
                if !threads.insert(thread) {
                    return Err(invalid(
                        "thread already belongs to a workspace in this profile",
                    ));
                }
            }
        }
        if !ids.contains(&WorkspaceId::default()) {
            return Err(invalid("missing default workspace"));
        }
        Ok(())
    }

    /// Read a catalog in a caller-validated private profile. No metadata file
    /// was needed for the original single-workspace profiles.
    pub fn read(profile_data: &Path) -> io::Result<Self> {
        let path = profile_data.join(CATALOG);
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK | nix::libc::O_NOCTTY)
            .open(&path)
        {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            result => result?,
        };
        let opened = file.metadata()?;
        // Atomic updates can unlink a reader's inode, in which case its link
        // count is zero and the reader still sees one complete generation.
        if !opened.is_file()
            || opened.uid() != nix::unistd::Uid::effective().as_raw()
            || opened.mode() & 0o077 != 0
            || opened.nlink() > 1
            || opened.len() > MAX_BYTES
        {
            return Err(invalid("expected a private workspace catalog"));
        }
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(invalid("workspace catalog too large"));
        }
        let catalog: Self =
            serde_json::from_slice(&bytes).map_err(|_| invalid("invalid workspace catalog"))?;
        catalog.validate()?;
        Ok(catalog)
    }

    /// Caller serializes read-modify-write operations using the catalog lock.
    pub fn write(&self, profile_data: &Path) -> io::Result<()> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(io::Error::other)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(invalid("workspace catalog too large"));
        }
        let path = profile_data.join(CATALOG);
        if fs::symlink_metadata(&path).is_ok_and(|s| !s.is_file()) {
            return Err(invalid("unexpected workspace catalog file type"));
        }
        let tmp = profile_data.join(format!(
            ".workspaces.{}.{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = OpenOptions::new()
            .create_new(true)
            .mode(0o600)
            .write(true)
            .open(&tmp)?;
        let result = (|| {
            file.write_all(&bytes)?;
            file.sync_all()?;
            fs::rename(&tmp, &path)?;
            File::open(profile_data)?.sync_all()
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}

/// Only the owner of a profile may start a workspace. Credentials are read
/// by the daemon from the specified file and are never part of the catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenWorkspace {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugins: Vec<crate::site::Site>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<crate::site::SiteTools>,
    pub workspace: WorkspaceId,
    pub mcp_port: Option<NonZeroU16>,
    pub mcp_token_file: Option<PathBuf>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};

    #[test]
    fn workspace_paths_keep_old_sessions_and_never_use_a_label_or_external_id() {
        let root = Path::new("/private/profile");
        let old = WorkspaceId::default();
        assert_eq!(old.key("alice"), "alice");
        assert_eq!(old.run_dir(root), root);
        assert_eq!(old.data_dir(root), root);
        let id: WorkspaceId = "shop-2026".parse().unwrap();
        assert_eq!(id.key("alice"), "alice/shop-2026");
        assert_eq!(id.data_dir(root), root.join("workspaces/shop-2026"));
        assert_eq!(id.run_dir(root), root.join("ws/shop-2026"));
        assert_eq!(serde_json::to_value(&id).unwrap(), "shop-2026");
        for value in [
            "",
            "/",
            "..",
            "../shop",
            "SHOP",
            "한글",
            "-x",
            "a/../../x",
            "a\n",
            &"x".repeat(41),
        ] {
            assert!(value.parse::<WorkspaceId>().is_err());
            assert!(serde_json::from_value::<OpenWorkspace>(json!({"workspace":value})).is_err());
        }
        assert!(
            serde_json::from_value::<OpenWorkspace>(json!({"workspace":"x", "profile":"other"}))
                .is_err()
        );
        assert!("z".repeat(40).parse::<WorkspaceId>().is_ok());
    }

    #[test]
    fn ensure_is_profile_local_not_keyed_by_the_title_or_run() {
        let mut catalog = Catalog::default();
        let mut other = Catalog::default();
        let (first, added) = catalog
            .ensure("team/스터디".into(), Some("여의도".into()))
            .unwrap();
        assert!(added);
        let second = catalog
            .ensure("team/스터디".into(), Some("changed".into()))
            .unwrap();
        assert_eq!(second, (first.clone(), false));
        let (third, added) = catalog
            .ensure("team/travel".into(), Some("여의도".into()))
            .unwrap();
        assert!(added);
        assert_ne!(third.id, first.id);
        assert_eq!(third.name, first.name);
        let (independent, added) = other
            .ensure("team/스터디".into(), Some("별도".into()))
            .unwrap();
        assert!(added);
        assert_eq!(independent.name, "별도");
        catalog.validate().unwrap();
        let count = catalog.workspaces.len();
        for invalid in ["", "name\nfoo", " starts with space", &"x".repeat(257)] {
            assert!(catalog.ensure(invalid.into(), None).is_err());
            assert_eq!(catalog.workspaces.len(), count);
        }
        catalog.workspaces.push(first);
        assert!(catalog.validate().is_err());
        catalog.workspaces.last_mut().unwrap().id = "another".parse().unwrap();
        assert!(catalog.validate().is_err()); // same thread id
        catalog.workspaces.clear();
        assert!(catalog.validate().is_err()); // no default
    }

    #[test]
    fn catalog_updates_are_private_atomic_and_preserve_unrelated_files() {
        let dir = std::env::temp_dir().join(crate::new_call_id("nb-catalog").unwrap().as_str());
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let path = dir.join(CATALOG);
        let mut catalog = Catalog::read(&dir).unwrap();
        assert!(!path.exists());
        catalog.agent_instance_id = Some("agent-01".into());
        catalog.write(&dir).unwrap();
        let old = File::open(&path).unwrap();
        let first = catalog.clone();
        catalog
            .ensure("discussion:one".into(), Some("도서 검색".into()))
            .unwrap();
        catalog.write(&dir).unwrap();
        assert_eq!(serde_json::from_reader::<_, Catalog>(old).unwrap(), first);
        assert_eq!(Catalog::read(&dir).unwrap(), catalog);
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        let backup = dir.join("old");
        fs::rename(&path, &backup).unwrap();
        symlink(&backup, &path).unwrap();
        assert!(catalog.write(&dir).is_err());
        assert!(Catalog::read(&dir).is_err());
        assert!(path.is_symlink());
        fs::remove_file(&path).unwrap();
        fs::rename(backup, &path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(Catalog::read(&dir).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
