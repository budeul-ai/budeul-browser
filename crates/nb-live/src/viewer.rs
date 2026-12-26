//! The built-in viewer's files, embedded in the binary (design §6.5): the page, its script and
//! style (`viewer/`), and noVNC as vendored (`vendor/novnc/`, see `vendor/README.md`). Every
//! vendored file is served, licences included, and nothing else; tests keep this table and the
//! directories in step, and the vendored files equal to the hashes in `vendor/novnc.sha256`.

use std::sync::LazyLock;

use crate::sha256;

/// One embedded file, named by its path under `/live/`.
pub struct Asset {
    pub path: &'static str,
    pub bytes: &'static [u8],
}

/// Embeds the files of one directory of this crate, named by `prefix` and their path in it.
macro_rules! files {
    ($dir:literal as $prefix:literal: $($path:literal),+ $(,)?) => {
        &[$(Asset {
            path: concat!($prefix, $path),
            bytes: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $dir, "/", $path)),
        }),+]
    };
}

/// `/live/`.
pub const PAGE: &[u8] = include_bytes!("../viewer/index.html");

static OWN: &[Asset] = files!("viewer" as "": "ime.js", "paste.js", "viewer.css", "viewer.js");

static ICON: &[Asset] = files!("../../packaging/desktop" as "": "icon.svg");

static NOVNC: &[Asset] = files!("vendor/novnc" as "novnc/":
    "AUTHORS",
    "LICENSE.txt",
    "core/base64.js",
    "core/crypto/aes.js",
    "core/crypto/bigint.js",
    "core/crypto/crypto.js",
    "core/crypto/des.js",
    "core/crypto/dh.js",
    "core/crypto/md5.js",
    "core/crypto/rsa.js",
    "core/decoders/copyrect.js",
    "core/decoders/h264.js",
    "core/decoders/hextile.js",
    "core/decoders/jpeg.js",
    "core/decoders/raw.js",
    "core/decoders/rre.js",
    "core/decoders/tight.js",
    "core/decoders/tightpng.js",
    "core/decoders/zlib.js",
    "core/decoders/zrle.js",
    "core/deflator.js",
    "core/display.js",
    "core/encodings.js",
    "core/inflator.js",
    "core/input/domkeytable.js",
    "core/input/fixedkeys.js",
    "core/input/gesturehandler.js",
    "core/input/keyboard.js",
    "core/input/keysym.js",
    "core/input/keysymdef.js",
    "core/input/util.js",
    "core/input/vkeys.js",
    "core/input/xtscancodes.js",
    "core/ra2.js",
    "core/rfb.js",
    "core/util/browser.js",
    "core/util/cursor.js",
    "core/util/element.js",
    "core/util/events.js",
    "core/util/eventtarget.js",
    "core/util/int.js",
    "core/util/logging.js",
    "core/util/strings.js",
    "core/websock.js",
    "docs/LICENSE.BSD-2-Clause",
    "docs/LICENSE.BSD-3-Clause",
    "docs/LICENSE.MPL-2.0",
    "docs/LICENSE.OFL-1.1",
    "vendor/pako/LICENSE",
    "vendor/pako/lib/utils/common.js",
    "vendor/pako/lib/zlib/adler32.js",
    "vendor/pako/lib/zlib/constants.js",
    "vendor/pako/lib/zlib/crc32.js",
    "vendor/pako/lib/zlib/deflate.js",
    "vendor/pako/lib/zlib/gzheader.js",
    "vendor/pako/lib/zlib/inffast.js",
    "vendor/pako/lib/zlib/inflate.js",
    "vendor/pako/lib/zlib/inftrees.js",
    "vendor/pako/lib/zlib/messages.js",
    "vendor/pako/lib/zlib/trees.js",
    "vendor/pako/lib/zlib/zstream.js",
);

fn assets() -> impl Iterator<Item = &'static Asset> {
    OWN.iter().chain(ICON).chain(NOVNC)
}

/// The file at `path` under `/live/`.
#[must_use]
pub fn find(path: &str) -> Option<&'static Asset> {
    assets().find(|asset| asset.path == path)
}

/// The file's `ETag`: the first half of its SHA-256 in hex, quoted. Every file's is worked out
/// at the first call (about 0.6 MB to hash).
#[must_use]
pub fn etag(asset: &Asset) -> &'static str {
    static TAGS: LazyLock<Vec<(&'static str, String)>> = LazyLock::new(|| {
        assets()
            .map(|asset| {
                let digest = sha256::hex_digest(asset.bytes);
                (asset.path, format!("\"{}\"", &digest[..32]))
            })
            .collect()
    });
    TAGS.iter()
        .find(|(path, _)| *path == asset.path)
        .map_or("\"\"", |(_, tag)| tag.as_str())
}

/// Scripts, the style, the app icon and the plain text of the licences.
#[must_use]
pub fn content_type(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, extension)| extension) {
        Some("svg") => "image/svg+xml",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        _ => "text/plain; charset=utf-8",
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    /// Every file under `dir`, as paths relative to it.
    fn walk(dir: &Path) -> Vec<String> {
        fn visit(root: &Path, dir: &Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    visit(root, &path, found);
                } else {
                    let relative = path.strip_prefix(root).unwrap();
                    found.push(relative.to_str().unwrap().replace('\\', "/"));
                }
            }
        }
        let mut found = Vec::new();
        visit(dir, dir, &mut found);
        found.sort();
        found
    }

    fn crate_dir(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(name)
    }

    #[test]
    fn the_table_serves_every_vendored_file_and_nothing_else() {
        let mut table: Vec<String> = NOVNC
            .iter()
            .map(|asset| asset.path.strip_prefix("novnc/").unwrap().to_owned())
            .collect();
        table.sort();
        assert_eq!(table, walk(&crate_dir("vendor/novnc")));
        let mut own: Vec<String> = OWN.iter().map(|asset| asset.path.to_owned()).collect();
        own.push("index.html".to_owned());
        own.sort();
        assert_eq!(own, walk(&crate_dir("viewer")));
    }

    /// Every vendored file is the one recorded when noVNC was vendored, and every recorded file
    /// is served.
    #[test]
    fn the_vendored_files_match_their_recorded_hashes() {
        let recorded = include_str!("../vendor/novnc.sha256");
        let mut listed = Vec::new();
        for line in recorded.lines() {
            let (digest, path) = line.split_once("  ").expect("`digest  path`");
            let asset = find(&format!("novnc/{path}"))
                .unwrap_or_else(|| panic!("{path} is recorded but not served"));
            assert_eq!(sha256::hex_digest(asset.bytes), digest, "{path}");
            listed.push(path);
        }
        listed.sort_unstable();
        let mut served: Vec<&str> = NOVNC
            .iter()
            .map(|asset| asset.path.strip_prefix("novnc/").unwrap())
            .collect();
        served.sort_unstable();
        assert_eq!(listed, served);
    }

    #[test]
    fn a_file_s_etag_is_its_content_s() {
        let rfb = find("novnc/core/rfb.js").unwrap();
        let tag = etag(rfb);
        assert_eq!(tag.len(), 34);
        assert_eq!(tag, format!("\"{}\"", &sha256::hex_digest(rfb.bytes)[..32]));
        assert_ne!(tag, etag(find("viewer.js").unwrap()));
    }

    #[test]
    fn files_are_found_by_their_path_under_live_with_their_type() {
        let rfb = find("novnc/core/rfb.js").unwrap();
        assert!(rfb.bytes.starts_with(b"/*\n * noVNC"));
        assert_eq!(content_type(rfb.path), "text/javascript; charset=utf-8");
        assert_eq!(
            content_type(find("viewer.css").unwrap().path),
            "text/css; charset=utf-8"
        );
        let licence = find("novnc/docs/LICENSE.MPL-2.0").unwrap();
        assert_eq!(content_type(licence.path), "text/plain; charset=utf-8");
        for missing in [
            "",
            "rfb.js",
            "novnc/core",
            "novnc/../viewer.js",
            "index.html",
            "/viewer.js",
        ] {
            assert!(find(missing).is_none(), "{missing}");
        }
    }

    /// Every module the page loads is served: the relative imports of the page's script and of
    /// every script it reaches resolve to a file in the table.
    #[test]
    fn every_import_resolves_to_an_embedded_file() {
        let mut stack = vec!["viewer.js".to_owned()];
        let mut seen = Vec::new();
        while let Some(path) = stack.pop() {
            if seen.contains(&path) {
                continue;
            }
            let asset = find(&path).unwrap_or_else(|| panic!("{path} is imported but not served"));
            let text = std::str::from_utf8(asset.bytes).unwrap();
            for line in text.lines().map(str::trim) {
                let Some(rest) = line
                    .split_once(" from ")
                    .map(|(_, rest)| rest)
                    .or_else(|| line.strip_prefix("import "))
                else {
                    continue;
                };
                let quoted = rest.trim_end_matches(';');
                let target = quoted
                    .strip_prefix('\'')
                    .and_then(|q| q.strip_suffix('\''))
                    .or_else(|| quoted.strip_prefix('"').and_then(|q| q.strip_suffix('"')));
                if let Some(target) = target.filter(|t| t.starts_with("./") || t.starts_with("../"))
                {
                    stack.push(resolve(&path, target));
                }
            }
            seen.push(path);
        }
        assert!(seen.len() > 40, "{seen:?}");
    }

    /// `target` imported from the file at `from`, as a path under `/live/`.
    fn resolve(from: &str, target: &str) -> String {
        let mut parts: Vec<&str> = from.split('/').collect();
        parts.pop();
        for part in target.split('/') {
            match part {
                "." => {}
                ".." => {
                    parts.pop().expect("an import above /live/");
                }
                other => parts.push(other),
            }
        }
        parts.join("/")
    }
}
