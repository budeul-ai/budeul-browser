//! From a ref to the page: the element it names as a handle the driver's script can use, the
//! point of it a click reaches, and the input itself.
//!
//! What a step asks about an element is answered by the page script (`page.js`) in the
//! driver's own JavaScript world, one round trip per question. Input goes through the
//! browser's input pipeline on the tab's own session, in the coordinates of the tab's
//! viewport, so a frame in another process gets it the way it gets a person's.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use nb_api::tools::{HIDDEN, Receipt};
use nb_api::{ApiError, ErrorCode, Quoted, Ref, TabId};
use nb_cdp::protocol::accessibility::{AxTree, GetPartialAxTree};
use nb_cdp::protocol::dom::{
    BackendNodeId, DescribeNode, GetContentQuads, GetFrameOwner, GetNodeForLocation,
    NodeForLocation, ResolveNode,
};
use nb_cdp::protocol::input::{
    DispatchKeyEvent, DispatchMouseEvent, ImeSetComposition, InsertText, KeyEventType,
    MouseEventType,
};
use nb_cdp::protocol::page::{CreateIsolatedWorld, GetLayoutMetrics, LayoutViewport};
use nb_cdp::protocol::runtime::{CallArgument, CallFunctionOn, ExecutionContextId, RemoteObject};
use nb_cdp::{CdpError, SessionId};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use serde_json::value::RawValue;

use crate::act::{Halt, Run, Stop, dialog_open, millis};
use crate::dispatch::WORLD;
use crate::keys::{self, Key};
use crate::model::Unreleased;
use crate::policy::{FieldSite, FormSite, MAX_FIELD_KINDS, MAX_VALUES, TargetSite, ValueSite};
use crate::refs::Binding;
use crate::roles::{compatible, outline_role};
use crate::settle::HANDLES;
use crate::snapshot::{self, BOUND_NAME_CHARS, Captured, bound_name, still_loading, tab_gone};
use crate::tree::{clean, cut, flag};

/// Puts the page script into a world that does not have it.
const INSTALL: &str = concat!("function(){", include_str!("page.js"), "}");
/// How far the focus is followed into frames and closed shadow roots.
const FOCUS_DEPTH: usize = 16;
/// A box smaller than this many square pixels has no point to click.
const MIN_AREA: f64 = 1.0;
/// For how long the page script keeps input out of secret fields after the driver last said
/// it is typing. The driver says so again before every unit of input and ends the watch with
/// the step; a step that cannot end it (a dialog holds the page) leaves it to run out, so a
/// person who types next is not held back for longer than this.
const WATCH: Duration = Duration::from_secs(2);
/// How many frames a target is brought into view through, its own document's included.
const REVEAL_DEPTH: usize = 16;

/// An element of the page a step acts on.
#[derive(Debug)]
pub(crate) struct Element {
    /// The ref that names it now: the one the step gave, or the one it was rebound to.
    pub target: Ref,
    pub binding: Binding,
    pub site: Site,
    /// The handle on it in the world of the page script.
    object: String,
    /// Its name as the browser's accessibility tree says it now, whole, when that is the
    /// name the ref was issued under (a ref remembers the start of a long name).
    named: Option<String>,
}

impl Element {
    /// The element in words, for a message: `e12 (button "담기")`.
    pub fn what(&self) -> String {
        described(self.target, &self.binding)
    }

    /// What the guard is told of it: the role and name the ref was issued with, which the
    /// step has just compared with the live element, and what the page script read with them.
    pub fn aim<'a>(&'a self, shape: &'a Shape) -> Aim<'a> {
        Aim {
            role: &self.binding.role,
            name: self.named.as_deref().unwrap_or(&self.binding.name),
            text: &shape.text,
            tag: &shape.tag,
            kind: &shape.kind,
            href: shape.href.as_deref(),
            download: shape.download.as_deref(),
            context: shape.context.as_deref(),
            question: shape.question.as_deref(),
            option: shape.option.as_deref(),
            multiline: multiline(&shape.tag, &shape.takes),
            form: shape.form.as_ref(),
            frame: &self.binding.frame,
            doc: self.binding.doc,
            node: self.binding.node,
        }
    }
}

/// What a step is aimed at as the page says it at that moment, for the guard.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Aim<'a> {
    pub role: &'a str,
    pub name: &'a str,
    /// The text inside the element, cut.
    pub text: &'a str,
    pub tag: &'a str,
    /// The `type` attribute of an input or a button.
    pub kind: &'a str,
    /// Where the link it is or is inside goes, and the file name that link asks for.
    pub href: Option<&'a str>,
    pub download: Option<&'a str>,
    /// What stands around it: the nearest dialog, row, list item or group.
    pub context: Option<&'a str>,
    /// The question of the modal it is in.
    pub question: Option<&'a str>,
    /// The option a `select` step chooses in it.
    pub option: Option<&'a str>,
    /// An Enter in it adds a line.
    pub multiline: bool,
    /// The form it belongs to.
    pub form: Option<&'a FormRead>,
    /// The frame it is in, the driver's number of that frame's document, and the browser's
    /// number of the element.
    pub frame: &'a str,
    pub doc: u64,
    pub node: BackendNodeId,
}

impl Aim<'_> {
    /// `frame_origin` is the origin of the frame it is in, when that is not the page's;
    /// `frames` the origins of all the frames around it.
    pub fn target_site(&self, frame_origin: Option<String>, frames: Vec<String>) -> TargetSite {
        TargetSite {
            tag: self.tag.to_owned(),
            input_type: self.kind.to_owned(),
            href: self.href.map(str::to_owned),
            download: self.download.map(str::to_owned),
            context: self.context.map(str::to_owned),
            frame_origin,
            frames,
            question: self.question.map(str::to_owned),
            option: self.option.map(str::to_owned),
            multiline: self.multiline,
            document: self.doc,
            node: self.node,
        }
    }
}

/// What the page script read of the form an element belongs to (`formOf` in `page.js`).
#[derive(Debug, Default, Clone, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct FormRead {
    name: String,
    action: String,
    method: String,
    fields: Vec<FieldSite>,
    values: Vec<ValueSite>,
    submit: String,
    implied: bool,
}

impl FormRead {
    pub fn site(&self) -> FormSite {
        let mut fields = self.fields.clone();
        fields.truncate(MAX_FIELD_KINDS);
        let mut values = self.values.clone();
        values.truncate(MAX_VALUES);
        FormSite {
            name: self.name.clone(),
            action: self.action.clone(),
            method: self.method.clone(),
            fields,
            values,
            submit: self.submit.clone(),
            implied: self.implied,
        }
    }
}

/// Does an Enter add a line to an element with this tag that takes text this way (`takes` of
/// the page script)? In a `textarea` and in content that is edited in place it does; in an
/// `input` it sends the form.
fn multiline(tag: &str, takes: &str) -> bool {
    tag == "textarea" || takes == "content"
}

fn described(target: Ref, binding: &Binding) -> String {
    if binding.name.is_empty() {
        format!("{target} ({})", binding.role)
    } else {
        format!(
            "{target} ({} {})",
            binding.role,
            Quoted(&cut(&binding.name, 80))
        )
    }
}

/// Where the page script of a document runs.
#[derive(Debug, Clone)]
pub(crate) struct Site {
    frame: Arc<str>,
    session: SessionId,
    world: ExecutionContextId,
}

impl Site {
    /// The frame and the session that speaks for it.
    pub fn frame_and_session(&self) -> (&Arc<str>, &SessionId) {
        (&self.frame, &self.session)
    }
}

/// What `state()` of the page script says about an element.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the page script's answer, one flag per question"
)]
pub(crate) struct Shape {
    pub tag: String,
    /// The `type` attribute of an input.
    #[serde(rename = "type")]
    pub kind: String,
    pub shown: bool,
    pub disabled: bool,
    pub readonly: bool,
    pub secret: bool,
    /// How it takes text: `text`, `value`, `content`, or empty when it takes none.
    pub takes: String,
    pub checked: Option<bool>,
    pub select: bool,
    /// Its role and name as the page script reads them; the browser's accessibility tree
    /// is asked first.
    pub role: String,
    pub name: String,
    /// The text inside the element, cut.
    pub text: String,
    /// The form it belongs to, when it is in one.
    pub form: Option<FormRead>,
    /// Where the link it is or is inside goes, and the file name that link asks for.
    pub href: Option<String>,
    pub download: Option<String>,
    /// What stands around it: the nearest dialog, row, list item or group.
    pub context: Option<String>,
    /// The question of the modal it is in.
    pub question: Option<String>,
    /// The label of the option a `select` step named.
    pub option: Option<String>,
    /// A press on it works another element: the button or link it is inside.
    pub other: bool,
}

/// What `focusToFill()` says.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Filled {
    pub gone: bool,
    pub refuse: Option<String>,
    pub how: String,
    pub focused: bool,
    pub empty: bool,
}

/// What `choose()` says.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Chosen {
    pub gone: bool,
    pub refuse: Option<String>,
    pub options: Vec<String>,
    pub total: usize,
    pub changed: bool,
}

/// What `scroll()` says.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Scrolled {
    pub refuse: Option<String>,
    pub moved: bool,
    pub top: f64,
}

/// What `reveal()` says: whether it moved anything, and where the target is now in the
/// viewport of its document.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Revealed {
    moved: bool,
    at: Option<Area>,
}

/// A part of a viewport, in CSS pixels.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize)]
struct Area {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Gone {
    gone: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Reach {
    ok: bool,
    cover: Option<Cover>,
    /// The click works another element than the one asked about.
    other: bool,
}

/// What is in the way of a click, as `cover()` says it.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
struct Cover {
    tag: String,
    role: String,
    name: String,
    /// The name is that of a dialog next to the cover, as with a backdrop.
    beside: bool,
}

#[derive(Debug)]
struct Covering {
    cover: Cover,
    /// The ref of the named element, when a snapshot gave it one.
    named: Option<Ref>,
}

impl Covering {
    fn unknown() -> Self {
        Self {
            cover: Cover::default(),
            named: None,
        }
    }

    fn in_words(&self) -> String {
        let Cover {
            tag,
            role,
            name,
            beside,
        } = &self.cover;
        let named = self
            .named
            .map_or_else(String::new, |named| format!(" ({named})"));
        if name.is_empty() {
            if tag.is_empty() {
                "another element".to_owned()
            } else {
                tag.clone()
            }
        } else if *beside {
            format!("{tag} next to {role} {}{named}", Quoted(name))
        } else {
            format!("{role} {}{named}", Quoted(name))
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Facts {
    tag: String,
    #[serde(rename = "type")]
    kind: String,
    role: String,
    name: String,
    text: String,
    form: Option<FormRead>,
    href: Option<String>,
    download: Option<String>,
    context: Option<String>,
    question: Option<String>,
    secret: bool,
    takes: String,
    readonly: bool,
}

/// A role and a name, as the page script says them.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Named {
    pub role: String,
    pub name: String,
}

impl Named {
    pub fn what(&self) -> String {
        if self.name.is_empty() {
            self.role.clone()
        } else {
            format!("{} {}", self.role, Quoted(&cut(&self.name, 80)))
        }
    }
}

/// What `typed()` of the page script says happened while it watched the input.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Typed {
    /// The secret field input was kept out of.
    pub stopped: Option<Named>,
    /// The focus is no longer on the element the text was meant for.
    pub moved: bool,
    /// The focus is in a secret field now.
    pub secret: bool,
}

/// The element typing goes to.
#[derive(Debug)]
pub(crate) struct Focus {
    pub binding: Binding,
    pub site: Site,
    pub secret: bool,
    pub readonly: bool,
    /// How it takes typed text, as the page script says it; empty when it takes none.
    takes: String,
    /// Its name, whole; the binding remembers the start of a long one.
    name: String,
    text: String,
    tag: String,
    kind: String,
    href: Option<String>,
    download: Option<String>,
    context: Option<String>,
    question: Option<String>,
    form: Option<FormRead>,
    /// The handle on it in the world of the page script.
    object: String,
}

impl Focus {
    fn of(binding: Binding, site: Site, name: String, facts: Facts, object: String) -> Self {
        Self {
            binding,
            site,
            secret: facts.secret,
            readonly: facts.readonly,
            takes: facts.takes,
            name,
            text: facts.text,
            tag: facts.tag,
            kind: facts.kind,
            href: facts.href,
            download: facts.download,
            context: facts.context,
            question: facts.question,
            form: facts.form,
            object,
        }
    }

    /// Does typing go into it at all?
    pub fn takes_text(&self) -> bool {
        !self.takes.is_empty()
    }

    /// What the guard is told of it, as the page script read it a moment ago.
    pub fn aim(&self) -> Aim<'_> {
        Aim {
            role: &self.binding.role,
            name: &self.name,
            text: &self.text,
            tag: &self.tag,
            kind: &self.kind,
            href: self.href.as_deref(),
            download: self.download.as_deref(),
            context: self.context.as_deref(),
            question: self.question.as_deref(),
            option: None,
            multiline: multiline(&self.tag, &self.takes),
            form: self.form.as_ref(),
            frame: &self.binding.frame,
            doc: self.binding.doc,
            node: self.binding.node,
        }
    }

    pub fn what(&self) -> String {
        if self.binding.name.is_empty() {
            self.binding.role.to_string()
        } else {
            format!(
                "{} {}",
                self.binding.role,
                Quoted(&cut(&self.binding.name, 80))
            )
        }
    }
}

/// What the browser's accessibility tree says a node is, in the outline's words.
#[derive(Debug)]
struct Seen {
    role: Cow<'static, str>,
    name: String,
    /// The name as the browser gave it, for the approval guard: a long one keeps both its
    /// ends, because the verb of a Korean label stands last.
    whole: String,
}

/// The most characters of a name the approval guard is given.
const WHOLE_NAME_CHARS: usize = 4096;

/// `text` with both its ends when it is longer than `max` characters.
fn both_ends(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_owned();
    }
    let half = max / 2;
    let head: String = text.chars().take(half).collect();
    let tail: String = text.chars().skip(count - half).collect();
    format!("{head} … {tail}")
}

/// The characters of a name that tell it from another: not the white space and not the mark
/// (` · `) the outline puts between parts of a name the page draws apart.
fn letters(name: &str) -> impl Iterator<Item = char> + '_ {
    name.chars().filter(|c| !c.is_whitespace() && *c != '·')
}

/// Whether the name a ref was issued under (`bound`: as much of the outline's name as a ref
/// remembers) is the name the browser gives the node (`now`). The outline writes a gap where
/// the page draws two parts of a name apart, and the browser's own name runs them together
/// ("노들섬 복합문화공간" and "노들섬복합문화공간"), so gaps do not count on either side.
fn same_name(bound: &str, now: &str) -> bool {
    // A name longer than a ref remembers is the same when it begins as the ref's does.
    let cut = bound.chars().count() >= BOUND_NAME_CHARS;
    let mut bound = letters(bound);
    let mut now = letters(now);
    loop {
        match (bound.next(), now.next()) {
            (None, None) => return true,
            (None, Some(_)) => return cut,
            (Some(was), Some(is)) if was == is => {}
            _ => return false,
        }
    }
}

impl Seen {
    /// Whether this is something else than `binding` was issued for: another name, or a role
    /// a site would not swap for the old one. A ref is used only for the element the model
    /// saw; a node the page reuses for another item of a list is not that element.
    ///
    /// Not compared: a name either side does not have, the name of a row (the outline makes
    /// it from the cells) and a name the outline hid a secret value in.
    fn replaces(&self, binding: &Binding) -> bool {
        self.renamed(binding) || self.recast(binding)
    }

    fn renamed(&self, binding: &Binding) -> bool {
        !binding.name.is_empty()
            && !self.name.is_empty()
            && &*binding.role != "row"
            && !binding.name.contains(HIDDEN)
            && !same_name(&binding.name, &self.name)
    }

    fn recast(&self, binding: &Binding) -> bool {
        // A plain element the outline shows as what it acts as keeps its own role here.
        self.role != "generic"
            && &*binding.role != "generic"
            && !compatible(&binding.role, &self.role)
    }

    /// A field that takes text and has another name than the ref was issued under, and is
    /// otherwise what it was. A search box is named by its placeholder until it has the
    /// focus and by something else after (seen on Naver Map: `click` then `fill` of the same
    /// ref in one call). Pages reuse the nodes of list items, not of their text fields.
    fn is_the_field_renamed(&self, binding: &Binding) -> bool {
        self.renamed(binding)
            && !self.recast(binding)
            && matches!(
                &*binding.role,
                "textbox" | "searchbox" | "combobox" | "spinbutton"
            )
    }
}

/// A point of the tab's viewport, in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Point {
    pub x: f64,
    pub y: f64,
}

/// Where a click on an element goes, and what the browser found there.
#[derive(Debug, Clone)]
pub(crate) struct Reached {
    /// The point in the tab's viewport: where the mouse goes.
    pub point: Point,
    /// The same point in the viewport of the element's own session.
    at: Point,
    /// The node the hit test found there and the frame whose document it is in.
    hit: BackendNodeId,
    hit_frame: String,
    /// The hit is the element itself, not something inside it.
    own: bool,
    /// A press there works another element than the one the step named: the button a
    /// named image is inside, the link in the middle of a card.
    other: bool,
}

/// What a step that was about to click ends with when the page put something else under
/// its point since the guard was asked.
/// A step whose element something else covers at the point, in the words of a cover found
/// when the point was chosen.
fn covered(element: &Element, covering: &Covering) -> Stop {
    ApiError::new(
        ErrorCode::Obscured,
        format!("{} is covered by {}", element.what(), covering.in_words()),
    )
    .into()
}

fn moved_under(element: &Element) -> Stop {
    ApiError::new(
        ErrorCode::PageChanged,
        format!(
            "what is under the point of {} changed while the step was checked; nothing \
                 was clicked",
            element.what()
        ),
    )
    .into()
}

/// The role and name of an element as refs have them: the accessibility tree's, with the
/// page script's own reading where the tree has no say (an element it does not expose, a
/// plain element without a role, a name it does not make).
fn named(seen: Option<Seen>, role: &str, name: &str) -> (String, String) {
    match seen {
        Some(seen) => (
            if seen.role.is_empty() || seen.role == "generic" {
                role.to_owned()
            } else {
                seen.role.into_owned()
            },
            if seen.whole.is_empty() {
                name.to_owned()
            } else {
                seen.whole
            },
        ),
        None => (role.to_owned(), name.to_owned()),
    }
}

enum Probe {
    /// A click there reaches the element.
    Reached(Reached),
    Covered(Covering),
    /// Nothing of the page is there: outside the viewport, or clipped away.
    Outside,
}

/// The frame of another process on the way from an element up to the tab.
struct Boundary {
    /// The topmost frame of the element's process.
    root: Arc<str>,
    parent: Arc<str>,
    parent_session: SessionId,
    /// The frame element in the parent's document, if the model knows it.
    owner: Option<BackendNodeId>,
}

fn declaration(helper: &str) -> String {
    format!("function(...a){{return globalThis.__budeulBrowser.{helper}.apply(this,a)}}")
}

fn value_of<T: DeserializeOwned>(helper: &str, object: &RemoteObject) -> Result<T, ApiError> {
    let raw = object.value.as_deref().map_or("null", RawValue::get);
    serde_json::from_str(raw).map_err(|error| {
        ApiError::new(
            ErrorCode::Internal,
            format!("the page script answered {helper} with something unexpected ({error})"),
        )
    })
}

fn area(quad: &[f64; 8]) -> f64 {
    let [x1, y1, x2, y2, x3, y3, x4, y4] = *quad;
    ((x1 * y2 - x2 * y1) + (x2 * y3 - x3 * y2) + (x3 * y4 - x4 * y3) + (x4 * y1 - x1 * y4)).abs()
        / 2.0
}

/// What a step that found no area to click says when it scrolled the page for it: the
/// scroll moves the page under a pointer that rests where an earlier `hover` left it, and a
/// menu that the pointer held open closes.
fn scrolled(moved: &[Site]) -> &'static str {
    match moved {
        [] => "",
        _ => {
            " once the page was scrolled to show it (a menu that the pointer held open may have \
              closed then; hover over it again)"
        }
    }
}

/// The points of a box to try, best first: its middle, then halfway to each corner.
fn candidates(quad: &[f64; 8]) -> [Point; 5] {
    let [x1, y1, x2, y2, x3, y3, x4, y4] = *quad;
    let middle = Point {
        x: (x1 + x2 + x3 + x4) / 4.0,
        y: (y1 + y2 + y3 + y4) / 4.0,
    };
    let towards = |x: f64, y: f64| Point {
        x: f64::midpoint(middle.x, x),
        y: f64::midpoint(middle.y, y),
    };
    [
        middle,
        towards(x1, y1),
        towards(x3, y3),
        towards(x2, y2),
        towards(x4, y4),
    ]
}

impl Run<'_> {
    /// Where the document a ref is bound to runs, or `stale_ref` when that document is gone.
    fn site_of(
        &self,
        target: Ref,
        binding: &Binding,
    ) -> Result<(SessionId, Option<ExecutionContextId>), ApiError> {
        let state = self.inner.lock();
        let tab = state
            .tabs
            .get(&binding.tab)
            .ok_or_else(|| tab_gone(binding.tab))?;
        match tab.frames.get(&binding.frame) {
            Some(frame) if frame.doc == binding.doc => Ok((frame.session.clone(), frame.world)),
            _ => Err(ApiError::new(
                ErrorCode::StaleRef,
                format!("{target} belongs to a document that is gone"),
            )),
        }
    }

    /// The world of the page script in a frame: the one the model knows, or without one the
    /// one the browser names (and makes, if the frame has none yet).
    async fn world_of(
        &self,
        tab: TabId,
        frame: &Arc<str>,
        session: &SessionId,
        known: Option<ExecutionContextId>,
    ) -> Result<ExecutionContextId, ApiError> {
        if let Some(world) = known {
            return Ok(world);
        }
        let ask = CreateIsolatedWorld {
            frame_id: frame,
            world_name: WORLD,
        };
        let world = self
            .page_call(tab, self.cdp.call(Some(session), &ask))
            .await
            .map_err(|halt| self.halted(tab, halt))?
            .execution_context_id;
        let mut state = self.inner.lock();
        if let Some(frame) = state
            .tabs
            .get_mut(&tab)
            .and_then(|tab| tab.frames.get_mut(frame))
            && frame.session == *session
        {
            frame.world = Some(world);
        }
        Ok(world)
    }

    /// A handle on a DOM node in the world of the page script, or `None` when the node is gone.
    /// A world the browser no longer has is asked for anew once.
    async fn resolve(
        &self,
        tab: TabId,
        frame: &Arc<str>,
        session: &SessionId,
        mut known: Option<ExecutionContextId>,
        node: BackendNodeId,
    ) -> Result<Option<(ExecutionContextId, String)>, ApiError> {
        for attempt in 0..2 {
            let world = self.world_of(tab, frame, session, known).await?;
            let resolve = ResolveNode {
                backend_node_id: node,
                execution_context_id: world,
                object_group: HANDLES,
            };
            match self
                .page_call(tab, self.cdp.call(Some(session), &resolve))
                .await
            {
                Ok(resolved) => return Ok(resolved.object.object_id.map(|object| (world, object))),
                Err(Halt::Cdp(CdpError::Protocol { message, .. }))
                    if message.contains("No node") =>
                {
                    return Ok(None);
                }
                Err(Halt::Cdp(CdpError::Protocol { message, .. })) if attempt == 0 => {
                    tracing::debug!(message, "DOM.resolveNode; asking for the world again");
                    known = None;
                }
                Err(halt) => return Err(self.halted(tab, halt)),
            }
        }
        Ok(None)
    }

    /// The element a ref is bound to, or `None` when its node is gone from the document.
    async fn handle(
        &self,
        tab: TabId,
        target: Ref,
        binding: &Binding,
    ) -> Result<Option<Element>, ApiError> {
        let (session, known) = self.site_of(target, binding)?;
        let resolved = self
            .resolve(tab, &binding.frame, &session, known, binding.node)
            .await?;
        Ok(resolved.map(|(world, object)| Element {
            target,
            binding: binding.clone(),
            site: Site {
                frame: Arc::clone(&binding.frame),
                session,
                world,
            },
            object,
            named: None,
        }))
    }

    /// Runs a helper of the page script: on the object `on`, or without one on the page of
    /// `site` as a whole. The answer comes as JSON, or with `as_handle` as a handle.
    async fn helper(
        &self,
        tab: TabId,
        site: &Site,
        on: Option<&str>,
        helper: &str,
        arguments: &[CallArgument<'_>],
        as_handle: bool,
    ) -> Result<RemoteObject, ApiError> {
        let declaration = declaration(helper);
        let mut world = site.world;
        for attempt in 0..2 {
            let call = CallFunctionOn {
                function_declaration: &declaration,
                object_id: on,
                execution_context_id: on.is_none().then_some(world),
                arguments,
                return_by_value: !as_handle,
                await_promise: false,
                object_group: as_handle.then_some(HANDLES),
            };
            let evaluated = match self
                .page_call(tab, self.cdp.call(Some(&site.session), &call))
                .await
            {
                Ok(evaluated) => evaluated,
                // The world went with its document and the model has not heard yet.
                Err(Halt::Cdp(CdpError::Protocol { .. })) if attempt == 0 && on.is_none() => {
                    world = self.world_of(tab, &site.frame, &site.session, None).await?;
                    continue;
                }
                Err(halt) => return Err(self.halted(tab, halt)),
            };
            let Some(exception) = evaluated.exception_details else {
                return Ok(evaluated.result);
            };
            let said = exception
                .exception
                .and_then(|exception| exception.description)
                .unwrap_or(exception.text);
            if attempt == 0 && said.contains("of undefined") {
                // The world has no page script: one made by name for a document that was
                // there before the driver. Put it in and ask again.
                let install = CallFunctionOn {
                    function_declaration: INSTALL,
                    object_id: None,
                    execution_context_id: Some(world),
                    arguments: &[],
                    return_by_value: true,
                    await_promise: false,
                    object_group: None,
                };
                self.page_call(tab, self.cdp.call(Some(&site.session), &install))
                    .await
                    .map_err(|halt| self.halted(tab, halt))?;
                continue;
            }
            let said = said.lines().next().unwrap_or_default();
            return Err(ApiError::new(
                ErrorCode::Internal,
                format!("the page script failed in {helper}: {said}"),
            ));
        }
        Err(ApiError::new(
            ErrorCode::Internal,
            format!("the page script could not run {helper}"),
        ))
    }

    /// Asks the page script about an element that is known to be there.
    pub(crate) async fn on<T: DeserializeOwned>(
        &self,
        tab: TabId,
        element: &Element,
        helper: &str,
        arguments: &[serde_json::Value],
    ) -> Result<T, Stop> {
        let arguments: Vec<CallArgument<'_>> =
            arguments.iter().cloned().map(CallArgument::Value).collect();
        let answer = self
            .helper(
                tab,
                &element.site,
                Some(&element.object),
                helper,
                &arguments,
                false,
            )
            .await?;
        Ok(value_of(helper, &answer)?)
    }

    /// Asks the page script about the tab's page as a whole.
    pub(crate) async fn on_page<T: DeserializeOwned>(
        &self,
        tab: TabId,
        helper: &str,
        arguments: &[serde_json::Value],
    ) -> Result<T, Stop> {
        let (frame, session, known) = {
            let state = self.inner.lock();
            let tab_state = state.tabs.get(&tab).ok_or_else(|| tab_gone(tab))?;
            let main = tab_state.main_frame().ok_or_else(|| tab_gone(tab))?;
            (
                Arc::clone(&tab_state.main),
                main.session.clone(),
                main.world,
            )
        };
        let world = self.world_of(tab, &frame, &session, known).await?;
        let site = Site {
            frame,
            session,
            world,
        };
        let arguments: Vec<CallArgument<'_>> =
            arguments.iter().cloned().map(CallArgument::Value).collect();
        let answer = self
            .helper(tab, &site, None, helper, &arguments, false)
            .await?;
        Ok(value_of(helper, &answer)?)
    }

    /// Finds the element `target` names and asks the page script `helper` about it. When the
    /// element is gone from its document and exactly one other element has its name and a
    /// compatible role, that one is taken in its place and the receipt says so.
    pub(crate) async fn asked<T: DeserializeOwned>(
        &self,
        tab: TabId,
        target: Ref,
        helper: &str,
        arguments: &[serde_json::Value],
    ) -> Result<(Element, T, Option<Receipt>), Stop> {
        let mut binding = self.inner.lock().refs.resolve(target, tab)?.clone();
        let mut named = target;
        let mut rebound = None;
        loop {
            // The node is there and is no longer what the ref was issued for.
            let mut replaced = false;
            if let Some(mut element) = self.handle(tab, named, &binding).await? {
                let arguments: Vec<CallArgument<'_>> =
                    arguments.iter().cloned().map(CallArgument::Value).collect();
                let asked = self.helper(
                    tab,
                    &element.site,
                    Some(&element.object),
                    helper,
                    &arguments,
                    false,
                );
                // Sent together: the page script's answer and the browser's own name for
                // the node, the same source the ref's name came from.
                let node = element.binding.node;
                let (answer, seen) =
                    tokio::join!(asked, self.seen(tab, &element.site.session, node));
                let answer = answer?;
                let raw = answer.value.as_deref().map_or("null", RawValue::get);
                let gone = serde_json::from_str::<Gone>(raw).is_ok_and(|gone| gone.gone);
                if !gone {
                    // A text field this call has acted on already is the same field under
                    // the name it has now: the step before gave it the focus, and its name
                    // changed with that.
                    let same_field = seen.as_ref().is_some_and(|seen| {
                        seen.is_the_field_renamed(&binding) && self.has_found(&binding)
                    });
                    if same_field || !seen.as_ref().is_some_and(|seen| seen.replaces(&binding)) {
                        // The guard reads the whole of the name the element has: the one
                        // the ref stands for, or the one the field has taken since.
                        element.named = seen
                            .filter(|seen| same_field || same_name(&binding.name, &seen.name))
                            .map(|seen| seen.whole)
                            .filter(|whole| !whole.is_empty() && !binding.name.contains(HIDDEN));
                        self.found
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .push((binding.doc, binding.node));
                        return Ok((element, value_of(helper, &answer)?, rebound));
                    }
                    replaced = true;
                }
            }
            if rebound.is_some() {
                return Err(ApiError::new(
                    ErrorCode::NotFound,
                    format!("{} is no longer on the page", described(named, &binding)),
                )
                .into());
            }
            let (to, bound) = self.rebind(tab, target, &binding, replaced).await?;
            rebound = Some(Receipt::Rebound { from: target, to });
            named = to;
            binding = bound;
        }
    }

    /// Whether a step of this call has found the element `binding` names before.
    fn has_found(&self, binding: &Binding) -> bool {
        self.found
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(&(binding.doc, binding.node))
    }

    /// What the browser's accessibility tree says the element is now. `None` when it has no
    /// say: the node is not exposed, or the browser did not answer in a way that can be read.
    async fn seen(&self, tab: TabId, session: &SessionId, at: BackendNodeId) -> Option<Seen> {
        let ask = GetPartialAxTree {
            backend_node_id: at,
            fetch_relatives: false,
        };
        let call = self
            .cdp
            .call_raw(Some(session), GetPartialAxTree::METHOD, &ask);
        let reply = match self.page_call(tab, call).await {
            Ok(reply) => reply,
            Err(halt) => {
                tracing::trace!(?halt, "Accessibility.getPartialAXTree");
                return None;
            }
        };
        let tree: AxTree<'_> = reply.decode().ok()?;
        let node = tree
            .nodes
            .iter()
            .find(|node| !node.ignored && node.backend_dom_node_id == Some(at))?;
        let role = node.role.as_ref().and_then(|role| role.text())?;
        let name = node.name.as_ref().and_then(|name| name.text());
        Some(Seen {
            role: outline_role(role),
            name: clean(name.unwrap_or_default()),
            whole: both_ends(name.unwrap_or_default().trim(), WHOLE_NAME_CHARS),
        })
    }

    /// The element `target` names and what a step needs to know about it before it acts.
    /// With `judged`, also what the approval guard reads of it: for a step the guard judges
    /// by words (a click, a tick, a choice). `option` is the option a `select` names.
    pub(crate) async fn shaped(
        &self,
        tab: TabId,
        target: Ref,
        judged: bool,
        option: Option<&str>,
    ) -> Result<(Element, Shape, Option<Receipt>), Stop> {
        self.asked(tab, target, "state", &[json!(judged), json!(option)])
            .await
    }

    /// Looks for the element that took the place of one that is gone, or that was `replaced`
    /// by something else than the ref was issued for: in the same document, with the same
    /// name and a compatible role, and the only such one.
    async fn rebind(
        &self,
        tab: TabId,
        target: Ref,
        binding: &Binding,
        replaced: bool,
    ) -> Result<(Ref, Binding), ApiError> {
        let capture = match self.inner.capture(tab, self.cancel, self.deadline).await? {
            Captured::Page(capture) => capture,
            Captured::Loading(url) => return Err(still_loading(tab, &url)),
            Captured::Dialog => {
                let state = self.inner.lock();
                return Err(
                    match state.tabs.get(&tab).and_then(|tab| tab.dialog.as_ref()) {
                        Some(dialog) => dialog_open(tab, &dialog.open),
                        None => tab_gone(tab),
                    },
                );
            }
        };
        let what = described(target, binding);
        let found = {
            let tree = &capture.tree;
            let same_document = |frame: u16| {
                tree.frames
                    .get(usize::from(frame))
                    .is_some_and(|frame| frame.doc == binding.doc)
            };
            // A node that shows something else is a ref to what is gone; a node that left its
            // document is something not found there. What the node shows now is said in the
            // outline's words, which hold no secret value, not in the browser's.
            let (code, gone) = if replaced {
                let now = tree
                    .nodes
                    .iter()
                    .find(|node| node.backend == binding.node && same_document(node.frame))
                    // A capture that still has the node as the ref knew it says nothing new.
                    .filter(|node| {
                        *node.role != *binding.role || bound_name(&node.name) != &*binding.name
                    })
                    .map(|node| match &*node.name {
                        "" => node.role.to_string(),
                        name => format!("{} {}", node.role, Quoted(&cut(name, 80))),
                    });
                let now = now.as_deref().unwrap_or("something else");
                (
                    ErrorCode::StaleRef,
                    format!("{what} is now {now}: the page put something else in its place"),
                )
            } else {
                (
                    ErrorCode::NotFound,
                    format!("{what} is no longer on the page"),
                )
            };
            if tree.frames.iter().any(|frame| frame.doc == binding.doc) {
                let mut alike = tree.nodes.iter().filter(|node| {
                    node.has(flag::REFABLE)
                        && same_document(node.frame)
                        && node.backend != binding.node
                        && !binding.name.is_empty()
                        && bound_name(&node.name) == &*binding.name
                        && compatible(&binding.role, &node.role)
                });
                match (alike.next(), alike.next()) {
                    (Some(node), None) => Ok(snapshot::binding(tab, tree, node)),
                    (None, _) => Err(ApiError::new(code, gone)),
                    (Some(_), Some(_)) => Err(ApiError::new(
                        code,
                        format!("{gone}, and more than one element has its name now"),
                    )),
                }
            } else {
                Err(ApiError::new(
                    ErrorCode::StaleRef,
                    format!("{target} belongs to a document that is gone"),
                ))
            }
        };
        self.inner.keep_capture(tab, *capture);
        let bound = found?;
        let to = self.inner.lock().refs.issue(bound.clone());
        Ok((to, bound))
    }

    /// Whether a person could act on the element at all.
    pub(crate) fn usable(element: &Element, shape: &Shape) -> Result<(), Stop> {
        let what = element.what();
        if shape.disabled {
            return Err(ApiError::new(ErrorCode::Disabled, format!("{what} is disabled")).into());
        }
        if !shape.shown {
            return Err(ApiError::new(
                ErrorCode::NotVisible,
                format!("{what} is not shown on the page"),
            )
            .into());
        }
        Ok(())
    }

    /// Brings the element into view if it is not, as a person could (see [`Self::reveal`]).
    pub(crate) async fn show(&self, tab: TabId, element: &Element) {
        let shown = self
            .reveal(
                tab,
                &element.site,
                &element.object,
                false,
                true,
                &mut Vec::new(),
            )
            .await;
        if let Err(error) = shown {
            tracing::trace!(?error, "reveal");
        }
    }

    /// Brings the element to the middle of every box around it that a person can scroll.
    pub(crate) async fn center(&self, tab: TabId, element: &Element) -> Result<(), ApiError> {
        let (site, object) = (&element.site, &element.object);
        self.reveal(tab, site, object, true, true, &mut Vec::new())
            .await
    }

    /// Brings `object`, a node of the document of `site`, into view the way a person could
    /// (`reveal()` of the page script): only boxes a person can scroll move, never one with
    /// `overflow: hidden`. Then the frames around that document, out to the top page, each
    /// with the part of it the target is in. With `middle`, to the middle of every box that
    /// scrolls; else only where the target is not wholly in view. `fresh` begins the step's
    /// list of what moved in each document. The documents in which something moved are
    /// added to `moved`, for [`Self::unreveal`].
    async fn reveal(
        &self,
        tab: TabId,
        site: &Site,
        object: &str,
        middle: bool,
        fresh: bool,
        moved: &mut Vec<Site>,
    ) -> Result<(), ApiError> {
        let mut site = site.clone();
        let mut object = object.to_owned();
        let mut part = serde_json::Value::Null;
        for _ in 0..REVEAL_DEPTH {
            let arguments = [
                CallArgument::Value(json!(middle)),
                CallArgument::Value(json!(fresh)),
                CallArgument::Value(part),
            ];
            let answer = self
                .helper(tab, &site, Some(&object), "reveal", &arguments, false)
                .await?;
            // An element that is gone, or a page script that answers otherwise: nothing more
            // to bring into view.
            let Ok(Some(revealed)) = value_of::<Option<Revealed>>("reveal", &answer) else {
                break;
            };
            let same = |other: &Site| other.frame == site.frame && other.session == site.session;
            if revealed.moved && !moved.iter().any(same) {
                moved.push(site.clone());
            }
            // The frame element that holds this document, in the document around it.
            let around = {
                let state = self.inner.lock();
                let tab_state = state.tabs.get(&tab).ok_or_else(|| tab_gone(tab))?;
                tab_state
                    .frames
                    .get(&site.frame)
                    .and_then(|frame| frame.parent.clone())
                    .and_then(|parent| {
                        let frame = tab_state.frames.get(&parent)?;
                        Some((parent, frame.session.clone(), frame.world))
                    })
            };
            let (Some((parent, session, known)), Some(at)) = (around, revealed.at) else {
                break;
            };
            let ask = GetFrameOwner {
                frame_id: &site.frame,
            };
            let owner = match self
                .page_call(tab, self.cdp.call(Some(&session), &ask))
                .await
            {
                Ok(owner) => owner.backend_node_id,
                // The frame left its parent since.
                Err(Halt::Cdp(CdpError::Protocol { .. })) => break,
                Err(halt) => return Err(self.halted(tab, halt)),
            };
            let Some((world, handle)) = self.resolve(tab, &parent, &session, known, owner).await?
            else {
                break;
            };
            site = Site {
                frame: parent,
                session,
                world,
            };
            object = handle;
            part = json!(at);
        }
        Ok(())
    }

    /// Puts back what [`Self::reveal`] moved in the documents of `moved` since its last
    /// `fresh`: a step that fails leaves no scroll behind.
    pub(crate) async fn unreveal(&self, tab: TabId, moved: &[Site]) {
        // Nothing is sent to a page a person has now.
        if moved.is_empty() || self.still_ours().is_err() {
            return;
        }
        for site in moved.iter().rev() {
            if let Err(error) = self.helper(tab, site, None, "unreveal", &[], false).await {
                tracing::debug!(?error, "unreveal");
            }
        }
    }

    /// The box of what an element without a box of its own shows: a wrapper of no size around
    /// something placed outside it, as a map's marker is. A click there is a click inside the
    /// element. With `show` that part is brought into view first, and what moved for it is
    /// added there. `None` when nothing inside the element has a box either.
    async fn part(
        &self,
        tab: TabId,
        element: &Element,
        show: Option<&mut Vec<Site>>,
    ) -> Result<Option<[f64; 8]>, ApiError> {
        let site = &element.site;
        let part = self
            .helper(tab, site, Some(&element.object), "part", &[], true)
            .await?;
        let Some(object) = part.object_id.as_deref() else {
            return Ok(None);
        };
        if let Some(moved) = show {
            self.reveal(tab, site, object, false, false, moved).await?;
        }
        let describe = DescribeNode { object_id: object };
        let node = match self
            .page_call(tab, self.cdp.call(Some(&site.session), &describe))
            .await
        {
            Ok(described) => described.node.backend_node_id,
            // Gone since the page script found it.
            Err(Halt::Cdp(CdpError::Protocol { .. })) => return Ok(None),
            Err(halt) => return Err(self.halted(tab, halt)),
        };
        self.quad(tab, &site.session, node).await
    }

    /// The first box of a node that has an area, in the viewport of its session.
    async fn quad(
        &self,
        tab: TabId,
        session: &SessionId,
        node: BackendNodeId,
    ) -> Result<Option<[f64; 8]>, ApiError> {
        let ask = GetContentQuads {
            backend_node_id: node,
        };
        match self
            .page_call(tab, self.cdp.call(Some(session), &ask))
            .await
        {
            Ok(boxes) => Ok(boxes.quads.into_iter().find(|quad| area(quad) >= MIN_AREA)),
            // A node without a box: not drawn.
            Err(Halt::Cdp(CdpError::Protocol { .. })) => Ok(None),
            Err(halt) => Err(self.halted(tab, halt)),
        }
    }

    /// Where a session's root frame is scrolled to and how large its viewport is. Asked once
    /// per session for the points of one look at an element.
    async fn view_of(
        &self,
        tab: TabId,
        session: &SessionId,
        views: &mut Vec<(SessionId, LayoutViewport)>,
    ) -> Result<LayoutViewport, ApiError> {
        if let Some((_, view)) = views.iter().find(|(known, _)| known == session) {
            return Ok(*view);
        }
        let view = self
            .page_call(tab, self.cdp.call(Some(session), &GetLayoutMetrics {}))
            .await
            .map_err(|halt| self.halted(tab, halt))?
            .css_layout_viewport;
        views.push((session.clone(), view));
        Ok(view)
    }

    /// The node a click at a point of a session's viewport would reach, or `None` when the
    /// point is outside that viewport.
    async fn hit(
        &self,
        tab: TabId,
        session: &SessionId,
        at: Point,
        views: &mut Vec<(SessionId, LayoutViewport)>,
    ) -> Result<Option<NodeForLocation>, ApiError> {
        let view = self.view_of(tab, session, views).await?;
        let inside =
            (0.0..view.client_width).contains(&at.x) && (0.0..view.client_height).contains(&at.y);
        if !inside {
            return Ok(None);
        }
        // The browser wants the point in the document, not in the viewport.
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a pixel of the page, rounded"
        )]
        let ask = GetNodeForLocation {
            x: (at.x + view.page_x).round() as i32,
            y: (at.y + view.page_y).round() as i32,
            include_user_agent_shadow_dom: false,
            ignore_pointer_events_none: false,
        };
        match self
            .page_call(tab, self.cdp.call(Some(session), &ask))
            .await
        {
            Ok(hit) => Ok(Some(hit)),
            // Nothing is there.
            Err(Halt::Cdp(CdpError::Protocol { .. })) => Ok(None),
            Err(halt) => Err(self.halted(tab, halt)),
        }
    }

    /// The point of the element a click reaches, in the tab's viewport: brings the element
    /// into view as a person could, then tries points of its box until one is not covered.
    /// Errors: `not_visible` when it has no box in view, `obscured` when every point tried is
    /// covered. The documents in which something was scrolled for it are added to `moved`:
    /// the caller puts them back with [`Self::unreveal`] when the step stops before input.
    pub(crate) async fn point(
        &self,
        tab: TabId,
        element: &Element,
        shape: &Shape,
        moved: &mut Vec<Site>,
    ) -> Result<Reached, Stop> {
        let what = element.what();
        let mut covered: Option<Covering> = None;
        let mut has_box = false;
        for round in 0..2 {
            // The second time, to the middle of what scrolls: under something that stays
            // put, such as a header, the middle of the view may be free.
            let (site, object) = (&element.site, &element.object);
            self.reveal(tab, site, object, round == 1, round == 0, moved)
                .await?;
            let own = self
                .quad(tab, &element.site.session, element.binding.node)
                .await?;
            let quad = match own {
                Some(quad) => Some(quad),
                None => {
                    self.part(tab, element, (round == 0).then_some(&mut *moved))
                        .await?
                }
            };
            let Some(quad) = quad else {
                break;
            };
            has_box = true;
            // Nothing scrolls while the points of this round are tried.
            let mut views = Vec::new();
            for at in candidates(&quad) {
                match self.probe(tab, element, at, &mut views).await? {
                    Probe::Reached(mut reached) => {
                        self.drawn(tab, element).await?;
                        // The element itself was hit: what a press on it works was asked
                        // with its state.
                        reached.other |= reached.own && shape.other;
                        return Ok(reached);
                    }
                    Probe::Covered(covering) => covered = covered.or(Some(covering)),
                    Probe::Outside => {}
                }
            }
        }
        let error = match covered {
            Some(covering) => ApiError::new(
                ErrorCode::Obscured,
                format!("{what} is covered by {}", covering.in_words()),
            ),
            None if !has_box && shape.tag == "option" => ApiError::new(
                ErrorCode::NotVisible,
                format!("{what} is an option of a native select; use a select step on the select"),
            ),
            None if !has_box => ApiError::new(
                ErrorCode::NotVisible,
                format!("{what} has no area to click{}", scrolled(moved)),
            ),
            None => ApiError::new(
                ErrorCode::NotVisible,
                format!("{what} is outside the part of the page that can be scrolled into view"),
            ),
        };
        Err(error.into())
    }

    /// Lets the tab draw before input goes to an element in a frame of another process. The
    /// browser hands a press to the frame it last drew under the point; when the page was
    /// just scrolled to show the element, that can be where the frame was before, and the
    /// press goes to the page around it and is lost. It happens when the next frame is held
    /// back, as it is while a picture of the screen is taken (measured: 3 of 10 clicks
    /// arrived). An element of the tab's own process needs no such wait: its page gets the
    /// press wherever the frames are.
    async fn drawn(&self, tab: TabId, element: &Element) -> Result<(), Stop> {
        let (frame, session, known) = {
            let state = self.inner.lock();
            let tab_state = state.tabs.get(&tab).ok_or_else(|| tab_gone(tab))?;
            let main = tab_state.main_frame().ok_or_else(|| tab_gone(tab))?;
            (
                Arc::clone(&tab_state.main),
                main.session.clone(),
                main.world,
            )
        };
        if element.site.session == session {
            return Ok(());
        }
        let world = self.world_of(tab, &frame, &session, known).await?;
        let declaration = declaration("drawn");
        let wait = CallFunctionOn {
            function_declaration: &declaration,
            object_id: None,
            execution_context_id: Some(world),
            arguments: &[],
            return_by_value: true,
            await_promise: true,
            object_group: None,
        };
        match self
            .page_call(tab, self.cdp.call(Some(&session), &wait))
            .await
        {
            // A world that went with its document: the step's own checks say what became of
            // the page.
            Ok(_) | Err(Halt::Cdp(CdpError::Protocol { .. })) => Ok(()),
            Err(halt) => Err(self.halted(tab, halt).into()),
        }
    }

    /// Whether a click at `at`, a point of the viewport of the element's session, reaches the
    /// element; and if so where that is in the tab's viewport.
    async fn probe(
        &self,
        tab: TabId,
        element: &Element,
        at: Point,
        views: &mut Vec<(SessionId, LayoutViewport)>,
    ) -> Result<Probe, ApiError> {
        let site = &element.site;
        let Some(hit) = self.hit(tab, &site.session, at, views).await? else {
            return Ok(Probe::Outside);
        };
        let same_document = *hit.frame_id == *site.frame;
        let own = same_document && hit.backend_node_id == element.binding.node;
        // A frame element: the click goes to whatever is there in the frame it holds.
        let mut other = !same_document;
        if same_document && hit.backend_node_id != element.binding.node {
            // Something else of the same document: part of the element, its label, or a cover.
            let resolved = self
                .resolve(
                    tab,
                    &site.frame,
                    &site.session,
                    Some(site.world),
                    hit.backend_node_id,
                )
                .await?;
            let Some((_, object)) = resolved else {
                return Ok(Probe::Outside);
            };
            let arguments = [CallArgument::ObjectId(&object)];
            let answer = self
                .helper(
                    tab,
                    site,
                    Some(&element.object),
                    "reaches",
                    &arguments,
                    false,
                )
                .await?;
            let reach: Reach = value_of("reaches", &answer)?;
            if !reach.ok {
                let covering = self
                    .covering(tab, &hit.frame_id, hit.backend_node_id, reach.cover)
                    .await;
                return Ok(Probe::Covered(covering));
            }
            other = reach.other;
        } else if !same_document && &*element.binding.role != "iframe" {
            // A frame laid over the element, or the page around the element's frame.
            return Ok(Probe::Covered(
                self.covering(tab, &hit.frame_id, hit.backend_node_id, None)
                    .await,
            ));
        }
        // Up through the frames of other processes: each is a box in its parent's viewport,
        // and the parent must not have laid anything over the point either.
        let mut point = at;
        let mut frame = Arc::clone(&site.frame);
        while let Some(boundary) = self.boundary(tab, &frame) {
            let owner = if let Some(owner) = boundary.owner {
                owner
            } else {
                let ask = GetFrameOwner {
                    frame_id: &boundary.root,
                };
                self.page_call(tab, self.cdp.call(Some(&boundary.parent_session), &ask))
                    .await
                    .map_err(|halt| self.halted(tab, halt))?
                    .backend_node_id
            };
            let Some(quad) = self.quad(tab, &boundary.parent_session, owner).await? else {
                return Ok(Probe::Outside);
            };
            point = Point {
                x: point.x + quad[0],
                y: point.y + quad[1],
            };
            match self
                .hit(tab, &boundary.parent_session, point, views)
                .await?
            {
                None => return Ok(Probe::Outside),
                Some(hit) if hit.backend_node_id == owner => {}
                Some(hit) => {
                    return Ok(Probe::Covered(
                        self.covering(tab, &hit.frame_id, hit.backend_node_id, None)
                            .await,
                    ));
                }
            }
            frame = boundary.parent;
        }
        Ok(Probe::Reached(Reached {
            point,
            at,
            hit: hit.backend_node_id,
            hit_frame: hit.frame_id,
            own,
            other,
        }))
    }

    /// The element a press at `reached` works, when that is another one than the step
    /// named, with what the guard reads of it: the button around a named image, the button
    /// in the middle of a card, what is under the point in the frame a frame element holds.
    /// It is named as refs are named. The guard judges what is activated, not what was named.
    pub(crate) async fn worked(
        &self,
        tab: TabId,
        element: &Element,
        reached: &Reached,
    ) -> Result<Option<(Element, Shape)>, Stop> {
        if !reached.other {
            return Ok(None);
        }
        self.activated_element(tab, Some(element), &reached.hit_frame, reached.hit)
            .await
    }

    async fn activated_element(
        &self,
        tab: TabId,
        original: Option<&Element>,
        hit_frame: &str,
        backend: BackendNodeId,
    ) -> Result<Option<(Element, Shape)>, Stop> {
        let moved = || original.map_or_else(|| crate::picture::changed().into(), moved_under);
        let known = {
            let state = self.inner.lock();
            let tab = state.tabs.get(&tab).ok_or_else(|| tab_gone(tab))?;
            tab.frames.get_key_value(hit_frame).map(|(id, frame)| {
                (
                    Arc::clone(id),
                    frame.session.clone(),
                    frame.world,
                    frame.doc,
                )
            })
        };
        let Some((frame, session, world, doc)) = known else {
            return Err(moved());
        };
        let Some((world, hit)) = self.resolve(tab, &frame, &session, world, backend).await? else {
            return Err(moved());
        };
        let site = Site {
            frame: Arc::clone(&frame),
            session,
            world,
        };
        let acts = self
            .helper(tab, &site, Some(&hit), "acts", &[], true)
            .await?;
        let Some(object) = acts.object_id else {
            return Ok(None);
        };
        let describe = DescribeNode { object_id: &object };
        let node = self
            .page_call(tab, self.cdp.call(Some(&site.session), &describe))
            .await
            .map_err(|halt| self.halted(tab, halt))?
            .node
            .backend_node_id;
        if original
            .is_some_and(|element| node == element.binding.node && *frame == *element.binding.frame)
        {
            return Ok(None);
        }
        let judged = [CallArgument::Value(json!(true))];
        let state = self.helper(tab, &site, Some(&object), "state", &judged, false);
        let (state, seen) = tokio::join!(state, self.seen(tab, &site.session, node));
        let shape: Shape = value_of("state", &state?)?;
        let (role, name) = named(seen, &shape.role, &shape.name);
        let binding = Binding {
            tab,
            frame,
            doc,
            node,
            role: role.into(),
            name: bound_name(&name).into(),
        };
        let worked = Element {
            target: original.map_or_else(
                || self.inner.lock().refs.issue(binding.clone()),
                |element| element.target,
            ),
            binding,
            site,
            object,
            named: Some(name),
        };
        Ok(Some((worked, shape)))
    }

    /// Looks once more at what is under the point, before the mouse goes there and again
    /// once it is there: the browser must still find the judged element (`worked`, or else
    /// the step's own). The guard was told of one element, so a page that has put another
    /// under the point since gets no click: a cover (a late banner, a frame that mounted, an
    /// overlay that the hover brought) is answered `obscured` and named, as a cover found
    /// before is; a target that is gone, or whose press now works another element, is
    /// `page_changed`.
    pub(crate) async fn still_under(
        &self,
        tab: TabId,
        element: &Element,
        worked: Option<&Element>,
        reached: &Reached,
    ) -> Result<(), Stop> {
        let mut views = Vec::new();
        let hit = self
            .hit(tab, &element.site.session, reached.at, &mut views)
            .await?;
        let Some(hit) = hit else {
            return Err(moved_under(element));
        };
        if hit.backend_node_id == reached.hit && hit.frame_id == reached.hit_frame {
            return Ok(());
        }
        // Another node, which may still be part of the judged element.
        let judged = worked.unwrap_or(element);
        if *hit.frame_id != *judged.site.frame {
            // A frame laid over the point.
            let covering = self
                .covering(tab, &hit.frame_id, hit.backend_node_id, None)
                .await;
            return Err(covered(element, &covering));
        }
        let resolved = self
            .resolve(
                tab,
                &judged.site.frame,
                &judged.site.session,
                Some(judged.site.world),
                hit.backend_node_id,
            )
            .await?;
        let Some((_, object)) = resolved else {
            return Err(moved_under(element));
        };
        let arguments = [CallArgument::ObjectId(&object)];
        let answer = self
            .helper(
                tab,
                &judged.site,
                Some(&judged.object),
                "reaches",
                &arguments,
                false,
            )
            .await?;
        let reach: Reach = value_of("reaches", &answer)?;
        match reach {
            Reach {
                ok: true,
                other: false,
                ..
            } => Ok(()),
            Reach {
                ok: false,
                cover: Some(cover),
                ..
            } if cover.tag != "nothing" => {
                let covering = self
                    .covering(tab, &hit.frame_id, hit.backend_node_id, Some(cover))
                    .await;
                Err(covered(element, &covering))
            }
            _ => Err(moved_under(element)),
        }
    }

    /// Whether the focus is still where the guard was told it is, right before a key goes
    /// there: on `focus`, or without one on the page as a whole. A page that moved the focus
    /// since gets no key.
    pub(crate) async fn still_focused(
        &self,
        tab: TabId,
        focus: Option<&Focus>,
    ) -> Result<(), Stop> {
        let main = {
            let state = self.inner.lock();
            Arc::clone(&state.tabs.get(&tab).ok_or_else(|| tab_gone(tab))?.main)
        };
        let same = match focus {
            // In the tab's own document one look says it.
            Some(focus) if focus.site.frame == main => {
                let answer = self
                    .helper(tab, &focus.site, Some(&focus.object), "focusIs", &[], false)
                    .await?;
                value_of::<bool>("focusIs", &answer)?
            }
            // In a frame: the way to it is walked again, because a frame's document keeps
            // its own focused element while the focus is somewhere else on the page.
            Some(focus) => self.focus_node(tab).await?.is_some_and(|now| {
                now.site.frame == focus.site.frame && now.node == focus.binding.node
            }),
            None => self.on_page::<bool>(tab, "focusIs", &[]).await?,
        };
        if same {
            return Ok(());
        }
        let was = focus.map_or_else(|| "the page as a whole".to_owned(), Focus::what);
        Err(ApiError::new(
            ErrorCode::PageChanged,
            format!("the focus moved away from {was} while the step was checked; no key was sent"),
        )
        .into())
    }

    /// The step from the process of `frame` to the process of the frame around it, or `None`
    /// when `frame` is in the tab's own process.
    fn boundary(&self, tab: TabId, frame: &Arc<str>) -> Option<Boundary> {
        let state = self.inner.lock();
        let tab = state.tabs.get(&tab)?;
        let session = &tab.frames.get(frame)?.session;
        if *session == tab.session {
            return None;
        }
        let mut root = Arc::clone(frame);
        loop {
            let parent = tab.frames.get(&root)?.parent.clone()?;
            let around = tab.frames.get(&parent)?;
            if around.session == *session {
                root = parent;
            } else {
                return Some(Boundary {
                    owner: tab.frames.get(&root)?.owner,
                    root,
                    parent,
                    parent_session: around.session.clone(),
                });
            }
        }
    }

    /// What the node `node` of the frame `frame` is, as the thing in the way: asked of the
    /// page script, and matched to a ref if a snapshot gave the named element one. A cover
    /// that cannot be asked about is still a cover.
    async fn covering(
        &self,
        tab: TabId,
        frame: &str,
        node: BackendNodeId,
        known: Option<Cover>,
    ) -> Covering {
        let found = async {
            let (frame, session, world, doc) = {
                let state = self.inner.lock();
                let tab = state.tabs.get(&tab)?;
                let (id, frame) = tab.frames.get_key_value(frame)?;
                (
                    Arc::clone(id),
                    frame.session.clone(),
                    frame.world,
                    frame.doc,
                )
            };
            let (world, object) = self
                .resolve(tab, &frame, &session, world, node)
                .await
                .ok()??;
            let site = Site {
                frame,
                session,
                world,
            };
            let cover = if let Some(cover) = known {
                cover
            } else {
                let answer = self
                    .helper(tab, &site, Some(&object), "cover", &[], false)
                    .await
                    .ok()?;
                value_of("cover", &answer).ok()?
            };
            let named = async {
                let named = self
                    .helper(tab, &site, Some(&object), "coverNamed", &[], true)
                    .await
                    .ok()?;
                let describe = DescribeNode {
                    object_id: named.object_id.as_deref()?,
                };
                let described = self
                    .page_call(tab, self.cdp.call(Some(&site.session), &describe))
                    .await
                    .ok()?;
                self.inner
                    .lock()
                    .refs
                    .of(doc, described.node.backend_node_id)
            };
            Some(Covering {
                named: named.await,
                cover,
            })
        };
        found.await.unwrap_or_else(Covering::unknown)
    }

    /// What an input command's answer means: `true` when the page took the input and answered,
    /// `false` when it opened a dialog or closed its tab on it, which also means it took it.
    /// Input goes to the tab's own session, so a session that detached is the tab closing.
    fn took<T>(&self, tab: TabId, sent: Result<T, Halt>) -> Result<bool, Stop> {
        match sent {
            Ok(_) => Ok(true),
            Err(Halt::Dialog | Halt::Closed | Halt::Detached) => Ok(false),
            Err(halt) => Err(self.halted(tab, halt).into()),
        }
    }

    pub(crate) async fn pointer(
        &mut self,
        tab: TabId,
        number: usize,
        step: &nb_api::tools::Step,
    ) -> crate::act::Stepped {
        use crate::picture::changed;
        let nb_api::tools::Step::Pointer {
            snapshot_id,
            x,
            y,
            to,
        } = *step
        else {
            unreachable!()
        };
        let expected = self
            .inner
            .lock()
            .visual
            .clone()
            .filter(|s| s.id == snapshot_id)
            .ok_or_else(changed)?;
        if self.inner.visual(tab, snapshot_id).await?.0 != expected {
            return Err(changed().into());
        }
        let session = self.top_session(tab)?;
        let at = Point {
            x: f64::from(x),
            y: f64::from(y),
        };
        let hit = self
            .hit(tab, &session, at, &mut Vec::new())
            .await?
            .ok_or_else(changed)?;
        if self
            .inner
            .lock()
            .tabs
            .get(&tab)
            .is_none_or(|page| *page.main != hit.frame_id)
        {
            return Err(
                ApiError::new(ErrorCode::NotVisible, "use an element ref inside a frame").into(),
            );
        }
        let (element, shape) = self
            .activated_element(tab, None, &hit.frame_id, hit.backend_node_id)
            .await?
            .ok_or_else(changed)?;
        Self::usable(&element, &shape)?;
        if shape.secret || matches!(shape.tag.as_str(), "iframe" | "frame" | "object" | "embed") {
            return Err(ApiError::new(
                ErrorCode::DeniedByPolicy,
                "use a non-sensitive element in the top document",
            )
            .into());
        }
        let path = self
            .drag_path(tab, &session, &hit, (&shape, &element), [x, y], to)
            .await?;
        self.guard(Some(tab), number, step, Some(element.aim(&shape)))?;
        self.inner.lock().visual = None;
        if !self.mouse_to(tab, at).await? {
            return Err(changed().into());
        }
        self.check_pointer_hit(tab, &session, at, &hit, &element, &shape)
            .await?;
        self.still_ours()?;
        let begun = self.inner.begin(tab);
        if path.is_empty() {
            self.click_at(tab, at).await?;
        } else {
            self.drag(tab, at, &path).await?;
        }
        self.finish(
            tab,
            begun,
            Some(&element.site),
            Vec::new(),
            crate::act::Expect::Answer,
        )
        .await
    }

    /// A hover can change the active element or the form it submits.
    async fn check_pointer_hit(
        &self,
        tab: TabId,
        session: &SessionId,
        at: Point,
        hit: &NodeForLocation,
        element: &Element,
        shape: &Shape,
    ) -> Result<(), Stop> {
        use crate::picture::changed;
        let next = self
            .hit(tab, session, at, &mut Vec::new())
            .await?
            .ok_or_else(changed)?;
        if next.backend_node_id != hit.backend_node_id || next.frame_id != hit.frame_id {
            return Err(changed().into());
        }
        let (now, live) = self
            .activated_element(tab, None, &next.frame_id, next.backend_node_id)
            .await?
            .ok_or_else(changed)?;
        if now.binding.node != element.binding.node
            || now.binding.doc != element.binding.doc
            || now.binding.name != element.binding.name
            || now.binding.role != element.binding.role
            || live.download != shape.download
            || live.question != shape.question
            || live.context != shape.context
            || live.secret
            || live.href != shape.href
            || live.text != shape.text
            || live.kind != shape.kind
            || live.form != shape.form
        {
            return Err(changed().into());
        }
        Self::usable(&now, &live)?;
        Ok(())
    }

    async fn drag_path(
        &self,
        tab: TabId,
        session: &SessionId,
        hit: &NodeForLocation,
        element: (&Shape, &Element),
        [x, y]: [u32; 2],
        to: Option<[u32; 2]>,
    ) -> Result<Vec<Point>, Stop> {
        use crate::picture::changed;
        let mut path = Vec::new();
        if let Some([u, v]) = to {
            if element.0.tag != "canvas" || element.1.binding.node != hit.backend_node_id {
                return Err(ApiError::invalid_argument("drag requires a canvas").into());
            }
            let mut views = Vec::new();
            for i in 1..=12 {
                let pixel =
                    |a, b| f64::from(a) + (f64::from(b) - f64::from(a)) * f64::from(i) / 12.0;
                let point = Point {
                    x: pixel(x, u),
                    y: pixel(y, v),
                };
                let next = self
                    .hit(tab, session, point, &mut views)
                    .await?
                    .ok_or_else(changed)?;
                if next.backend_node_id != hit.backend_node_id || next.frame_id != hit.frame_id {
                    return Err(changed().into());
                }
                path.push(point);
            }
        }
        Ok(path)
    }

    async fn drag(&self, tab: TabId, start: Point, path: &[Point]) -> Result<(), Stop> {
        let session = self.top_session(tab)?;
        let mut last = start;
        let down = mouse_event(start, MouseEventType::MousePressed, "left", 1, 1);
        let mut sent = self
            .page_call(tab, self.cdp.call(Some(&session), &down))
            .await;
        if sent.is_ok() {
            for &point in path {
                let motion = mouse_event(point, MouseEventType::MouseMoved, "left", 1, 0);
                let moved = self
                    .page_call(tab, self.cdp.call(Some(&session), &motion))
                    .await;
                if matches!(moved, Err(Halt::Cancelled)) {
                    // The press already happened. A cancelled move still owes a release.
                    let up = mouse_event(last, MouseEventType::MouseReleased, "left", 0, 1);
                    let _ = self.cdp.send(Some(&session), &up);
                    return Err(self.halted(tab, Halt::Cancelled).into());
                }
                if moved.is_err() {
                    sent = moved;
                    break;
                }
                last = point;
            }
        }
        let up = mouse_event(last, MouseEventType::MouseReleased, "left", 0, 1);
        self.released(tab, &session, sent, &up, || Unreleased::Mouse {
            x: last.x,
            y: last.y,
        })
        .await?;
        Ok(())
    }

    /// Moves the mouse to a point of the tab's viewport. `false` when the page opened a
    /// dialog or closed its tab on the move.
    pub(crate) async fn mouse_to(&self, tab: TabId, at: Point) -> Result<bool, Stop> {
        let session = self.top_session(tab)?;
        let moved = mouse_event(at, MouseEventType::MouseMoved, "none", 0, 0);
        let sent = self
            .page_call(tab, self.cdp.call(Some(&session), &moved))
            .await;
        self.took(tab, sent)
    }

    /// Presses the left button at a point of the tab's viewport, where the mouse is, and
    /// releases it there.
    pub(crate) async fn click_at(&self, tab: TabId, at: Point) -> Result<(), Stop> {
        let session = self.top_session(tab)?;
        let down = mouse_event(at, MouseEventType::MousePressed, "left", 1, 1);
        let up = mouse_event(at, MouseEventType::MouseReleased, "left", 0, 1);
        let pressed = self
            .page_call(tab, self.cdp.call(Some(&session), &down))
            .await;
        let later = || Unreleased::Mouse { x: at.x, y: at.y };
        self.released(tab, &session, pressed, &up, later).await?;
        Ok(())
    }

    /// The second half of a press: the release goes out whatever became of the press, so the
    /// page never keeps a button or a key held down. A press that got its answer is followed
    /// by a release that is waited for. A press that ran out of time is followed by one that
    /// is sent and not waited for. A press that opened a dialog is released when the dialog
    /// has closed (`later`): Chromium drops input sent to a page while its dialog is open.
    /// `false` when the page opened a dialog or closed its tab over the input, which also
    /// means it took it.
    async fn released<T, C: nb_cdp::protocol::Command>(
        &self,
        tab: TabId,
        session: &SessionId,
        pressed: Result<T, Halt>,
        release: &C,
        later: impl FnOnce() -> Unreleased,
    ) -> Result<bool, Stop> {
        match pressed {
            Ok(_) => {
                let sent = self
                    .race(Some(tab), false, self.cdp.call(Some(session), release))
                    .await;
                self.took(tab, sent)
            }
            // The press never went out: a person has the browser, and nothing is held down.
            Err(Halt::Cancelled) => self.took::<T>(tab, Err(Halt::Cancelled)),
            Err(halt) => {
                let kept =
                    matches!(halt, Halt::Dialog) && self.inner.lock().keep_release(tab, later());
                if !kept && let Err(error) = self.cdp.send(Some(session), release) {
                    tracing::debug!(%error, %tab, "the release after a press that got no answer");
                }
                self.took::<T>(tab, Err(halt))
            }
        }
    }

    /// Presses and releases a key with the modifiers held. `false` when the page opened a
    /// dialog or closed its tab over it.
    pub(crate) async fn key(&self, tab: TabId, modifiers: u8, key: &Key) -> Result<bool, Stop> {
        let session = self.top_session(tab)?;
        let event = |kind, text| DispatchKeyEvent {
            kind,
            modifiers,
            key: &key.key,
            code: &key.code,
            windows_virtual_key_code: key.vk,
            text,
        };
        let down = match key.text.as_deref() {
            Some(text) => event(KeyEventType::KeyDown, Some(text)),
            None => event(KeyEventType::RawKeyDown, None),
        };
        let up = event(KeyEventType::KeyUp, None);
        let pressed = self
            .page_call(tab, self.cdp.call(Some(&session), &down))
            .await;
        let later = || Unreleased::Key {
            modifiers,
            key: (&*key.key).into(),
            code: (&*key.code).into(),
            vk: key.vk,
        };
        self.released(tab, &session, pressed, &up, later).await
    }

    /// Puts text into the element with the focus, the way an input method commits it: between
    /// the press and the release of the key a keyboard reports while an input method has the
    /// keys (`Process`, key code 229), so the page gets a `keydown` before the text and a
    /// `keyup` after it, as it does from a person who types. A page that starts a field on
    /// its first key (drops a placeholder text, marks it as touched) or checks it on `keyup`
    /// would not see text that came without one (Yes24's search box is one). Text in a
    /// script people compose (Hangul, kana, Han) is composed first, so the page gets the
    /// composition events too. `false` when the page opened a dialog or closed its tab over
    /// it.
    pub(crate) async fn insert(&self, tab: TabId, text: &str) -> Result<bool, Stop> {
        let session = self.top_session(tab)?;
        let key = &keys::COMPOSING;
        let event = |kind| DispatchKeyEvent {
            kind,
            modifiers: 0,
            key: &key.key,
            code: &key.code,
            windows_virtual_key_code: key.vk,
            text: None,
        };
        let (down, up) = (event(KeyEventType::RawKeyDown), event(KeyEventType::KeyUp));
        let later = || Unreleased::Key {
            modifiers: 0,
            key: (&*key.key).into(),
            code: (&*key.code).into(),
            vk: key.vk,
        };
        let pressed = self
            .page_call(tab, self.cdp.call(Some(&session), &down))
            .await;
        // The text goes in only when the page answered the key: a page that opened a dialog
        // on it, or went away, gets the release and nothing more.
        let committed = match pressed {
            Ok(_) => self.commit(tab, &session, text).await,
            Err(halt) => Err(halt),
        };
        self.released(tab, &session, committed, &up, later).await
    }

    /// The text itself, composed first where people compose it.
    async fn commit(&self, tab: TabId, session: &SessionId, text: &str) -> Result<(), Halt> {
        if keys::composed(text) {
            let end = i32::try_from(text.encode_utf16().count()).unwrap_or(i32::MAX);
            let compose = ImeSetComposition {
                text,
                selection_start: end,
                selection_end: end,
            };
            self.page_call(tab, self.cdp.call(Some(session), &compose))
                .await?;
        }
        self.page_call(tab, self.cdp.call(Some(session), &InsertText { text }))
            .await?;
        Ok(())
    }

    /// A date, a colour or a range is set and checked in one call. For a text field the
    /// page script selects its content and watches the input that follows (see `page.js`).
    pub(crate) async fn focus_to_fill(
        &self,
        tab: TabId,
        element: &Element,
        shape: &Shape,
        text: &str,
    ) -> Result<Filled, Stop> {
        let mut arguments = vec![json!(millis(WATCH))];
        if shape.takes == "value" {
            arguments.extend([json!(shape.kind), json!(text)]);
        }
        self.on(tab, element, "focusToFill", &arguments).await
    }

    /// Asks the page script of `site` what happened to the input it watched, and with
    /// `renew` to watch on; without, the watch ends.
    pub(crate) async fn typed(&self, tab: TabId, site: &Site, renew: bool) -> Result<Typed, Stop> {
        let lease = if renew { millis(WATCH) } else { 0 };
        let arguments = [CallArgument::Value(json!(lease))];
        let answer = self
            .helper(tab, site, None, "typed", &arguments, false)
            .await?;
        Ok(value_of("typed", &answer)?)
    }

    /// Ends the watch of `site` when the step ends some other way than by its last unit of
    /// input. If the page cannot be asked, the watch runs out by itself.
    pub(crate) async fn unwatch(&self, tab: TabId, site: &Site) {
        if let Err(stop) = self.typed(tab, site, false).await {
            tracing::trace!(error = %stop.error, "the watch on typing was left to run out");
        }
    }

    /// Has the page script of the tab's own document watch the input of a key that is
    /// pressed while nothing has the focus.
    pub(crate) async fn watch_page(&self, tab: TabId) -> Result<Site, Stop> {
        let (frame, session, known) = {
            let state = self.inner.lock();
            let tab_state = state.tabs.get(&tab).ok_or_else(|| tab_gone(tab))?;
            let main = tab_state.main_frame().ok_or_else(|| tab_gone(tab))?;
            (
                Arc::clone(&tab_state.main),
                main.session.clone(),
                main.world,
            )
        };
        let world = self.world_of(tab, &frame, &session, known).await?;
        let site = Site {
            frame,
            session,
            world,
        };
        let arguments = [CallArgument::Value(json!(millis(WATCH)))];
        self.helper(tab, &site, None, "watch", &arguments, false)
            .await?;
        Ok(site)
    }

    /// The node that has the focus, followed into frames and shadow roots, and where its
    /// page script runs. `None` when the focus is on the page as a whole.
    async fn focus_node(&self, tab: TabId) -> Result<Option<FocusNode>, Stop> {
        let mut frame = {
            let state = self.inner.lock();
            Arc::clone(&state.tabs.get(&tab).ok_or_else(|| tab_gone(tab))?.main)
        };
        // A closed shadow root to look into; the page script cannot get there by itself.
        let mut root: Option<String> = None;
        let mut found: Option<FocusNode> = None;
        for _ in 0..FOCUS_DEPTH {
            let known = {
                let state = self.inner.lock();
                let tab_state = state.tabs.get(&tab).ok_or_else(|| tab_gone(tab))?;
                tab_state
                    .frames
                    .get(&frame)
                    .map(|frame| (frame.session.clone(), frame.world, frame.doc))
            };
            let Some((session, world, doc)) = known else {
                break;
            };
            let world = self.world_of(tab, &frame, &session, world).await?;
            let site = Site {
                frame: Arc::clone(&frame),
                session,
                world,
            };
            let active = self
                .helper(tab, &site, root.as_deref(), "focus", &[], true)
                .await?;
            let Some(object) = active.object_id else {
                break;
            };
            let describe = DescribeNode { object_id: &object };
            let node = self
                .page_call(tab, self.cdp.call(Some(&site.session), &describe))
                .await
                .map_err(|halt| self.halted(tab, halt))?
                .node;
            // A frame element: the focus is inside the frame it holds.
            if let Some(inner) = node.frame_id.as_deref() {
                let inner_frame = {
                    let state = self.inner.lock();
                    let frames = &state.tabs.get(&tab).ok_or_else(|| tab_gone(tab))?.frames;
                    frames.get_key_value(inner).map(|(id, _)| Arc::clone(id))
                };
                let Some(inner_frame) = inner_frame else {
                    // A frame the browser has not let the driver into (another process that
                    // has not attached yet): what has the focus in there cannot be said, and
                    // a key would go to it unjudged.
                    return Err(ApiError::new(
                        ErrorCode::Timeout,
                        format!(
                            "the focus is inside a frame of tab {tab} that the browser has not \
                             shown the driver yet; no key was sent"
                        ),
                    )
                    .into());
                };
                frame = inner_frame;
                root = None;
                found = None;
                continue;
            }
            let closed = node
                .shadow_roots
                .iter()
                .find(|root| root.shadow_root_type == "closed");
            let inside = match closed {
                Some(closed) => {
                    self.resolve(
                        tab,
                        &site.frame,
                        &site.session,
                        Some(site.world),
                        closed.backend_node_id,
                    )
                    .await?
                }
                None => None,
            };
            found = Some(FocusNode {
                site,
                doc,
                object,
                node: node.backend_node_id,
            });
            match inside {
                Some((_, shadow)) => root = Some(shadow),
                None => break,
            }
        }
        Ok(found)
    }

    /// The element typing would go to: the focused one, followed into frames and shadow
    /// roots. `None` when the focus is on the page as a whole. With `watch`, the page script
    /// keeps the input that follows out of secret fields (see `page.js`). With `judged`, what
    /// the approval guard reads of it is gathered too: for a key the guard judges by words.
    ///
    /// It is named as refs are named, by the browser's accessibility tree: a button gets
    /// the name its `value`, its image's `alt` or its `aria-label` gives it, so a key gets
    /// the verdict a click on the same element gets.
    pub(crate) async fn focused(
        &self,
        tab: TabId,
        watch: bool,
        judged: bool,
    ) -> Result<Option<Focus>, Stop> {
        let Some(FocusNode {
            site,
            doc,
            object,
            node,
        }) = self.focus_node(tab).await?
        else {
            return Ok(None);
        };
        let lease = if watch { millis(WATCH) } else { 0 };
        let arguments = [
            CallArgument::Value(json!(lease)),
            CallArgument::Value(json!(judged)),
        ];
        let facts = self.helper(tab, &site, Some(&object), "facts", &arguments, false);
        let (facts, seen) = tokio::join!(facts, self.seen(tab, &site.session, node));
        let facts: Facts = value_of("facts", &facts?)?;
        let (role, name) = named(seen, &facts.role, &facts.name);
        let binding = Binding {
            tab,
            frame: Arc::clone(&site.frame),
            doc,
            node,
            role: role.into(),
            name: bound_name(&name).into(),
        };
        Ok(Some(Focus::of(binding, site, name, facts, object)))
    }
}

/// The node that has the focus and where its page script runs.
struct FocusNode {
    site: Site,
    doc: u64,
    /// The handle on it in the world of the page script.
    object: String,
    node: BackendNodeId,
}

/// A mouse event at a point of the tab's viewport.
fn mouse_event(
    at: Point,
    kind: MouseEventType,
    button: &'static str,
    buttons: u8,
    click_count: u8,
) -> DispatchMouseEvent {
    DispatchMouseEvent {
        kind,
        x: at.x,
        y: at.y,
        button,
        buttons,
        click_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tries_the_middle_of_a_box_first_then_towards_its_corners() {
        let quad = [10.0, 20.0, 110.0, 20.0, 110.0, 60.0, 10.0, 60.0];
        assert!((area(&quad) - 4000.0).abs() < f64::EPSILON);
        let points = candidates(&quad);
        assert_eq!(points[0], Point { x: 60.0, y: 40.0 });
        assert_eq!(points[1], Point { x: 35.0, y: 30.0 });
        assert_eq!(points[2], Point { x: 85.0, y: 50.0 });
        // A box squeezed to a line has nothing to click.
        assert!(area(&[5.0, 5.0, 50.0, 5.0, 50.0, 5.0, 5.0, 5.0]) < MIN_AREA);
    }

    /// The outline writes a gap where the page draws the parts of a name apart (Naver Map
    /// does); the browser's own name of the node has none. The ref is still that node's.
    #[test]
    fn a_name_is_the_same_with_or_without_the_gaps_the_outline_writes() {
        assert!(same_name("노들섬 복합문화공간", "노들섬복합문화공간"));
        assert!(same_name("노들섬 · 복합문화공간", "노들섬복합문화공간"));
        assert!(same_name(
            "운영 중 21시 0분에 운영 종료",
            "운영 중21시 0분에 운영 종료"
        ));
        assert!(same_name("제출", "제출"));
        assert!(!same_name(
            "노들섬 복합문화공간",
            "노들섬 복합문화공간 저장"
        ));
        assert!(!same_name("노들섬 복합문화공간 저장", "노들섬복합문화공간"));
        assert!(!same_name("제출", "삭제"));
        // A ref remembers the beginning of a long name: gaps move where that ends.
        let long = "가 ".repeat(BOUND_NAME_CHARS);
        let bound = bound_name(&long);
        assert_eq!(bound.chars().count(), BOUND_NAME_CHARS);
        assert!(same_name(bound, &"가".repeat(BOUND_NAME_CHARS)));
        assert!(!same_name(bound, &"나".repeat(BOUND_NAME_CHARS)));
    }

    #[test]
    fn says_what_is_in_the_way() {
        let cover = |tag: &str, role: &str, name: &str, beside| Covering {
            cover: Cover {
                tag: tag.to_owned(),
                role: role.to_owned(),
                name: name.to_owned(),
                beside,
            },
            named: None,
        };
        assert_eq!(
            cover("section#cookie-banner", "dialog", "쿠키 사용 동의", false).in_words(),
            "dialog \"쿠키 사용 동의\""
        );
        assert_eq!(
            cover("div.backdrop", "dialog", "공지사항", true).in_words(),
            "div.backdrop next to dialog \"공지사항\""
        );
        assert_eq!(
            cover("div.overlay", "", "", false).in_words(),
            "div.overlay"
        );
        assert_eq!(Covering::unknown().in_words(), "another element");
        let named = Covering {
            named: Some(Ref(31)),
            ..cover("section", "dialog", "쿠키 사용 동의", false)
        };
        assert_eq!(named.in_words(), "dialog \"쿠키 사용 동의\" (e31)");
    }
}
