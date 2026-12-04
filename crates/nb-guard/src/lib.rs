//! The approval guard: which steps need a person's approval, what the policy says about each
//! category, and approvals bound to a page and a target.
//!
//! It decides from facts the driver read off the live page ([`Site`]); it never reads the page,
//! and it has no clock: every call takes `now`. The control side calls [`Guard::check`] before
//! each step that changes something, [`Guard::preflight`] for a planned step, and
//! [`Guard::approve`] when a person approved. [`classify`] is the classification alone.
//!
//! Everything a [`Facts`] or a [`Reason`] carries apart from the category, the rule and the
//! action is text a page chose: print it with `nb_api::text::Quoted` or `PageText`, never at
//! the start of a line. How the guard works with the driver, the daemon and a person is in
//! design §7.

mod approvals;
mod classify;
mod config;
mod facts;
mod fingerprint;
mod fold;
mod guard;
mod host;
mod page;
mod rules;
mod site;
mod strict;

pub use classify::{Reason, Source, classify};
pub use config::{ConfigError, GuardConfig, Policy};
pub use facts::{Facts, FactsDialog, FactsForm, FactsTarget, FactsValue, HIDDEN, VALUES_SHOWN};
pub use fingerprint::Bound;
pub use guard::{ApproveError, Counts, Guard, GuardError, Issued, TokenRefusal, Verdict, Waiting};
pub use host::HostError;
pub use site::{
    Action, ActionKind, FieldKind, FieldValue, Form, Modifiers, Page, Site, Target, Value,
};
pub use strict::{BUILT_IN, Listed};
