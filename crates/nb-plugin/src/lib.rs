//! Versioned, owner-managed rule packages. A single atomic pointer controls all workspaces.
mod registry;
mod rules;

use nb_api::{ToolName, site::Site};
use registry::Registry;
pub use rules::{BrandRoute, Detail, Package, Search, checked_url};
use rules::{bundled, version};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |s| s.as_secs())
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn read_small(file: &Path, max: usize) -> io::Result<Vec<u8>> {
    let opened = File::options()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK | nix::libc::O_NOCTTY)
        .open(file)?;
    if !opened.metadata()?.is_file() {
        return Err(invalid("expected a regular file"));
    }
    let mut bytes = Vec::new();
    opened.take(max as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err(invalid("file too large"));
    }
    Ok(bytes)
}

fn atomic(dir: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
    let unique = nb_api::new_call_id("tmp").map_err(io::Error::other)?;
    let tmp = dir.join(unique.as_str());
    let mut file = OpenOptions::new()
        .write(true)
        .mode(0o600)
        .create_new(true)
        .open(&tmp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        File::open(dir)?.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

#[derive(Serialize, Deserialize, Default, Debug, Clone)]
#[serde(deny_unknown_fields)]
struct Catalog {
    registry: Option<Registry>,
    installed: BTreeMap<Site, Installed>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
struct Installed {
    active: Pin,
    previous: Option<Pin>,
    highest: [u32; 3],
    disabled: bool,
    stopped: BTreeSet<String>,
    epoch: u64,
    #[serde(default)]
    revision: u64,
}
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
struct Pin {
    version: String,
    sha256: String,
}

#[derive(Clone, Debug)]
pub struct Pinned {
    pub package: Package,
    pub digest: String,
    pub epoch: u64,
    pub revision: u64,
}
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
    loopback: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Operation {
    Install,
    Update,
    Rollback,
    Disable,
    Enable,
}

impl Store {
    #[must_use]
    pub fn new(dir: PathBuf, loopback: bool) -> Self {
        Self { dir, loopback }
    }
    pub fn check(&self, file: &Path) -> io::Result<Value> {
        let bytes = read_small(file, 65536)?;
        let package = Package::parse(&bytes, self.loopback)?;
        Ok(json!({"id":package.id,"version":package.version,"sha256":digest(&bytes),"valid":true}))
    }
    fn check_dir(&self) -> io::Result<()> {
        let meta = fs::symlink_metadata(&self.dir)?;
        if !meta.is_dir()
            || meta.uid() != nix::unistd::Uid::effective().as_raw()
            || meta.mode() & 0o077 != 0
        {
            return Err(invalid("expected private owner-only plugin directory"));
        }
        Ok(())
    }
    fn lock(&self, name: &str) -> io::Result<File> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        self.check_dir()?;
        let file = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
            .open(self.dir.join(name))?;
        let meta = file.metadata()?;
        if !meta.is_file()
            || meta.nlink() != 1
            || meta.uid() != nix::unistd::Uid::effective().as_raw()
            || meta.mode() & 0o077 != 0
        {
            return Err(invalid("insecure plugin lock"));
        }
        file.lock()?;
        Ok(file)
    }
    fn catalog(&self) -> io::Result<Catalog> {
        self.check_dir()?;
        match read_small(&self.dir.join("catalog.json"), 4 * 1024 * 1024) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Catalog::default()),
            Err(e) => Err(e),
        }
    }
    fn save(&self, c: &Catalog) -> io::Result<()> {
        let bytes = serde_json::to_vec(c)?;
        if bytes.len() > 4 * 1024 * 1024 {
            return Err(invalid("catalog limit exceeded"));
        }
        atomic(&self.dir, &self.dir.join("catalog.json"), &bytes)
    }
    pub fn registry(&self, source: &str, root: &Path) -> io::Result<Value> {
        let _updates = self.lock("updates.lock")?;
        let mut c = self.catalog()?;
        if c.registry.is_some() {
            return Err(invalid("registry already pinned; use signed root rotation"));
        }
        let mut registry = Registry::new(source, root)?;
        registry.refresh(now())?;
        c.registry = Some(registry);
        self.apply_index(&mut c)?;
        self.summary(&c, None)
    }
    fn apply_index(&self, c: &mut Catalog) -> io::Result<()> {
        // A stop must not wait for a registry request. While the updates lock
        // is held, only local disable operations can change the catalog.
        let _writer = self.lock("catalog.lock")?;
        c.installed = self.catalog()?.installed;
        if let Some(index) = c.registry.as_ref().and_then(|r| r.index.as_ref()) {
            for (site, item) in &mut c.installed {
                let before = item.stopped.len();
                for tool in ToolName::SITE
                    .into_iter()
                    .filter(|t| t.site() == Some(*site))
                {
                    if index.disabled.contains(tool.as_str()) {
                        item.stopped.insert(tool.as_str().to_owned());
                    }
                }
                if before != item.stopped.len() {
                    item.epoch += 1;
                }
            }
        }
        self.save(c)
    }
    /// Refresh only metadata. No executable or rule file is downloaded here.
    pub fn refresh(&self, force: bool, layout: Option<Site>) -> io::Result<()> {
        let at = now();
        if !force
            && !self
                .catalog()?
                .registry
                .is_some_and(|reg| reg.due(at, layout))
        {
            return Ok(());
        }
        let _updates = self.lock("updates.lock")?;
        let mut c = self.catalog()?;
        if let Some(reg) = &mut c.registry
            && (force || reg.due(at, layout))
        {
            if let Some(id) = layout {
                reg.changed.insert(id, at);
            }
            let result = reg.refresh(at);
            // Even when the new index is corrupt a verified replacement root must stick.
            self.apply_index(&mut c)?;
            result?;
        }
        Ok(())
    }
    fn object(&self, id: Site, pin: &Pin) -> io::Result<Package> {
        if pin.sha256.len() != 64 || !pin.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid("invalid package digest"));
        }
        let bytes = read_small(&self.dir.join(&pin.sha256), 65536)?;
        if digest(&bytes) != pin.sha256 {
            return Err(invalid("plugin integrity check failed"));
        }
        let package = Package::parse(&bytes, self.loopback)?;
        if package.id != id || package.version != pin.version {
            return Err(invalid("unexpected package id or version"));
        }
        Ok(package)
    }

    pub fn apply(&self, id: Site, op: Operation, approve_scope: bool) -> io::Result<Value> {
        if matches!(op, Operation::Disable) {
            let _writer = self.lock("catalog.lock")?;
            let mut c = self.catalog()?;
            let item = c
                .installed
                .get_mut(&id)
                .ok_or_else(|| invalid("plugin not installed"))?;
            item.disabled = true;
            item.epoch += 1;
            self.save(&c)?;
            return self.summary(&c, Some(id));
        }
        let _updates = self.lock("updates.lock")?;
        let mut c = self.catalog()?;
        let requested_epoch = c.installed.get(&id).map(|entry| entry.epoch);
        if let Some(reg) = &mut c.registry {
            let result = reg.refresh(now());
            self.apply_index(&mut c)?;
            result?;
        }
        let downloaded = Self::next_pin(&c, id, op)?;
        let _writer = self.lock("catalog.lock")?;
        c.installed = self.catalog()?.installed;
        if matches!(op, Operation::Enable)
            && requested_epoch != c.installed.get(&id).map(|entry| entry.epoch)
        {
            return Err(invalid("new stop during enable; review current status"));
        }
        self.activate(&mut c, id, op, approve_scope, downloaded)?;
        self.save(&c)?;
        self.summary(&c, Some(id))
    }

    fn next_pin(c: &Catalog, id: Site, op: Operation) -> io::Result<(Pin, Option<Vec<u8>>)> {
        let old = c.installed.get(&id);
        Ok(match op {
            Operation::Enable | Operation::Rollback => {
                let item = old.ok_or_else(|| invalid("plugin not installed"))?;
                let pin = if matches!(op, Operation::Enable) {
                    &item.active
                } else {
                    item.previous
                        .as_ref()
                        .ok_or_else(|| invalid("no previous version"))?
                };
                (pin.clone(), None)
            }
            _ => {
                if let Some(reg) = &c.registry {
                    let r = reg
                        .latest(id, true)
                        .ok_or_else(|| invalid("no compatible signed release"))?;
                    let bytes = reg.fetch(&format!("{}.json", r.sha256))?;
                    if digest(&bytes) != r.sha256 {
                        return Err(invalid("package checksum mismatch"));
                    }
                    (
                        Pin {
                            version: r.version.clone(),
                            sha256: r.sha256.clone(),
                        },
                        Some(bytes),
                    )
                } else {
                    let bytes = bundled(id);
                    let p = Package::parse(bytes, false)?;
                    (
                        Pin {
                            version: p.version,
                            sha256: digest(bytes),
                        },
                        Some(bytes.to_owned()),
                    )
                }
            }
        })
    }
    fn activate(
        &self,
        c: &mut Catalog,
        id: Site,
        op: Operation,
        approve_scope: bool,
        downloaded: (Pin, Option<Vec<u8>>),
    ) -> io::Result<()> {
        let old = c.installed.get(&id);
        if old.is_none() && !matches!(op, Operation::Install) {
            return Err(invalid("plugin not installed"));
        }
        let (next, bytes) = downloaded;
        if let Some(reg) = &c.registry {
            trusted(reg, id, &next).map_err(invalid)?;
            if reg.index.as_ref().is_some_and(|index| {
                index
                    .disabled
                    .iter()
                    .any(|s| s.starts_with(&format!("{}_", id.id())))
            }) {
                return Err(invalid("package has remotely disabled actions"));
            }
        }
        let p = if let Some(bytes) = &bytes {
            let p = Package::parse(bytes, self.loopback)?;
            if p.id != id || p.version != next.version {
                return Err(invalid("wrong package version or id"));
            }
            p
        } else {
            self.object(id, &next)?
        };
        let baseline = old.map_or_else(
            || Package::parse(bundled(id), false),
            |o| {
                if o.active == next || approve_scope {
                    Ok(p.clone())
                } else {
                    self.object(id, &o.active)
                }
            },
        )?;
        if p.expands(&baseline) && !approve_scope {
            return Err(invalid("scope expansion requires --approve-scope"));
        }
        let v = version(&p.version)?;
        if let Some(item) = old {
            if item.active.version == p.version && item.active != next {
                return Err(invalid("same version has different content"));
            }
            if v < item.highest && item.active != next && !matches!(op, Operation::Rollback) {
                return Err(invalid("downgrade requires rollback"));
            }
        }
        if let Some(bytes) = bytes {
            atomic(&self.dir, &self.dir.join(&next.sha256), &bytes)?;
        }
        if let Some(item) = c.installed.get_mut(&id) {
            if matches!(op, Operation::Enable) {
                item.disabled = false;
                item.stopped.clear();
            }
            if next != item.active {
                item.revision = item
                    .revision
                    .checked_add(1)
                    .ok_or_else(|| invalid("plugin revision exhausted"))?;
                item.highest = item.highest.max(v);
                item.previous = Some(std::mem::replace(&mut item.active, next));
            }
        } else {
            c.installed.insert(
                id,
                Installed {
                    active: next,
                    previous: None,
                    highest: v,
                    disabled: false,
                    stopped: BTreeSet::new(),
                    epoch: 0,
                    revision: 0,
                },
            );
        }
        Ok(())
    }

    pub fn describe(&self, id: Option<Site>) -> io::Result<Value> {
        if !self.dir.try_exists()? {
            return self.summary(&Catalog::default(), id);
        }
        self.summary(&self.catalog()?, id)
    }
    fn summary(&self, c: &Catalog, id: Option<Site>) -> io::Result<Value> {
        if id.is_some_and(|id| !c.installed.contains_key(&id)) {
            return Err(invalid("plugin not installed"));
        }
        let reg = c.registry.as_ref();
        let mut list = Vec::new();
        for (site, entry) in &c.installed {
            if id.is_some_and(|id| id != *site) {
                continue;
            }
            let intact = self.object(*site, &entry.active).is_ok();
            let state = |t| {
                if !intact {
                    return "plugin_revoked";
                }
                Self::authorize(c, *site, &entry.active, t)
                    .err()
                    .unwrap_or("enabled")
            };
            list.push(json!({"id":site,"version":entry.active.version,"sha256":entry.active.sha256,
                "previous":entry.previous.as_ref().map(|p|&p.version),"search":state(site.action(false)),"detail":state(site.action(true)),
                "update":update_status(c,*site,&entry.active),"latest":reg.and_then(|r|r.latest(*site,true)).map(|r|&r.version)}));
        }
        Ok(
            json!({"plugins":list,"registry":reg.map_or("bundled",|_|"signed"),
            "last_checked":reg.map(|r|r.checked),"root_version":reg.map(|r|r.root.version),
            "expires":reg.and_then(|r|r.index.as_ref()).map(|i|i.expires)}),
        )
    }
    fn authorize(c: &Catalog, site: Site, pin: &Pin, tool: ToolName) -> Result<(), &'static str> {
        let entry = c.installed.get(&site).ok_or("plugin_disabled")?;
        if entry.disabled
            || entry.stopped.contains(tool.as_str())
            || entry.stopped.contains(site.action(false).as_str())
        {
            return Err("plugin_disabled");
        }
        if let Some(reg) = &c.registry {
            trusted(reg, site, pin)?;
        } else if pin.sha256 != digest(bundled(site)) {
            return Err("plugin_revoked");
        }
        Ok(())
    }
    pub fn pin(&self, tool: ToolName) -> Result<Pinned, &'static str> {
        let site = tool.site().ok_or("forbidden")?;
        let c = self.catalog().map_err(|_| "plugin_disabled")?;
        let item = c.installed.get(&site).ok_or("plugin_disabled")?;
        Self::authorize(&c, site, &item.active, tool)?;
        let package = self
            .object(site, &item.active)
            .map_err(|_| "plugin_revoked")?;
        Ok(Pinned {
            package,
            digest: item.active.sha256.clone(),
            epoch: item.epoch,
            revision: item.revision,
        })
    }
    /// A normal update preserves the current in-flight pin, a stop or revocation does not.
    pub fn recheck(&self, tool: ToolName, held: &Pinned) -> Result<(), &'static str> {
        let site = tool.site().ok_or("forbidden")?;
        if held.package.id != site {
            return Err("forbidden");
        }
        let c = self.catalog().map_err(|_| "index_stale")?;
        if c.installed.get(&site).is_none_or(|i| i.epoch != held.epoch) {
            return Err("plugin_disabled");
        }
        Self::authorize(
            &c,
            site,
            &Pin {
                sha256: held.digest.clone(),
                version: held.package.version.clone(),
            },
            tool,
        )
    }
    #[must_use]
    pub fn update_status(&self, held: &Pinned) -> &'static str {
        self.catalog().map_or("unknown", |c| {
            update_status(
                &c,
                held.package.id,
                &Pin {
                    sha256: held.digest.clone(),
                    version: held.package.version.clone(),
                },
            )
        })
    }
}
fn trusted(reg: &Registry, site: Site, pin: &Pin) -> Result<(), &'static str> {
    let Some(index) = reg.index.as_ref() else {
        return Err("index_stale");
    };
    if reg.stale(now()) {
        return Err("index_stale");
    }
    if index.revoked.contains(&pin.sha256)
        || (!index.releases.iter().any(|r| {
            r.id == site && r.version == pin.version && r.sha256 == pin.sha256 && r.engine_api == 1
        }) && pin.sha256 != digest(bundled(site)))
    {
        return Err("plugin_revoked");
    }
    Ok(())
}
fn update_status(c: &Catalog, site: Site, pin: &Pin) -> &'static str {
    let Some(r) = c.registry.as_ref() else {
        return "current";
    };
    if r.stale(now()) {
        return "unknown";
    }
    if let Some(next) = r.latest(site, true)
        && version(&next.version).ok() > version(&pin.version).ok()
    {
        return "available";
    }
    if r.latest(site, false).is_some_and(|n| n.engine_api != 1) {
        "requires_app"
    } else {
        "current"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(nb_api::new_call_id("rules").expect("id").as_str());
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .expect("temp");
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn bundled_sites_and_the_mcp_catalog_agree() {
        let mut names = BTreeSet::new();
        for site in Site::ALL {
            assert_eq!(site.id().parse::<Site>(), Ok(site));
            let package = Package::parse(bundled(site), false).expect("bundled rules");
            assert_eq!(package.id, site);
            for detail in [false, true] {
                let tool = site.action(detail);
                assert_eq!(tool.site(), Some(site));
                assert_eq!(tool.detail(), detail);
                assert!(ToolName::SITE.contains(&tool));
                assert!(!ToolName::ALL.contains(&tool));
                let spec = nb_api::site::spec(tool).expect("public tool schema");
                assert_eq!(spec["name"], tool.as_str());
                assert!(names.insert(tool.as_str()));
                let proof = if detail {
                    &package.detail.binding
                } else {
                    &package.search.binding
                };
                let verification = &spec["outputSchema"]["oneOf"][0]["properties"]["verified_by"];
                if detail {
                    assert_eq!(verification["const"], proof.as_str());
                } else {
                    assert!(
                        verification["enum"]
                            .as_array()
                            .expect("evidence")
                            .contains(&json!(proof))
                    );
                }
            }
        }
        assert_eq!(names.len(), ToolName::SITE.len());
    }

    #[test]
    fn disable_does_not_wait_for_download_or_revive_old_pins() {
        let temp = Temp::new();
        let store = Store::new(temp.0.join("plugins"), false);
        let id = Site::Navermap;
        let action = id.action(false);
        store.apply(id, Operation::Install, false).expect("install");
        let first = store.pin(action).expect("pinned");
        let held = store.lock("updates.lock").expect("ongoing metadata fetch");
        let (notify, wait) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                store.apply(id, Operation::Disable, false).expect("stop");
                notify.send(()).expect("signal");
            });
            let stopped = wait.recv_timeout(std::time::Duration::from_secs(3));
            drop(held);
            stopped.expect("stop must not block");
        });
        assert_eq!(store.recheck(action, &first), Err("plugin_disabled"));
        store.apply(id, Operation::Enable, false).expect("enable");
        assert_eq!(store.recheck(action, &first), Err("plugin_disabled"));
        assert!(store.pin(action).is_ok());
    }

    #[test]
    fn tamper_is_visible_and_reinstall_restores_verified_bytes() {
        let temp = Temp::new();
        let store = Store::new(temp.0.join("plugins"), false);
        let id = Site::Navershopping;
        store.apply(id, Operation::Install, false).expect("install");
        let pin = store.pin(id.action(false)).expect("pinned");
        fs::write(store.dir.join(pin.digest), b"{}").expect("tamper test blob");
        assert_eq!(
            store.describe(Some(id)).expect("report")["plugins"][0]["search"],
            "plugin_revoked"
        );
        assert!(store.pin(id.action(true)).is_err());
        store.apply(id, Operation::Install, false).expect("repair");
        assert!(store.pin(id.action(true)).is_ok());
    }

    #[test]
    fn rules_are_closed_and_expansions_are_explicit() {
        let original = Package::parse(bundled(Site::Navermap), false).expect("packaged map");
        let mut update = original.clone();
        update.search.input_names = vec!["새 검색창".to_owned()];
        assert!(!update.expands(&original));
        update.search.paths.push("/other".to_owned());
        assert!(update.expands(&original));
        let mut value = json!(original);
        value["code"] = json!("no script");
        assert!(Package::parse(value.to_string().as_bytes(), false).is_err());
        for url in [
            "https://map.naver.com.example.com/",
            "https://name@map.naver.com/",
            "https://map.naver.com:81/",
            "file:///tmp/site",
            "http://127.0.0.1:5000/",
            "https://pay.naver.com/",
        ] {
            assert!(checked_url(url, false).is_err(), "{url}");
        }
        for v in [
            "1.0",
            "1.0.0.0",
            "0.00.1",
            "1.a.1",
            "1.0.0-dev",
            "4294967296.0.0",
        ] {
            assert!(version(v).is_err());
        }
    }
}
