//! Opt-in shared Chromium for server workspaces. The existing single-workspace
//! server never enters this code. A virtual CDP connection owns one generation
//! of a workspace, never an entire profile. Only the supervisor can close the
//! physical browser. The profile is the boundary for cookies and site data.

mod downloads;
mod targets;
mod wire;

use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use nb_api::workspace::WorkspaceId;
use nb_cdp::protocol::{Command, network::Latency};
use nb_cdp::{Cdp, CdpOptions, Transport, frame::Frame};
use serde_json::{Value, json};
use tokio::io::DuplexStream;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use downloads::Downloads;
use targets::{Ownership, PendingTab};
use wire::{Envelope, Link};

type Client = u64;
const BROWSER: Client = 0;
const WAIT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct ServerMux {
    inbox: mpsc::Sender<Message>,
    // Last supervisor handle dropped: release every connection and the browser pipe.
    _lifetime: watch::Sender<()>,
}

enum Message {
    Open(
        WorkspaceId,
        PathBuf,
        DuplexStream,
        oneshot::Sender<io::Result<()>>,
    ),
    Packet(Client, Frame),
    Closed(Client),
    Shutdown(oneshot::Sender<io::Result<()>>),
}

fn closed() -> io::Error {
    io::Error::new(
        io::ErrorKind::BrokenPipe,
        "shared Chromium connection ended",
    )
}

impl ServerMux {
    /// Start a profile's sole CDP router. Only explicitly created targets,
    /// their popups and their child sessions are exposed to a workspace.
    pub fn start<T: Transport>(pipe: T, staging: PathBuf, visitor: bool) -> io::Result<Self> {
        Self::start_limited(
            pipe,
            staging,
            CdpOptions::default().max_message_bytes,
            visitor,
        )
    }

    fn start_limited<T: Transport>(
        pipe: T,
        staging: PathBuf,
        limit: usize,
        visitor: bool,
    ) -> io::Result<Self> {
        crate::dirs::own(&staging, crate::dirs::PRIVATE)?;
        let (inbox, rx) = mpsc::channel(512);
        let (keep, mut dropped) = watch::channel(());
        let browser = Link::start(pipe, BROWSER, &inbox, limit)?;
        let mut hub = Hub::new(inbox.clone(), browser, staging);
        hub.visitor = visitor;
        tokio::spawn(async move {
            tokio::select! {
                result = hub.run(rx) => if let Err(error) = result {
                    tracing::warn!(%error, "shared Chromium connection stopped");
                },
                _ = dropped.changed() => {}
            }
        });
        Ok(Self {
            inbox,
            _lifetime: keep,
        })
    }

    /// The driver on this connection subscribes and attaches as it would on a
    /// dedicated browser pipe. Dropping it closes only this workspace's tabs.
    pub async fn connect(&self, id: WorkspaceId, downloads: PathBuf) -> io::Result<Cdp> {
        crate::dirs::own(&downloads, crate::dirs::PRIVATE)?;
        let (client, peer) = tokio::io::duplex(256 * 1024);
        let (reply, wait) = oneshot::channel();
        self.inbox
            .send(Message::Open(id, downloads, peer, reply))
            .await
            .map_err(|_| closed())?;
        wait.await.map_err(|_| closed())??;
        Cdp::start(client, &CdpOptions::default())
    }

    pub async fn closed(&self) {
        self.inbox.closed().await;
    }

    pub async fn shutdown(&self) -> io::Result<()> {
        let (answer, done) = oneshot::channel();
        self.inbox
            .send(Message::Shutdown(answer))
            .await
            .map_err(|_| closed())?;
        let outcome = done.await.map_err(|_| closed())?;
        self.closed().await;
        outcome
    }
}

struct Workspace {
    context: Option<String>,
    id: WorkspaceId,
    link: Link,
    downloads: PathBuf,
    attach: Option<u64>,
    started: bool,
}

#[derive(Clone, Copy)]
struct Call {
    owner: Client,
    id: u64,
}

enum Pending {
    Context(Call),
    DenyDownloads(Call),
    Anchor,
    Attach,
    DownloadSetup,
    Create(PendingTab),
    Reply(Call, Option<String>),
}

struct Hub {
    visitor: bool,
    inbox: mpsc::Sender<Message>,
    browser: Link,
    clients: HashMap<Client, Workspace>,
    next_client: u64,
    next_id: u64,
    pending: HashMap<u64, (Instant, Pending)>,
    anchor: Option<String>,
    ready: bool,
    map: Ownership,
    downloads: Downloads,
}

impl Hub {
    fn new(inbox: mpsc::Sender<Message>, browser: Link, staging: PathBuf) -> Self {
        Self {
            inbox,
            browser,
            clients: HashMap::new(),
            visitor: false,
            next_client: 1,
            next_id: 1,
            pending: HashMap::new(),
            anchor: None,
            ready: false,
            map: Ownership::default(),
            downloads: Downloads::new(staging),
        }
    }

    async fn run(mut self, mut incoming: mpsc::Receiver<Message>) -> io::Result<()> {
        // Keep one unexposed blank window so closing the last tab does not take
        // down the profile while a different workspace is opening.
        self.internal(
            "Target.createTarget",
            &json!({"url":"about:blank","newWindow":true}),
            Some(Pending::Anchor),
        )?;
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                msg = incoming.recv() => match msg {
                    Some(Message::Open(id, downloads, pipe, reply)) => {
                        if !reply.is_closed() {
                            let _ = reply.send(self.open(id, downloads, pipe));
                        }
                    }
                    Some(Message::Packet(owner, Frame::Skipped {head,bytes})) => self.skipped(owner, &head, bytes)?,
                    Some(Message::Packet(BROWSER, Frame::Message(bytes))) => self.received(&bytes)?,
                    Some(Message::Packet(owner, Frame::Message(bytes))) if self.clients.contains_key(&owner) => {
                        self.command(owner, &bytes)?;
                    }
                    Some(Message::Closed(BROWSER)) | None => return Ok(()),
                    Some(Message::Closed(owner)) => self.disconnect(owner)?,
                    Some(Message::Shutdown(answer)) => {
                        let _ = answer.send(self.shutdown(&mut incoming).await);
                        return Ok(());
                    }
                    _ => {}
                },
                _ = tick.tick() => self.expire()?,
            }
        }
    }

    // Keep reading the browser's pipe through its actual exit so it can finish
    // writing the profile. Closing the pipe early can interrupt that shutdown.
    async fn shutdown(&mut self, incoming: &mut mpsc::Receiver<Message>) -> io::Result<()> {
        self.clients.clear();
        self.internal("Browser.close", &json!({}), None)?;
        let eof = async {
            while let Some(next) = incoming.recv().await {
                match next {
                    Message::Closed(BROWSER) => break,
                    Message::Open(_, _, _, reply) => {
                        let _ = reply.send(Err(closed()));
                    }
                    Message::Shutdown(other) => {
                        let _ = other.send(Err(closed()));
                    }
                    _ => {}
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(5), eof)
            .await
            .map_err(|_| {
                io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Chromium did not close the CDP pipe",
                )
            })
    }

    fn open(&mut self, id: WorkspaceId, downloads: PathBuf, pipe: DuplexStream) -> io::Result<()> {
        if self
            .clients
            .values()
            .any(|c| c.id == id || c.downloads == downloads)
            || self.downloads.staging == downloads
        {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "workspace or download directory already in use",
            ));
        }
        let owner = self.next_client;
        self.next_client += 1;
        let link = Link::start(
            pipe,
            owner,
            &self.inbox,
            CdpOptions::default().max_message_bytes,
        )?;
        self.clients.insert(
            owner,
            Workspace {
                context: None,
                id,
                link,
                downloads,
                attach: None,
                started: false,
            },
        );
        Ok(())
    }

    fn disconnect(&mut self, owner: Client) -> io::Result<()> {
        let Some(workspace) = self.clients.remove(&owner) else {
            return Ok(());
        };
        if let Some(id) = workspace.context {
            self.internal(
                "Target.disposeBrowserContext",
                &json!({"browserContextId":id}),
                None,
            )?;
        }
        for target in self.map.remove_owner(owner) {
            self.close_target(&target)?;
        }
        self.cancel_downloads(owner)?;
        self.pending.retain(
            |_, (_, pending)| !matches!(pending, Pending::Reply(call, _) if call.owner == owner),
        );
        Ok(())
    }

    fn expire(&mut self) -> io::Result<()> {
        let now = Instant::now();
        let expired: Vec<_> = self
            .pending
            .extract_if(|_, (due, _)| *due <= now)
            .map(|(_, (_, item))| item)
            .collect();
        for item in expired {
            match item {
                Pending::Reply(..) => {} // the virtual client has its own deadline
                Pending::Create(request) => self.refuse(request.call)?,
                Pending::Anchor
                | Pending::Attach
                | Pending::DownloadSetup
                | Pending::Context(_)
                | Pending::DenyDownloads(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "shared Chromium setup timed out",
                    ));
                }
            }
        }
        self.expire_targets(now)
    }

    fn number(&mut self, pending: Option<Pending>) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        if let Some(pending) = pending {
            self.pending.insert(id, (Instant::now() + WAIT, pending));
        }
        id
    }

    fn internal(
        &mut self,
        method: &str,
        params: &Value,
        pending: Option<Pending>,
    ) -> io::Result<()> {
        let id = self.number(pending);
        self.browser.send(serde_json::to_vec(
            &json!({"id":id,"method":method,"params":params}),
        )?)
    }

    fn deliver(&mut self, owner: Client, bytes: Vec<u8>) -> io::Result<()> {
        if self
            .clients
            .get(&owner)
            .is_some_and(|c| c.link.send(bytes).is_err())
        {
            // A slow reader terminates its own connection only.
            self.disconnect(owner)?;
        }
        Ok(())
    }

    fn answer(&mut self, call: Call, result: &Value) -> io::Result<()> {
        self.deliver(
            call.owner,
            serde_json::to_vec(&json!({"id":call.id,"result":result}))?,
        )
    }

    fn refuse(&mut self, call: Call) -> io::Result<()> {
        let message = json!({"id":call.id,"error":{"code":-32000,"message":"not available in this workspace"}});
        self.deliver(call.owner, serde_json::to_vec(&message)?)
    }

    fn command(&mut self, owner: Client, bytes: &[u8]) -> io::Result<()> {
        let Ok(mut cmd) = serde_json::from_slice::<Envelope<'_>>(bytes) else {
            return self.disconnect(owner);
        };
        let (Some(id), Some(method)) = (cmd.id, cmd.method) else {
            return self.disconnect(owner);
        };
        let call = Call { owner, id };
        if cmd.error.is_some() || cmd.result.is_some() {
            return self.refuse(call);
        }
        if method == "Target.setAutoAttach" {
            let options = parse(cmd.params)?;
            if options != json!({"autoAttach":true,"waitForDebuggerOnStart":true,"flatten":true}) {
                return self.refuse(call);
            }
        }
        if let Some(session) = cmd.session_id {
            if !self.map.has_session(owner, session) {
                return self.refuse(call);
            }
            let allowed = if session_method(method) {
                true
            } else if self.visitor {
                false
            } else if method == Latency::METHOD {
                scoped_latency(&parse(cmd.params)?)
            } else {
                is_cookie_method(method) && scoped_cookie_command(method, &parse(cmd.params)?)
            };
            if !allowed {
                return self.refuse(call);
            }
        } else {
            match method {
                "Browser.getVersion" => {}
                "Target.setAutoAttach" => {
                    let ws = self.clients.get_mut(&owner).ok_or_else(closed)?;
                    if ws.started || ws.attach.is_some() {
                        return self.refuse(call);
                    }
                    ws.attach = Some(call.id);
                    return self.start_workspace(owner);
                }
                "Browser.setDownloadBehavior" => return self.answer(call, &json!({})),
                "Browser.close" => {
                    self.answer(call, &json!({}))?;
                    if let Some(workspace) = self.clients.get_mut(&owner) {
                        workspace.link.finish();
                    }
                    return self.disconnect(owner);
                }
                "Target.createTarget" => {
                    let params = parse(cmd.params)?;
                    if params["url"] != "about:blank" || !self.clients[&owner].started {
                        return self.refuse(call);
                    }
                    return self.create(call, false);
                }
                "Target.getTargetInfo" | "Target.closeTarget" | "Browser.getWindowForTarget" => {
                    let params = parse(cmd.params)?;
                    let Some(target) = params["targetId"]
                        .as_str()
                        .filter(|id| self.map.has_target(owner, id))
                    else {
                        return self.refuse(call);
                    };
                    return self.internal(
                        method,
                        &json!({"targetId":target}),
                        Some(Pending::Reply(call, None)),
                    );
                }
                _ => return self.refuse(call),
            }
        }
        cmd.id = Some(self.number(Some(Pending::Reply(
            call,
            cmd.session_id.map(str::to_owned),
        ))));
        self.browser.send(serde_json::to_vec(&cmd)?)
    }

    fn start_workspace(&mut self, owner: Client) -> io::Result<()> {
        if self.ready
            && let Some(id) = self.clients.get(&owner).and_then(|ws| ws.attach)
        {
            let call = Call { owner, id };
            if self.visitor && !self.clients[&owner].id.is_default() {
                self.internal(
                    "Target.createBrowserContext",
                    &json!({"disposeOnDetach":true}),
                    Some(Pending::Context(call)),
                )?;
            } else {
                self.create(call, true)?;
            }
        }
        Ok(())
    }

    // Chromium and our typed client put the command id first. An oversized
    // event has no owner to notify. Never log the prefix: it may contain
    // page data. The frame reader has already drained through the delimiter.
    fn skipped(&mut self, owner: Client, head: &[u8], size: usize) -> io::Result<()> {
        let Some(digits) = head.strip_prefix(br#"{"id":"#) else {
            tracing::warn!(size, "skipped oversized CDP event");
            return Ok(());
        };
        let end = digits.iter().take_while(|d| d.is_ascii_digit()).count();
        let Some(id) = std::str::from_utf8(&digits[..end])
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
        else {
            return Ok(());
        };
        let call = if owner == BROWSER {
            match self.pending.remove(&id) {
                Some((_, Pending::Reply(call, _))) => call,
                Some((_, Pending::Create(request))) => request.call,
                Some(_) => return Err(io::Error::other("oversized Chromium setup response")),
                None => return Ok(()),
            }
        } else {
            Call { owner, id }
        };
        self.deliver(call.owner, serde_json::to_vec(&json!({
            "id":call.id, "error":{"code":-32000,"message":"CDP message exceeds the workspace size limit"}
        }))?)
    }

    fn received(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut message: Envelope = serde_json::from_slice(bytes)?;
        let Some(id) = message.id else {
            return self.event(&message, bytes);
        };
        let Some((_, pending)) = self.pending.remove(&id) else {
            return Ok(());
        };
        match pending {
            Pending::Reply(call, session) => {
                // Never deliver a reply from an unrelated child or a detached
                // generation, even when the original numeric ids were identical.
                if message.session_id.is_some() && session.as_deref() != message.session_id
                    || session
                        .as_deref()
                        .is_some_and(|sid| !self.map.has_session(call.owner, sid))
                {
                    return self.refuse(call);
                }
                message.id = Some(call.id);
                self.deliver(call.owner, serde_json::to_vec(&message)?)
            }
            Pending::Create(request) => self.created(request, &parse(message.result)?),
            _ if message.error.is_some() => {
                Err(io::Error::other("Chromium refused shared session setup"))
            }
            Pending::Context(call) => {
                let context = parse(message.result)?["browserContextId"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| io::Error::other("missing public browser context"))?
                    .to_owned();
                if let Some(client) = self.clients.get_mut(&call.owner) {
                    client.context = Some(context.clone());
                    self.internal(
                        "Browser.setDownloadBehavior",
                        &json!({"behavior":"deny","browserContextId":context}),
                        Some(Pending::DenyDownloads(call)),
                    )
                } else {
                    self.internal(
                        "Target.disposeBrowserContext",
                        &json!({"browserContextId":context}),
                        None,
                    )
                }
            }
            Pending::DenyDownloads(call) => {
                if self.clients.contains_key(&call.owner) {
                    self.create(call, true)
                } else {
                    Ok(())
                }
            }
            Pending::Anchor => {
                let result = parse(message.result)?;
                let target_id = result["targetId"]
                    .as_str()
                    .ok_or_else(|| io::Error::other("missing anchor id"))?;
                self.anchor = Some(target_id.to_owned());
                self.internal(
                    "Target.setAutoAttach",
                    &json!({"autoAttach":true,"waitForDebuggerOnStart":true,"flatten":true}),
                    Some(Pending::Attach),
                )
            }
            Pending::Attach => {
                let args = json!({"behavior":"allowAndName","downloadPath":self.downloads.staging,"eventsEnabled":true});
                self.internal(
                    "Browser.setDownloadBehavior",
                    &args,
                    Some(Pending::DownloadSetup),
                )
            }
            Pending::DownloadSetup => {
                self.ready = true;
                for owner in self.clients.keys().copied().collect::<Vec<_>>() {
                    self.start_workspace(owner)?;
                }
                Ok(())
            }
        }
    }
}

fn parse(raw: Option<&serde_json::value::RawValue>) -> io::Result<Value> {
    raw.map_or(Ok(Value::Null), |s| {
        serde_json::from_str(s.get()).map_err(io::Error::from)
    })
}

// Only allow the driver's literal web-origin rule and its reset. No global
// pattern, offline mode, extra fields or arbitrary emulation commands.
fn scoped_latency(params: &Value) -> bool {
    let rules = &params["matchedNetworkConditions"];
    let expected = if rules.as_array().is_some_and(Vec::is_empty) {
        Latency::default()
    } else {
        let Some(origin) = rules[0]["urlPattern"]
            .as_str()
            .and_then(|p| p.strip_suffix("/*"))
        else {
            return false;
        };
        let Some(ms) = rules[0]["latency"]
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
        else {
            return false;
        };
        if !(1..=nb_api::tools::DiagnosticOp::MAX_LATENCY_MS).contains(&ms) {
            return false;
        }
        // Rebuild and compare the entire command. Only the canonical
        // spelling of a literal IPv6 host will round-trip.
        let Some(rule) = Latency::for_origin(&origin.replace(r"\:", ":"), ms) else {
            return false;
        };
        rule
    };
    *params == json!(expected)
}

// Only the driver, after binding a tool call to a page, may send these
// commands. Never allow browser-wide queries, empty URLs or bulk deletion.
fn is_cookie_method(method: &str) -> bool {
    matches!(
        method,
        "Network.getCookies" | "Network.setCookie" | "Network.deleteCookies"
    )
}

fn scoped_cookie_command(method: &str, params: &Value) -> bool {
    let single_web_url = |v: &Value| {
        v.as_str().is_some_and(|s| {
            let origin = nb_driver::origin(s);
            (origin.starts_with("http://") || origin.starts_with("https://"))
                && s.strip_prefix(&origin)
                    .is_some_and(|path| path.starts_with('/'))
                && !s.contains(['?', '#'])
                && !s.chars().any(char::is_control)
        })
    };
    let Some(fields) = params.as_object() else {
        return false;
    };
    if method == "Network.getCookies" {
        return fields.len() == 1
            && params["urls"]
                .as_array()
                .is_some_and(|list| list.len() == 1 && single_web_url(&list[0]));
    }
    if !is_cookie_method(method)
        || !single_web_url(&params["url"])
        || params["name"].as_str().is_none_or(str::is_empty)
        || !params["path"].as_str().is_some_and(|v| v.starts_with('/'))
    {
        return false;
    }
    let common = ["name", "domain", "url", "path"];
    if method == "Network.deleteCookies" {
        return params["domain"].as_str().is_some_and(|s| !s.is_empty())
            && fields.keys().all(|s| common.contains(&s.as_str()));
    }
    params["value"].is_string()
        && fields.keys().all(|s| {
            common.contains(&s.as_str())
                || matches!(
                    s.as_str(),
                    "value" | "secure" | "httpOnly" | "sameSite" | "expires"
                )
        })
}

/// These are the only renderer-scoped command families sent by nb-driver.
/// In particular, possession of a tab session never grants browser-level access.
fn session_method(method: &str) -> bool {
    matches!(
        method,
        "Target.setAutoAttach"
            | "Runtime.runIfWaitingForDebugger"
            | "Page.enable"
            | "Page.setLifecycleEventsEnabled"
            | "Page.addScriptToEvaluateOnNewDocument"
            | "Page.createIsolatedWorld"
            | "Page.getFrameTree"
            | "Page.navigate"
            | "Page.reload"
            | "Page.stopLoading"
            | "Page.getNavigationHistory"
            | "Page.navigateToHistoryEntry"
            | "Page.getLayoutMetrics"
            | "Page.captureScreenshot"
            | "Page.bringToFront"
            | "Page.startScreencast"
            | "Page.stopScreencast"
            | "Page.screencastFrameAck"
            | "Page.handleJavaScriptDialog"
            | "Page.setInterceptFileChooserDialog"
            | "Network.enable"
            | "Runtime.enable"
            | "Runtime.addBinding"
            | "Runtime.callFunctionOn"
            | "Runtime.releaseObjectGroup"
            | "Input.dispatchMouseEvent"
            | "Input.dispatchKeyEvent"
            | "Input.insertText"
            | "Input.imeSetComposition"
            | "DOM.resolveNode"
            | "DOM.scrollIntoViewIfNeeded"
            | "DOM.getContentQuads"
            | "DOM.getNodeForLocation"
            | "DOM.focus"
            | "DOM.getFrameOwner"
            | "DOM.describeNode"
            | "DOMSnapshot.captureSnapshot"
            | "Accessibility.getFullAXTree"
            | "Accessibility.getPartialAXTree"
    )
}

#[cfg(test)]
mod tests;
