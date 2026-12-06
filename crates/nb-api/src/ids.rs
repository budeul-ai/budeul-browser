//! Identifiers that appear in arguments and results.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A number written with a one-letter prefix, such as `e12`. Numbers only grow within a browser
/// session and are never reused.
macro_rules! prefixed_id {
    ($(#[$doc:meta])* $name:ident, $prefix:literal, $what:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub u64);

        impl $name {
            pub const PREFIX: char = $prefix;
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}{}", $prefix, self.0)
            }
        }

        impl FromStr for $name {
            type Err = String;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                text.strip_prefix($prefix)
                    .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
                    .and_then(|digits| digits.parse().ok())
                    .map(Self)
                    .ok_or_else(|| format!("`{text}` is not {}", $what))
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
                text.parse().map_err(serde::de::Error::custom)
            }
        }
    };
}

prefixed_id!(
    /// An element the model can act on or scope to, as issued by a snapshot: `e12`.
    Ref,
    'e',
    "a ref such as e12"
);
prefixed_id!(
    /// A tab: `t2`.
    TabId,
    't',
    "a tab id such as t2"
);
prefixed_id!(
    /// One captured snapshot, kept for a while so a cut result can be continued: `s41`.
    SnapshotId,
    's',
    "a snapshot id such as s41"
);
prefixed_id!(
    /// A guarded step waiting for a person's approval: `a3`.
    ApprovalId,
    'a',
    "an approval id such as a3"
);

/// The caller's id for one tool call. A repeated id gets the journaled result of the first
/// call instead of acting again.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct CallId(String);

impl CallId {
    pub const MAX_LEN: usize = 128;

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for CallId {
    type Error = String;

    fn try_from(id: String) -> Result<Self, Self::Error> {
        let fits = (1..=Self::MAX_LEN).contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'));
        if fits {
            Ok(Self(id))
        } else {
            Err(format!(
                "a call_id is 1 to {} characters of A-Z, a-z, 0-9, `-`, `_`, `.` and `:`",
                Self::MAX_LEN
            ))
        }
    }
}

impl fmt::Display for CallId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A new call id such as `cli-1764781234567-4242-1`: the prefix, the time in milliseconds, the
/// process id and a counter, so ids do not repeat across processes. Fails only for a prefix that
/// is not valid in a call id.
pub fn new_call_id(prefix: &str) -> Result<CallId, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    let count = COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
    CallId::try_from(format!("{prefix}-{millis}-{}-{count}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixed_ids_read_and_write_their_text_form() {
        assert_eq!("e12".parse::<Ref>(), Ok(Ref(12)));
        assert_eq!(Ref(12).to_string(), "e12");
        assert_eq!(serde_json::to_string(&TabId(3)).unwrap(), "\"t3\"");
        assert_eq!(
            serde_json::from_str::<SnapshotId>("\"s41\"").unwrap(),
            SnapshotId(41)
        );
        for bad in [
            "",
            "e",
            "12",
            "t12",
            "e-1",
            "e1x",
            "e 1",
            "[ref=e12]",
            "e99999999999999999999",
        ] {
            assert!(bad.parse::<Ref>().is_err(), "{bad}");
        }
        let error = serde_json::from_str::<Ref>("\"button\"")
            .unwrap_err()
            .to_string();
        assert!(error.contains("is not a ref such as e12"), "{error}");
    }

    #[test]
    fn call_ids_are_short_plain_text() {
        assert!(serde_json::from_str::<CallId>("\"toolu_01A:b.c-d\"").is_ok());
        assert!(serde_json::from_str::<CallId>("\"\"").is_err());
        assert!(serde_json::from_str::<CallId>("\"has space\"").is_err());
        let long = format!("\"{}\"", "x".repeat(CallId::MAX_LEN + 1));
        assert!(serde_json::from_str::<CallId>(&long).is_err());
    }
}
