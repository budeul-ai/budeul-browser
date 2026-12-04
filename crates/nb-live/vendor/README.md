# Vendored noVNC

`novnc/` holds files of noVNC, the HTML5 VNC client, exactly as its release ships them. The
daemon embeds every file under `novnc/` (`src/viewer.rs`) and serves it unchanged under
`/live/novnc/`, for the built-in viewer page (`../viewer/`). Do not edit anything under `novnc/`:
our own code is in `../viewer/`, and a test keeps the table in `src/viewer.rs` equal to the
files here.

## Source

| | |
|---|---|
| Package | `@novnc/novnc` on the npm registry (the noVNC project's own package) |
| Version | 1.7.0, the `latest` tag, published 2026-04-28 |
| Tarball | `https://registry.npmjs.org/@novnc/novnc/-/novnc-1.7.0.tgz`, 155,185 bytes |
| Integrity (registry `dist.integrity`) | `sha512-ucEJOx4T2avIRCleodk7YobZj5O2Ga2AeLfQ69A/yjG9HHba2+PDgwSkN3FttrmG+70ZGx21sElNFouK13RzyA==` |
| SHA-1 (registry `dist.shasum`) | `7f832cf07c66475a81a25708b8e5299a5c4efec5` |
| SHA-256 of the tarball | `32689f18d6abe96bc6530828a6bd0b9ae33bda07c083a6575ed255b5a8f2e903` |
| Fetched | 2026-12-04, `npm pack --ignore-scripts @novnc/novnc@1.7.0` into an empty directory; the SHA-512 of the file was computed and matched the registry's integrity value before it was unpacked |

`novnc.sha256` lists the SHA-256 of every file here; `shasum -a 256 -c ../novnc.sha256` run in
`novnc/` (or in the unpacked tarball's `package/`) checks that nothing changed.

Copied from the tarball's `package/`: `core/` (all of it), `vendor/pako/lib/` and
`vendor/pako/LICENSE`, `LICENSE.txt`, `AUTHORS`, `docs/LICENSE.*`. Left out: `README.md`,
`package.json`, `docs/API.md`, `docs/LIBRARY.md`, `vendor/pako/README.md`.

## Licences

- noVNC's core (`core/**/*.js`): MPL-2.0, text in `novnc/docs/LICENSE.MPL-2.0`; `LICENSE.txt`
  says which parts carry other licences. `core/base64.js` is MPL-2.0, `core/des.js` carries
  BSD-style licences in its own header.
- pako (`vendor/pako/`): MIT, text in `novnc/vendor/pako/LICENSE`.
- `docs/LICENSE.BSD-2-Clause`, `BSD-3-Clause` and `OFL-1.1` are the texts `LICENSE.txt` refers to
  for noVNC's HTML, CSS and fonts, none of which is used here; they are kept with it.

The files are served in their source form, unmodified, with their licence headers, and the
viewer page links to `novnc/LICENSE.txt`. MPL-2.0 applies file by file: changing a file here
would oblige us to publish the change under MPL-2.0, which is one more reason not to.

## Updating

1. Pick a release: `npm view @novnc/novnc dist-tags time --json`. Prefer `latest`, never a
   `-g<hash>` build or `beta`.
2. In a new, empty directory outside the repository: `npm pack --ignore-scripts
   @novnc/novnc@X.Y.Z`. Compare `echo sha512-$(openssl dgst -sha512 -binary novnc-novnc-X.Y.Z.tgz
   | openssl base64 -A)` with `npm view @novnc/novnc@X.Y.Z dist.integrity`; stop if they differ.
3. Unpack into another new directory and replace `novnc/` with the same set of files as above.
4. Regenerate `novnc.sha256` (in `novnc/`: `find . -type f | sed 's|^\./||' | LC_ALL=C sort |
   xargs shasum -a 256 > ../novnc.sha256`), update the table in `src/viewer.rs` (the test
   `the_table_serves_every_vendored_file_and_nothing_else` names any difference), and this file.
5. Read what changed in `core/rfb.js`'s `_sendEncodings` and in the client messages it can send:
   the relay's filter (`src/filter.rs`) must still pass everything a viewer needs and nothing
   else. Then try the page against a running container (`scripts/run.sh`, then `scripts/live.sh`).
