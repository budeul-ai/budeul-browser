//! What a person sends, encrypted in their browser and opened here (design §8.9).
//!
//! One HPKE message (RFC 9180, base mode) per submission, to a key made for the session. The
//! suite is fixed: DHKEM(P-256, HKDF-SHA256), HKDF-SHA256, AES-128-GCM. The associated data is
//! the description of the screen the person saw, byte for byte, so a message opens only for the
//! request, the session, the site and the version it was typed for.
//!
//! The plaintext has one length per kind, so that its length says nothing: each value as two
//! bytes of length and its UTF-8, then zeros.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hpke::aead::AesGcm128;
use hpke::kdf::HkdfSha256;
use hpke::kem::DhP256HkdfSha256;
use hpke::{Deserializable, Kem, OpModeR, Serializable};
use nb_api::view::Act;
use nb_api::{Credentials, Secret};
use serde::Deserialize;
use zeroize::Zeroizing;

const INFO: &[u8] = b"budeul-secure-input/1";
/// The length of a login's plaintext.
pub const LOGIN_LEN: usize = 1024;
/// The length of a code's plaintext.
pub const CODE_LEN: usize = 64;
/// What a person does in the tab is padded to a multiple of this.
pub const ACTS_BLOCK: usize = 256;
/// The most things in one message.
const MAX_ACTS: usize = 64;

type Private = <DhP256HkdfSha256 as Kem>::PrivateKey;

/// One message as the page sends it: for which version of the screen, the sender's key and the
/// ciphertext, both in base64.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sealed {
    pub version: u32,
    #[serde(deserialize_with = "base64")]
    pub enc: Vec<u8>,
    #[serde(deserialize_with = "base64")]
    pub ct: Vec<u8>,
}

fn base64<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Vec<u8>, D::Error> {
    let text = String::deserialize(from)?;
    URL_SAFE_NO_PAD
        .decode(text)
        .map_err(serde::de::Error::custom)
}

/// The key of one session.
pub struct Key {
    private: Private,
    public: Vec<u8>,
}

impl Key {
    /// A key from the kernel's randomness, by RFC 9180's own derivation.
    pub fn new() -> Result<Self, getrandom::Error> {
        let mut seed = Zeroizing::new([0_u8; 32]);
        getrandom::fill(seed.as_mut_slice())?;
        Ok(Self::derived(seed.as_slice()))
    }

    fn derived(seed: &[u8]) -> Self {
        let (private, public) = DhP256HkdfSha256::derive_keypair(seed);
        Self {
            private,
            public: public.to_bytes().to_vec(),
        }
    }

    /// The public half, as an uncompressed point.
    pub fn public(&self) -> &[u8] {
        &self.public
    }

    /// Opens one message. `None` says only that it is not one for this key and `seen`.
    pub fn open(&self, message: &Sealed, seen: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        self.open_for(INFO, &message.enc, &message.ct, seen)
    }

    fn open_for(
        &self,
        info: &[u8],
        sender: &[u8],
        sealed: &[u8],
        seen: &[u8],
    ) -> Option<Zeroizing<Vec<u8>>> {
        let sender = <DhP256HkdfSha256 as Kem>::EncappedKey::from_bytes(sender).ok()?;
        hpke::single_shot_open::<AesGcm128, HkdfSha256, DhP256HkdfSha256>(
            &OpModeR::Base,
            &self.private,
            &sender,
            info,
            sealed,
            seen,
        )
        .ok()
        .map(Zeroizing::new)
    }
}

/// What a person did in the tab, as the page sends it: JSON, then zeros up to a multiple of
/// [`ACTS_BLOCK`]. `seq` is higher in every message of a session.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Acts {
    pub seq: u64,
    pub acts: Vec<Act>,
}

pub fn unpack_acts(plain: &[u8]) -> Option<Acts> {
    if plain.is_empty() || !plain.len().is_multiple_of(ACTS_BLOCK) {
        return None;
    }
    let end = plain.iter().rposition(|byte| *byte != 0)? + 1;
    let acts: Acts = serde_json::from_slice(&plain[..end]).ok()?;
    (acts.acts.len() <= MAX_ACTS).then_some(acts)
}

pub fn unpack_login(plain: &[u8]) -> Option<Credentials> {
    let mut rest = (plain.len() == LOGIN_LEN).then_some(plain)?;
    let (username, password) = (value(&mut rest)?, value(&mut rest)?);
    padded(rest).then(|| Credentials::Login { username, password })
}

/// A code of `least` to `most` digits.
pub fn unpack_code(plain: &[u8], least: u8, most: u8) -> Option<Credentials> {
    let mut rest = (plain.len() == CODE_LEN).then_some(plain)?;
    let code = value(&mut rest)?;
    let digits = code.expose();
    let fits = (usize::from(least)..=usize::from(most)).contains(&digits.len())
        && digits.bytes().all(|b| b.is_ascii_digit());
    (fits && padded(rest)).then_some(Credentials::Code(code))
}

/// The next value: not empty, and nothing a key press would do something else for.
fn value(rest: &mut &[u8]) -> Option<Secret> {
    let (head, tail) = rest.split_first_chunk::<2>()?;
    let (text, tail) = tail.split_at_checked(usize::from(u16::from_be_bytes(*head)))?;
    let text = std::str::from_utf8(text).ok()?;
    let fits = !text.is_empty() && !text.chars().any(char::is_control);
    *rest = tail;
    fits.then(|| Secret::new(text.to_owned()))
}

fn padded(rest: &[u8]) -> bool {
    rest.iter().all(|byte| *byte == 0)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
            .collect()
    }

    /// RFC 9180, A.3.1: the first message of DHKEM(P-256, HKDF-SHA256), HKDF-SHA256,
    /// AES-128-GCM in base mode.
    #[test]
    fn opens_the_message_of_the_rfc() {
        let key = Key::derived(&hex(
            "668b37171f1072f3cf12ea8a236a45df23fc13b82af3609ad1e354f6ef817550",
        ));
        let sender = "04a92719c6195d5085104f469a8b9814d5838ff72b60501e2c4466e5e67b325ac98536d7b61a1af4b78e5b7f951c0900be863c403ce65c9bfcb9382657222d18c4";
        assert_eq!(
            key.public(),
            hex(
                "04fe8c19ce0905191ebc298a9245792531f26f0cece2460639e8bc39cb7f706a826a779b4cf969b8a0e539c7f62fb3d30ad6aa8f80e30f1d128aafd68a2ce72ea0"
            )
        );
        let sealed = hex(
            "5ad590bb8baa577f8619db35a36311226a896e7342a6d836d8b7bcd2f20b6c7f9076ac232e3ab2523f39513434",
        );
        let info = hex("4f6465206f6e2061204772656369616e2055726e");
        let seen = hex("436f756e742d30");
        let plain = key.open_for(&info, &hex(sender), &sealed, &seen).unwrap();
        assert_eq!(plain.as_slice(), b"Beauty is truth, truth beauty");
        // Under this protocol's own name it is not a message.
        assert!(key.open_for(INFO, &hex(sender), &sealed, &seen).is_none());
    }

    /// Made by `page/seal.js` with the vendored library, for the key of 32 bytes of 7.
    #[test]
    fn opens_what_the_page_sealed() {
        let message = r#"{"version":4,
            "enc":"BI3BDPc2d3TgP2JVKo4m_9Wyuv-FMSE2vuOnraOvs7Qd6CG6BSgvK7yE68ULR7ivdExNLtOkrJaJqpJHNQFUPT0",
            "ct":"JifRz5bDhVR_j6zps5v9lx-rRJrqR9s0iVYJA36ltFWUuwSsqBbv95NSnYSo2CxqKjEeMi7IZ5yW09zBbXpVSB7qtR38c2n_m54QadFQOFU"}"#;
        let message: Sealed = serde_json::from_str(message).unwrap();
        let key = Key::derived(&[7; 32]);
        let seen = r#"{"version":4,"name":"시험"}"#.as_bytes();
        let plain = key.open(&message, seen).unwrap();
        let Some(Credentials::Code(code)) = unpack_code(&plain, 6, 6) else {
            panic!("a code");
        };
        assert_eq!(code.expose(), "482913");
        assert!(key.open(&message, b"{}").is_none(), "another screen");
        let other = Key::derived(&[8; 32]);
        assert!(other.open(&message, seen).is_none(), "another key");
    }

    /// The plaintext of a submission, as `page/seal.js` packs it.
    pub fn packed(len: usize, values: &[&str]) -> Vec<u8> {
        let mut plain = Vec::new();
        for value in values {
            plain.extend(u16::try_from(value.len()).unwrap().to_be_bytes());
            plain.extend(value.as_bytes());
        }
        assert!(plain.len() <= len);
        plain.resize(len, 0);
        plain
    }

    #[test]
    fn acts_are_json_and_zeros() {
        let padded = |text: &str, len: usize| {
            let mut plain = text.as_bytes().to_vec();
            plain.resize(len, 0);
            plain
        };
        let one = r#"{"seq":7,"acts":[{"do":"text","text":"삼천이백"}]}"#;
        let acts = unpack_acts(&padded(one, ACTS_BLOCK)).unwrap();
        assert!(acts.seq == 7 && acts.acts.len() == 1 && !format!("{acts:?}").contains("삼천"));
        assert!(
            unpack_acts(&padded(one, ACTS_BLOCK + 1)).is_none(),
            "its length is told"
        );
        assert!(unpack_acts(&padded("", ACTS_BLOCK)).is_none());
        let many = format!(
            r#"{{"seq":1,"acts":[{}]}}"#,
            vec![r#"{"do":"move","x":1,"y":1}"#; MAX_ACTS + 1].join(",")
        );
        assert!(unpack_acts(&padded(&many, 8 * ACTS_BLOCK)).is_none());
    }

    #[test]
    fn a_login_is_two_values_and_zeros() {
        let plain = packed(LOGIN_LEN, &["달토끼@example.com", "나무아래 7!"]);
        let Some(Credentials::Login { username, password }) = unpack_login(&plain) else {
            panic!("a login");
        };
        assert_eq!(
            (username.expose(), password.expose()),
            ("달토끼@example.com", "나무아래 7!")
        );
        assert!(unpack_login(&plain[1..]).is_none(), "another length");
        for bad in [
            vec!["a", ""],
            vec!["", "b"],
            vec!["a", "b\n"],
            vec!["a\t", "b"],
            vec!["a"],
            vec!["a", "b", "c"],
        ] {
            assert!(unpack_login(&packed(LOGIN_LEN, &bad)).is_none(), "{bad:?}");
        }
        let mut long = packed(LOGIN_LEN, &["a", "b"]);
        long[3] = 0xff;
        assert!(unpack_login(&long).is_none(), "a length past the end");
        let mut broken = packed(LOGIN_LEN, &["가", "b"]);
        broken[2] = 0xff;
        assert!(unpack_login(&broken).is_none(), "not UTF-8");
    }

    #[test]
    fn a_code_is_as_many_digits_as_the_site_asks_for() {
        let code = |text: &str| unpack_code(&packed(CODE_LEN, &[text]), 6, 8);
        assert!(
            matches!(code("482913"), Some(Credentials::Code(code)) if code.expose() == "482913")
        );
        assert!(code("48291377").is_some());
        for bad in ["48291", "482913777", "48291a", "４８２９１３", "48 913"] {
            assert!(code(bad).is_none(), "{bad}");
        }
    }
}
