//! Pending approvals and the tokens issued for them, in memory and bounded. Nothing here
//! survives a restart, which is the safe side: an old id or token is unknown afterwards.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use nb_api::control::GuardCategory;
use nb_api::{ApprovalId, CallId};
use subtle::ConstantTimeEq;

use crate::facts::Facts;
use crate::fingerprint::{Bound, Fingerprint, PagePrint};
use crate::guard::TokenRefusal;

/// The most approvals that wait at one time; at the cap the oldest one without a live token
/// goes first.
pub(crate) const PENDING_MAX: usize = 256;
/// The most new approvals asked within [`ASK_WINDOW`]; past that a step still stops, and its
/// approval is not kept (approving it says so).
pub(crate) const ASK_MAX: usize = 16;
pub(crate) const ASK_WINDOW: Duration = Duration::from_secs(60);
/// Ids handed out without being kept, remembered to say so.
const THROTTLED_MAX: usize = 256;
const THROTTLED_KEEP: Duration = Duration::from_hours(1);
/// How long an approval waits for a person.
pub(crate) const PENDING_LIFE: Duration = Duration::from_hours(24);
/// The most tokens that are valid at one time; the oldest is revoked first.
pub(crate) const TOKENS_MAX: usize = 64;
/// Spent tokens remembered to say why one is refused (used, expired, replaced).
const SPENT_MAX: usize = 256;
const SPENT_KEEP: Duration = Duration::from_hours(1);
/// The dialog or confirm button that the same call runs as the very next step after an
/// approved click, on the same page and in the same category, within this time, is covered by
/// the click's approval, once.
pub(crate) const FOLLOW_ON_LIFE: Duration = Duration::from_secs(60);
const FOLLOW_ON_MAX: usize = 16;

pub(crate) const TOKEN_PREFIX: &str = "nbt_";
pub(crate) const SECRET_LEN: usize = 32;
type Secret = [u8; SECRET_LEN];

/// Approval ids have this bit set and 47 random bits below it: 15 digits, and an id from
/// before a restart names nothing after it.
const ID_TOP: u64 = 1 << 47;

struct Pending {
    id: ApprovalId,
    created: Instant,
    print: Fingerprint,
    facts: Facts,
}

struct Live {
    secret: Secret,
    id: ApprovalId,
    print: Fingerprint,
    bind: Option<(CallId, u32)>,
    by: String,
    expires: Instant,
}

struct Spent {
    secret: Secret,
    why: TokenRefusal,
    until: Instant,
}

struct FollowOn {
    call: CallId,
    /// The step of the approved click; the next step may follow on.
    step: u32,
    page: PagePrint,
    category: GuardCategory,
    id: ApprovalId,
    by: String,
    until: Instant,
}

/// A token was accepted.
pub(crate) struct Accepted {
    pub(crate) id: ApprovalId,
    pub(crate) by: String,
}

/// Why an approval could not be given a token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Missing {
    /// Never asked, used, swept or pushed out.
    Unknown,
    /// Asked while too many others were, and not kept.
    Throttled,
}

pub(crate) enum Redeem {
    Accepted(Accepted),
    /// The token is valid for its step, but the page or the target is not the one approved.
    Changed(Vec<Bound>),
    Refused(TokenRefusal),
}

pub(crate) struct Store {
    seed: u64,
    counter: u64,
    pending: VecDeque<Pending>,
    /// When each approval asked within the last [`ASK_WINDOW`] was made.
    asked: VecDeque<Instant>,
    throttled: VecDeque<(ApprovalId, Instant)>,
    tokens: VecDeque<Live>,
    spent: VecDeque<Spent>,
    follow_ons: VecDeque<FollowOn>,
}

impl Store {
    pub(crate) fn new(seed: u64) -> Self {
        Store {
            seed,
            counter: 0,
            pending: VecDeque::new(),
            asked: VecDeque::new(),
            throttled: VecDeque::new(),
            tokens: VecDeque::new(),
            spent: VecDeque::new(),
            follow_ons: VecDeque::new(),
        }
    }

    pub(crate) fn counts(&self) -> (usize, usize) {
        (self.pending.len(), self.tokens.len())
    }

    /// Forgets what is past its time.
    pub(crate) fn sweep(&mut self, now: Instant) {
        self.pending
            .retain(|p| now.saturating_duration_since(p.created) < PENDING_LIFE);
        while let Some(index) = self.tokens.iter().position(|t| now >= t.expires) {
            if let Some(token) = self.tokens.remove(index) {
                self.spend(token.secret, TokenRefusal::Expired, now);
            }
        }
        self.spent.retain(|s| now < s.until);
        self.follow_ons.retain(|f| now < f.until);
        self.asked
            .retain(|at| now.saturating_duration_since(*at) < ASK_WINDOW);
        self.throttled
            .retain(|(_, at)| now.saturating_duration_since(*at) < THROTTLED_KEEP);
    }

    /// The pending approval for this fingerprint and the facts a person is shown for it: the
    /// one already waiting with the facts it was made with, or a new one. Past [`ASK_MAX`] new
    /// ones a minute, the id is not kept. The store is swept first.
    pub(crate) fn ask(
        &mut self,
        print: Fingerprint,
        facts: Facts,
        now: Instant,
    ) -> (ApprovalId, Facts) {
        if let Some(pending) = self.pending.iter().find(|p| p.print == print) {
            return (pending.id, pending.facts.clone());
        }
        let id = self.next_id();
        self.asked
            .retain(|at| now.saturating_duration_since(*at) < ASK_WINDOW);
        if self.asked.len() >= ASK_MAX {
            if self.throttled.len() >= THROTTLED_MAX {
                self.throttled.pop_front();
            }
            self.throttled.push_back((id, now));
            return (id, facts);
        }
        self.asked.push_back(now);
        if self.pending.len() >= PENDING_MAX {
            let tokens = &self.tokens;
            let unused = self
                .pending
                .iter()
                .position(|p| !tokens.iter().any(|t| t.id == p.id));
            self.pending.remove(unused.unwrap_or(0));
        }
        self.pending.push_back(Pending {
            id,
            created: now,
            print,
            facts: facts.clone(),
        });
        (id, facts)
    }

    /// Every approval that waits, oldest first: its id, its facts, when it was made, and
    /// whether a live token was issued for it.
    pub(crate) fn waiting(&self) -> impl Iterator<Item = (ApprovalId, &Facts, Instant, bool)> {
        self.pending.iter().map(|p| {
            let approved = self.tokens.iter().any(|t| t.id == p.id);
            (p.id, &p.facts, p.created, approved)
        })
    }

    pub(crate) fn facts(&self, id: ApprovalId) -> Option<&Facts> {
        self.pending.iter().find(|p| p.id == id).map(|p| &p.facts)
    }

    /// Issues a token for a pending approval, in place of any earlier token for it.
    pub(crate) fn approve(
        &mut self,
        id: ApprovalId,
        by: String,
        bind: Option<(CallId, u32)>,
        expires: Instant,
        secret: Secret,
        now: Instant,
    ) -> Result<String, Missing> {
        let Some(pending) = self.pending.iter().find(|p| p.id == id) else {
            let throttled = self.throttled.iter().any(|(kept, _)| *kept == id);
            return Err(if throttled {
                Missing::Throttled
            } else {
                Missing::Unknown
            });
        };
        let print = pending.print.clone();
        if let Some(index) = self.tokens.iter().position(|t| t.id == id)
            && let Some(old) = self.tokens.remove(index)
        {
            self.spend(old.secret, TokenRefusal::Replaced, now);
        }
        if self.tokens.len() >= TOKENS_MAX
            && let Some(old) = self.tokens.pop_front()
        {
            self.spend(old.secret, TokenRefusal::Replaced, now);
        }
        self.tokens.push_back(Live {
            secret,
            id,
            print,
            bind,
            by,
            expires,
        });
        Ok(encode(&secret))
    }

    /// Uses a token for a step, if it is valid for that step on that page and target.
    pub(crate) fn redeem(
        &mut self,
        token: &str,
        call: &CallId,
        step: u32,
        print: &Fingerprint,
        now: Instant,
    ) -> Redeem {
        let Some(secret) = decode(token) else {
            return Redeem::Refused(TokenRefusal::Malformed);
        };
        let Some(index) = find(self.tokens.iter().map(|t| &t.secret), &secret) else {
            let why = find(self.spent.iter().map(|s| &s.secret), &secret)
                .and_then(|index| self.spent.get(index))
                .map_or(TokenRefusal::Unknown, |s| s.why);
            return Redeem::Refused(why);
        };
        let Some(token) = self.tokens.get(index) else {
            return Redeem::Refused(TokenRefusal::Unknown);
        };
        if now >= token.expires {
            return Redeem::Refused(TokenRefusal::Expired);
        }
        if let Some((bound_call, bound_step)) = &token.bind {
            if bound_call != call {
                return Redeem::Refused(TokenRefusal::OtherCall);
            }
            if *bound_step != step {
                return Redeem::Refused(TokenRefusal::OtherStep);
            }
        }
        let changed = token.print.differences(print);
        if !changed.is_empty() {
            return Redeem::Changed(changed);
        }
        let Some(token) = self.tokens.remove(index) else {
            return Redeem::Refused(TokenRefusal::Unknown);
        };
        self.spend(token.secret, TokenRefusal::Used, now);
        self.pending.retain(|p| p.id != token.id);
        Redeem::Accepted(Accepted {
            id: token.id,
            by: token.by,
        })
    }

    /// Remembers an approved click for the question that the same call may answer next.
    pub(crate) fn follow_on(
        &mut self,
        (call, step): (&CallId, u32),
        page: PagePrint,
        category: GuardCategory,
        accepted: &Accepted,
        now: Instant,
    ) {
        if self.follow_ons.len() >= FOLLOW_ON_MAX {
            self.follow_ons.pop_front();
        }
        self.follow_ons.push_back(FollowOn {
            call: call.clone(),
            step,
            page,
            category,
            id: accepted.id,
            by: accepted.by.clone(),
            until: now.checked_add(FOLLOW_ON_LIFE).unwrap_or(now),
        });
    }

    /// Takes the approved click that covers this dialog or confirm button: the step right
    /// before it in the same call, on this page, in this category.
    pub(crate) fn take_follow_on(
        &mut self,
        (call, step): (&CallId, u32),
        page: &PagePrint,
        category: GuardCategory,
        now: Instant,
    ) -> Option<Accepted> {
        let index = self.follow_ons.iter().position(|f| {
            now < f.until
                && f.category == category
                && &f.call == call
                && f.step.checked_add(1) == Some(step)
                && f.page.same(page)
        })?;
        let follow_on = self.follow_ons.remove(index)?;
        Some(Accepted {
            id: follow_on.id,
            by: follow_on.by,
        })
    }

    fn spend(&mut self, secret: Secret, why: TokenRefusal, now: Instant) {
        if self.spent.len() >= SPENT_MAX {
            self.spent.pop_front();
        }
        self.spent.push_back(Spent {
            secret,
            why,
            until: now.checked_add(SPENT_KEEP).unwrap_or(now),
        });
    }

    fn next_id(&mut self) -> ApprovalId {
        loop {
            self.counter = self.counter.wrapping_add(1);
            let id = ApprovalId(ID_TOP | (mix(mix(self.counter) ^ self.seed) & (ID_TOP - 1)));
            let taken = self.pending.iter().any(|p| p.id == id)
                || self.tokens.iter().any(|t| t.id == id)
                || self.follow_ons.iter().any(|f| f.id == id);
            if !taken {
                return id;
            }
        }
    }
}

/// The index of the secret that equals `wanted`. Every secret is compared in constant time
/// and all of them are compared, so the time says nothing about how much of a guess was right.
fn find<'a>(secrets: impl Iterator<Item = &'a Secret>, wanted: &Secret) -> Option<usize> {
    let mut found = None;
    for (index, secret) in secrets.enumerate() {
        let equal: bool = secret.ct_eq(wanted).into();
        if equal && found.is_none() {
            found = Some(index);
        }
    }
    found
}

/// `SplitMix64`: a bijection that spreads a counter over all bits.
fn mix(value: u64) -> u64 {
    let mut z = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn encode(secret: &Secret) -> String {
    let mut text = String::with_capacity(TOKEN_PREFIX.len() + SECRET_LEN * 2);
    text.push_str(TOKEN_PREFIX);
    for byte in secret {
        // Writing to a String cannot fail.
        let _ = write!(text, "{byte:02x}");
    }
    text
}

fn decode(token: &str) -> Option<Secret> {
    let hex = token.strip_prefix(TOKEN_PREFIX)?.as_bytes();
    if hex.len() != SECRET_LEN * 2 {
        return None;
    }
    let nibble = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let mut secret = [0; SECRET_LEN];
    let (pairs, _) = hex.as_chunks::<2>();
    for (byte, [high, low]) in secret.iter_mut().zip(pairs) {
        *byte = (nibble(*high)? << 4) | nibble(*low)?;
    }
    Some(secret)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_written_and_read_back_exactly() {
        let secret: Secret = core::array::from_fn(|i| u8::try_from(i * 7 % 256).unwrap_or(0));
        let text = encode(&secret);
        assert_eq!(text.len(), 4 + 64);
        assert_eq!(decode(&text), Some(secret));
        assert_eq!(decode(&text.to_uppercase()), None);
        assert_eq!(decode(&text[..text.len() - 1]), None);
        assert_eq!(decode(&format!("{text}0")), None);
        assert_eq!(decode(&text.replacen("nbt_", "xyz_", 1)), None);
        assert_eq!(decode("nbt_"), None);
    }

    #[test]
    fn ids_carry_47_random_bits_and_differ_between_seeds() {
        let mut first = Store::new(1);
        let mut second = Store::new(2);
        let a: Vec<u64> = (0..100).map(|_| first.next_id().0).collect();
        let b: Vec<u64> = (0..100).map(|_| second.next_id().0).collect();
        assert!(
            a.iter()
                .chain(&b)
                .all(|id| (ID_TOP..ID_TOP << 1).contains(id))
        );
        assert!(a.iter().all(|id| !b.contains(id)));
        let unique: std::collections::HashSet<_> = a.iter().collect();
        assert_eq!(unique.len(), a.len());
        assert_eq!(ApprovalId(a[0]).to_string().len(), 16);
    }

    #[test]
    fn finding_a_secret_compares_them_all() {
        let secrets = [[1; SECRET_LEN], [2; SECRET_LEN], [2; SECRET_LEN]];
        assert_eq!(find(secrets.iter(), &[2; SECRET_LEN]), Some(1));
        assert_eq!(find(secrets.iter(), &[3; SECRET_LEN]), None);
    }
}
