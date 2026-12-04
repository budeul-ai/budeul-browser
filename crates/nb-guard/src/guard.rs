//! The guard: the policy applied to a classified step, pending approvals, and tokens checked
//! at the moment of acting.

use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use nb_api::control::GuardCategory;
use nb_api::{ApprovalId, CallId};

use crate::approvals::{ASK_MAX, Accepted, Missing, PENDING_LIFE, Redeem, SECRET_LEN, Store};
use crate::classify::{Reason, classify, confirm_in_context};
use crate::config::{GuardConfig, Policy};
use crate::facts::{Facts, shown};
use crate::fingerprint::{Bound, Fingerprint, Keys};
use crate::site::{Action, Site};

/// The most characters kept of the name of who approved.
const APPROVER_CHARS: usize = 100;

/// What the guard says about a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// No category: the step goes ahead. A token the call brought is left alone.
    Free,
    /// The category's policy is `allow`: the step goes ahead without asking.
    Allowed { reason: Reason },
    /// A person approved this step: the token is used up. `follow_on` when the approval of the
    /// click just before covers this dialog or confirm button (the previous step of the same
    /// call, same page and category, within a minute, once).
    Approved {
        reason: Reason,
        approval_id: ApprovalId,
        approved_by: String,
        follow_on: bool,
    },
    /// The category's policy is `deny` (`denied_by_policy`).
    Denied { reason: Reason },
    /// The step waits for a person (`approval_required`). `token` says why a token the call
    /// brought did not open it.
    ApprovalRequired {
        reason: Reason,
        approval_id: ApprovalId,
        token: Option<TokenRefusal>,
        facts: Box<Facts>,
    },
    /// The call brought a token for this step, but the page or the target is not the one that
    /// was approved (`page_changed`); the token is not used up. `approval_id` is a new pending
    /// approval for the step as the page is now.
    PageChanged {
        reason: Reason,
        approval_id: ApprovalId,
        changed: Vec<Bound>,
        facts: Box<Facts>,
    },
}

impl Verdict {
    /// The step may act.
    #[must_use]
    pub fn proceeds(&self) -> bool {
        matches!(
            self,
            Verdict::Free | Verdict::Allowed { .. } | Verdict::Approved { .. }
        )
    }

    #[must_use]
    pub fn reason(&self) -> Option<&Reason> {
        match self {
            Verdict::Free => None,
            Verdict::Allowed { reason }
            | Verdict::Approved { reason, .. }
            | Verdict::Denied { reason }
            | Verdict::ApprovalRequired { reason, .. }
            | Verdict::PageChanged { reason, .. } => Some(reason),
        }
    }

    #[must_use]
    pub fn category(&self) -> Option<GuardCategory> {
        self.reason().map(|reason| reason.category)
    }

    /// The approval a person is asked for, or the one that opened the step.
    #[must_use]
    pub fn approval_id(&self) -> Option<ApprovalId> {
        match self {
            Verdict::Approved { approval_id, .. }
            | Verdict::ApprovalRequired { approval_id, .. }
            | Verdict::PageChanged { approval_id, .. } => Some(*approval_id),
            _ => None,
        }
    }

    /// What a person is shown, for `approval_required` and `page_changed`.
    #[must_use]
    pub fn facts(&self) -> Option<&Facts> {
        match self {
            Verdict::ApprovalRequired { facts, .. } | Verdict::PageChanged { facts, .. } => {
                Some(facts)
            }
            _ => None,
        }
    }
}

/// Why a token the call brought did not open its step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenRefusal {
    /// Not the form of an approval token.
    Malformed,
    /// Never issued here, or forgotten (a restart forgets every token).
    Unknown,
    Expired,
    /// It already opened a step.
    Used,
    /// A newer approval of the same step, or too many tokens at once, revoked it.
    Replaced,
    /// It was approved for another call.
    OtherCall,
    /// It was approved for another step of this call.
    OtherStep,
}

impl TokenRefusal {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            TokenRefusal::Malformed => "the approval is not a token this browser issued",
            TokenRefusal::Unknown => {
                "the approval token is not known here (tokens are forgotten when the browser restarts)"
            }
            TokenRefusal::Expired => "the approval token expired",
            TokenRefusal::Used => "the approval token was already used for a step",
            TokenRefusal::Replaced => "the approval token was replaced by a newer approval",
            TokenRefusal::OtherCall => "the approval token was given for another call",
            TokenRefusal::OtherStep => "the approval token was given for another step of this call",
        }
    }
}

impl fmt::Display for TokenRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A token for one approved step.
#[derive(Clone, PartialEq, Eq)]
pub struct Issued {
    /// `nbt_` and 64 hex digits; it goes into the `approval` of the `act` that runs the step.
    pub token: String,
    pub approval_id: ApprovalId,
    pub expires_at: Instant,
    /// How long it lives from now; `expires_at_ms` of the answer is now plus this.
    pub ttl: Duration,
}

/// Written without the token, which must never reach a log.
impl fmt::Debug for Issued {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Issued")
            .field("token", &"<hidden>")
            .field("approval_id", &self.approval_id)
            .field("expires_at", &self.expires_at)
            .field("ttl", &self.ttl)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApproveError {
    /// No step waits for this approval: never asked, already used, older than a day, pushed out
    /// by newer ones, or asked before the daemon restarted.
    Unknown(ApprovalId),
    /// The approval names nobody.
    NoApprover,
    /// Steps are numbered from 1.
    BadStep,
    /// The system gave no random bytes for the token.
    Randomness(String),
    /// The approval was asked while too many others were, and was not kept.
    Throttled(ApprovalId),
}

impl fmt::Display for ApproveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApproveError::Unknown(id) => write!(
                f,
                "no step waits for approval {id}: it was used, is older than a day, or was asked \
                 before the browser restarted"
            ),
            ApproveError::NoApprover => f.write_str("say who approved"),
            ApproveError::BadStep => f.write_str("steps are numbered from 1"),
            ApproveError::Randomness(error) => {
                write!(f, "no random bytes for the token: {error}")
            }
            ApproveError::Throttled(id) => write!(
                f,
                "approval {id} was not kept: more than {ASK_MAX} approvals were asked within a \
                 minute; run the step again to ask for it anew"
            ),
        }
    }
}

impl std::error::Error for ApproveError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardError {
    Randomness(String),
}

impl fmt::Display for GuardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GuardError::Randomness(error) => write!(f, "no random bytes for the guard: {error}"),
        }
    }
}

impl std::error::Error for GuardError {}

/// An approval that waits for a person, as a view that opens late lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub approval_id: ApprovalId,
    /// The facts as they were when the approval was first asked; they do not change while it
    /// waits.
    pub facts: Facts,
    pub made_at: Instant,
    /// When it is forgotten if nobody uses it.
    pub expires_at: Instant,
    /// A person approved it and its token is not used yet; approving it again replaces that
    /// token.
    pub approved: bool,
}

/// How much the guard holds, for `/v1/info` and tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub pending: usize,
    pub live_tokens: usize,
}

/// The guard: settings, pending approvals and live tokens. All in memory.
pub struct Guard {
    config: GuardConfig,
    keys: Keys,
    store: Mutex<Store>,
}

impl fmt::Debug for Guard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Guard")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

enum Need {
    Free,
    Allow(Reason),
    Deny(Reason),
    Ask(Reason),
}

impl Guard {
    pub fn new(config: GuardConfig) -> Result<Self, GuardError> {
        let mut seed = [0; 8];
        getrandom::fill(&mut seed).map_err(|error| GuardError::Randomness(error.to_string()))?;
        Ok(Guard {
            config,
            keys: Keys::new(),
            store: Mutex::new(Store::new(u64::from_le_bytes(seed))),
        })
    }

    #[must_use]
    pub fn config(&self) -> &GuardConfig {
        &self.config
    }

    /// At the moment of acting: may this step act? A valid token for exactly this step is used
    /// up here; a token shown on a step that needs no approval is left alone.
    pub fn check(&self, site: &Site<'_>, now: Instant) -> Verdict {
        let reason = match self.need(site) {
            Need::Free => return Verdict::Free,
            Need::Allow(reason) => return Verdict::Allowed { reason },
            Need::Deny(reason) => return Verdict::Denied { reason },
            Need::Ask(reason) => reason,
        };
        let print = Fingerprint::of(site, reason.category, &self.keys);
        let mut store = self.store();
        store.sweep(now);
        if follows_a_click(site, &reason)
            && let Some(accepted) =
                store.take_follow_on((site.call_id, site.step), &print.page, reason.category, now)
        {
            return Verdict::Approved {
                reason,
                approval_id: accepted.id,
                approved_by: accepted.by,
                follow_on: true,
            };
        }
        let mut refusal = None;
        if let Some(token) = site.token {
            match store.redeem(token, site.call_id, site.step, &print, now) {
                Redeem::Accepted(accepted) => {
                    if matches!(site.action, Action::Click | Action::PressEnter) {
                        let step = (site.call_id, site.step);
                        store.follow_on(step, print.page, reason.category, &accepted, now);
                    }
                    let Accepted { id, by } = accepted;
                    return Verdict::Approved {
                        reason,
                        approval_id: id,
                        approved_by: by,
                        follow_on: false,
                    };
                }
                Redeem::Changed(changed) => {
                    let (approval_id, facts) = store.ask(print, Facts::of(site, &reason), now);
                    return Verdict::PageChanged {
                        reason,
                        approval_id,
                        changed,
                        facts: Box::new(facts),
                    };
                }
                Redeem::Refused(why) => refusal = Some(why),
            }
        }
        let (approval_id, facts) = store.ask(print, Facts::of(site, &reason), now);
        Verdict::ApprovalRequired {
            reason,
            approval_id,
            token: refusal,
            facts: Box::new(facts),
        }
    }

    /// For a planned step, against the page as it is now: what the policy says, and for a step
    /// that needs approval, a pending approval a person can answer. Tokens are not looked at.
    pub fn preflight(&self, site: &Site<'_>, now: Instant) -> Verdict {
        match self.need(site) {
            Need::Free => Verdict::Free,
            Need::Allow(reason) => Verdict::Allowed { reason },
            Need::Deny(reason) => Verdict::Denied { reason },
            Need::Ask(reason) => {
                let print = Fingerprint::of(site, reason.category, &self.keys);
                let mut store = self.store();
                store.sweep(now);
                let (approval_id, facts) = store.ask(print, Facts::of(site, &reason), now);
                Verdict::ApprovalRequired {
                    reason,
                    approval_id,
                    token: None,
                    facts: Box::new(facts),
                }
            }
        }
    }

    /// A person approved: a token for the step, valid for the approval TTL, once. With `bind`
    /// it opens only that step of that call. A second approval of the same id replaces the
    /// first token.
    pub fn approve(
        &self,
        id: ApprovalId,
        by: &str,
        bind: Option<(&CallId, u32)>,
        now: Instant,
    ) -> Result<Issued, ApproveError> {
        let by = shown(by, APPROVER_CHARS);
        if by.is_empty() {
            return Err(ApproveError::NoApprover);
        }
        if bind.is_some_and(|(_, step)| step == 0) {
            return Err(ApproveError::BadStep);
        }
        let mut secret = [0; SECRET_LEN];
        getrandom::fill(&mut secret)
            .map_err(|error| ApproveError::Randomness(error.to_string()))?;
        let ttl = self.config.approval_ttl();
        let expires_at = now.checked_add(ttl).unwrap_or(now);
        let mut store = self.store();
        store.sweep(now);
        let bind = bind.map(|(call, step)| (call.clone(), step));
        let token = store
            .approve(id, by, bind, expires_at, secret, now)
            .map_err(|missing| match missing {
                Missing::Unknown => ApproveError::Unknown(id),
                Missing::Throttled => ApproveError::Throttled(id),
            })?;
        Ok(Issued {
            token,
            approval_id: id,
            expires_at,
            ttl,
        })
    }

    /// Every approval that waits, oldest first, for `GET /v1/approvals`. At most
    /// 256; an approval asked while too many others were is not among them.
    #[must_use]
    pub fn waiting(&self, now: Instant) -> Vec<Waiting> {
        let mut store = self.store();
        store.sweep(now);
        store
            .waiting()
            .map(|(approval_id, facts, made_at, approved)| Waiting {
                approval_id,
                facts: facts.clone(),
                made_at,
                expires_at: made_at.checked_add(PENDING_LIFE).unwrap_or(made_at),
                approved,
            })
            .collect()
    }

    /// What a person approving `id` is shown, while it waits.
    #[must_use]
    pub fn pending(&self, id: ApprovalId, now: Instant) -> Option<Facts> {
        let mut store = self.store();
        store.sweep(now);
        store.facts(id).cloned()
    }

    #[must_use]
    pub fn counts(&self, now: Instant) -> Counts {
        let mut store = self.store();
        store.sweep(now);
        let (pending, live_tokens) = store.counts();
        Counts {
            pending,
            live_tokens,
        }
    }

    fn need(&self, site: &Site<'_>) -> Need {
        let Some(reason) = classify(site, &self.config) else {
            return Need::Free;
        };
        match self.config.policy(reason.category) {
            Policy::Deny => Need::Deny(reason),
            Policy::Allow if !reason.hard => Need::Allow(reason),
            Policy::Ask | Policy::Allow => Need::Ask(reason),
        }
    }

    fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Steps that only confirm the click before them: accepting a dialog, or a button that says
/// yes to the question around it.
fn follows_a_click(site: &Site<'_>, reason: &Reason) -> bool {
    match site.action {
        Action::Dialog { accept, .. } => accept,
        Action::Click => reason.rule == confirm_in_context(reason.category),
        _ => false,
    }
}
