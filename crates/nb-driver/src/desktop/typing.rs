//! Native text commits are key events too. A site may initialize a field on keydown
//! and only read its value on keyup. Never send the text past a change of document.

use nb_api::{ApiError, ErrorCode, TabId};
use nb_cdp::protocol::input::{DispatchKeyEvent, ImeSetComposition, InsertText, KeyEventType};
use nb_cdp::{Cdp, SessionId};
use tokio::time::Instant;

use super::{changed, desktop_key};
use crate::{Cancel, Driver, People, TAB_WAIT, cdp_error, keys, wait::Check};

/// A keydown can open a dialog and suspend its CDP reply. The outer dialog race then
/// drops the input future, so its release must also work from Drop.
struct ProcessKey<'a> {
    driver: &'a Driver,
    cdp: &'a Cdp,
    session: &'a SessionId,
    tab: TabId,
    document: u64,
    people: People,
    held: bool,
}

fn event(kind: KeyEventType) -> DispatchKeyEvent<'static> {
    static PROCESS: keys::Key = keys::COMPOSING;
    DispatchKeyEvent {
        kind,
        modifiers: 0,
        key: &PROCESS.key,
        code: &PROCESS.code,
        windows_virtual_key_code: PROCESS.vk,
        text: None,
    }
}

impl ProcessKey<'_> {
    // The input reply and the preceding events arrive on different queues. Wait for
    // the events before sending any text, including after starting composition.
    async fn can_continue(&self) -> Result<bool, ApiError> {
        let deadline = Instant::now() + TAB_WAIT;
        self.driver
            .inner
            .barrier(self.tab, None, deadline, &Cancel::new())
            .await;
        if Instant::now() >= deadline {
            return Err(ApiError::new(
                ErrorCode::Timeout,
                "the input target did not settle",
            ));
        }
        self.driver.check_human(self.people)?;
        let state = self.driver.inner.lock();
        let page = state.tabs.get(&self.tab).ok_or_else(changed)?;
        if state.active != Some(self.tab)
            || state.front.is_some_and(|id| id != self.tab)
            || page
                .main_frame()
                .is_none_or(|frame| frame.doc != self.document)
            || page.waiting_for().is_some()
        {
            return Err(changed());
        }
        Ok(page.dialog.is_none())
    }
}

impl Drop for ProcessKey<'_> {
    fn drop(&mut self) {
        if !self.held {
            return;
        }
        if self.driver.desktop_dialog(self.tab).is_none() {
            let _ = self
                .cdp
                .send(Some(self.session), &event(KeyEventType::KeyUp));
            return;
        }
        // Chromium discards input while a dialog is open. Only the release, never
        // the user's text, can follow it, and only in that same human session.
        let driver = self.driver.clone();
        let (tab, document, people) = (self.tab, self.document, self.people);
        tokio::spawn(async move {
            let _ = driver
                .inner
                .until(None, &Cancel::new(), |state| {
                    let Some(page) = state.tabs.get(&tab) else {
                        return Check::Done(());
                    };
                    if state.active != Some(tab)
                        || page.main_frame().is_none_or(|frame| frame.doc != document)
                        || driver.check_human(people).is_err()
                    {
                        return Check::Done(());
                    }
                    if page.dialog.is_some() {
                        return Check::Later;
                    }
                    if let Some(cdp) = &state.cdp {
                        let _ = cdp.send(Some(&page.session), &event(KeyEventType::KeyUp));
                    }
                    Check::Done(())
                })
                .await;
        });
    }
}

impl Driver {
    pub(super) async fn desktop_text(
        &self,
        cdp: &Cdp,
        session: &SessionId,
        tab: TabId,
        document: u64,
        people: People,
        text: &str,
    ) -> Result<(), ApiError> {
        if text.is_empty() || text.len() > 65_536 || text.contains('\0') {
            return Err(ApiError::invalid_argument(
                "invalid desktop text length or character",
            ));
        }
        // A single printable US key carries its own text. A paste is one commit,
        // including when it resembles a key name or contains line breaks.
        if text.len() == 1 && !text.as_bytes()[0].is_ascii_control() {
            return desktop_key(cdp, session, text, 0).await;
        }
        let mut key = ProcessKey {
            driver: self,
            cdp,
            session,
            tab,
            document,
            people,
            held: true,
        };
        let to = Some(session);
        cdp.call(to, &event(KeyEventType::RawKeyDown))
            .await
            .map_err(cdp_error)?;
        if !key.can_continue().await? {
            return Ok(());
        }
        if keys::composed(text) {
            let end = i32::try_from(text.encode_utf16().count()).unwrap_or(i32::MAX);
            cdp.call(
                to,
                &ImeSetComposition {
                    text,
                    selection_start: end,
                    selection_end: end,
                },
            )
            .await
            .map_err(cdp_error)?;
            if !key.can_continue().await? {
                return Ok(());
            }
        }
        cdp.call(to, &InsertText { text })
            .await
            .map_err(cdp_error)?;
        key.held = false;
        cdp.call(to, &event(KeyEventType::KeyUp))
            .await
            .map_err(cdp_error)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use nb_cdp::fake::{Answer, FakeEvent, Request};
    use serde_json::{Value, json};

    use super::*;
    use crate::desktop::tests::{send, workspace};
    use crate::testkit::{Recorded, settle};

    const KEY: &str = "Input.dispatchKeyEvent";
    const IME: &str = "Input.imeSetComposition";
    const INSERT: &str = "Input.insertText";

    fn inputs(recorded: &Recorded) -> Vec<Request> {
        recorded
            .browser
            .requests()
            .into_iter()
            .filter(|request| request.method.starts_with("Input."))
            .collect()
    }

    fn text(value: &str) -> Value {
        json!({"op":"text","tab":"t1","text":value})
    }

    #[tokio::test]
    async fn one_printable_key_and_a_paste_each_generate_one_keyup() {
        let r = workspace().await;
        send(&r, text("A")).await.unwrap();
        send(&r, json!({"op":"key","tab":"t1","key":"a","modifiers":2}))
            .await
            .unwrap();
        send(&r, text("Enter\nhello")).await.unwrap();
        let events = inputs(&r);
        assert_eq!(events.len(), 7);
        assert_eq!(events[0].params["type"], "keyDown");
        assert_eq!(events[0].params["key"], "A");
        assert_eq!(events[0].params["text"], "A");
        assert_eq!(events[0].params["modifiers"], keys::SHIFT);
        assert_eq!(events[1].params["type"], "keyUp");
        assert_eq!(events[2].params["commands"], json!(["selectAll"]));
        assert_eq!(events[3].params["type"], "keyUp");
        assert_eq!(events[4].params["key"], "Process");
        assert_eq!(events[4].params["windowsVirtualKeyCode"], 229);
        assert_eq!(events[5].method, INSERT);
        assert_eq!(events[5].params["text"], "Enter\nhello");
        assert_eq!(events[6].params["type"], "keyUp");
    }

    #[tokio::test]
    async fn composition_uses_utf16_offsets_and_commits_before_keyup() {
        let r = workspace().await;
        send(&r, text("한😀글")).await.unwrap();
        let events = inputs(&r);
        assert_eq!(events.len(), 4);
        assert_eq!(events[0].params["key"], "Process");
        assert_eq!(events[0].params["type"], "rawKeyDown");
        assert_eq!(events[1].method, IME);
        assert_eq!(
            events[1].params,
            json!({"selectionStart":4,"selectionEnd":4,"text":"한😀글"})
        );
        assert_eq!(events[2].method, INSERT);
        assert_eq!(events[2].params["text"], "한😀글");
        assert_eq!(events[3].params["key"], "Process");
        assert_eq!(events[3].params["type"], "keyUp");
    }

    #[tokio::test(start_paused = true)]
    async fn a_dialog_suspends_only_the_release_of_the_process_key() {
        for trigger in [KEY, IME] {
            let r = workspace().await;
            r.browser.answer_after(
                trigger,
                vec![FakeEvent::new(
                    Some("page"),
                    "Page.javascriptDialogOpening",
                    json!({"type":"alert","message":"stop"}),
                )],
                Answer::Silent,
            );
            send(&r, text("입력")).await.unwrap();
            assert_eq!(r.sent(KEY), 1);
            assert_eq!(r.sent(INSERT), 0);
            r.browser.answer(KEY, Answer::Result(json!({})));
            r.browser.emit(
                Some("page"),
                "Page.javascriptDialogClosed",
                json!({"result":true}),
            );
            settle().await;
            let events = inputs(&r);
            assert_eq!(r.sent(KEY), 2);
            assert_eq!(r.sent(INSERT), 0);
            assert_eq!(events.last().unwrap().params["type"], "keyUp");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn changing_document_during_a_commit_never_types_into_the_next_one() {
        for trigger in [KEY, IME] {
            let r = workspace().await;
            let navigation = FakeEvent::new(
                Some("page"),
                "Page.frameNavigated",
                json!({
                    "frame":{"id":r.frame(),"loaderId":"other","url":"https://example.org/new"}
                }),
            );
            r.browser.respond(trigger, move |request| {
                let events = if request.params["type"] == "keyUp" {
                    vec![]
                } else {
                    vec![navigation.clone()]
                };
                (events, Answer::Result(json!({})))
            });
            let error = send(&r, text("입력")).await.unwrap_err();
            assert_eq!(error.code, ErrorCode::WrongState);
            settle().await;
            assert_eq!(r.sent(INSERT), 0);
            assert_eq!(inputs(&r).last().unwrap().params["type"], "keyUp");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_popup_on_keydown_cannot_receive_the_text() {
        let r = workspace().await;
        let popup = FakeEvent::new(
            None,
            "Target.attachedToTarget",
            json!({
                "sessionId":"popup","waitingForDebugger":true,
                "targetInfo":{"targetId":"popup","type":"page","url":"about:blank","title":""}
            }),
        );
        r.browser.respond(KEY, move |request| {
            let events = if request.params["type"] == "keyUp" {
                vec![]
            } else {
                vec![popup.clone()]
            };
            (events, Answer::Result(json!({})))
        });
        let error = send(&r, text("입력")).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::WrongState);
        settle().await;
        assert_eq!(r.sent(IME), 0);
        assert_eq!(r.sent(INSERT), 0);
        let events = inputs(&r);
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].params["type"], "keyUp");
        assert_eq!(events[1].session_id.as_deref(), Some("page"));
    }
}
