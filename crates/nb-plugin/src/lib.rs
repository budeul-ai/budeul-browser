//! Versioned, owner-managed rule packages. A single atomic pointer controls all workspaces.
mod manifest;
mod official;
mod registry;
mod rules;
mod source;
pub mod workflow;

pub use manifest::{Invocation, Manifest};
use nb_api::{
    ToolName,
    site::{Site, SiteTools},
};
use registry::Registry;
use rules::version;
pub use rules::{BrandRoute, Detail, OrderMenu, Package, Search, VisitRules, checked_url};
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
    sync::Arc,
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
    #[serde(default)]
    stopped_at: BTreeMap<String, u64>,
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
    fn provides(&self, site: Site, tool: ToolName) -> bool {
        if self.tools.is_empty() {
            site.action(tool.detail()) == tool
        } else {
            self.tools.contains(&tool)
        }
    }
    fn uses_registry(&self, id: Site) -> bool {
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
    epoch: u64,
    stopped_at: BTreeMap<String, u64>,
    pub revision: u64,
}
impl Pinned {
    /// A local package stop invalidates every tool. A signed stop carries
    /// the monotonic index serial of this tool or its search prerequisite.
    #[must_use]
    pub fn epoch_for(&self, tool: ToolName) -> (u64, u64) {
        (
            self.epoch,
            stop_serial(&self.manifest, tool, &self.stopped_at),
        )
    }
}

fn stop_serial(manifest: &Manifest, tool: ToolName, stops: &BTreeMap<String, u64>) -> u64 {
    let serial = |t: ToolName| stops.get(t.as_str()).copied().unwrap_or_default();
    let direct = serial(tool);
    if matches!(manifest, Manifest::Search(_)) && tool.detail() {
        direct.max(serial(manifest.id().action(false)))
    } else {
        direct
    }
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
        self.pack(file, None)
    }

    /// Validate the actual bytes used for installation. An offline mirror can
    /// distribute the resulting self-contained JSON with the same digest.
    pub fn pack(&self, file: &Path, out: Option<&Path>) -> io::Result<Value> {
        let input = file.to_str().ok_or_else(|| invalid("invalid path"))?;
        let source = Source::parse(input, None, None)?;
        if !matches!(source, Source::Local { .. }) {
            return Err(invalid("expected a local file or directory"));
        }
        let bytes = source.read()?.bytes;
        let package = Manifest::parse(&bytes, self.loopback)?;
        if let Some(path) = out {
            let mut output = OpenOptions::new()
                .write(true)
                .mode(0o600)
                .create_new(true)
                .open(path)?;
            if let Err(e) = output.write_all(&bytes).and_then(|()| output.sync_all()) {
                let _ = fs::remove_file(path);
                return Err(e);
            }
        }
        Ok(json!({
            "id":package.id(), "version":package.version(), "engine_api":package.engine_api(),
            "sha256":digest(&bytes), "valid":true, "tools":package.names(),
            "permissions":package.scope(),
        }))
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
    /// Fast path for launchers on an installation with no plugin configuration.
    #[must_use]
    pub fn has_catalog(&self) -> bool {
        self.dir.join("catalog.json").is_file()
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
                for tool in item.active.exports(*site) {
                    let name = tool.as_str();
                    if index.disabled.contains(name) && item.stopped.insert(name.to_owned()) {
                        item.stopped_at.insert(name.to_owned(), index.serial);
                    }
                }
            }
        }
        self.save(c)
    }
    /// A package from a local directory or an independent Git provider is
    /// usable without access to an unrelated signed mirror.
    pub fn refresh_for(&self, tools: &[ToolName], layout: Option<Site>) -> io::Result<()> {
        let catalog = self.catalog()?;
        if catalog
            .registry
            .as_ref()
            .is_some_and(|reg| reg.due(now(), layout))
            && catalog.installed.iter().any(|(id, item)| {
                item.active.uses_registry(*id)
                    && tools.iter().any(|t| item.active.provides(*id, *t))
            })
        {
            drop(catalog);
            self.refresh(false, layout)?;
        }
        Ok(())
    }
    /// On automatic open, renew expired mirror metadata outside the profile
    /// queue. A mirror outage cannot disable unrelated Git installations.
    pub fn renew_expired(&self) {
        let Ok(catalog) = self.catalog() else { return };
        if catalog.registry.as_ref().is_some_and(|r| r.stale(now()))
            && catalog
                .installed
                .iter()
                .any(|(id, item)| !item.disabled && item.active.uses_registry(*id))
        {
            drop(catalog);
            let _ = self.refresh(false, None);
        }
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
        approve_scope: Option<&str>,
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
        approve_scope: Option<&str>,
    ) -> io::Result<Value> {
        let (id, artifact) = Artifact::from_source(source, self.loopback)?;
        if expected.is_some_and(|e| e != id) {
            return Err(invalid("unexpected plugin id"));
        }
        let _updates = self.lock("updates.lock")?;
        let _writer = self.lock("catalog.lock")?;
        let mut c = self.catalog()?;
        self.publish(&mut c, id, Operation::Install, approve_scope, artifact)
    }

    /// Only consider a digest explicitly owned by this installation. Never
    /// sweep the directory, follow a link or remove externally changed data.
    fn discard(&self, catalog: &Catalog, object: &Pin) -> io::Result<()> {
        let hash = &object.sha256;
        if hash.len() != 64
            || !hash.bytes().all(|b| b.is_ascii_hexdigit())
            || catalog.installed.values().any(|item| {
                item.active.sha256 == *hash
                    || item.previous.as_ref().is_some_and(|p| p.sha256 == *hash)
            })
        {
            return Ok(());
        }
        let file = self.dir.join(hash);
        if let Ok(data) = read_small(&file, source::LIMIT)
            && digest(&data) == *hash
        {
            fs::remove_file(file)?;
        }
        Ok(())
    }

    /// The catalog pointer is always changed before releasing the previous
    /// rollback copy. A failed validation or write preserves the old version.
    fn publish(
        &self,
        catalog: &mut Catalog,
        id: Site,
        op: Operation,
        approve_scope: Option<&str>,
        artifact: Artifact,
    ) -> io::Result<Value> {
        let previous = catalog.installed.get(&id).and_then(|i| i.previous.clone());
        self.activate(catalog, id, op, approve_scope, artifact)?;
        self.save(catalog)?;
        if let Some(pin) = previous {
            self.discard(catalog, &pin)?;
        }
        self.summary(catalog, Some(id))
    }

    pub fn uninstall(&self, id: Site) -> io::Result<Value> {
        let _updates = self.lock("updates.lock")?;
        let _writer = self.lock("catalog.lock")?;
        let mut catalog = self.catalog()?;
        let removed = catalog
            .installed
            .remove(&id)
            .ok_or_else(|| invalid("plugin not installed"))?;
        self.save(&catalog)?;
        for pin in std::iter::once(&removed.active).chain(removed.previous.iter()) {
            self.discard(&catalog, pin)?;
        }
        Ok(json!({"id":id,"uninstalled":true}))
    }

    /// Expand package grants only after the metadata refresh. An explicit
    /// tool grant is kept intact and must pass the daemon's strict check.
    pub fn prepare_tools(
        &self,
        ids: &[Site],
        explicit: Option<&SiteTools>,
    ) -> io::Result<Option<SiteTools>> {
        if ids.is_empty() {
            if let Some(tools) = explicit {
                if tools.names().len() > 64 {
                    return Err(invalid("select at most 64 plugin tools"));
                }
                let _ = self.refresh_for(tools.names(), None);
            } else {
                self.renew_expired();
            }
            return Ok(explicit.cloned());
        }
        if explicit.is_some()
            || ids.len() > 64
            || ids.iter().enumerate().any(|(i, id)| ids[..i].contains(id))
        {
            return Err(invalid(
                "select distinct packages or explicit tools, not both",
            ));
        }
        let before = self.catalog()?;
        if ids.iter().any(|id| {
            before
                .installed
                .get(id)
                .is_some_and(|item| item.active.uses_registry(*id))
        }) {
            let _ = self.refresh(false, None);
        }
        let current = self.catalog()?;
        let mut selected = Vec::new();
        for id in ids {
            let item = current
                .installed
                .get(id)
                .ok_or_else(|| invalid("plugin not installed"))?;
            if before.installed.get(id).is_none_or(|old| {
                old.installation != item.installation || old.active.sha256 != item.active.sha256
            }) {
                return Err(invalid(
                    "plugin changed during workspace open; review and reopen",
                ));
            }
            let manifest = self.object(*id, &item.active)?;
            let start = selected.len();
            for tool in manifest.names() {
                match Self::authorize(&current, &manifest, &item.active, tool) {
                    Ok(()) => selected.push(tool),
                    Err("plugin_disabled") => (),
                    Err(reason) => return Err(invalid(reason)),
                }
            }
            if selected.len() == start {
                return Err(invalid("no enabled plugin tools"));
            }
        }
        SiteTools::selection(selected)
            .map(Some)
            .map_err(|error| invalid(&error))
    }

    pub fn apply(&self, id: Site, op: Operation, approve_scope: Option<&str>) -> io::Result<Value> {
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
        if c.installed
            .get(&id)
            .is_none_or(|e| e.active.uses_registry(id))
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
        self.publish(&mut c, id, op, approve_scope, downloaded)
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
            && old.is_none_or(|v| v.active.uses_registry(id))
        {
            let release = reg
                .latest(id, true)
                .ok_or_else(|| invalid("no compatible signed release"))?;
            let bytes = reg.fetch(&format!("{}.json", release.sha256))?;
            if digest(&bytes) != release.sha256 {
                return Err(invalid("package checksum mismatch"));
            }
            let package = Manifest::parse(&bytes, self.loopback)?;
            if package.engine_api() != release.engine_api {
                return Err(invalid("mismatched engine API in plugin release"));
            }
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

    /// Approval is a comparison with immutable package bytes, never a
    /// blanket permission to take whatever a moving branch returns next.
    fn review_scope(
        &self,
        old: Option<&Installed>,
        next: &Pin,
        proposed: &Manifest,
        approval: Option<&str>,
    ) -> io::Result<Option<String>> {
        if let Some(expected) = approval {
            if expected != next.sha256 {
                return Err(invalid(
                    "the package differs from the approved SHA-256; review again without --approve-scope",
                ));
            }
            // Approval gives new access to future conversations only. Safe
            // changes to extraction rules can keep the current installation.
            if let Some(prior) = old
                && next.sha256 != prior.active.sha256
                && proposed.expands(&self.object(proposed.id(), &prior.active)?)
            {
                let id = nb_api::new_call_id("install").map_err(io::Error::other)?;
                return Ok(Some(id.as_str().to_owned()));
            }
            return Ok(None);
        }
        let id = proposed.id();
        let prior = if let Some(item) = old {
            if item.active.sha256 == next.sha256 {
                return Ok(None);
            }
            let active = self.object(id, &item.active)?;
            if !proposed.expands(&active) {
                return Ok(None);
            }
            Some(active)
        } else {
            if !next.uses_registry(id) || official::trusted(id, &next.sha256) {
                return Ok(None);
            }
            None
        };
        let describe = |manifest: &Manifest| {
            json!({
                "version":manifest.version(),"permissions":manifest.scope(),"tools":manifest.names()
            })
        };
        let review = json!({
            "id":id,"current":prior.as_ref().map(describe),"proposed":describe(proposed),
            "commit":next.commit,"sha256":next.sha256,
            "changed_tools":proposed.changed_tools(prior.as_ref()),
        });
        Err(invalid(&format!(
            "review plugin scope {review} and retry only after inspection with --approve-scope {}",
            next.sha256
        )))
    }

    fn activate(
        &self,
        c: &mut Catalog,
        id: Site,
        op: Operation,
        approve_scope: Option<&str>,
        downloaded: Artifact,
    ) -> io::Result<()> {
        let old = c.installed.get(&id);
        if old.is_none() && !matches!(op, Operation::Install) {
            return Err(invalid("plugin not installed"));
        }
        let Artifact { pin: next, bytes } = downloaded;
        if let Some(reg) = &c.registry {
            verify_registry(reg, id, &next).map_err(invalid)?;
            if !matches!(op, Operation::Enable)
                && reg.index.as_ref().is_some_and(|index| {
                    next.exports(id)
                        .iter()
                        .any(|s| index.disabled.contains(s.as_str()))
                })
            {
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
        }
        let replacement = self.review_scope(old, &next, &p, approve_scope)?;
        if let Some(bytes) = bytes {
            atomic(&self.dir, &self.dir.join(&next.sha256), &bytes)?;
        }
        if let Some(item) = c.installed.get_mut(&id) {
            if let Some(installation) = replacement {
                item.installation = installation;
            }
            if matches!(op, Operation::Enable) {
                if let Some(index) = c.registry.as_ref().and_then(|r| r.index.as_ref()) {
                    let names = next.exports(id);
                    if names.iter().all(|t| index.disabled.contains(t.as_str()))
                        || matches!(p, Manifest::Search(_))
                            && index.disabled.contains(id.action(false).as_str())
                    {
                        return Err(invalid("all package actions are remotely disabled"));
                    }
                    item.stopped.retain(|name| index.disabled.contains(name));
                } else {
                    item.stopped.clear();
                }
                item.disabled = false;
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
                    stopped_at: BTreeMap::new(),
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
            let active = &entry.active;
            let names = active.exports(*site);
            let state = |tool| {
                manifest.as_ref().map_or("plugin_revoked", |m| {
                    Self::authorize(c, m, active, tool)
                        .err()
                        .unwrap_or("enabled")
                })
            };
            let by_tool = names
                .iter()
                .map(|t| (t.as_str(), state(*t)))
                .collect::<BTreeMap<_, _>>();
            let enabled = names
                .iter()
                .filter(|t| by_tool[t.as_str()] == "enabled")
                .collect::<Vec<_>>();
            let status = if enabled.is_empty() {
                state(names[0])
            } else if enabled.len() == names.len() {
                "enabled"
            } else {
                "partial"
            };
            let mut info = json!({
                "id":site, "version":active.version, "sha256":active.sha256,
                "previous":entry.previous.as_ref().map(|p|&p.version),
                "source":active.source, "commit":active.commit,
                "official":active.source.as_ref().is_some_and(|v|v.official_for(*site)),
                "tools":names, "status":status, "tool_status":by_tool,"available_tools":enabled,
                "permissions":manifest.as_ref().map(Manifest::scope),
                "update":update_status(c,*site,active),
                "latest":reg.and_then(|r|r.latest(*site,true)).map(|r|&r.version),
            });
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
        Ok(json!({
            "plugins":list,"registry":reg.map_or("git",|_|"signed"),
            "last_checked":reg.map(|r|r.checked),"root_version":reg.map(|r|r.root.version),
            "expires":reg.and_then(|r|r.index.as_ref()).map(|i|i.expires)
        }))
    }
    fn authorize(
        c: &Catalog,
        manifest: &Manifest,
        pin: &Pin,
        tool: ToolName,
    ) -> Result<(), &'static str> {
        let site = manifest.id();
        let entry = c.installed.get(&site).ok_or("plugin_disabled")?;
        let stopped = |name: &ToolName| {
            entry.stopped.contains(name.as_str())
                || c.registry
                    .as_ref()
                    .and_then(|r| r.index.as_ref())
                    .is_some_and(|idx| idx.disabled.contains(name.as_str()))
        };
        if entry.disabled
            || stopped(&tool)
            || matches!(manifest, Manifest::Search(_))
                && tool.detail()
                && stopped(&site.action(false))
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

    fn provider(catalog: &Catalog, tool: ToolName) -> Result<(Site, &Installed), &'static str> {
        let mut providers = catalog
            .installed
            .iter()
            .filter(|(id, item)| item.active.provides(**id, tool));
        let (&id, item) = providers.next().ok_or("plugin_disabled")?;
        if providers.next().is_some() {
            return Err("forbidden");
        }
        Ok((id, item))
    }

    fn load(&self, id: Site, item: &Installed) -> Result<Pinned, &'static str> {
        let manifest = self
            .object(id, &item.active)
            .map_err(|_| "plugin_revoked")?;
        Ok(Pinned {
            manifest,
            pin: item.active.clone(),
            installation: item.installation.clone(),
            digest: item.active.sha256.clone(),
            epoch: item.epoch,
            stopped_at: item.stopped_at.clone(),
            revision: item.revision,
        })
    }

    pub fn pin(&self, tool: ToolName) -> Result<Pinned, &'static str> {
        let catalog = self.catalog().map_err(|_| "plugin_disabled")?;
        let (id, item) = Self::provider(&catalog, tool)?;
        let held = self.load(id, item)?;
        Self::authorize(&catalog, &held.manifest, &held.pin, tool)?;
        Ok(held)
    }

    /// Snapshot active installations for a new regular workspace. The caller
    /// must keep these installation IDs, not look the names up a second time.
    /// This step only reads local data. Mirror renewal occurs before the profile queue.
    pub fn active_tools(&self) -> io::Result<Vec<(ToolName, Arc<Pinned>)>> {
        let catalog = match self.catalog() {
            Ok(catalog) => catalog,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut selected = Vec::new();
        for (&id, entry) in &catalog.installed {
            if entry.disabled {
                continue;
            }
            let Ok(manifest) = self.load(id, entry) else {
                continue;
            };
            let held = Arc::new(manifest);
            for tool in held.manifest.names() {
                if Self::authorize(&catalog, &held.manifest, &held.pin, tool).is_ok() {
                    selected.push((tool, Arc::clone(&held)));
                }
            }
        }
        Ok(selected)
    }

    /// One coherent catalog per discovery request. Verify each distinct
    /// package once, including when it exports dozens of tools. Nothing is
    /// cached across requests. Disabled actions remain independently filtered.
    pub fn resolve<'a>(
        &'a self,
        tools: &'a [ToolName],
    ) -> impl Iterator<Item = (ToolName, Result<Arc<Pinned>, &'static str>)> + 'a {
        let catalog = self.catalog().ok();
        let mut objects = BTreeMap::new();
        tools.iter().copied().map(move |tool| {
            let pin = catalog.as_ref().ok_or("plugin_disabled").and_then(|c| {
                let (id, item) = Self::provider(c, tool)?;
                let held = objects
                    .entry(id)
                    .or_insert_with(|| self.load(id, item).map(Arc::new))
                    .clone()?;
                Self::authorize(c, &held.manifest, &held.pin, tool)?;
                Ok(held)
            });
            (tool, pin)
        })
    }

    pub fn recheck(&self, tool: ToolName, held: &Pinned) -> Result<(), &'static str> {
        let site = held.manifest.id();
        if !held.pin.provides(site, tool) {
            return Err("forbidden");
        }
        let c = self.catalog().map_err(|_| "index_stale")?;
        if c.installed.get(&site).is_none_or(|i| {
            i.installation != held.installation
                || (i.epoch, stop_serial(&held.manifest, tool, &i.stopped_at))
                    != held.epoch_for(tool)
        }) {
            return Err("plugin_disabled");
        }
        Self::authorize(&c, &held.manifest, &held.pin, tool)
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
    if !pin.uses_registry(site) {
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
        r.id == site && r.version == pin.version && r.sha256 == pin.sha256 && r.supported()
    }) && !official::trusted(site, &pin.sha256)
    {
        return Err("plugin_revoked");
    }
    Ok(())
}
fn update_status(c: &Catalog, site: Site, pin: &Pin) -> &'static str {
    let Some(r) = c.registry.as_ref().filter(|_| pin.uses_registry(site)) else {
        // A normal Git call never contacts its upstream from the daemon.
        return "unknown";
    };
    if r.stale(now()) {
        return "unknown";
    }
    if let Some(next) = r.latest(site, true)
        && version(&next.version).ok() > version(&pin.version).ok()
    {
        return "available";
    }
    if r.latest(site, false).is_some_and(|n| !n.supported()) {
        "requires_app"
    } else {
        "current"
    }
}

#[cfg(test)]
mod tests;
