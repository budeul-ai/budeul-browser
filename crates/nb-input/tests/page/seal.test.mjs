// The page's own packing and encryption, against RFC 9180 and against what the daemon reads.
// `crates/nb-input/src/seal.rs` opens a message this code made.

import assert from "node:assert/strict";
import { test } from "node:test";
import { Aes128Gcm, CipherSuite, DhkemP256HkdfSha256, HkdfSha256 } from "../../vendor/hpke-core.js";

// The page imports the library beside it, where the daemon serves it.
import { register } from "node:module";
register(
  `data:text/javascript,${encodeURIComponent(`
    export const resolve = (name, context, next) =>
      next(name === "./hpke-core.js" ? "../vendor/hpke-core.js" : name, context);`)}`,
  import.meta.url,
);
const { fromBase64, pack, seal, toBase64 } = await import("../../page/seal.js");

const hex = (text) => Uint8Array.from(text.match(/../g), (byte) => parseInt(byte, 16));
const suite = () =>
  new CipherSuite({ kem: new DhkemP256HkdfSha256(), kdf: new HkdfSha256(), aead: new Aes128Gcm() });

test("opens the first message of RFC 9180 A.3.1", async () => {
  const recipientKey = await suite().kem.deriveKeyPair(
    hex("668b37171f1072f3cf12ea8a236a45df23fc13b82af3609ad1e354f6ef817550"),
  );
  const plain = await suite().open(
    {
      recipientKey,
      info: hex("4f6465206f6e2061204772656369616e2055726e"),
      enc: hex("04a92719c6195d5085104f469a8b9814d5838ff72b60501e2c4466e5e67b325ac98536d7b61a1af4b78e5b7f951c0900be863c403ce65c9bfcb9382657222d18c4"),
    },
    hex("5ad590bb8baa577f8619db35a36311226a896e7342a6d836d8b7bcd2f20b6c7f9076ac232e3ab2523f39513434"),
    hex("436f756e742d30"),
  );
  assert.equal(new TextDecoder().decode(plain), "Beauty is truth, truth beauty");
});

test("packs every login into the same length", () => {
  const short = pack("login", ["a", "b"]);
  const long = pack("login", ["달토끼@example.com", "나무".repeat(100)]);
  assert.deepEqual([short.length, long.length], [1024, 1024]);
  assert.deepEqual([...short.slice(0, 7)], [0, 1, 97, 0, 1, 98, 0]);
  assert.equal(long[0] * 256 + long[1], 21);
  assert.equal(pack("login", ["a", "나".repeat(400)]), null);
  assert.equal(pack("code", ["482913"]).length, 64);
});

test("seals for one screen only", async () => {
  const recipientKey = await suite().kem.generateKeyPair();
  const publicKey = new Uint8Array(await suite().kem.serializePublicKey(recipientKey.publicKey));
  const seen = new TextEncoder().encode('{"version":1}');
  const { enc, ct } = await seal(publicKey, seen, pack("code", ["482913"]));
  assert.equal(toBase64(fromBase64(ct)), ct);
  const params = {
    recipientKey,
    info: new TextEncoder().encode("budeul-secure-input/1"),
    enc: fromBase64(enc),
  };
  const plain = new Uint8Array(await suite().open(params, fromBase64(ct), seen));
  assert.deepEqual([...plain.slice(0, 8)], [0, 6, ...new TextEncoder().encode("482913")]);
  await assert.rejects(suite().open(params, fromBase64(ct), new TextEncoder().encode('{"version":2}')));
});
