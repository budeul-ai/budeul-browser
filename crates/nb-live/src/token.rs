//! Live tokens (design §6.4): 32 random bytes each, with a role, a person's label and an expiry,
//! kept in this process's memory only.
//!
//! A token opens live connections and takes control only before it expires
//! ([`LiveTokens::check`]). Its connections end when it expires, except one that holds control,
//! which lasts until the browser is handed back (the relay sees to that); until then the token
//! still works for the viewer page's state and for handing back
//! ([`LiveTokens::check_connected`]). [`LiveTokens::revoke`] ends a token at once: it is refused
//! everywhere and its connections close.
//!
//! The secret is compared in constant time against every token held; it is never logged and
//! never leaves this module except in [`LiveSecret`], whose `Debug` hides it.

use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nb_api::control::{LiveRole, LiveTokenId, MAX_LABEL_CHARS};
use subtle::{Choice, ConstantTimeEq};
use tokio::sync::watch;
use tokio::time::Instant;

/// The bytes of randomness in a token.
const SECRET_LEN: usize = 32;
/// How long a token lasts when the caller does not say.
pub const DEFAULT_TTL: Duration = Duration::from_mins(10);
/// The longest a token lasts; a longer request gets this.
pub const MAX_TTL: Duration = Duration::from_hours(1);
/// Tokens held at once. When a new one would pass this, the oldest that no connection uses is
/// forgotten first.
const MAX_TOKENS: usize = 256;

/// What a token stands for. The secret is not part of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenInfo {
    pub id: LiveTokenId,
    pub role: LiveRole,
    pub label: String,
    /// Milliseconds since the Unix epoch.
    pub expires_at_ms: u64,
}

/// The secret of a new token, to hand to the person once. `Debug` does not show it.
pub struct LiveSecret(String);

impl LiveSecret {
    /// The token as it goes into a URL fragment, a query or a bearer header: 64 hex digits.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for LiveSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LiveSecret(..)")
    }
}

/// A token just made.
#[derive(Debug)]
pub struct Issued {
    pub secret: LiveSecret,
    pub info: TokenInfo,
}

#[derive(Debug, thiserror::Error)]
#[error("the system's random source failed: {0}")]
pub struct RandomError(getrandom::Error);

/// The live tokens of one daemon.
#[derive(Default)]
pub struct LiveTokens {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    /// Oldest first.
    tokens: Vec<Entry>,
    last_id: u64,
}

struct Entry {
    secret: [u8; SECRET_LEN],
    info: TokenInfo,
    expires: Instant,
    /// Live connections open with this token.
    connections: usize,
    /// Turns true when the token is revoked; each of its connections watches it.
    revoked: watch::Sender<bool>,
}

impl Entry {
    fn fresh(&self, now: Instant) -> bool {
        now < self.expires && !self.is_revoked()
    }

    fn is_revoked(&self) -> bool {
        *self.revoked.borrow()
    }
}

/// A connection counted for its token.
pub(crate) struct Connected {
    /// Whether it is the token's only open connection.
    pub first: bool,
    /// When the token expires.
    pub expires: Instant,
    /// Turns true when the token is revoked.
    pub revoked: watch::Receiver<bool>,
}

/// Why a connection may not open with a token that checked out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotConnected {
    /// The token expired, was revoked or was forgotten since it was checked.
    Gone,
    /// The token has as many connections open as its role may.
    Full(usize),
}

impl LiveTokens {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Makes a token. `ttl` is cut to [`MAX_TTL`] and has no floor (a test may ask for one
    /// second); the label is cut to [`MAX_LABEL_CHARS`]
    /// characters and control characters in it become spaces. Ids start at 1 and are never
    /// reused while the process runs.
    pub fn issue(&self, role: LiveRole, label: &str, ttl: Duration) -> Result<Issued, RandomError> {
        let mut secret = [0; SECRET_LEN];
        getrandom::fill(&mut secret).map_err(RandomError)?;
        let ttl = ttl.min(MAX_TTL);
        let now = Instant::now();
        let mut inner = self.lock();
        inner.forget_stale(now);
        if inner.tokens.len() >= MAX_TOKENS
            && let Some(unused) = inner.tokens.iter().position(|entry| entry.connections == 0)
        {
            inner.tokens.remove(unused);
        }
        inner.last_id += 1;
        let info = TokenInfo {
            id: LiveTokenId(inner.last_id),
            role,
            label: clean_label(label),
            expires_at_ms: epoch_ms(SystemTime::now() + ttl),
        };
        inner.tokens.push(Entry {
            secret,
            info: info.clone(),
            expires: now + ttl,
            connections: 0,
            revoked: watch::Sender::new(false),
        });
        Ok(Issued {
            secret: LiveSecret(hex(&secret)),
            info,
        })
    }

    /// The token's facts while it opens connections and takes control: before it expires and
    /// unless it was revoked. `None` otherwise, and for an unknown token.
    pub fn check(&self, token: &str) -> Option<TokenInfo> {
        self.find(token, false)
    }

    /// The token's facts for the viewer page's state and for handing back: as [`Self::check`],
    /// and also after it expired while a connection opened with it is still open (one that
    /// holds control; the others close at expiry). Never for a revoked token.
    pub fn check_connected(&self, token: &str) -> Option<TokenInfo> {
        self.find(token, true)
    }

    /// The facts of token `id` while it opens connections and takes control, as
    /// [`Self::check`] by id: `None` for an id never issued, and for a token that expired, was
    /// revoked or was forgotten. For the control scope, which names a token by id.
    #[must_use]
    pub fn info(&self, id: LiveTokenId) -> Option<TokenInfo> {
        let now = Instant::now();
        let mut inner = self.lock();
        inner
            .entry(id)
            .filter(|entry| entry.fresh(now))
            .map(|entry| entry.info.clone())
    }

    /// Forgets token `id` at once: it is refused everywhere from now on, and its open
    /// connections close. Whether such a token was held and not revoked already.
    pub fn revoke(&self, id: LiveTokenId) -> bool {
        let mut inner = self.lock();
        let revoked = inner
            .entry(id)
            .is_some_and(|entry| !entry.revoked.send_replace(true));
        inner.forget_stale(Instant::now());
        revoked
    }

    /// Counts a connection that opens with token `id`, unless the token already has `most`
    /// open or is no longer usable.
    pub(crate) fn connect(&self, id: LiveTokenId, most: usize) -> Result<Connected, NotConnected> {
        let now = Instant::now();
        let mut inner = self.lock();
        let entry = inner
            .entry(id)
            .filter(|entry| entry.fresh(now))
            .ok_or(NotConnected::Gone)?;
        if entry.connections >= most {
            return Err(NotConnected::Full(most));
        }
        entry.connections += 1;
        Ok(Connected {
            first: entry.connections == 1,
            expires: entry.expires,
            revoked: entry.revoked.subscribe(),
        })
    }

    /// Counts a connection that closed. Whether it was the token's last.
    pub(crate) fn disconnected(&self, id: LiveTokenId) -> bool {
        let mut inner = self.lock();
        let last = inner.entry(id).is_some_and(|entry| {
            entry.connections = entry.connections.saturating_sub(1);
            entry.connections == 0
        });
        inner.forget_stale(Instant::now());
        last
    }

    fn find(&self, token: &str, while_connected: bool) -> Option<TokenInfo> {
        let presented = unhex(token)?;
        let now = Instant::now();
        let mut inner = self.lock();
        inner.forget_stale(now);
        // Every held token is compared, whichever matches.
        let mut found = None;
        for entry in &inner.tokens {
            let matches: Choice = entry.secret.ct_eq(&presented);
            if bool::from(matches) {
                found = Some(entry);
            }
        }
        let entry = found?;
        let usable =
            entry.fresh(now) || (while_connected && entry.connections > 0 && !entry.is_revoked());
        usable.then(|| entry.info.clone())
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Inner {
    /// Forgets the tokens that expired or were revoked and that no connection uses.
    fn forget_stale(&mut self, now: Instant) {
        self.tokens
            .retain(|entry| entry.fresh(now) || entry.connections > 0);
    }

    fn entry(&mut self, id: LiveTokenId) -> Option<&mut Entry> {
        self.tokens.iter_mut().find(|entry| entry.info.id == id)
    }
}

/// At most [`MAX_LABEL_CHARS`] characters, none of them a control character.
fn clean_label(label: &str) -> String {
    label
        .trim()
        .chars()
        .take(MAX_LABEL_CHARS)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn hex(bytes: &[u8; SECRET_LEN]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(2 * SECRET_LEN);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 0xf)]));
    }
    text
}

/// The bytes of a presented token; `None` unless it is 64 hex digits.
fn unhex(text: &str) -> Option<[u8; SECRET_LEN]> {
    let digits = text.as_bytes();
    if digits.len() != 2 * SECRET_LEN {
        return None;
    }
    let mut bytes = [0; SECRET_LEN];
    for (byte, &[high, low]) in bytes.iter_mut().zip(digits.as_chunks::<2>().0) {
        *byte = (digit(high)? << 4) | digit(low)?;
    }
    Some(bytes)
}

fn digit(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn epoch_ms(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn a_token_is_64_hex_digits_and_checks_out_with_its_role_and_label() {
        let tokens = LiveTokens::new();
        let viewer = tokens.issue(LiveRole::Viewer, "김철수", MINUTE).unwrap();
        let controller = tokens
            .issue(LiveRole::Controller, "이영희", MINUTE)
            .unwrap();
        let text = viewer.secret.expose();
        assert_eq!(text.len(), 64);
        assert!(
            text.bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_ne!(text, controller.secret.expose());
        assert_eq!(viewer.info.id, LiveTokenId(1));
        assert_eq!(controller.info.id, LiveTokenId(2));
        let checked = tokens.check(text).unwrap();
        assert_eq!(checked, viewer.info);
        assert_eq!(checked.role, LiveRole::Viewer);
        assert_eq!(checked.label, "김철수");
        let checked = tokens.check(controller.secret.expose()).unwrap();
        assert_eq!(checked.role, LiveRole::Controller);
        // Upper case is the same token.
        assert!(tokens.check(&text.to_ascii_uppercase()).is_some());
        assert!(format!("{:?}", viewer.secret).ends_with("(..)"));
        assert!(!format!("{viewer:?}").contains(text));
    }

    #[test]
    fn unknown_and_malformed_tokens_are_refused() {
        let tokens = LiveTokens::new();
        let issued = tokens.issue(LiveRole::Controller, "a", MINUTE).unwrap();
        let text = issued.secret.expose();
        let mut flipped = text.to_owned();
        flipped.replace_range(63.., if text.ends_with('0') { "1" } else { "0" });
        for wrong in [
            flipped.as_str(),
            &text[..63],
            &format!("{text}0"),
            "",
            &"g".repeat(64),
            &format!(" {}", &text[1..]),
            &"0".repeat(64),
        ] {
            assert_eq!(tokens.check(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn connections_are_counted_up_to_the_most_a_token_may_have() {
        let tokens = LiveTokens::new();
        let issued = tokens.issue(LiveRole::Viewer, "a", MINUTE).unwrap();
        let id = issued.info.id;
        let first = tokens.connect(id, 2).unwrap();
        assert!(first.first);
        assert_eq!(first.expires, tokens.lock().tokens[0].expires);
        assert!(!tokens.connect(id, 2).unwrap().first);
        assert_eq!(tokens.connect(id, 2).err(), Some(NotConnected::Full(2)));
        assert!(!tokens.disconnected(id));
        assert!(tokens.connect(id, 2).is_ok(), "a place came free");
        assert_eq!(
            tokens.connect(LiveTokenId(99), 2).err(),
            Some(NotConnected::Gone)
        );
    }

    /// An expired token takes nothing and opens nothing; while a connection of it is still open
    /// (the relay keeps only one that holds control) the page's state and handing back work.
    #[test]
    fn an_expired_token_serves_only_state_and_release_while_connected() {
        let tokens = LiveTokens::new();
        let short = tokens
            .issue(LiveRole::Controller, "a", Duration::from_millis(30))
            .unwrap();
        let unused = tokens
            .issue(LiveRole::Viewer, "b", Duration::from_millis(30))
            .unwrap();
        let id = short.info.id;
        let secret = short.secret.expose();
        assert_eq!(tokens.check(secret).map(|info| info.id), Some(id));
        assert_eq!(tokens.check_connected(secret).map(|info| info.id), Some(id));
        tokens.connect(id, 2).unwrap();
        tokens.connect(id, 2).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(tokens.check(unused.secret.expose()), None);
        assert_eq!(tokens.check_connected(unused.secret.expose()), None);
        assert_eq!(tokens.check(secret), None, "no take with an expired token");
        assert_eq!(tokens.connect(id, 3).err(), Some(NotConnected::Gone));
        assert_eq!(
            tokens.check_connected(secret).map(|info| info.id),
            Some(id),
            "still connected: state and release work"
        );
        assert!(!tokens.disconnected(id));
        assert!(tokens.disconnected(id), "the last connection closed");
        assert_eq!(tokens.check_connected(secret), None);
        assert!(tokens.lock().tokens.is_empty(), "forgotten");
    }

    #[test]
    fn a_token_is_looked_up_by_id_while_it_may_take() {
        let tokens = LiveTokens::new();
        let issued = tokens.issue(LiveRole::Controller, "a", MINUTE).unwrap();
        let short = tokens
            .issue(LiveRole::Viewer, "b", Duration::from_millis(20))
            .unwrap();
        let revoked = tokens.issue(LiveRole::Controller, "c", MINUTE).unwrap();
        assert_eq!(tokens.info(issued.info.id), Some(issued.info.clone()));
        assert_eq!(tokens.info(short.info.id), Some(short.info.clone()));
        assert_eq!(tokens.info(LiveTokenId(99)), None);
        assert_eq!(tokens.info(LiveTokenId(0)), None);
        tokens.revoke(revoked.info.id);
        assert_eq!(tokens.info(revoked.info.id), None);
        tokens.connect(short.info.id, 2).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(
            tokens.info(short.info.id),
            None,
            "expired, though connected"
        );
    }

    #[test]
    fn a_revoked_token_is_refused_everywhere_and_its_connections_are_told() {
        let tokens = LiveTokens::new();
        let issued = tokens.issue(LiveRole::Controller, "a", MINUTE).unwrap();
        let other = tokens.issue(LiveRole::Viewer, "b", MINUTE).unwrap();
        let id = issued.info.id;
        let secret = issued.secret.expose();
        let connected = tokens.connect(id, 1).unwrap();
        assert!(!*connected.revoked.borrow());
        assert!(tokens.revoke(id));
        assert!(*connected.revoked.borrow(), "the connection hears of it");
        assert!(!tokens.revoke(id), "once");
        assert!(!tokens.revoke(LiveTokenId(99)));
        assert_eq!(tokens.check(secret), None);
        assert_eq!(tokens.check_connected(secret), None);
        assert_eq!(tokens.connect(id, 1).err(), Some(NotConnected::Gone));
        assert!(
            tokens.check(other.secret.expose()).is_some(),
            "only that one"
        );
        assert!(tokens.disconnected(id));
        assert_eq!(
            tokens.lock().tokens.len(),
            1,
            "forgotten with its last connection"
        );
        // A token nobody uses goes at once.
        assert!(tokens.revoke(other.info.id));
        assert!(tokens.lock().tokens.is_empty());
    }

    #[test]
    fn ttl_and_label_are_bounded_and_ids_are_not_reused() {
        let tokens = LiveTokens::new();
        let before = epoch_ms(SystemTime::now());
        let long = tokens
            .issue(LiveRole::Viewer, "  x\u{7}y\n", Duration::from_hours(24))
            .unwrap();
        let after = epoch_ms(SystemTime::now());
        let max_ms = u64::try_from(MAX_TTL.as_millis()).unwrap();
        assert!((before + max_ms..=after + max_ms).contains(&long.info.expires_at_ms));
        assert_eq!(long.info.label, "x y");
        // One second is taken as it is, for tests of expiry.
        let before = epoch_ms(SystemTime::now());
        let short = tokens
            .issue(LiveRole::Viewer, "s", Duration::from_secs(1))
            .unwrap();
        let after = epoch_ms(SystemTime::now());
        assert!((before + 1000..=after + 1000).contains(&short.info.expires_at_ms));
        assert!(tokens.check(short.secret.expose()).is_some());
        let label = "가".repeat(MAX_LABEL_CHARS + 5);
        let cut = tokens.issue(LiveRole::Viewer, &label, MINUTE).unwrap();
        assert_eq!(cut.info.label.chars().count(), MAX_LABEL_CHARS);
        // Past the cap the oldest unused token goes; ids keep counting.
        let busy = tokens.issue(LiveRole::Controller, "busy", MINUTE).unwrap();
        tokens.connect(busy.info.id, 1).unwrap();
        let mut last = busy.info.id;
        for _ in 0..MAX_TOKENS {
            last = tokens.issue(LiveRole::Viewer, "n", MINUTE).unwrap().info.id;
        }
        assert_eq!(last, LiveTokenId(4 + u64::try_from(MAX_TOKENS).unwrap()));
        assert_eq!(tokens.lock().tokens.len(), MAX_TOKENS);
        assert_eq!(tokens.check(long.secret.expose()), None, "the oldest went");
        assert!(tokens.check(busy.secret.expose()).is_some(), "in use: kept");
    }
}
