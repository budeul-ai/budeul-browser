//! What a person typed for a site and nobody else: a name, a password, a code.

use zeroize::Zeroizing;

/// Text that is wiped when it is dropped. It has no `Display`, no `Serialize` and no
/// `Clone`, and its `Debug` says only that it is there, so it cannot end up in a log, a
/// journal or a tool's result by being part of something else.
pub struct Secret(Zeroizing<String>);

impl Secret {
    #[must_use]
    pub fn new(text: String) -> Self {
        Self(Zeroizing::new(text))
    }

    /// The text, for the one place that types it.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

/// For a message that was sealed for the daemon; whoever reads one wipes its bytes.
impl<'de> serde::Deserialize<'de> for Secret {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        String::deserialize(from).map(Self::new)
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(…)")
    }
}

/// What a person gives a site that asks who they are.
#[derive(Debug)]
pub enum Credentials {
    Login { username: Secret, password: Secret },
    Code(Secret),
}

#[cfg(test)]
mod tests {
    use super::Secret;

    #[test]
    fn says_nothing_of_itself() {
        let secret = Secret::new("hunter2".to_owned());
        assert_eq!(format!("{secret:?}"), "Secret(…)");
        assert_eq!(secret.expose(), "hunter2");
    }
}
