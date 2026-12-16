//! One tab for a person who is somewhere else (design §8.9): its picture, and what they do
//! there, as the browser gets it from a mouse and a keyboard.
//!
//! The picture is Chromium's screencast of the tab, which other windows may cover. It is the
//! tab of one workspace and nothing around it: what the browser itself would draw over the
//! page, a drop-down list or a dialog, is not in it and is told in the [`Scene`].
//!
//! The daemon decides who may look and when. Nothing here asks whether a person has the
//! browser, and no call of the agent is held back by it.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use nb_api::view::{Act, MAX_ITEMS, MAX_TEXT_CHARS, Picture, Scene, SceneItem, SceneTab, ViewKey};
use nb_api::{ApiError, TabId};
use nb_cdp::protocol::input::{
    DispatchKeyEvent, DispatchMouseEvent, ImeSetComposition, InsertText, KeyEventType,
    MouseEventType,
};
use nb_cdp::protocol::page::{
    BringToFront, CreateIsolatedWorld, HandleJavaScriptDialog, ScreencastFrame, ScreencastFrameAck,
    StartScreencast, StopScreencast,
};
use nb_cdp::protocol::runtime::{CallArgument, CallFunctionOn};
use nb_cdp::protocol::target::GetTargetInfo;
use nb_cdp::{Cdp, Event, SessionId};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Notify, watch};
use tokio::task::AbortHandle;
use tokio::time::Instant;

use crate::keys::{self, Key, Piece};
use crate::model::State;
use crate::{Driver, Inner, address, cdp_error};

const SCRIPT: &str = include_str!("view.js");
const WORLD: &str = "budeul-view";
const QUALITY: u8 = 60;
/// A picture is acknowledged this long after it came, and no new one comes until then: a page
/// that never rests sends at most some 25 pictures a second.
const PACE: Duration = Duration::from_millis(40);
/// How long the page may take to say whether a drop-down list is under the pointer.
const LIST_WAIT: Duration = Duration::from_millis(500);
const MAX_TITLE_CHARS: usize = 60;
/// How often the browser is asked for the titles while there is more than one tab: it does not
/// tell when they change.
const TITLES: Duration = Duration::from_secs(1);

/// A person's view of the tab. Dropping it ends the pictures.
pub struct View {
    inner: Arc<Inner>,
    desk: Arc<Desk>,
    task: AbortHandle,
}

/// What the view and the task behind it share.
struct Desk {
    scene: watch::Sender<Scene>,
    at: Mutex<At>,
    /// The person chose another tab, or a list opened or closed.
    stirred: Notify,
}

#[derive(Default)]
struct At {
    /// The tab that is shown.
    tab: Option<TabId>,
    /// The session whose pictures come.
    cast: Option<(Cdp, SessionId)>,
    /// How many pictures there were, of any tab.
    pictures: u64,
    items: Option<Vec<SceneItem>>,
    titles: BTreeMap<TabId, String>,
    /// The press opened a list instead, so its release means nothing.
    swallow: bool,
    held: bool,
}

impl Desk {
    fn at(&self) -> MutexGuard<'_, At> {
        self.at.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the scene, and its number when it is another one now.
    fn tell(&self, change: impl FnOnce(&mut Scene) -> bool) {
        self.scene.send_if_modified(|scene| {
            let changed = change(scene);
            scene.number += u64::from(changed);
            changed
        });
    }
}

impl Drop for View {
    fn drop(&mut self) {
        self.task.abort();
        if let Some((cdp, session)) = self.desk.at().cast.take() {
            let _ = cdp.send(Some(&session), &StopScreencast {});
        }
    }
}

impl Driver {
    /// Shows the active tab, and from then on the tab a page opens last or the person chooses.
    /// The tab shown is the active one for the agent too.
    pub fn view(&self) -> Result<View, ApiError> {
        let inner = Arc::clone(&self.inner);
        let (cdp, tab, newest) = {
            let state = inner.lock();
            let tab = state.pick_tab(None)?;
            let cdp = state
                .cdp
                .clone()
                .ok_or_else(|| cdp_error(nb_cdp::CdpError::Closed))?;
            (cdp, tab, state.next_tab)
        };
        let desk = Arc::new(Desk {
            scene: watch::Sender::new(Scene::default()),
            at: Mutex::new(At {
                tab: Some(tab),
                ..At::default()
            }),
            stirred: Notify::new(),
        });
        let follow = follow(Arc::clone(&inner), Arc::clone(&desk), cdp, newest);
        let task = tokio::spawn(follow).abort_handle();
        Ok(View { inner, desk, task })
    }
}

/// What the model says of the tab to show.
struct Shown {
    tab: TabId,
    session: SessionId,
    site: String,
    tabs: Vec<SceneTab>,
    dialog: Option<nb_api::tools::OpenDialog>,
}

/// Which tab to show: one that opened since, else the one shown, else the one that opened it.
fn shown(state: &State, at: &mut At, newest: &mut u64) -> Option<Shown> {
    let opened = state
        .tabs
        .values()
        .filter(|tab| tab.ready && tab.id.0 >= *newest);
    if let Some(tab) = opened.map(|tab| tab.id).max() {
        *newest = tab.0 + 1;
        at.tab = Some(tab);
    }
    let open = |id: &TabId| state.tabs.contains_key(id);
    let id = at.tab.filter(open).or_else(|| {
        let last = state
            .tabs
            .values()
            .filter(|tab| tab.ready)
            .map(|tab| tab.id)
            .max();
        state.active.filter(open).or(last)
    })?;
    at.tab = Some(id);
    let tab = state.tabs.get(&id)?;
    Some(Shown {
        tab: id,
        session: tab.session.clone(),
        site: address::origin(tab.url()),
        tabs: state
            .tabs
            .values()
            .map(|tab| SceneTab {
                id: tab.id,
                title: at.titles.get(&tab.id).cloned().unwrap_or_default(),
                shown: tab.id == id,
            })
            .collect(),
        dialog: tab.dialog.as_ref().map(|dialog| dialog.open.clone()),
    })
}

/// Asks for the titles of the tabs, when there is a choice between them.
async fn name_tabs(inner: &Inner, desk: &Desk, cdp: &Cdp) {
    let tabs: Vec<_> = {
        let state = inner.lock();
        let tabs = state.tabs.values().filter(|_| state.tabs.len() > 1);
        tabs.map(|tab| (tab.id, tab.target.clone())).collect()
    };
    let mut titles = BTreeMap::new();
    for (tab, target) in tabs {
        let ask = GetTargetInfo { target_id: &target };
        // One that does not answer is closing.
        if let Ok(known) = cdp.call(None, &ask).await {
            let title = known.target_info.title;
            titles.insert(tab, title.chars().take(MAX_TITLE_CHARS).collect());
        }
    }
    let mut at = desk.at();
    if at.titles != titles {
        at.titles = titles;
        desk.stirred.notify_one();
    }
}

/// Keeps the scene what the tab is, until the browser is gone.
async fn follow(inner: Arc<Inner>, desk: Arc<Desk>, cdp: Cdp, mut newest: u64) {
    let mut events = cdp.subscribe_all();
    let mut due: Option<(Instant, SessionId, i64)> = None;
    let names = async {
        loop {
            name_tabs(&inner, &desk, &cdp).await;
            tokio::time::sleep(TITLES).await;
        }
    };
    tokio::pin!(names);
    loop {
        let changed = inner.changed.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        let now = {
            let mut state = inner.lock();
            let mut at = desk.at();
            let now = shown(&state, &mut at, &mut newest);
            if let Some(now) = &now
                && at
                    .cast
                    .as_ref()
                    .is_none_or(|(_, session)| *session != now.session)
            {
                if let Some((_, before)) = at.cast.take() {
                    let _ = cdp.send(Some(&before), &StopScreencast {});
                }
                // What is done on the picture of the tab before is not meant for this one:
                // without a picture there is no place to press; see `within`.
                desk.tell(|scene| scene.picture.take().is_some());
                at.items = None;
                at.held = false;
                state.active = Some(now.tab);
                state.front = Some(now.tab);
                // A tab that another one of its window covers is not drawn.
                let _ = cdp.send(Some(&now.session), &BringToFront {});
                let start = StartScreencast {
                    format: "jpeg",
                    quality: QUALITY,
                };
                if cdp.send(Some(&now.session), &start).is_err() {
                    return;
                }
                at.cast = Some((cdp.clone(), now.session.clone()));
            }
            let items = at.items.clone();
            now.map(|now| (now, items))
        };
        if let Some((now, items)) = now {
            desk.tell(|scene| {
                let same = scene.site == now.site
                    && scene.tabs == now.tabs
                    && scene.dialog == now.dialog
                    && scene.items == items;
                scene.site = now.site;
                scene.tabs = now.tabs;
                scene.dialog = now.dialog;
                scene.items = items;
                !same
            });
        }
        let acknowledge = async {
            match &due {
                Some((at, ..)) => tokio::time::sleep_until(*at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = changed => {}
            () = desk.stirred.notified() => {}
            () = &mut names => {}
            () = acknowledge => {
                if let Some((_, session, frame)) = due.take() {
                    let _ = cdp.send(Some(&session), &ScreencastFrameAck { session_id: frame });
                }
            }
            event = events.next() => match event {
                Some(event) => {
                    if let Some((session, frame)) = drawn(&desk, &event) {
                        // The one before was not waited for: two are on their way at most.
                        if let Some((_, session, frame)) = due.take() {
                            let _ = cdp.send(Some(&session), &ScreencastFrameAck { session_id: frame });
                        }
                        due = Some((Instant::now() + PACE, session, frame));
                    }
                }
                None => return,
            },
        }
    }
}

/// Takes the picture in, when `event` is one of the tab that is shown: what to acknowledge.
fn drawn(desk: &Desk, event: &Event) -> Option<(SessionId, i64)> {
    let frame = event.parse::<ScreencastFrame>()?.ok()?;
    let (session, number) = {
        let mut at = desk.at();
        let (_, session) = at.cast.as_ref()?;
        let session = (event.session() == Some(session.as_str())).then(|| session.clone())?;
        at.pictures += 1;
        (session, at.pictures)
    };
    let jpeg = STANDARD.decode(&frame.data).ok()?;
    desk.tell(|scene| {
        scene.picture = Some(Picture {
            number,
            width: frame.metadata.device_width,
            height: frame.metadata.device_height,
            jpeg: jpeg.into(),
        });
        true
    });
    Some((session, frame.session_id))
}

impl View {
    /// What there is to see, now and from now on.
    #[must_use]
    pub fn scenes(&self) -> watch::Receiver<Scene> {
        self.desk.scene.subscribe()
    }

    /// Does one thing in the tab that is shown. What cannot be done there is left out: the
    /// person sees what became of it. Input is sent in order and its answer not waited for,
    /// since the browser gives none while a dialog that it opened is open.
    pub async fn act(&self, act: Act) {
        let Some((cdp, session)) = self.desk.at().cast.clone() else {
            return;
        };
        let dialog = {
            let state = self.inner.lock();
            let tab = state.tab_of_session(session.as_str());
            let tab = tab.and_then(|tab| state.tabs.get(&tab));
            tab.and_then(|tab| Some(tab.dialog.as_ref()?.session.clone()))
        };
        let hand = Hand {
            cdp: &cdp,
            session: &session,
        };
        match act {
            Act::Tab { tab } => {
                self.desk.at().tab = Some(tab);
                self.desk.stirred.notify_one();
            }
            Act::Answer { accept, text } => {
                let Some(dialog) = dialog else { return };
                let text = text.as_ref().map(nb_api::Secret::expose);
                let prompt_text = text.map(|text| cut(text, MAX_TEXT_CHARS));
                let answer = HandleJavaScriptDialog {
                    accept,
                    prompt_text,
                };
                let _ = cdp.send(Some(&dialog), &answer);
            }
            // The page hears nothing else while its dialog is open.
            _ if dialog.is_some() => {}
            Act::Choose { item } => {
                let open = self.desk.at().items.take().is_some();
                self.desk.stirred.notify_one();
                if let Some(item) = item.filter(|_| open) {
                    let _: Option<bool> = self.ask(&hand, "choose", &json!([item])).await;
                }
            }
            Act::Press { x, y, clicks } => self.press(&hand, (x, y), clicks).await,
            Act::Move { x, y } => {
                if let Some(at) = self.within(x, y) {
                    hand.mouse(MouseEventType::MouseMoved, at, self.desk.at().held, 0);
                }
            }
            Act::Release { x, y, clicks } => {
                let held = {
                    let mut at = self.desk.at();
                    !std::mem::take(&mut at.swallow) && std::mem::take(&mut at.held)
                };
                if let Some(at) = self.within(x, y).filter(|_| held) {
                    hand.mouse(MouseEventType::MouseReleased, at, true, clicks.clamp(1, 3));
                }
            }
            Act::Wheel { x, y, dx, dy } => {
                if let Some(at) = self.within(x, y) {
                    let far = |by: f64| {
                        if by.is_finite() {
                            by.clamp(-2000.0, 2000.0)
                        } else {
                            0.0
                        }
                    };
                    let (delta_x, delta_y) = (far(dx), far(dy));
                    hand.mouse(
                        MouseEventType::MouseWheel { delta_x, delta_y },
                        at,
                        false,
                        0,
                    );
                }
            }
            Act::Text { text } => hand.write(cut(text.expose(), MAX_TEXT_CHARS)),
            Act::Key { key, shift } => {
                if let Some(key) = known(key) {
                    hand.key(if shift { keys::SHIFT } else { 0 }, &key);
                }
            }
        }
    }

    async fn press(&self, hand: &Hand<'_>, (x, y): (f64, f64), clicks: u8) {
        let Some(at) = self.within(x, y) else { return };
        {
            let mut desk = self.desk.at();
            // A press beside an open list closes it, as it does in a browser.
            if desk.items.take().is_some() {
                desk.swallow = true;
                drop(desk);
                self.desk.stirred.notify_one();
                return;
            }
            desk.swallow = false;
        }
        let items: Option<Option<Vec<SceneItem>>> =
            self.ask(hand, "open", &json!([at.0, at.1])).await;
        if let Some(Some(mut items)) = items {
            items.truncate(MAX_ITEMS);
            let mut desk = self.desk.at();
            (desk.items, desk.swallow) = (Some(items), true);
            drop(desk);
            self.desk.stirred.notify_one();
            return;
        }
        self.desk.at().held = true;
        hand.mouse(MouseEventType::MouseMoved, at, false, 0);
        hand.mouse(MouseEventType::MousePressed, at, true, clicks.clamp(1, 3));
    }

    /// A point of the picture, or none when it is beside it.
    fn within(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let scene = self.desk.scene.borrow();
        let picture = scene.picture.as_ref()?;
        let fits = (0.0..=picture.width).contains(&x) && (0.0..=picture.height).contains(&y);
        fits.then_some((x, y))
    }

    /// Asks the page script in the top document. `None` when it does not answer in time.
    async fn ask<T: for<'de> Deserialize<'de>>(
        &self,
        hand: &Hand<'_>,
        name: &str,
        arguments: &Value,
    ) -> Option<T> {
        let frame = {
            let state = self.inner.lock();
            let tab = state.tab_of_session(hand.session.as_str())?;
            Arc::clone(&state.tabs.get(&tab)?.main)
        };
        let mut values = vec![CallArgument::Value(json!(name))];
        values.extend(
            arguments
                .as_array()?
                .iter()
                .cloned()
                .map(CallArgument::Value),
        );
        let call = async {
            let world = CreateIsolatedWorld {
                frame_id: &frame,
                world_name: WORLD,
            };
            let world = hand.cdp.call(Some(hand.session), &world).await.ok()?;
            let call = CallFunctionOn {
                function_declaration: SCRIPT,
                object_id: None,
                execution_context_id: Some(world.execution_context_id),
                arguments: &values,
                return_by_value: true,
                await_promise: false,
                object_group: None,
            };
            let answer = hand.cdp.call(Some(hand.session), &call).await.ok()?;
            serde_json::from_str(answer.result.value?.get()).ok()
        };
        in_time(call).await
    }
}

async fn in_time<T>(call: impl Future<Output = Option<T>>) -> Option<T> {
    tokio::time::timeout(LIST_WAIT, call).await.ok().flatten()
}

fn known(key: ViewKey) -> Option<Key> {
    keys::chord(key.name()).ok().map(|(_, key)| key)
}

/// `text` up to so many characters.
fn cut(text: &str, chars: usize) -> &str {
    text.char_indices()
        .nth(chars)
        .map_or(text, |(end, _)| &text[..end])
}

/// Sends input to one tab, in order, without waiting.
struct Hand<'a> {
    cdp: &'a Cdp,
    session: &'a SessionId,
}

impl Hand<'_> {
    fn mouse(&self, kind: MouseEventType, (x, y): (f64, f64), left: bool, click_count: u8) {
        let held = left && !matches!(kind, MouseEventType::MouseReleased);
        let event = DispatchMouseEvent {
            kind,
            x,
            y,
            button: if left { "left" } else { "none" },
            buttons: u8::from(held),
            click_count,
        };
        let _ = self.cdp.send(Some(self.session), &event);
    }

    fn key(&self, modifiers: u8, key: &Key) {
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
        let _ = self.cdp.send(Some(self.session), &down);
        let _ = self
            .cdp
            .send(Some(self.session), &event(KeyEventType::KeyUp, None));
    }

    /// Text as typing it sends it: keys for what a US keyboard has, and the rest the way an
    /// input method commits it.
    fn write(&self, text: &str) {
        for piece in keys::pieces(text) {
            match piece {
                Piece::Key(modifiers, key) => self.key(modifiers, &key),
                Piece::Text(text) => {
                    let composing = &keys::COMPOSING;
                    let event = |kind| DispatchKeyEvent {
                        kind,
                        modifiers: 0,
                        key: &composing.key,
                        code: &composing.code,
                        windows_virtual_key_code: composing.vk,
                        text: None,
                    };
                    let _ = self
                        .cdp
                        .send(Some(self.session), &event(KeyEventType::RawKeyDown));
                    if keys::composed(text) {
                        let end = i32::try_from(text.encode_utf16().count()).unwrap_or(i32::MAX);
                        let compose = ImeSetComposition {
                            text,
                            selection_start: end,
                            selection_end: end,
                        };
                        let _ = self.cdp.send(Some(self.session), &compose);
                    }
                    let _ = self.cdp.send(Some(self.session), &InsertText { text });
                    let _ = self
                        .cdp
                        .send(Some(self.session), &event(KeyEventType::KeyUp));
                }
            }
        }
    }
}
