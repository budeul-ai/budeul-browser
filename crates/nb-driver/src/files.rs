//! A download is selected from this workspace's directory, never by a supplied path.
use std::fmt::Write;
use std::fs::{self, Metadata};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use nb_api::tools::{Attachment, ExtractArgs, ExtractData};
use nb_api::{ApiError, ErrorCode, Quoted, ToolName};
use sha2::{Digest, Sha256};

use crate::{Cancel, Inner};

const MAX_BYTES: u64 = 8 * 1024 * 1024;
type Download = (ExtractData, String, Option<Attachment>);

fn unavailable() -> ApiError {
    ApiError::new(
        ErrorCode::NotFound,
        "download unavailable, list this workspace's downloads again",
    )
}

fn id(path: &Path, meta: &Metadata) -> String {
    let mut hash = Sha256::new();
    hash.update(path.as_os_str().as_encoded_bytes());
    hash.update(meta.dev().to_le_bytes());
    hash.update(meta.ino().to_le_bytes());
    hash.update(meta.len().to_le_bytes());
    hash.update(meta.mtime().to_le_bytes());
    hash.update(meta.mtime_nsec().to_le_bytes());
    format!("{:x}", hash.finalize())
}

fn downloads(dir: &Path, request: Option<&str>) -> Result<Download, ApiError> {
    let mut text = String::from("[downloads]\n");
    let mut attachment = None;
    let entries = fs::read_dir(dir).map_err(|_| unavailable())?;
    let mut rows = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(std::ffi::OsStr::to_str) else {
            continue;
        };
        if name.starts_with('.')
            || path
                .extension()
                .and_then(std::ffi::OsStr::to_str)
                .is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("crdownload") || ext.eq_ignore_ascii_case("part")
                })
        {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let file_id = id(&path, &meta);
        if let Some(wanted) = request {
            if file_id != wanted {
                continue;
            }
            if meta.len() > MAX_BYTES {
                return Err(ApiError::invalid_argument("download exceeds 8 MiB"));
            }
            let file = fs::OpenOptions::new()
                .read(true)
                .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
                .open(&path)
                .map_err(|_| unavailable())?;
            if id(&path, &file.metadata().map_err(|_| unavailable())?) != file_id {
                return Err(unavailable());
            }
            let mut bytes = Vec::new();
            (&file)
                .take(MAX_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| unavailable())?;
            if bytes.len() as u64 != meta.len()
                || id(&path, &file.metadata().map_err(|_| unavailable())?) != file_id
            {
                return Err(unavailable());
            }
            let _ = writeln!(text, "File attached · SHA-256 {:x}", Sha256::digest(&bytes));
            attachment = Some(Attachment::File {
                file_id: file_id.clone(),
                base64: STANDARD.encode(bytes),
            });
        }
        rows.push((
            meta.mtime(),
            meta.mtime_nsec(),
            format!("{file_id} {} bytes {}", meta.len(), Quoted(name)),
        ));
        if request.is_some() {
            break;
        }
    }
    if request.is_some() && attachment.is_none() {
        return Err(unavailable());
    }
    rows.sort_unstable_by(|a, b| b.cmp(a));
    if rows.len() > 100 {
        text.push_str("Showing newest 100 files.\n");
    }
    for (_, _, row) in rows.into_iter().take(100) {
        let _ = writeln!(text, "{row}");
    }
    let data = ExtractData {
        offset: 0,
        total_chars: u32::try_from(text.chars().count()).unwrap_or(u32::MAX),
        next_offset: None,
    };
    Ok((data, text, attachment))
}

impl Inner {
    pub(crate) async fn downloads(
        &self,
        args: &ExtractArgs,
        cancel: &Cancel,
    ) -> Result<Download, ApiError> {
        let _turn = self.enter(ToolName::Extract, cancel).await?;
        let dir = self.options.downloads_dir.clone();
        let request = args.file_id.clone();
        tokio::task::spawn_blocking(move || downloads(&dir, request.as_deref()))
            .await
            .map_err(|_| unavailable())?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_scoped_to_workspace_and_file_version_and_partial_files_are_hidden() {
        let root = std::env::temp_dir().join(
            nb_api::new_call_id("download-test")
                .expect("test id")
                .as_str(),
        );
        fs::create_dir(&root).expect("private test directory");
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir(&a).expect("first workspace");
        fs::create_dir(&b).expect("second workspace");
        let file = a.join("example.txt");
        fs::write(&file, b"example").expect("fixture");
        fs::hard_link(&file, b.join("example.txt")).expect("same inode in a different workspace");
        fs::write(a.join("partial.crdownload"), b"unfinished").expect("partial file");
        std::os::unix::fs::symlink(&file, a.join("symlink")).expect("symbolic link");
        let (_, list, body) = downloads(&a, None).expect("list");
        assert!(body.is_none());
        assert_eq!(list.lines().count(), 2);
        let id = list
            .lines()
            .nth(1)
            .expect("one file")
            .split_whitespace()
            .next()
            .expect("id");
        let (_, _, fetched) = downloads(&a, Some(id)).expect("file bytes");
        assert!(matches!(fetched,Some(Attachment::File{base64,..}) if base64=="ZXhhbXBsZQ=="));
        assert!(downloads(&b, Some(id)).is_err());
        assert!(downloads(&a, Some("../b/example.txt")).is_err());
        fs::write(&file, b"different bytes").expect("replacement");
        assert!(downloads(&a, Some(id)).is_err());
        fs::remove_dir_all(root).expect("cleanup");
    }
}
