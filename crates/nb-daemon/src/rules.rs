//! What the driver asks before it lets the agent do something: the control state, and the
//! approval guard for each step that changes something.
//!
//! The guard decides from what the driver read off the live page in the step's own round trip
//! ([`StepSite`]); [`judge`] hands it over in the guard's terms. A step the guard stops ends
//! with `approval_required`, `page_changed` or `denied_by_policy`, and when a person is asked,
//! whoever listens for events is told.

use std::sync::{Arc, LazyLock};
use std::time::Instant;

use nb_api::control::{
    BoundFacts, ControlState, DaemonEvent, FormFacts, GuardedStep, HumanSpan, ValueFacts,
};
use nb_api::tools::Receipt;
use nb_api::{ApiError, ApprovalId, CallId, ErrorCode, Quoted, ToolName};
use nb_driver::{Action, People, Policy, Refused, StepSite};
use nb_guard::{
    Facts, FieldKind, FieldValue, Form, Guard, Modifiers, Page, Reason, Site, Target, Value,
    Verdict,
};

use crate::control::{Control, wall_ms};
use crate::events::Events;

/// The daemon's [`Policy`].
pub struct Rules {
    control: Control,
    guard: Arc<Guard>,
    events: Events,
}

impl Rules {
    pub fn new(control: Control, guard: Arc<Guard>, events: Events) -> Self {
        Self {
            control,
            guard,
            events,
        }
    }
}

impl Policy for Rules {
    fn control(&self) -> ControlState {
        self.control.state()
    }

    fn admit(&self, tool: ToolName) -> Result<(), ApiError> {
        self.control.admit(tool)
    }

    fn before_step(&self, site: &StepSite) -> Result<Option<Receipt>, Refused> {
        let verdict = judge(site, |site| self.guard.check(site, Instant::now()));
        let number = site.facts.step;
        // The rule is the guard's own word; nothing a page wrote goes to the log.
        let rule = verdict.reason().map_or("", |reason| reason.rule);
        match verdict {
            Verdict::Free | Verdict::Allowed { .. } => Ok(None),
            // Who approved it goes into the step's result, and with that into the journal
            // and the trace; the log has the approval's id.
            Verdict::Approved {
                approval_id,
                approved_by,
                ..
            } => {
                tracing::info!(call_id = site.call.as_str(), step = number, rule, %approval_id, "an approved step runs");
                Ok(Some(Receipt::Approved {
                    approval_id,
                    by: approved_by,
                }))
            }
            Verdict::Denied { reason } => {
                tracing::info!(
                    call_id = site.call.as_str(),
                    step = number,
                    rule,
                    "a step is denied by policy"
                );
                let category = reason.category;
                let why = clause(&reason);
                Err(Refused {
                    error: ApiError::new(
                        ErrorCode::DeniedByPolicy,
                        format!(
                            "step {number} is {category} ({why}), which this browser does not do"
                        ),
                    ),
                    facts: Some(Box::new(denied(site, &reason))),
                })
            }
            Verdict::ApprovalRequired {
                reason,
                approval_id,
                token,
                facts,
            } => {
                tracing::info!(call_id = site.call.as_str(), step = number, rule, %approval_id, "a step waits for approval");
                let category = reason.category;
                let why = clause(&reason);
                let asks =
                    format!("step {number} is {category} ({why}) and needs a person's approval");
                let message = match token {
                    Some(refusal) => format!("{refusal}; {asks}"),
                    None => asks,
                };
                Err(self.ask(
                    site,
                    &facts,
                    approval_id,
                    ApiError::new(ErrorCode::ApprovalRequired, message),
                ))
            }
            Verdict::PageChanged {
                approval_id,
                changed,
                facts,
                ..
            } => {
                tracing::info!(call_id = site.call.as_str(), step = number, rule, %approval_id, "an approved step found another page");
                let mut differs = String::new();
                for (at, bound) in changed.iter().enumerate() {
                    if at > 0 {
                        differs.push_str(", ");
                    }
                    differs.push_str(bound.as_str());
                }
                let message = format!(
                    "what was approved is not what step {number} would act on now (it differs \
                     in: {differs}); the approval was not used"
                );
                Err(self.ask(
                    site,
                    &facts,
                    approval_id,
                    ApiError::new(ErrorCode::PageChanged, message),
                ))
            }
        }
    }

    fn handed_back(&self) -> Option<HumanSpan> {
        self.control.handed_back()
    }

    fn take_release_time(&self) -> Option<tokio::time::Instant> {
        self.control.take_release_time()
    }

    fn people(&self) -> People {
        self.control.people()
    }

    fn on_change(&self, wake: Box<dyn Fn() + Send + Sync>) {
        self.control.on_change(wake);
    }

    /// A page on the guard's strict list, where people type card numbers and bank
    /// passwords, is not pictured. Asked as the guard would be about a click on the page:
    /// the strict rule is the guard's own.
    fn no_pictures_of(&self, url: &str) -> bool {
        static NO_CALL: LazyLock<Option<CallId>> =
            LazyLock::new(|| CallId::try_from("trace".to_owned()).ok());
        let origin = nb_driver::origin(url);
        let Some(call_id) = NO_CALL.as_ref().filter(|_| !origin.is_empty()) else {
            return false;
        };
        let site = Site {
            call_id,
            step: 0,
            action: nb_guard::Action::Click,
            page: Page {
                origin: &origin,
                url,
                title: "",
                ..Default::default()
            },
            target: None,
            form: None,
            token: None,
        };
        nb_guard::classify(&site, self.guard.config()).is_some_and(|reason| reason.hard)
    }
}

impl Rules {
    /// A person is asked about the step: the event for whoever shows it to them, and the
    /// refusal the step ends with.
    fn ask(
        &self,
        site: &StepSite,
        facts: &Facts,
        approval_id: ApprovalId,
        error: ApiError,
    ) -> Refused {
        let id = Some(approval_id);
        self.events.publish(DaemonEvent::ApprovalNeeded {
            call_id: site.call.clone(),
            facts: Box::new(asked(facts, id)),
            at_ms: wall_ms(),
        });
        // The driver renders both text and structured data from this copy. It is also
        // the only copy supplied to the journal and the trace.
        Refused {
            error,
            facts: Some(Box::new(present(facts, id, Audience::Agent))),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Audience {
    Reviewer,
    Agent,
}

/// What a person is shown of a step the guard asks about: the guard's facts under the id the
/// approval waits with, why the guard asks, what stands around the target, and what the
/// approval is bound to beyond that: where the act goes and what it sends (the bound facts are
/// the facts shown). For a dialog the target is the element whose step opened it, and
/// `context` is what the dialog says.
pub fn asked(facts: &Facts, approval_id: Option<ApprovalId>) -> GuardedStep {
    present(facts, approval_id, Audience::Reviewer)
}

fn present(facts: &Facts, approval_id: Option<ApprovalId>, audience: Audience) -> GuardedStep {
    let target = facts.target.as_ref();
    let around = target.and_then(|target| target.context.clone());
    let dialog = facts.dialog.as_ref().map(|dialog| dialog.message.clone());
    let mut step = facts.step_facts(approval_id);
    // A dialog that no step opened has a target that names nothing.
    step.target = step.target.filter(named);
    GuardedStep {
        facts: step,
        reason: Some(reason(&facts.reason)),
        bound: BoundFacts {
            question: target.and_then(|target| target.question.clone()),
            option: target.and_then(|target| target.option.clone()),
            href: target.and_then(|target| target.href.clone()),
            frames: target.map_or_else(Vec::new, |target| target.frames.clone()),
            opener_origin: facts.opener_origin.clone(),
            opened_from: around.clone().filter(|_| dialog.is_some()),
            form: facts.form.as_ref().map(|form| FormFacts {
                name: form.name.clone(),
                action: form.action.clone(),
                submit: form.submit_text.clone(),
                values: form
                    .values
                    .iter()
                    .map(|field| ValueFacts {
                        name: field.name.clone(),
                        value: if audience == Audience::Agent && field.hidden {
                            nb_guard::HIDDEN.to_owned()
                        } else {
                            field.value.clone()
                        },
                        secret: field.secret,
                    })
                    .collect(),
                values_left_out: form.values_left_out,
            }),
        },
        context: dialog.or(around),
    }
}

fn named(target: &nb_api::control::TargetFacts) -> bool {
    !(target.role.is_empty() && target.name.is_empty() && target.text.is_none())
}

/// The same of a step the policy denies: nobody is asked, so no approval waits and nothing
/// is bound; where the act would have gone is said.
pub fn denied(site: &StepSite, why: &Reason) -> GuardedStep {
    let mut facts = site.facts.clone();
    facts.category = Some(why.category);
    facts.target = facts.target.filter(named);
    let target = site.target.as_ref();
    let around = target.and_then(|target| target.context.clone());
    let dialog = site.dialog.as_ref().map(|dialog| dialog.message.clone());
    GuardedStep {
        facts,
        reason: Some(reason(why)),
        bound: BoundFacts {
            href: target.and_then(|target| target.href.clone()),
            frames: target.map_or_else(Vec::new, |target| target.frames.clone()),
            opener_origin: site.opener_origin.clone(),
            opened_from: around.clone().filter(|_| dialog.is_some()),
            ..BoundFacts::default()
        },
        context: dialog.or(around),
    }
}

/// Why the guard put a step in its category, in one clause: `"결제하기" in the target's name`.
/// The words are the rule's own, or a host of the strict list, which is the operator's text:
/// quoted like a page's all the same.
fn clause(reason: &Reason) -> String {
    let (words, place) = (Quoted(&reason.matched), reason.source);
    if reason.hard {
        format!("{words}, {place}, is on the strict list")
    } else {
        format!("{words} in {place}")
    }
}

/// The clause with the rule, as [`GuardedStep::reason`] carries it.
fn reason(reason: &Reason) -> String {
    format!("{} (rule {})", clause(reason), reason.rule)
}

fn guard_action(site: &StepSite) -> nb_guard::Action<'_> {
    match site.action {
        Action::Click => nb_guard::Action::Click,
        Action::Upload => nb_guard::Action::Upload,
        // In a field of several lines a plain Enter adds a line; the guard is told the
        // field is one (`Target::multiline`) and decides.
        Action::PressEnter => nb_guard::Action::PressEnter,
        Action::PressSpace => nb_guard::Action::PressSpace,
        Action::PressKey(held) => nb_guard::Action::Press {
            key: &site.key,
            modifiers: Modifiers {
                ctrl: held.ctrl,
                meta: held.meta,
                alt: held.alt,
                shift: held.shift,
            },
        },
        Action::Select => nb_guard::Action::Select,
        Action::Check { checked } => nb_guard::Action::Check { checked },
        Action::Dialog { accept } => match &site.dialog {
            Some(dialog) => nb_guard::Action::Dialog {
                kind: dialog.kind,
                message: &dialog.message,
                accept,
            },
            None => nb_guard::Action::Other,
        },
        Action::Fill | Action::Type | Action::Navigate => nb_guard::Action::Other,
    }
}

/// Hands `site` to `with` as the guard reads it.
pub fn judge<T>(site: &StepSite, with: impl FnOnce(&Site<'_>) -> T) -> T {
    let target = site.facts.target.as_ref().zip(site.target.as_ref());
    let document = (site.document != 0).then(|| site.document.to_string());
    // The element is named with its document; a dialog that no step opened has none.
    let node = site
        .target
        .as_ref()
        .filter(|target| target.node != 0)
        .map(|target| format!("{}:{}", target.document, target.node));
    let fields: Vec<FieldKind> = site.form.as_ref().map_or_else(Vec::new, |form| {
        let kinds = form.fields.iter().map(|field| {
            FieldKind::from_element(
                &field.tag,
                some(&field.input_type),
                some(&field.autocomplete),
            )
        });
        kinds.collect()
    });
    // What the form sends. Of a secret only whether it is filled: the driver read no more.
    let values: Vec<FieldValue<'_>> = site.form.as_ref().map_or_else(Vec::new, |form| {
        let sent = form.values.iter().map(|field| FieldValue {
            name: &field.name,
            value: if field.secret {
                Value::Secret {
                    filled: field.filled,
                }
            } else if field.hidden {
                Value::Hidden(&field.value)
            } else {
                Value::Text(&field.value)
            },
        });
        sent.collect()
    });
    let frames: Vec<&str> = site.target.as_ref().map_or_else(Vec::new, |target| {
        target.frames.iter().map(String::as_str).collect()
    });
    let action_origin = site.form.as_ref().map(nb_driver::FormSite::action_origin);
    let action = guard_action(site);
    let read = Site {
        call_id: &site.call,
        step: site.facts.step,
        action,
        page: Page {
            origin: &site.facts.origin,
            url: &site.facts.url,
            title: &site.facts.title,
            document: document.as_deref(),
            opener_origin: site.opener_origin.as_deref(),
        },
        target: target.map(|(facts, more)| Target {
            role: &facts.role,
            name: &facts.name,
            text: facts.text.as_deref(),
            input_type: match (more.tag.as_str(), more.input_type.as_str()) {
                // What a button without the attribute is.
                ("button", "") => Some("submit"),
                (_, kind) => some(kind),
            },
            href: more.href.as_deref(),
            download: more.download.as_deref(),
            context: more.context.as_deref(),
            frame_origin: more.frame_origin.as_deref(),
            node: node.as_deref(),
            frames: &frames,
            question: more.question.as_deref(),
            option: more.option.as_deref(),
            multiline: more.multiline,
        }),
        // The method and the address are given only for a form element: the guard takes
        // them to mean one. The form the driver made up around a field outside any form has
        // neither.
        form: site.form.as_ref().map(|form| Form {
            name: some(&form.name),
            action_origin: action_origin.as_deref().and_then(some),
            method: some(&form.method),
            fields: &fields,
            submit_text: some(&form.submit),
            action: some(&form.action),
            values: &values,
        }),
        token: site.approval.as_deref(),
    };
    with(&read)
}

fn some(text: &str) -> Option<&str> {
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::time::Duration;

    use nb_api::CallId;
    use nb_api::control::{GuardCategory, StepFacts, TargetFacts};
    use nb_driver::{FieldSite, FormSite, Held, TargetSite, ValueSite};
    use nb_guard::GuardConfig;

    use super::*;

    fn call(id: &str) -> CallId {
        CallId::try_from(id.to_owned()).unwrap()
    }

    /// A click on the button that pays, on a checkout page.
    pub(crate) fn pay(call_id: &str) -> StepSite {
        StepSite {
            call: call(call_id),
            facts: StepFacts {
                step: 2,
                origin: "https://shop.example".to_owned(),
                url: "https://shop.example/checkout".to_owned(),
                title: "주문/결제".to_owned(),
                target: Some(TargetFacts {
                    role: "button".to_owned(),
                    name: "결제하기".to_owned(),
                    text: None,
                }),
                category: None,
                approval_id: None,
            },
            step: "click e12".to_owned(),
            action: Action::Click,
            document: 41,
            target: Some(TargetSite {
                tag: "button".to_owned(),
                context: Some("주문 요약 · 합계 12,000원".to_owned()),
                document: 41,
                node: 77,
                ..TargetSite::default()
            }),
            form: Some(FormSite {
                name: "결제".to_owned(),
                action: "https://pay.example/charge?order=1".to_owned(),
                method: "post".to_owned(),
                fields: vec![FieldSite {
                    tag: "input".to_owned(),
                    input_type: "text".to_owned(),
                    autocomplete: "cc-number".to_owned(),
                }],
                values: vec![
                    ValueSite {
                        name: "받는 분".to_owned(),
                        value: "홍길동".to_owned(),
                        ..ValueSite::default()
                    },
                    ValueSite {
                        name: "카드 비밀번호".to_owned(),
                        secret: true,
                        filled: true,
                        ..ValueSite::default()
                    },
                ],
                submit: "결제하기".to_owned(),
                implied: false,
            }),
            dialog: None,
            key: String::new(),
            opener_origin: None,
            approval: None,
        }
    }

    fn rules(config: GuardConfig) -> (Rules, Events) {
        let events = Events::default();
        let control = Control::new(Some(Duration::from_secs(60)), events.clone(), None);
        let guard = Arc::new(Guard::new(config).unwrap());
        (Rules::new(control, guard, events.clone()), events)
    }

    /// The driver learns of people from the control state, by its count and by the wake at
    /// every change.
    #[tokio::test]
    async fn the_driver_hears_of_people_through_the_policy() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let events = Events::default();
        let control = Control::new(Some(Duration::from_secs(60)), events.clone(), None);
        let guard = Arc::new(Guard::new(GuardConfig::default()).unwrap());
        let rules = Rules::new(control.clone(), guard, events);
        let woken = Arc::new(AtomicBool::new(false));
        let wake = Arc::clone(&woken);
        Policy::on_change(
            &rules,
            Box::new(move || wake.store(true, Ordering::Relaxed)),
        );
        let before = Policy::people(&rules);
        control.take(None, None).unwrap();
        assert!(woken.load(Ordering::Relaxed));
        let after = Policy::people(&rules);
        assert_eq!(
            (after.takes, after.pauses),
            (before.takes + 1, before.pauses)
        );
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one step, and each fact the guard is handed of it"
    )]
    fn the_guard_reads_a_step_as_the_driver_found_it() {
        judge(&pay("c1"), |site| {
            assert_eq!((site.call_id.as_str(), site.step), ("c1", 2));
            assert_eq!(site.action, nb_guard::Action::Click);
            assert_eq!(site.page.origin, "https://shop.example");
            assert_eq!(site.page.document, Some("41"));
            let target = site.target.unwrap();
            assert_eq!((target.role, target.name), ("button", "결제하기"));
            // A button without the attribute submits; the element is named with its document.
            assert_eq!(target.input_type, Some("submit"));
            assert_eq!(target.node, Some("41:77"));
            assert_eq!(target.href, None);
            assert_eq!(target.context, Some("주문 요약 · 합계 12,000원"));
            let form = site.form.unwrap();
            assert_eq!(form.action_origin, Some("https://pay.example"));
            assert_eq!(
                (form.method, form.submit_text),
                (Some("post"), Some("결제하기"))
            );
            assert_eq!(form.fields, [FieldKind::CardNumber]);
            // Where the form goes, whole, and what it sends; a secret only as filled.
            assert_eq!(form.action, Some("https://pay.example/charge?order=1"));
            assert_eq!(
                form.values,
                [
                    FieldValue {
                        name: "받는 분",
                        value: Value::Text("홍길동")
                    },
                    FieldValue {
                        name: "카드 비밀번호",
                        value: Value::Secret { filled: true }
                    },
                ]
            );
            assert!(target.frames.is_empty() && !target.multiline);
            assert_eq!(site.page.opener_origin, None);
            assert_eq!(site.token, None);
        });
        // A Space goes to the guard as a Space for every role; the guard decides what it is
        // on a button, a box or a field.
        let mut space = pay("c1");
        space.action = Action::PressSpace;
        space.facts.target.as_mut().unwrap().role = "textbox".to_owned();
        judge(&space, |site| {
            assert_eq!(site.action, nb_guard::Action::PressSpace);
        });
        // A plain Enter is an Enter, and the guard hears whether the field takes lines.
        let mut enter = pay("c1");
        enter.action = Action::PressEnter;
        enter.target.as_mut().unwrap().multiline = true;
        judge(&enter, |site| {
            assert_eq!(site.action, nb_guard::Action::PressEnter);
            assert!(site.target.unwrap().multiline);
        });
        // Any other key or chord, an Enter with a modifier among them, with what is held.
        let mut chord = pay("c1");
        chord.action = Action::PressKey(Held {
            ctrl: true,
            ..Held::default()
        });
        chord.key = "Enter".to_owned();
        judge(&chord, |site| {
            let held = Modifiers {
                ctrl: true,
                ..Modifiers::default()
            };
            assert_eq!(
                site.action,
                nb_guard::Action::Press {
                    key: "Enter",
                    modifiers: held
                }
            );
        });
        // The frames around the target, the question of its modal, the option chosen, and
        // the page that opened a page without an origin of its own.
        let mut framed = pay("c1");
        framed.opener_origin = Some("https://stdpay.inicis.com".to_owned());
        let more = framed.target.as_mut().unwrap();
        more.frames = vec![
            "https://issuer.example".to_owned(),
            "https://pg.example".to_owned(),
        ];
        more.question = Some("결제하시겠습니까?".to_owned());
        more.option = Some("일시불".to_owned());
        judge(&framed, |site| {
            let target = site.target.unwrap();
            assert_eq!(
                target.frames,
                ["https://issuer.example", "https://pg.example"]
            );
            assert_eq!(target.question, Some("결제하시겠습니까?"));
            assert_eq!(target.option, Some("일시불"));
            assert_eq!(site.page.opener_origin, Some("https://stdpay.inicis.com"));
        });
        // A dialog that no step opened: a target that names nothing and no element.
        let mut dialog = pay("c1");
        dialog.action = Action::Dialog { accept: true };
        dialog.dialog = Some(nb_api::tools::OpenDialog {
            kind: nb_api::tools::DialogKind::Confirm,
            message: "주문하시겠습니까?".to_owned(),
        });
        dialog.facts.target = Some(TargetFacts {
            role: String::new(),
            name: String::new(),
            text: None,
        });
        dialog.target = Some(TargetSite {
            frames: vec!["https://pg.example".to_owned()],
            ..TargetSite::default()
        });
        judge(&dialog, |site| {
            let target = site.target.unwrap();
            assert_eq!((target.role, target.name, target.node), ("", "", None));
            assert_eq!(target.frames, ["https://pg.example"]);
        });
        // A step without a page or a target: a first `tab new`.
        let mut bare = pay("c1");
        (bare.document, bare.target, bare.form) = (0, None, None);
        bare.facts.target = None;
        bare.action = Action::Navigate;
        judge(&bare, |site| {
            assert_eq!(site.action, nb_guard::Action::Other);
            assert_eq!(site.page.document, None);
            assert!(site.target.is_none() && site.form.is_none());
        });
    }

    #[tokio::test]
    async fn a_guarded_step_waits_for_a_person_and_runs_once_with_their_token() {
        let (rules, events) = rules(GuardConfig::default());
        let mut heard = events.listen();
        let site = pay("c1");
        let refused = rules.before_step(&site).unwrap_err();
        assert_eq!(refused.error.code, ErrorCode::ApprovalRequired);
        assert_eq!(
            refused.error.message,
            "step 2 is payment (\"결제하기\" in the target's name) and needs a person's approval"
        );
        let facts = refused.facts.unwrap();
        assert_eq!(facts.facts.category, Some(GuardCategory::Payment));
        assert_eq!(facts.facts.target.as_ref().unwrap().name, "결제하기");
        // Why the guard asks, and what stands around the button.
        assert_eq!(
            facts.reason.as_deref(),
            Some("\"결제하기\" in the target's name (rule payment/final-ko)")
        );
        assert_eq!(facts.context.as_deref(), Some("주문 요약 · 합계 12,000원"));
        // Where the form goes and what it sends, as the approval is bound to them; of a
        // secret only that it is filled.
        let sends = facts.bound.form.as_ref().unwrap();
        assert_eq!(
            sends.action.as_deref(),
            Some("https://pay.example/charge?order=1")
        );
        let values: Vec<(&str, &str, bool)> = sends
            .values
            .iter()
            .map(|field| (&*field.name, &*field.value, field.secret))
            .collect();
        assert_eq!(
            values,
            [
                ("받는 분", "홍길동", false),
                ("카드 비밀번호", "<hidden>", true)
            ]
        );
        let approval = facts.facts.approval_id.unwrap();
        // Whoever shows it to a person hears of it, with the same facts.
        let event = heard.try_recv().unwrap();
        assert_eq!(
            *event,
            DaemonEvent::ApprovalNeeded {
                call_id: call("c1"),
                facts,
                at_ms: match &*event {
                    DaemonEvent::ApprovalNeeded { at_ms, .. } => *at_ms,
                    other => panic!("{other:?}"),
                },
            }
        );

        let issued = rules
            .guard
            .approve(approval, "김철수", None, Instant::now())
            .unwrap();
        let mut approved = pay("c2");
        approved.approval = Some(issued.token.clone());
        // The page is another one by now: the token does not open the step, and is kept.
        let mut moved = approved.clone();
        moved.facts.url = "https://shop.example/checkout?step=2".to_owned();
        let refused = rules.before_step(&moved).unwrap_err();
        assert_eq!(refused.error.code, ErrorCode::PageChanged);
        assert!(
            refused.error.message.contains("address"),
            "{}",
            refused.error
        );
        assert!(refused.facts.unwrap().facts.approval_id.is_some());
        // The step as it was approved runs, once, and says who approved it.
        assert_eq!(
            rules.before_step(&approved),
            Ok(Some(Receipt::Approved {
                approval_id: approval,
                by: "김철수".to_owned(),
            }))
        );
        let again = rules.before_step(&approved).unwrap_err();
        assert_eq!(again.error.code, ErrorCode::ApprovalRequired);
        assert!(
            again
                .error
                .message
                .starts_with("the approval token was already used for a step;"),
            "{}",
            again.error
        );
    }

    #[tokio::test]
    async fn a_step_the_policy_denies_or_allows_asks_nobody() {
        let deny =
            GuardConfig::default().with_policy(GuardCategory::Payment, nb_guard::Policy::Deny);
        let (rules, events) = rules(deny);
        let mut heard = events.listen();
        let refused = rules.before_step(&pay("c1")).unwrap_err();
        assert_eq!(refused.error.code, ErrorCode::DeniedByPolicy);
        assert_eq!(
            refused.error.message,
            "step 2 is payment (\"결제하기\" in the target's name), which this browser does not do"
        );
        let facts = refused.facts.unwrap();
        assert_eq!(
            (facts.facts.category, facts.facts.approval_id),
            (Some(GuardCategory::Payment), None)
        );
        assert!(
            facts
                .reason
                .as_deref()
                .unwrap()
                .ends_with("(rule payment/final-ko)")
        );
        assert_eq!(facts.context.as_deref(), Some("주문 요약 · 합계 12,000원"));
        assert!(
            heard.try_recv().is_err(),
            "nobody is asked about a denied step"
        );

        let allow =
            GuardConfig::default().with_policy(GuardCategory::Payment, nb_guard::Policy::Allow);
        let (rules, _) = self::rules(allow);
        assert_eq!(rules.before_step(&pay("c1")), Ok(None));
        // A step of no category is nobody's business.
        let (rules, _) = self::rules(GuardConfig::default());
        let mut plain = pay("c1");
        plain.facts.target.as_mut().unwrap().name = "다음".to_owned();
        plain.facts.title = "배송지".to_owned();
        plain.form = None;
        assert_eq!(rules.before_step(&plain), Ok(None));
    }
}
