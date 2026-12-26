//! Versioned, owner-managed rule packages. A single atomic pointer controls all workspaces.
mod manifest;
mod official;
mod registry;
mod rules;
mod source;
pub mod workflow;

pub use manifest::{Invocation, Manifest};
use nb_api::{ToolName, site::Site};
use registry::Registry;
use rules::version;
pub use rules::{BrandRoute, Detail, Package, Search, checked_url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use source::Source;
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
    #[serde(default)]
    installation: String,
}
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
struct Pin {
    version: String,
    sha256: String,
    #[serde(default)]
    source: Option<Source>,
    #[serde(default)]
    commit: Option<String>,
    #[serde(default)]
    tools: Vec<ToolName>,
}

impl Installed {
    fn check_update(&self, id: Site, next: &Pin, v: [u32; 3], op: Operation) -> io::Result<()> {
        let active = &self.active;
        let same = active.sha256 == next.sha256;
        let compatible = match (&active.source, &next.source) {
            (Some(previous), Some(new)) => previous.same_provider(new),
            (Some(s), None) | (None, Some(s)) => s.official_for(id),
            (None, None) => true,
        };
        if !compatible {
            return Err(invalid("plugin id already belongs to a different source"));
        }
        if active.version == next.version && !same
            || self
                .previous
                .as_ref()
                .is_some_and(|p| p.version == next.version && p.sha256 != next.sha256)
        {
            return Err(invalid("same version has different content"));
        }
        if v < self.highest && !same && !matches!(op, Operation::Rollback) {
            return Err(invalid("downgrade requires rollback"));
        }
        Ok(())
    }
}

impl Pin {
    fn exports(&self, id: Site) -> Vec<ToolName> {
        if self.tools.is_empty() {
            // Prior catalogs contained only search bindings.
            vec![id.action(false), id.action(true)]
        } else {
            self.tools.clone()
        }
    }
    fn signed(&self, id: Site) -> bool {
        self.source.as_ref().is_none_or(|s| s.official_for(id))
    }
}

struct Artifact {
    pin: Pin,
    bytes: Option<Vec<u8>>,
}

impl Artifact {
    fn from_source(source: Source, loopback: bool) -> io::Result<(Site, Self)> {
        let data = source.read()?;
        let package = Manifest::parse(&data.bytes, loopback)?;
        let pin = Pin {
            version: package.version().into(),
            sha256: digest(&data.bytes),
            source: Some(source),
            commit: data.commit,
            tools: package.names(),
        };
        Ok((
            package.id(),
            Self {
                pin,
                bytes: Some(data.bytes),
            },
        ))
    }
}

#[derive(Clone, Debug)]
pub struct Pinned {
    pub manifest: Manifest,
    pub installation: String,
    pin: Pin,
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
        let input = file.to_str().ok_or_else(|| invalid("invalid path"))?;
        let source = Source::parse(input, None, None)?;
        if !matches!(source, Source::Local { .. }) {
            return Err(invalid("plugin check expects a local file or directory"));
        }
        let bytes = source.read()?.bytes;
        let package = Manifest::parse(&bytes, self.loopback)?;
        Ok(
            json!({"id":package.id(),"version":package.version(),"sha256":digest(&bytes),"valid":true,
            "tools":package.names(), "permissions":package.scope()}),
        )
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
                for tool in item.active.exports(*site) {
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
    fn object(&self, id: Site, pin: &Pin) -> io::Result<Manifest> {
        if pin.sha256.len() != 64 || !pin.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid("invalid package digest"));
        }
        let bytes = read_small(&self.dir.join(&pin.sha256), 65536)?;
        if digest(&bytes) != pin.sha256 {
            return Err(invalid("plugin integrity check failed"));
        }
        let package = Manifest::parse(&bytes, self.loopback)?;
        if package.id() != id
            || package.version() != pin.version
            || package.names() != pin.exports(id)
        {
            return Err(invalid("unexpected package id or version"));
        }
        Ok(package)
    }

    /// Resolve an explicit owner-supplied source only during installation.
    pub fn install(
        &self,
        input: &str,
        subdir: Option<&str>,
        revision: Option<&str>,
        approve_scope: bool,
    ) -> io::Result<Value> {
        let name = input.strip_suffix("@latest").unwrap_or(input);
        if let Ok(id) = name.parse::<Site>() {
            if subdir.is_some() {
                return Err(invalid("use --package only with a repository or directory"));
            }
            if revision.is_none() {
                return self.apply(id, Operation::Install, approve_scope);
            }
            let source = Source::parse(official::REPOSITORY, Some(id.id()), revision)?;
            return self.install_from(source, Some(id), approve_scope);
        }
        let source = Source::parse(input, subdir, revision)?;
        self.install_from(source, None, approve_scope)
    }

    fn install_from(
        &self,
        source: Source,
        expected: Option<Site>,
        approve_scope: bool,
    ) -> io::Result<Value> {
        let (id, artifact) = Artifact::from_source(source, self.loopback)?;
        if expected.is_some_and(|e| e != id) {
            return Err(invalid("unexpected plugin id"));
        }
        let _updates = self.lock("updates.lock")?;
        let _writer = self.lock("catalog.lock")?;
        let mut c = self.catalog()?;
        self.activate(&mut c, id, Operation::Install, approve_scope, artifact)?;
        self.save(&c)?;
        self.summary(&c, Some(id))
    }

    pub fn uninstall(&self, id: Site) -> io::Result<Value> {
        let _updates = self.lock("updates.lock")?;
        let _writer = self.lock("catalog.lock")?;
        let mut c = self.catalog()?;
        c.installed
            .remove(&id)
            .ok_or_else(|| invalid("plugin not installed"))?;
        self.save(&c)?;
        // Only unlink unreferenced content-addressed objects in this store.
        let retained: BTreeSet<_> = c
            .installed
            .values()
            .flat_map(|v| std::iter::once(&v.active).chain(v.previous.iter()))
            .map(|v| v.sha256.as_str())
            .collect();
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            if let Some(name) = entry.file_name().to_str()
                && name.len() == 64
                && name.bytes().all(|c| c.is_ascii_hexdigit())
                && !retained.contains(name)
                && entry.file_type()?.is_file()
            {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(json!({"id":id,"uninstalled":true}))
    }

    pub fn tools(&self, id: Site) -> io::Result<Vec<ToolName>> {
        let c = self.catalog()?;
        let item = c
            .installed
            .get(&id)
            .ok_or_else(|| invalid("plugin not installed"))?;
        Ok(self.object(id, &item.active)?.names())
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
        if c.installed.get(&id).is_none_or(|e| e.active.signed(id))
            && let Some(reg) = &mut c.registry
        {
            let result = reg.refresh(now());
            self.apply_index(&mut c)?;
            result?;
        }
        let downloaded = self.next_pin(&c, id, op)?;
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

    fn next_pin(&self, c: &Catalog, id: Site, op: Operation) -> io::Result<Artifact> {
        let old = c.installed.get(&id);
        if !matches!(op, Operation::Install) && old.is_none() {
            return Err(invalid("plugin not installed"));
        }
        if matches!(op, Operation::Enable | Operation::Rollback) {
            let item = old.ok_or_else(|| invalid("plugin not installed"))?;
            let pin = if matches!(op, Operation::Enable) {
                &item.active
            } else {
                item.previous
                    .as_ref()
                    .ok_or_else(|| invalid("no previous version"))?
            };
            return Ok(Artifact {
                pin: pin.clone(),
                bytes: None,
            });
        }
        if let Some(reg) = &c.registry
            && old.is_none_or(|v| v.active.signed(id))
        {
            let release = reg
                .latest(id, true)
                .ok_or_else(|| invalid("no compatible signed release"))?;
            let bytes = reg.fetch(&format!("{}.json", release.sha256))?;
            if digest(&bytes) != release.sha256 {
                return Err(invalid("package checksum mismatch"));
            }
            let package = Manifest::parse(&bytes, self.loopback)?;
            let pin = Pin {
                version: release.version.clone(),
                sha256: release.sha256.clone(),
                source: None,
                commit: None,
                tools: package.names(),
            };
            return Ok(Artifact {
                pin,
                bytes: Some(bytes),
            });
        }
        let source = if matches!(op, Operation::Update) {
            old.and_then(|v| v.active.source.clone())
                .unwrap_or_else(|| Source::official(id))
        } else {
            Source::official(id)
        };
        let (actual, artifact) = Artifact::from_source(source, self.loopback)?;
        if actual != id {
            return Err(invalid("wrong plugin id at source"));
        }
        Ok(artifact)
    }

    fn activate(
        &self,
        c: &mut Catalog,
        id: Site,
        op: Operation,
        approve_scope: bool,
        downloaded: Artifact,
    ) -> io::Result<()> {
        let old = c.installed.get(&id);
        if old.is_none() && !matches!(op, Operation::Install) {
            return Err(invalid("plugin not installed"));
        }
        let Artifact { pin: next, bytes } = downloaded;
        if let Some(reg) = &c.registry {
            verify_registry(reg, id, &next).map_err(invalid)?;
            if reg.index.as_ref().is_some_and(|index| {
                next.exports(id)
                    .iter()
                    .any(|s| index.disabled.contains(s.as_str()))
            }) {
                return Err(invalid("package has remotely disabled actions"));
            }
        }
        if next.source.is_none() && c.registry.is_none() && !official::trusted(id, &next.sha256) {
            return Err(invalid("unknown source"));
        }
        let p = if let Some(bytes) = &bytes {
            Manifest::parse(bytes, self.loopback)?
        } else {
            self.object(id, &next)?
        };
        if p.id() != id || p.version() != next.version || p.names() != next.exports(id) {
            return Err(invalid("wrong package version, id or tools"));
        }
        for (other, installed) in &c.installed {
            if *other != id
                && installed
                    .active
                    .exports(*other)
                    .iter()
                    .any(|t| p.names().contains(t))
            {
                return Err(invalid("tool name already belongs to another plugin"));
            }
        }
        let v = version(p.version())?;
        if let Some(item) = old {
            item.check_update(id, &next, v, op)?;
            if item.active.sha256 != next.sha256
                && !approve_scope
                && p.expands(&self.object(id, &item.active)?)
            {
                return Err(invalid("scope expansion requires --approve-scope"));
            }
        } else if next.signed(id) && !official::trusted(id, &next.sha256) && !approve_scope {
            return Err(invalid(
                "unrecognized initial scope requires --approve-scope",
            ));
        }
        if let Some(bytes) = bytes {
            atomic(&self.dir, &self.dir.join(&next.sha256), &bytes)?;
        }
        if let Some(item) = c.installed.get_mut(&id) {
            if matches!(op, Operation::Enable) {
                item.disabled = false;
                item.stopped.clear();
            }
            if next.sha256 == item.active.sha256 {
                item.active = next;
            } else {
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
                    installation: nb_api::new_call_id("install")
                        .map_err(io::Error::other)?
                        .as_str()
                        .to_owned(),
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
            let manifest = self.object(*site, &entry.active).ok();
            let state = |tool| {
                if manifest.is_none() {
                    return "plugin_revoked";
                }
                Self::authorize(c, *site, &entry.active, tool)
                    .err()
                    .unwrap_or("enabled")
            };
            let active = &entry.active;
            let names = active.exports(*site);
            let mut info = json!({"id":site,"version":active.version,"sha256":active.sha256,
                "previous":entry.previous.as_ref().map(|p|&p.version),
                "source":active.source,"commit":active.commit,"official":active.source.as_ref().is_some_and(|v|v.official_for(*site)),
                "tools":names,"status":state(names[0]),"permissions":manifest.as_ref().map(Manifest::scope),
                "update":update_status(c,*site,active),"latest":reg.and_then(|r|r.latest(*site,true)).map(|r|&r.version)});
            if names == [site.action(false), site.action(true)] {
                info["search"] = json!(state(names[0]));
                info["detail"] = json!(state(names[1]));
            }
            if id.is_some()
                && let Some(m) = manifest
            {
                info["specs"] = json!(
                    names
                        .into_iter()
                        .filter_map(|tool| m.spec(tool))
                        .collect::<Vec<_>>()
                );
            }
            list.push(info);
        }
        Ok(
            json!({"plugins":list,"registry":reg.map_or("git",|_|"signed"),
            "last_checked":reg.map(|r|r.checked),"root_version":reg.map(|r|r.root.version),
            "expires":reg.and_then(|r|r.index.as_ref()).map(|i|i.expires)}),
        )
    }
    fn authorize(c: &Catalog, site: Site, pin: &Pin, tool: ToolName) -> Result<(), &'static str> {
        let entry = c.installed.get(&site).ok_or("plugin_disabled")?;
        if entry.disabled
            || entry.stopped.contains(tool.as_str())
            || tool == site.action(true) && entry.stopped.contains(site.action(false).as_str())
        {
            return Err("plugin_disabled");
        }
        if let Some(reg) = &c.registry {
            verify_registry(reg, site, pin)?;
        } else if pin.source.is_none() && !official::trusted(site, &pin.sha256) {
            return Err("plugin_revoked");
        }
        Ok(())
    }

    pub fn pin(&self, tool: ToolName) -> Result<Pinned, &'static str> {
        let c = self.catalog().map_err(|_| "plugin_disabled")?;
        let mut providers = c
            .installed
            .iter()
            .filter(|(s, item)| item.active.exports(**s).contains(&tool));
        let (&id, item) = providers.next().ok_or("plugin_disabled")?;
        if providers.next().is_some() {
            return Err("forbidden");
        }
        Self::authorize(&c, id, &item.active, tool)?;
        let manifest = self
            .object(id, &item.active)
            .map_err(|_| "plugin_revoked")?;
        Ok(Pinned {
            manifest,
            pin: item.active.clone(),
            installation: item.installation.clone(),
            digest: item.active.sha256.clone(),
            epoch: item.epoch,
            revision: item.revision,
        })
    }

    pub fn recheck(&self, tool: ToolName, held: &Pinned) -> Result<(), &'static str> {
        let site = held.manifest.id();
        if !held.pin.exports(site).contains(&tool) {
            return Err("forbidden");
        }
        let c = self.catalog().map_err(|_| "index_stale")?;
        if c.installed
            .get(&site)
            .is_none_or(|i| i.epoch != held.epoch || i.installation != held.installation)
        {
            return Err("plugin_disabled");
        }
        Self::authorize(&c, site, &held.pin, tool)
    }

    #[must_use]
    pub fn update_status(&self, held: &Pinned) -> &'static str {
        self.catalog().map_or("unknown", |c| {
            update_status(&c, held.manifest.id(), &held.pin)
        })
    }
}

fn verify_registry(reg: &Registry, site: Site, pin: &Pin) -> Result<(), &'static str> {
    let index = reg.index.as_ref().ok_or("index_stale")?;
    if index.revoked.contains(&pin.sha256) {
        return Err("plugin_revoked");
    }
    if !pin.signed(site) {
        // A Git package is independent of the mirror and cannot replace a
        // mirror's package or escape its sticky revocation list.
        if index.releases.iter().any(|r| r.id == site) {
            return Err("plugin_revoked");
        }
        return Ok(());
    }
    if reg.stale(now()) {
        return Err("index_stale");
    }
    if !index.releases.iter().any(|r| {
        r.id == site && r.version == pin.version && r.sha256 == pin.sha256 && r.engine_api == 1
    }) && !official::trusted(site, &pin.sha256)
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

    const PLACES: &[u8] = include_bytes!("../../../qa/site-plugins/data/places.json");
    const PRODUCTS: &[u8] = include_bytes!("../../../qa/site-plugins/data/products.json");

    fn local(temp: &Temp, store: &Store, bytes: &[u8]) -> Site {
        let file = temp.0.join("plugin.json");
        fs::write(&file, bytes).expect("create plugin");
        store
            .install(file.to_str().expect("utf8"), None, None, false)
            .expect("install");
        Manifest::parse(bytes, false).expect("manifest").id()
    }

    #[test]
    fn the_same_search_bindings_work_for_arbitrary_package_ids() {
        let mut names = BTreeSet::new();
        for bytes in [PLACES, PRODUCTS] {
            let p = Package::parse(bytes, false).expect("fixture");
            let site = p.id;
            for detail in [false, true] {
                let tool = site.action(detail);
                let spec = nb_api::site::spec(p.binding(), tool);
                assert_eq!(spec["name"], tool.as_str());
                assert!(names.insert(tool.as_str().to_owned()));
                let proof = &spec["outputSchema"]["oneOf"][0]["properties"]["verified_by"];
                if detail {
                    assert_eq!(proof["const"], p.detail.binding);
                } else {
                    assert_eq!(proof["enum"][0], p.search.binding);
                }
            }
        }
        assert_eq!(names.len(), 4);
    }

    #[test]
    fn disable_does_not_wait_for_download_or_revive_old_pins() {
        let temp = Temp::new();
        let store = Store::new(temp.0.join("plugins"), false);
        let id = local(&temp, &store, PLACES);
        let action = id.action(false);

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
        let id = local(&temp, &store, PRODUCTS);

        let pin = store.pin(id.action(false)).expect("pinned");
        fs::write(store.dir.join(pin.digest), b"{}").expect("tamper test blob");
        assert_eq!(
            store.describe(Some(id)).expect("report")["plugins"][0]["search"],
            "plugin_revoked"
        );
        assert!(store.pin(id.action(true)).is_err());
        local(&temp, &store, PRODUCTS);
        assert!(store.pin(id.action(true)).is_ok());
    }

    #[test]
    fn rules_are_closed_and_expansions_are_explicit() {
        let original = Package::parse(PLACES, false).expect("packaged map");
        let mut update = original.clone();
        update.search.input_names = vec!["새 검색창".to_owned()];
        assert!(!update.expands(&original));
        update.search.paths.push("/other".to_owned());
        assert!(update.expands(&original));
        let mut value = json!(original);
        value["code"] = json!("no script");
        assert!(Package::parse(value.to_string().as_bytes(), false).is_err());
        for url in [
            "https://*.example/",
            "https://name@map.example/",
            "http://map.example:81/",
            "file:///tmp/site",
            "http://127.0.0.1:5000/",
            "javascript:alert(0)",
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

    fn workflow() -> Value {
        json!({
            "id":"acme-erp", "version":"1.0.0", "engine_api":1,
            "permissions":{"session":"authenticated","origins":["https://erp.example"],"actions":["navigate","read"]},
            "tools":[{"name":"get","description":"Get an order",
                "inputSchema":{"type":"object","properties":{"q":{"type":"string","maxLength":32,"minLength":1}},"required":["q"]},
                "steps":[{"do":"goto","url":"https://erp.example/orders","query":{"q":"${q}"}},
                         {"do":"extract","role":"table","name":"Orders","fields":{"name":"Name"},"query":{"q":"${q}"}}]
            }]
        })
    }

    #[test]
    fn input_schema_drives_validation_and_url_encoding() {
        let package = Manifest::parse(workflow().to_string().as_bytes(), false).expect("manifest");
        let [name] = package.names()[..] else {
            panic!("one tool")
        };
        assert_eq!(name.as_str(), "acme_erp_get");
        assert!(!package.public());
        assert_eq!(
            package.spec(name).expect("spec")["inputSchema"]["additionalProperties"],
            false
        );
        for bad in [
            json!({"q":""}),
            json!({}),
            json!({"q":"x","other":0}),
            json!({"q":12}),
            json!({"q":"a\nb"}),
            json!({"q":"z".repeat(33)}),
        ] {
            assert!(package.invocation(name, &bad).is_err());
        }
        let query = "A+B&admin=1 / 한글";
        let Invocation::Workflow(steps) = package
            .invocation(name, &json!({"q":query}))
            .expect("valid")
        else {
            panic!("workflow")
        };
        let workflow::Step::Goto { url, .. } = &steps[0] else {
            panic!("first step")
        };
        assert_eq!(
            url::Url::parse(url)
                .expect("url")
                .query_pairs()
                .collect::<Vec<_>>(),
            vec![("q".into(), query.into())]
        );
    }

    #[test]
    fn unknown_scriptable_or_unscoped_steps_never_load() {
        for (pointer, value) in [
            (
                "/tools/0/steps/0/url",
                json!("https://other.example/orders"),
            ),
            ("/tools/0/steps/0/do", json!("eval")),
            ("/tools/0/steps/0/query/q", json!("${missing}")),
            ("/tools/0/steps/1/limit", json!(0)),
            ("/tools/0/inputSchema/properties/q/type", json!("object")),
            ("/tools/0/inputSchema/required", json!([])),
            ("/permissions/origins", json!(["https://erp.example/"])),
            ("/permissions/actions", json!(["read"])),
            (
                "/permissions/actions",
                json!(["navigate", "read", "cookies"]),
            ),
        ] {
            let mut manifest = workflow();
            if pointer.ends_with("/limit") {
                manifest["tools"][0]["steps"][1]["limit"] = json!(1);
            }
            *manifest.pointer_mut(pointer).expect("field") = value;
            assert!(
                Manifest::parse(manifest.to_string().as_bytes(), false).is_err(),
                "{pointer}"
            );
        }
    }

    #[test]
    fn changes_require_review_and_reinstall_does_not_inherit_grants() {
        let temp = Temp::new();
        let store = Store::new(temp.0.join("plugins"), false);
        let mut packet = workflow();
        let id = local(&temp, &store, packet.to_string().as_bytes());
        let tool = id.tool("get").expect("tool");
        let first = store.pin(tool).expect("pin");
        packet["permissions"]["actions"] = json!(["navigate", "read", "click"]);
        let path = temp.0.join("plugin.json");
        fs::write(&path, packet.to_string()).expect("scope");
        assert!(store.apply(id, Operation::Update, true).is_err());
        packet["version"] = json!("1.1.0");
        fs::write(&path, packet.to_string()).expect("new version");
        assert!(store.apply(id, Operation::Update, false).is_err());
        store.apply(id, Operation::Update, true).expect("approved");
        assert!(store.recheck(tool, &first).is_ok());
        store
            .apply(id, Operation::Rollback, false)
            .expect("rollback");
        assert_ne!(store.pin(tool).expect("pin").revision, first.revision);
        store.uninstall(id).expect("uninstall");
        assert!(store.pin(tool).is_err());
        local(&temp, &store, workflow().to_string().as_bytes());
        assert_eq!(store.recheck(tool, &first), Err("plugin_disabled"));
        assert_ne!(
            store.pin(tool).expect("new").installation,
            first.installation
        );
    }

    #[test]
    fn equivalent_names_cannot_capture_another_plugins_grant() {
        let temp = Temp::new();
        let store = Store::new(temp.0.join("plugins"), false);
        let mut packet = workflow();
        local(&temp, &store, packet.to_string().as_bytes());
        packet["id"] = json!("acme");
        packet["tools"][0]["name"] = json!("erp_get");
        let file = temp.0.join("second.json");
        fs::write(&file, packet.to_string()).expect("other");
        assert!(
            store
                .install(file.to_str().expect("utf8"), None, None, true)
                .is_err()
        );
    }
}
