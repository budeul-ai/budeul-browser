// Packs what was typed into one length per kind and encrypts it for the daemon. The other side
// is src/seal.rs.

import { Aes128Gcm, CipherSuite, DhkemP256HkdfSha256, HkdfSha256 } from "./hpke-core.js";

const utf8 = new TextEncoder();
const INFO = utf8.encode("budeul-secure-input/1");
const LENGTHS = { login: 1024, code: 64 };

/** Each value as two bytes of length and its UTF-8, then zeros. `null` when it does not fit. */
export function pack(kind, values) {
  const plain = new Uint8Array(LENGTHS[kind]);
  let at = 0;
  for (const value of values) {
    const bytes = utf8.encode(value);
    if (at + 2 + bytes.length > plain.length) return null;
    plain[at] = bytes.length >> 8;
    plain[at + 1] = bytes.length & 0xff;
    plain.set(bytes, at + 2);
    bytes.fill(0);
    at += 2 + plain[at] * 256 + plain[at + 1];
  }
  return plain;
}

export function fromBase64(text) {
  const binary = atob(text.replaceAll("-", "+").replaceAll("_", "/"));
  return Uint8Array.from(binary, (char) => char.charCodeAt(0));
}

export function toBase64(buffer) {
  const binary = String.fromCharCode(...new Uint8Array(buffer));
  return btoa(binary).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
}

/** One message for the holder of `publicKey`, which opens only for the screen `seen`. */
export async function seal(publicKey, seen, plain) {
  const suite = new CipherSuite({
    kem: new DhkemP256HkdfSha256(),
    kdf: new HkdfSha256(),
    aead: new Aes128Gcm(),
  });
  const recipientPublicKey = await suite.kem.deserializePublicKey(publicKey);
  const { enc, ct } = await suite.seal({ recipientPublicKey, info: INFO }, plain, seen);
  return { enc: toBase64(enc), ct: toBase64(ct) };
}
