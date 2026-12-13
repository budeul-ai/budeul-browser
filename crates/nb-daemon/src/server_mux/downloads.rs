//! Chromium configures downloads once per browser context. All workspaces share
//! one cookie jar. Use Chromium's GUID staging names and move completed files
//! only to the initiating frame's workspace, without overwriting existing files.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::json;

use super::{Client, Envelope, Hub, parse};

struct Transfer {
    owner: Client,
    file: String,
}

pub(super) struct Downloads {
    pub staging: PathBuf,
    transfers: HashMap<String, Transfer>,
}

impl Downloads {
    pub fn new(staging: PathBuf) -> Self {
        Self {
            staging,
            transfers: HashMap::new(),
        }
    }

    // Only call with a key from transfers. The browser's filePath and the
    // suggested filename must never influence what gets removed here.
    fn cleanup(&self, guid: &str) {
        debug_assert!(valid_guid(guid));
        for path in [
            self.staging.join(guid),
            self.staging.join(format!("{guid}.crdownload")),
        ] {
            if let Err(error) = fs::remove_file(path)
                && error.kind() != io::ErrorKind::NotFound
            {
                tracing::warn!(%error, "could not remove staged workspace download");
            }
        }
    }
}

impl Drop for Downloads {
    fn drop(&mut self) {
        // A browser exit may never send terminal progress events.
        for guid in self.transfers.keys() {
            self.cleanup(guid);
        }
    }
}

fn valid_guid(guid: &str) -> bool {
    !guid.is_empty() && guid.len() <= 80 && guid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

fn name(suggestion: &str) -> Option<String> {
    let clean = Path::new(suggestion).file_name()?.to_str()?;
    if clean != suggestion
        || clean.len() > 220
        || clean.contains('\\')
        || clean.chars().any(char::is_control)
    {
        return None;
    }
    Some(clean.into())
}

fn finish(staging: &Path, destination: &Path, guid: &str, file: &str) -> io::Result<()> {
    let source = staging.join(guid);
    if !fs::symlink_metadata(&source)?.is_file() {
        return Err(io::Error::other("invalid download entry"));
    }
    let path = destination.join(file);
    match fs::hard_link(&source, path) {
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            fs::hard_link(&source, destination.join(guid))
        }
        result => result,
    }
}

impl Hub {
    pub(super) fn download_event(&mut self, event: &Envelope<'_>, bytes: &[u8]) -> io::Result<()> {
        let params = parse(event.params)?;
        let Some(guid) = params["guid"].as_str().filter(|g| valid_guid(g)) else {
            return Ok(());
        };
        if event.method == Some("Browser.downloadWillBegin") {
            if self.downloads.transfers.contains_key(guid) {
                return Ok(());
            }
            let Some(owner) = params["frameId"]
                .as_str()
                .and_then(|f| self.map.owner_of_frame(f))
            else {
                return self.internal("Browser.cancelDownload", &json!({"guid":guid}), None);
            };
            let file = params["suggestedFilename"]
                .as_str()
                .and_then(name)
                .unwrap_or_else(|| guid.to_owned());
            self.downloads
                .transfers
                .insert(guid.to_owned(), Transfer { owner, file });
            return self.deliver(owner, bytes.to_vec());
        }
        if !matches!(params["state"].as_str(), Some("completed" | "canceled")) {
            return Ok(());
        }
        let Some(transfer) = self.downloads.transfers.remove(guid) else {
            return Ok(());
        };
        if let Some(workspace) = self.clients.get(&transfer.owner)
            && params["state"] == "completed"
            && let Err(error) = finish(
                &self.downloads.staging,
                &workspace.downloads,
                guid,
                &transfer.file,
            )
        {
            tracing::warn!(%error,workspace=%workspace.id,"could not finalize workspace download");
        }
        self.downloads.cleanup(guid);
        // Never forward Chromium's profile-wide absolute staging path.
        Ok(())
    }

    pub(super) fn cancel_downloads(&mut self, owner: Client) -> io::Result<()> {
        // Keep the old generation's ownership until the terminal event. A
        // completion racing cancellation can create the staged file again.
        let ids: Vec<_> = self
            .downloads
            .transfers
            .iter()
            .filter(|(_, item)| item.owner == owner)
            .map(|(id, _)| id.clone())
            .collect();
        for guid in ids {
            self.internal("Browser.cancelDownload", &json!({"guid":guid}), None)?;
            self.downloads.cleanup(&guid);
        }
        Ok(())
    }
}
