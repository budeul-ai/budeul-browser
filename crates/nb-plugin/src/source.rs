//! Owner-side resolution. A repository is a source of blobs, never a working tree.
use crate::{invalid, official, read_small};
use nb_api::site::Site;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use url::Url;

mod git;

pub(super) const LIMIT: usize = 64 * 1024;
const MANIFEST: &str = "plugin.json";
// Keep the old filename usable by installed browsers. Only absence permits
// fallback: a corrupt file or symbolic link must fail the install.
const V2: &str = "plugin.v2.json";

#[derive(Deserialize)]
struct Header {
    id: Site,
    engine_api: u32,
    version: String,
}

fn variant(base: &[u8], next: Vec<u8>) -> io::Result<Vec<u8>> {
    let prior: Header = serde_json::from_slice(base)?;
    let variant: Header = serde_json::from_slice(&next)?;
    if prior.id != variant.id
        || prior.engine_api != 1
        || variant.engine_api != 2
        || crate::rules::version(&variant.version)? <= crate::rules::version(&prior.version)?
    {
        return Err(invalid("expected a newer API 2 variant of the same plugin"));
    }
    Ok(next)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Source {
    Git {
        url: String,
        path: String,
        reference: String,
    },
    Local {
        file: PathBuf,
    },
}

pub(super) struct Download {
    pub bytes: Vec<u8>,
    pub commit: Option<String>,
}

fn component(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(['.', '-'])
        && !s.ends_with('.')
        && !s.contains("..")
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
}

fn relative(s: &str) -> bool {
    s.len() <= 256 && s.split('/').all(component)
}

fn validate_git(url: &str, path: &str, reference: &str) -> io::Result<()> {
    let bad = || {
        invalid(
            "expected a credential-free HTTPS, SSH or local file Git URL, a relative package path and a branch, tag or commit",
        )
    };
    let parsed = Url::parse(url).map_err(|_| bad())?;
    let allowed = match parsed.scheme() {
        "https" => {
            parsed.host().is_some() && parsed.username().is_empty() && url.starts_with("https://")
        }
        "ssh" => {
            parsed.host().is_some()
                && (parsed.username().is_empty() || component(parsed.username()))
                && url.starts_with("ssh://")
        }
        "file" => {
            parsed.host().is_none() && parsed.to_file_path().is_ok() && url.starts_with("file:///")
        }
        _ => false,
    };
    if !allowed
        || url.len() > 2048
        || url.contains('\\')
        || url.chars().any(|c| c.is_control() || c.is_whitespace())
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.host_str().is_some_and(|h| h.starts_with('-'))
        || (parsed.scheme() != "file" && !relative(parsed.path().trim_matches('/')))
        || (!path.is_empty() && !relative(path))
        || !relative(reference)
        || Path::new(reference)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("lock"))
    {
        return Err(bad());
    }
    Ok(())
}

impl Source {
    pub fn official(site: Site) -> Self {
        Self::Git {
            url: official::REPOSITORY.into(),
            path: site.id().into(),
            reference: "HEAD".into(),
        }
    }

    pub fn official_for(&self, id: Site) -> bool {
        let Self::Git { url, path, .. } = self else {
            return false;
        };
        path == id.id()
            && (url == official::REPOSITORY
                || url == "ssh://git@github.com/budeul-ai/budeul-browser-plugins.git")
    }

    pub fn same_provider(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Git { url, path, .. },
                Self::Git {
                    url: u, path: p, ..
                },
            ) => url == u && path == p,
            (Self::Local { file }, Self::Local { file: other }) => {
                let manifest = |p: &Path| p.file_name().is_some_and(|n| n == MANIFEST || n == V2);
                file == other
                    || (file.parent() == other.parent() && manifest(file) && manifest(other))
            }
            _ => false,
        }
    }

    pub fn parse(input: &str, subdir: Option<&str>, revision: Option<&str>) -> io::Result<Self> {
        let mut path = subdir.unwrap_or_default().to_owned();
        if !path.is_empty() && !relative(&path) {
            return Err(invalid("expected a relative package directory"));
        }
        let raw = input.strip_prefix("git+").unwrap_or(input);
        let url = if let Some(short) = raw.strip_prefix("github:") {
            let mut parts = short.splitn(3, '/');
            let owner = parts.next().unwrap_or_default();
            let repo = parts.next().unwrap_or_default().trim_end_matches(".git");
            if !component(owner) || !component(repo) {
                return Err(invalid("expected github:OWNER/REPO[/PACKAGE]"));
            }
            if let Some(rest) = parts.next() {
                if !path.is_empty() {
                    return Err(invalid("specify a package directory only once"));
                }
                rest.clone_into(&mut path);
            }
            format!("https://github.com/{owner}/{repo}.git")
        } else if raw.starts_with("git@") {
            let (host, repo) = raw
                .split_once(':')
                .ok_or_else(|| invalid("invalid SSH Git URL"))?;
            if !relative(repo) {
                return Err(invalid("invalid SSH repository path"));
            }
            format!("ssh://{host}/{repo}")
        } else if raw.contains("://") {
            raw.to_owned()
        } else {
            if revision.is_some() || input.starts_with("git+") {
                return Err(invalid(
                    "use file:///absolute/repo for a local Git revision",
                ));
            }
            if fs::symlink_metadata(input)?.is_symlink() {
                return Err(invalid("plugin source cannot be a symlink"));
            }
            let root = Path::new(input).canonicalize()?;
            let root = if path.is_empty() {
                root
            } else {
                child(&root, &path)?
            };
            let file = if root.is_dir() {
                match fs::symlink_metadata(root.join(V2)) {
                    Ok(_) => root.join(V2),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => root.join(MANIFEST),
                    Err(e) => return Err(e),
                }
            } else {
                root
            };
            return Ok(Self::Local { file });
        };
        let url = match url.trim_end_matches('/') {
            "https://github.com/budeul-ai/budeul-browser-plugins" => {
                official::REPOSITORY.to_owned()
            }
            _ => url,
        };
        let reference = revision.unwrap_or("HEAD").to_owned();
        validate_git(&url, &path, &reference)?;
        Ok(Self::Git {
            url,
            path,
            reference,
        })
    }

    pub fn read(&self) -> io::Result<Download> {
        match self {
            Self::Local { file } => {
                let dir = file
                    .parent()
                    .ok_or_else(|| invalid("missing plugin directory"))?;
                let bytes = read_small(file, LIMIT)?;
                let bytes = if file.file_name().is_some_and(|n| n == V2) {
                    variant(&read_small(&dir.join(MANIFEST), LIMIT)?, bytes)?
                } else {
                    bytes
                };
                let bytes = bundle(bytes, |p| read_small(&child(dir, p)?, LIMIT))?;
                Ok(Download {
                    bytes,
                    commit: None,
                })
            }
            Self::Git {
                url,
                path,
                reference,
            } => {
                validate_git(url, path, reference)?;
                let repo = git::Fetch::new(url, reference)?;
                let read = |name: &str| {
                    if path.is_empty() {
                        repo.blob(name)
                    } else {
                        repo.blob(&format!("{path}/{name}"))
                    }
                };
                let base = read(MANIFEST)?;
                let bytes = match read(V2) {
                    Ok(bytes) => variant(&base, bytes)?,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => base,
                    Err(e) => return Err(e),
                };
                let bytes = bundle(bytes, read)?;
                Ok(Download {
                    bytes,
                    commit: Some(repo.commit.clone()),
                })
            }
        }
    }
}

fn child(dir: &Path, name: &str) -> io::Result<PathBuf> {
    if !relative(name) {
        return Err(invalid("unsafe plugin file path"));
    }
    let mut path = dir.to_owned();
    for part in name.split('/') {
        path.push(part);
        if fs::symlink_metadata(&path)?.is_symlink() {
            return Err(invalid("plugin files cannot use symlinks"));
        }
    }
    Ok(path)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Action {
    steps: Vec<Value>,
}

/// Inline relative JSON action files once, before validation and hashing. Single
/// file packages keep their original bytes, including existing signed releases.
fn bundle(bytes: Vec<u8>, read: impl Fn(&str) -> io::Result<Vec<u8>>) -> io::Result<Vec<u8>> {
    let mut data: Value = serde_json::from_slice(&bytes)?;
    let Some(tools) = data.get_mut("tools").and_then(Value::as_array_mut) else {
        return Ok(bytes);
    };
    if tools.len() > 32 {
        return Err(invalid("too many plugin tools"));
    }
    let mut size = bytes.len();
    for tool in tools {
        let Some(path) = tool.get("action") else {
            continue;
        };
        let path = path
            .as_str()
            .filter(|s| {
                relative(s)
                    && s.starts_with("actions/")
                    && Path::new(s)
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            })
            .ok_or_else(|| invalid("expected actions/NAME.json"))?;
        let action = read(path)?;
        size += action.len();
        if size > LIMIT {
            return Err(invalid("plugin exceeds 64 KiB"));
        }
        let action: Action = serde_json::from_slice(&action)?;
        let Some(object) = tool.as_object_mut().filter(|o| !o.contains_key("steps")) else {
            return Err(invalid("choose either steps or an action file"));
        };
        object.remove("action");
        object.insert("steps".into(), Value::Array(action.steps));
    }
    if size == bytes.len() {
        Ok(bytes)
    } else {
        Ok(serde_json::to_vec(&data)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_sources_and_plain_refs() {
        for good in [
            "github:acme/erp",
            "github:company/integrations/erp",
            "https://git.example.com/org/repo.git",
            "git+ssh://git@git.example.com:2222/project/repo",
            "git@git.example.com:group/subgroup/repo.git",
            "file:///tmp/repo.git",
        ] {
            assert!(
                Source::parse(good, None, Some("release/v1.0.0")).is_ok(),
                "{good}"
            );
        }
        for bad in [
            "https://alice:token@company.org/x",
            "https://token@company.org/x",
            "https://company.org/x?access_token=secret",
            "ssh://git@-x/x",
            "file://malicious.example/repo",
            "ssh://user:secret@corp.example/x",
            "https://company.org/x#main",
            "git://example.net/x",
            "ext::bad://x",
            "github:acme/repo/../secret",
            "https://company.org/x\n",
        ] {
            assert!(Source::parse(bad, None, None).is_err(), "{bad}");
        }
        for bad in [
            "--upload-pack=something",
            "a:b",
            "refs/heads/*",
            "HEAD~1",
            "../x",
            "foo.lock",
            "x\ny",
            "",
        ] {
            assert!(
                Source::parse("github:org/repo", None, Some(bad)).is_err(),
                "{bad}"
            );
        }
    }
}
