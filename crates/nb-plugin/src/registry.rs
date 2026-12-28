//! The operator pins an initial root out of band. The index never supplies a download URL.
//! Signatures cover the original UTF-8 payload (domain separated by role).
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use nb_api::{ToolName, site::Site};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::{digest, invalid, read_small, rules::version};

const DAY: u64 = 86400;
const MAX_BYTES: usize = 512 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Signed {
    payload: String,
    signatures: Vec<String>,
}

fn key(encoded: &str) -> io::Result<VerifyingKey> {
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| invalid("invalid public key"))?;
    let key = VerifyingKey::from_bytes(
        bytes
            .as_slice()
            .try_into()
            .map_err(|_| invalid("public key length"))?,
    )
    .map_err(|_| invalid("invalid public key"))?;
    if key.is_weak() {
        return Err(invalid("weak public key"));
    }
    Ok(key)
}

fn signed_by(keys: &[String], role: &str, message: &Signed, threshold: usize) -> io::Result<()> {
    if message.signatures.len() > 6 {
        return Err(invalid("too many signatures"));
    }
    let input = format!("budeul-{role}-v1\n{}", message.payload);
    let signatures = message
        .signatures
        .iter()
        .filter_map(|s| Signature::from_slice(&STANDARD.decode(s).ok()?).ok())
        .collect::<Vec<_>>();
    let mut seen = BTreeSet::new();
    for encoded in keys {
        let k = key(encoded)?;
        if signatures
            .iter()
            .any(|sig| k.verify_strict(input.as_bytes(), sig).is_ok())
        {
            seen.insert(k.to_bytes());
        }
    }
    if seen.len() < threshold {
        return Err(invalid(
            "invalid signature or insufficient distinct signing keys",
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Root {
    pub version: u64,
    pub expires: u64,
    keys: [String; 3],
    index_key: String,
    package_key: String,
}
impl Root {
    fn parse(bytes: &[u8], previous: Option<&Self>) -> io::Result<Self> {
        let signed: Signed = serde_json::from_slice(bytes)?;
        let root: Self = serde_json::from_str(&signed.payload)?;
        if let Some(prev) = previous {
            if prev.version.checked_add(1) != Some(root.version) {
                return Err(invalid("root rotation skipped a version"));
            }
            signed_by(&prev.keys, "root", &signed, 2)?;
        }
        let mut keys = BTreeSet::new();
        for k in root.keys.iter().chain([&root.index_key, &root.package_key]) {
            if !keys.insert(key(k)?.to_bytes()) {
                return Err(invalid("root, package and index keys must be distinct"));
            }
        }
        signed_by(&root.keys, "root", &signed, 2)?;
        if root.version == 0 {
            return Err(invalid("invalid root version"));
        }
        Ok(root)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Release {
    pub id: Site,
    pub version: String,
    pub engine_api: u32,
    pub sha256: String,
    signature: String,
}

impl Release {
    pub fn supported(&self) -> bool {
        matches!(self.engine_api, 1..=3)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Index {
    root_version: u64,
    pub serial: u64,
    issued: u64,
    pub expires: u64,
    pub releases: Vec<Release>,
    pub revoked: BTreeSet<String>,
    pub disabled: BTreeSet<String>,
}

fn check_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

impl Index {
    fn check(&self, root: &Root, now: u64) -> io::Result<()> {
        if self.root_version != root.version
            || self.serial == 0
            || self.issued > now
            || self.expires <= now
            || self.expires.saturating_sub(self.issued) > DAY * 2
            || root.expires <= now
            || self.releases.len() > 128
            || self
                .disabled
                .iter()
                .any(|k| !k.parse::<ToolName>().is_ok_and(ToolName::is_plugin))
            || !self.revoked.iter().all(|s| check_hash(s))
        {
            return Err(invalid("invalid or stale index"));
        }
        let mut ids = BTreeSet::new();
        for r in &self.releases {
            if !check_hash(&r.sha256) || !ids.insert((r.id, version(&r.version)?)) {
                return Err(invalid("invalid or duplicate package version"));
            }
            let message = Signed {
                payload: format!(
                    "{}\n{}\n{}\n{}",
                    r.id.id(),
                    r.version,
                    r.engine_api,
                    r.sha256
                ),
                signatures: vec![r.signature.clone()],
            };
            signed_by(
                std::slice::from_ref(&root.package_key),
                "package",
                &message,
                1,
            )?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Registry {
    pub source: String,
    pub root: Root,
    pub index: Option<Index>,
    index_hash: String,
    published: BTreeMap<String, String>,
    pub checked: u64,
    pub changed: BTreeMap<Site, u64>,
}

impl Registry {
    pub fn new(source: &str, root: &Path) -> io::Result<Self> {
        validate_source(source)?;
        let root = Root::parse(&read_small(root, 16384)?, None)?;
        Ok(Self {
            source: source.to_owned(),
            root,
            index: None,
            index_hash: String::new(),
            published: BTreeMap::new(),
            checked: 0,
            changed: BTreeMap::new(),
        })
    }
    pub fn stale(&self, now: u64) -> bool {
        self.checked > now
            || self.root.expires <= now
            || self
                .index
                .as_ref()
                .is_none_or(|i| i.expires <= now || i.root_version != self.root.version)
    }
    pub fn due(&self, now: u64, layout: Option<Site>) -> bool {
        self.stale(now)
            || self.checked.saturating_add(DAY) <= now
            || layout.is_some_and(|id| {
                self.changed
                    .get(&id)
                    .is_none_or(|t| t.saturating_add(600) <= now)
            })
    }
    pub fn refresh(&mut self, now: u64) -> io::Result<()> {
        if now < self.checked {
            return Err(invalid("clock precedes the last verified index"));
        }
        let bytes = self.fetch("index.json")?;
        let signed: Signed = serde_json::from_slice(&bytes)?;
        let index: Index = serde_json::from_str(&signed.payload)?;
        let hash = digest(signed.payload.as_bytes());
        if index.root_version < self.root.version || index.root_version - self.root.version > 16 {
            return Err(invalid("invalid root chain length"));
        }
        if self.index.as_ref().is_some_and(|prev| {
            prev.serial > index.serial
                || prev.serial == index.serial && self.index_hash != hash
                || !prev.revoked.is_subset(&index.revoked)
        }) {
            return Err(invalid(
                "index rollback, conflicting content, or omitted revocations",
            ));
        }
        while self.root.version < index.root_version {
            let next = self.fetch(&format!("{}.root.json", self.root.version + 1))?;
            self.root = Root::parse(&next, Some(&self.root))?;
        }
        signed_by(
            std::slice::from_ref(&self.root.index_key),
            "index",
            &signed,
            1,
        )?;
        index.check(&self.root, now)?;
        for release in &index.releases {
            let key = format!("{}@{}", release.id.id(), release.version);
            if self
                .published
                .get(&key)
                .is_some_and(|h| h != &release.sha256)
            {
                return Err(invalid("release content cannot be changed"));
            }
        }
        for release in &index.releases {
            self.published.insert(
                format!("{}@{}", release.id.id(), release.version),
                release.sha256.clone(),
            );
        }
        self.index = Some(index);
        self.index_hash = hash;
        self.checked = now;
        Ok(())
    }
    pub fn latest(&self, id: Site, compatible: bool) -> Option<&Release> {
        let index = self.index.as_ref()?;
        index
            .releases
            .iter()
            .filter(|r| {
                r.id == id && (!compatible || r.supported()) && !index.revoked.contains(&r.sha256)
            })
            .max_by_key(|r| version(&r.version).ok())
    }
    pub fn fetch(&self, name: &str) -> io::Result<Vec<u8>> {
        validate_source(&self.source)?;
        if Path::new(&self.source).is_absolute() {
            return read_small(&Path::new(&self.source).join(name), MAX_BYTES);
        }
        // No shell, curlrc, redirects, credentials, browser cookies or site input.
        let url = format!("{}/{}", self.source.trim_end_matches('/'), name);
        let output = Command::new("/usr/bin/curl")
            .env_clear()
            .args([
                "-q",
                "--silent",
                "--fail",
                "--proto",
                "=https",
                "--max-time",
                "8",
                "--max-filesize",
                "524288",
                "--url",
                &url,
            ])
            .stdin(Stdio::null())
            .output()?;
        if !output.status.success() || output.stdout.len() > MAX_BYTES {
            return Err(invalid("registry download failed or too large"));
        }
        Ok(output.stdout)
    }
}

fn validate_source(source: &str) -> io::Result<()> {
    if Path::new(source).is_absolute() {
        return Ok(());
    }
    if !Url::parse(source).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str().is_some()
            && u.username().is_empty()
            && u.password().is_none()
            && u.fragment().is_none()
            && u.query().is_none()
    }) || source.contains(['{', '}', '[', ']'])
        || source.len() > 2048
    {
        return Err(invalid(
            "registry must be an absolute directory or HTTPS URL without credentials",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_deadlines_and_layout_backoff_are_independent_of_the_version() {
        let checked = 100 * DAY;
        let expires = checked + 2 * DAY;
        let mut r = Registry {
            source: String::new(),
            root: Root {
                version: 1,
                expires: expires + 1,
                keys: std::array::from_fn(|_| String::new()),
                index_key: String::new(),
                package_key: String::new(),
            },
            index: Some(Index {
                root_version: 1,
                serial: 1,
                issued: checked,
                expires,
                releases: Vec::new(),
                revoked: BTreeSet::new(),
                disabled: BTreeSet::new(),
            }),
            index_hash: String::new(),
            published: BTreeMap::new(),
            checked,
            changed: BTreeMap::new(),
        };
        assert!(!r.due(checked + DAY - 1, None));
        assert!(r.due(checked + DAY, None));
        assert!(!r.stale(expires - 1));
        assert!(r.stale(expires));
        assert!(r.stale(checked - 1));
        assert!(r.refresh(checked - 1).is_err());
        assert_eq!(r.checked, checked);
        assert!(r.due(checked, Some("directory".parse().expect("site"))));
        r.changed
            .insert("directory".parse().expect("site"), checked);
        assert!(!r.due(checked + 599, Some("directory".parse().expect("site"))));
        assert!(r.due(checked + 599, Some("inventory".parse().expect("site"))));
        assert!(r.due(checked + 600, Some("directory".parse().expect("site"))));
        r.root.version += 1;
        assert!(r.stale(checked));
    }
}
