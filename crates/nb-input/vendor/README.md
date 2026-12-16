# Vendored HPKE

`hpke-core.js` is the part of `@hpke/core` that the input page needs to encrypt: one ES module,
not minified, bundled from the two packages below. The daemon embeds it and serves it unchanged.
Do not edit it: a test (`src/http.rs`) checks its hash.

| | |
|---|---|
| Packages | `@hpke/core` 1.10.1 and its one dependency `@hpke/common` 1.13.0, from the npm registry |
| Integrity of `@hpke/core` | `sha512-VZOk0rHC4vPsbW/fIRz7Q2IviSl0+9dRhP9yi/PmkKVKjj4vZDs1ufkN47twBFLZmiw37YFtTqBrxKAI7dlOrg==` |
| Integrity of `@hpke/common` | `sha512-PqaJR89RWJQmt/WOGuBLrcrtXtEMbWu91XIbxDjKDTDgKvqvhlxOzQ9BAf9a0Q+yqqbTtQ0pK6KUyVi2WMehbA==` |
| Bundler | esbuild 0.28.0 |
| SHA-256 of `hpke-core.js` | `ae803ed9c2bb710b7dda77b5278c129f0dcd2b0e05a0d99318b5070ebc07d63b` |
| Made | 2026-12-16 |
| Licence | MIT, `LICENSE.txt` |

## Making it again

In a new, empty directory outside the repository, with `entry.js` holding

```js
export { Aes128Gcm, CipherSuite, DhkemP256HkdfSha256, HkdfSha256 } from "@hpke/core";
```

run `npm install --ignore-scripts @hpke/core@1.10.1 esbuild@0.28.0`, compare the integrity values in
`package-lock.json` with the table, and then

```sh
npx esbuild entry.js --bundle --format=esm --target=es2022 --legal-comments=inline --charset=utf8 --outfile=hpke-core.js
```

Run `cargo test -p nb-input` and `node --test crates/nb-input/tests/page/*.test.mjs` after a change:
they open messages of RFC 9180 and of the page itself.
