//! Attribute top-level tabs from the actual create reply or a known opener.
//! Never guess from the most recent request, active window, or URL.

use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io;
use tokio::time::Instant;

use super::{Call, Client, Envelope, Hub, Pending, WAIT, parse};

#[derive(Clone, Copy)]
pub(super) struct PendingTab {
    pub(super) call: Call,
    first: bool,
}

struct Session {
    owner: Client,
    parent: Option<String>,
    root: String,
}

struct Waiting {
    at: Instant,
    session: String,
    // None when a detach arrived ahead of the create reply.
    event: Option<Vec<u8>>,
}

#[derive(Default)]
pub(super) struct Ownership {
    targets: HashMap<String, Client>,
    sessions: HashMap<String, Session>,
    frames: HashMap<String, String>,
    // Chromium announces a target either side of the create command's answer.
    waiting: HashMap<String, Waiting>,
    claims: HashMap<String, (Instant, PendingTab)>,
}

impl Ownership {
    pub fn has_target(&self, owner: Client, target: &str) -> bool {
        self.targets.get(target) == Some(&owner)
    }

    pub fn has_session(&self, owner: Client, session: &str) -> bool {
        self.sessions.get(session).is_some_and(|s| s.owner == owner)
    }

    pub fn owner_of_frame(&self, frame: &str) -> Option<Client> {
        self.frames
            .get(frame)
            .and_then(|s| self.sessions.get(s))
            .map(|s| s.owner)
    }

    pub fn remove_owner(&mut self, owner: Client) -> Vec<String> {
        let mut tabs = Vec::new();
        self.targets.retain(|target, client| {
            if *client == owner {
                tabs.push(target.clone());
                false
            } else {
                true
            }
        });
        self.sessions.retain(|_, s| s.owner != owner);
        self.frames.retain(|_, s| self.sessions.contains_key(s));
        self.claims.retain(|target, (_, request)| {
            if request.call.owner == owner {
                tabs.push(target.clone());
                false
            } else {
                true
            }
        });
        tabs
    }

    fn detach(&mut self, id: &str) -> Option<Client> {
        let session = self.sessions.remove(id)?;
        if session.parent.is_none() {
            self.targets.remove(&session.root);
        }
        let mut gone = HashSet::from([id.to_owned()]);
        loop {
            let count = gone.len();
            self.sessions.retain(|id, nested| {
                if nested.parent.as_ref().is_some_and(|p| gone.contains(p)) {
                    gone.insert(id.clone());
                    false
                } else {
                    true
                }
            });
            if count == gone.len() {
                break;
            }
        }
        self.frames.retain(|_, sid| !gone.contains(sid));
        Some(session.owner)
    }
}

impl Hub {
    pub(super) fn close_target(&mut self, id: &str) -> io::Result<()> {
        self.internal("Target.closeTarget", &json!({"targetId":id}), None)
    }

    pub(super) fn create(&mut self, call: Call, first: bool) -> io::Result<()> {
        let mut params = json!({"url":"about:blank","newWindow":true});
        if let Some(context) = &self.clients[&call.owner].context {
            params["browserContextId"] = json!(context);
        }
        self.internal(
            "Target.createTarget",
            &params,
            Some(Pending::Create(PendingTab { call, first })),
        )
    }

    pub(super) fn created(&mut self, request: PendingTab, result: &Value) -> io::Result<()> {
        let Some(target) = result["targetId"].as_str() else {
            return self.refuse(request.call);
        };
        if self.map.targets.contains_key(target)
            || self.map.claims.contains_key(target)
            || self.anchor.as_deref() == Some(target)
        {
            return self.refuse(request.call);
        }
        if !self.clients.contains_key(&request.call.owner) {
            self.map.waiting.remove(target);
            return self.close_target(target);
        }
        if let Some(pending) = self.map.waiting.remove(target) {
            let Some(bytes) = pending.event else {
                return self.refuse(request.call);
            };
            let event: Envelope = serde_json::from_slice(&bytes)?;
            let params = parse(event.params)?;
            self.accept_page(request.call.owner, &params, bytes, request.first)?;
            self.confirm(request, target)
        } else {
            self.map
                .claims
                .insert(target.to_owned(), (Instant::now() + WAIT, request));
            Ok(())
        }
    }

    fn confirm(&mut self, request: PendingTab, target: &str) -> io::Result<()> {
        let call = request.call;
        if request.first {
            if let Some(workspace) = self.clients.get_mut(&call.owner) {
                workspace.started = true;
            }
            self.answer(call, &json!({}))
        } else {
            self.answer(call, &json!({"targetId":target}))
        }
    }

    pub(super) fn event(&mut self, message: &Envelope<'_>, bytes: &[u8]) -> io::Result<()> {
        match message.method {
            Some("Target.attachedToTarget") => {
                self.attached(message.session_id, &parse(message.params)?, bytes)
            }
            Some("Target.detachedFromTarget") => {
                let params = parse(message.params)?;
                let Some(id) = params["sessionId"].as_str() else {
                    return Ok(());
                };
                if let Some(target) = params["targetId"].as_str()
                    && let Some(waiting) = self.map.waiting.get_mut(target)
                    && waiting.session == id
                {
                    waiting.event = None;
                    return Ok(());
                }
                if self
                    .map
                    .sessions
                    .get(id)
                    .is_some_and(|binding| binding.parent.as_deref() != message.session_id)
                {
                    return Ok(());
                }
                if let Some(owner) = self.map.detach(id) {
                    self.deliver(owner, bytes.to_vec())?;
                }
                Ok(())
            }
            Some("Browser.downloadWillBegin" | "Browser.downloadProgress") => {
                self.download_event(message, bytes)
            }
            Some(method) => {
                let Some(session) = message.session_id else {
                    return Ok(());
                };
                let Some(binding) = self.map.sessions.get(session) else {
                    return Ok(());
                };
                let owner = binding.owner;
                if matches!(
                    method,
                    "Page.frameAttached" | "Page.frameNavigated" | "Page.frameDetached"
                ) {
                    let p = parse(message.params)?;
                    if let Some(frame) = p["frameId"].as_str().or_else(|| p["frame"]["id"].as_str())
                    {
                        if method == "Page.frameDetached" {
                            if self.map.frames.get(frame).is_some_and(|s| s == session) {
                                self.map.frames.remove(frame);
                            }
                        } else if self
                            .map
                            .owner_of_frame(frame)
                            .is_none_or(|known| known == owner)
                        {
                            self.map.frames.insert(frame.into(), session.into());
                        }
                    }
                }
                self.deliver(owner, bytes.to_vec())
            }
            None => Ok(()),
        }
    }

    fn attached(&mut self, parent: Option<&str>, p: &Value, bytes: &[u8]) -> io::Result<()> {
        let info = &p["targetInfo"];
        let (Some(session), Some(target)) = (p["sessionId"].as_str(), info["targetId"].as_str())
        else {
            return Ok(());
        };
        if self.map.sessions.contains_key(session) || self.map.targets.contains_key(target) {
            return Ok(());
        }
        // Workers shared by the profile are never a workspace's authority.
        if matches!(
            info["type"].as_str(),
            Some("service_worker" | "shared_worker")
        ) {
            if p["waitingForDebugger"] == true {
                self.resume(session)?;
            }
            return Ok(());
        }
        if let Some(parent) = parent {
            // Frames and workers of an attached target inherit the owning workspace.
            let Some(existing) = self.map.sessions.get(parent) else {
                return Ok(());
            };
            let owner = existing.owner;
            if self
                .map
                .owner_of_frame(target)
                .is_some_and(|known| known != owner)
            {
                return Ok(());
            }
            self.map.sessions.insert(
                session.to_owned(),
                Session {
                    root: existing.root.clone(),
                    owner,
                    parent: Some(parent.to_owned()),
                },
            );
            if info["type"] == "iframe" {
                self.map
                    .frames
                    .insert(target.to_owned(), session.to_owned());
            }
            return self.deliver(owner, bytes.to_vec());
        }
        if info["type"] != "page"
            || !info["subtype"].is_null()
            || self.anchor.as_deref() == Some(target)
        {
            // No client owns the anchor or other browser-level targets.
            if p["waitingForDebugger"] == true {
                self.resume(session)?;
            }
            return Ok(());
        }
        if let Some((_, request)) = self.map.claims.remove(target) {
            self.accept_page(request.call.owner, p, bytes.to_vec(), request.first)?;
            return self.confirm(request, target);
        }
        let opener = info["openerId"]
            .as_str()
            .and_then(|s| self.map.targets.get(s).copied());
        let frame = info["openerFrameId"]
            .as_str()
            .and_then(|f| self.map.owner_of_frame(f));
        if let (Some(left), Some(right)) = (opener, frame)
            && left != right
        {
            return self.close_target(target);
        }
        if let Some(owner) = opener.or(frame) {
            return self.accept_page(owner, p, bytes.to_vec(), false);
        }
        if self
            .pending
            .values()
            .any(|(_, item)| matches!(item, Pending::Create(_)))
        {
            self.map.waiting.insert(
                target.to_owned(),
                Waiting {
                    at: Instant::now() + WAIT,
                    session: session.to_owned(),
                    event: Some(bytes.to_vec()),
                },
            );
            return Ok(());
        }
        // Unidentified and restored targets are never assigned to a client.
        self.close_target(target)
    }

    fn accept_page(
        &mut self,
        owner: Client,
        p: &Value,
        event: Vec<u8>,
        first: bool,
    ) -> io::Result<()> {
        let (Some(session), Some(target)) = (
            p["sessionId"].as_str(),
            p["targetInfo"]["targetId"].as_str(),
        ) else {
            return Err(io::Error::other("missing Chromium identifiers"));
        };
        if !self.clients.contains_key(&owner) {
            return self.close_target(target);
        }
        self.map.targets.insert(target.to_owned(), owner);
        self.map.sessions.insert(
            session.to_owned(),
            Session {
                owner,
                root: target.to_owned(),
                parent: None,
            },
        );
        self.map
            .frames
            .insert(target.to_owned(), session.to_owned());
        if first && p["waitingForDebugger"] == true {
            // The driver treats a page born while its connection is attached
            // as a popup. Its initial blank tab pre-exists that connection.
            self.resume(session)?;
            let mut ready = p.clone();
            ready["waitingForDebugger"] = Value::Bool(false);
            let message = json!({"method":"Target.attachedToTarget","params":ready});
            return self.deliver(owner, serde_json::to_vec(&message)?);
        }
        self.deliver(owner, event)
    }

    fn resume(&mut self, session: &str) -> io::Result<()> {
        let id = self.number(None);
        self.browser.send(serde_json::to_vec(&json!({
            "id":id,"sessionId":session,"method":"Runtime.runIfWaitingForDebugger","params":{}
        }))?)
    }

    pub(super) fn expire_targets(&mut self, now: Instant) -> io::Result<()> {
        let creating = self
            .pending
            .values()
            .any(|(_, item)| matches!(item, Pending::Create(_)));
        let orphans: Vec<_> = self
            .map
            .waiting
            .extract_if(|_, wait| !creating || wait.at <= now)
            .filter_map(|(id, wait)| wait.event.map(|_| id))
            .collect();
        for id in orphans {
            self.close_target(&id)?;
        }
        let expired: Vec<_> = self
            .map
            .claims
            .extract_if(|_, (deadline, _)| *deadline <= now)
            .collect();
        for (id, (_, request)) in expired {
            self.refuse(request.call)?;
            self.close_target(&id)?;
        }
        Ok(())
    }
}
