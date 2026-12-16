//! Tickets and sessions, in this process's memory only.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use nb_api::control::InputTicketResponse;
use nb_api::view::Scene;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;
use zeroize::Zeroizing;

use crate::seal::{self, Key, Sealed};
use crate::{Knock, Sees, Shown, Stage, What};

/// How long a ticket opens the input area.
const TICKET_TTL: Duration = Duration::from_secs(60);
/// How long a session is remembered: longer than any request lasts once it is open.
const SESSION_TTL: Duration = Duration::from_mins(20);
/// How long one look at the state waits for a change.
const STATE_WAIT: Duration = Duration::from_secs(20);

/// The way to one request of the daemon.
#[derive(Clone)]
pub struct Door {
    pub request: String,
    /// The origin of the site, for the person to read.
    pub site: String,
    /// What the operator calls the site.
    pub name: String,
    pub knocks: mpsc::Sender<Knock>,
}

/// The input area of one daemon. Clones share it.
#[derive(Clone)]
pub struct Input {
    shared: Arc<Shared>,
}

pub(crate) struct Shared {
    /// `https://…`, without a path.
    pub url: String,
    pub parents: Vec<String>,
    held: Mutex<Held>,
}

/// Both by the hash of their secret, so that neither the secrets nor the time a lookup takes
/// says anything about one.
#[derive(Default)]
struct Held {
    tickets: HashMap<[u8; 32], Ticket>,
    sessions: HashMap<[u8; 32], Arc<Session>>,
}

struct Ticket {
    door: Door,
    user: String,
    parent: String,
    ends: Instant,
}

struct Session {
    id: String,
    door: Door,
    key: Key,
    sees: Sees,
    /// The number of the last message of acts that was taken.
    acted: AtomicU64,
    ends: Instant,
}

/// What `open` answers.
#[derive(Serialize)]
pub(crate) struct Opened {
    /// The session's secret, for the `Authorization` header.
    session: String,
    public_key: String,
}

/// Everything the page knows of the screen. Its bytes are what a submission is bound to.
#[derive(Serialize)]
struct Screen<'a> {
    request: &'a str,
    session: &'a str,
    site: &'a str,
    name: &'a str,
    version: u32,
    #[serde(flatten)]
    stage: Stage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The ticket or the session is none, or no longer one.
    Gone,
    /// Typed for a screen that is over.
    Stale,
    /// Not a message this session can open, or not what the screen asks for.
    Invalid,
    Failed,
}

impl Input {
    #[must_use]
    pub fn new(url: String, parents: Vec<String>) -> Self {
        Self {
            shared: Arc::new(Shared {
                url,
                parents,
                held: Mutex::default(),
            }),
        }
    }

    pub(crate) fn shared(&self) -> &Shared {
        &self.shared
    }

    /// May pages of `origin` hold the input area?
    #[must_use]
    pub fn takes_parent(&self, origin: &str) -> bool {
        self.shared.parents.iter().any(|parent| parent == origin)
    }

    /// A ticket that opens `door` once, for `user`, in a page of `parent`. An earlier ticket
    /// for the same request opens nothing any more.
    pub fn issue(
        &self,
        door: Door,
        user: &str,
        parent: &str,
    ) -> Result<InputTicketResponse, getrandom::Error> {
        let secret = secret()?;
        let mut held = self.held();
        held.forget_old();
        held.tickets
            .retain(|_, ticket| ticket.door.request != door.request);
        held.tickets.insert(
            digest(&secret),
            Ticket {
                door,
                user: user.to_owned(),
                parent: parent.to_owned(),
                ends: Instant::now() + TICKET_TTL,
            },
        );
        Ok(InputTicketResponse {
            ticket: secret,
            url: format!("{}{}", self.shared.url, crate::http::PAGE_PATH),
            expires_at_ms: wall_ms() + millis(TICKET_TTL),
        })
    }

    /// Trades a ticket for a session. The ticket is spent, whatever comes of it.
    pub(crate) async fn open(&self, ticket: &str, parent: &str) -> Result<Opened, Refused> {
        let ticket = {
            let mut held = self.held();
            held.forget_old();
            held.tickets.remove(&digest(ticket)).ok_or(Refused::Gone)?
        };
        if ticket.parent != parent {
            tracing::warn!(
                request = ticket.door.request,
                "a ticket came from another page"
            );
            return Err(Refused::Gone);
        }
        let failed = |error: getrandom::Error| {
            tracing::error!(%error, "no randomness");
            Refused::Failed
        };
        let (secret, key) = (secret().map_err(failed)?, Key::new().map_err(failed)?);
        let id = public_id().map_err(failed)?;
        let (reply, answer) = oneshot::channel();
        let door = ticket.door;
        let knock = Knock {
            session: id.clone(),
            what: What::Open {
                user: ticket.user,
                reply,
            },
        };
        door.knocks.send(knock).await.map_err(|_| Refused::Gone)?;
        let sees = answer.await.map_err(|_| Refused::Gone)?;
        let opened = Opened {
            public_key: URL_SAFE_NO_PAD.encode(key.public()),
            session: secret.clone(),
        };
        let mut held = self.held();
        // Whoever had it open before sees that it is gone.
        held.sessions
            .retain(|_, session| session.door.request != door.request);
        held.sessions.insert(
            digest(&secret),
            Arc::new(Session {
                id,
                door,
                key,
                sees,
                acted: AtomicU64::new(0),
                ends: Instant::now() + SESSION_TTL,
            }),
        );
        Ok(opened)
    }

    /// What to show, as soon as it is not version `seen` any more, or after a while as it is.
    pub(crate) async fn state(
        &self,
        secret: &str,
        seen: Option<u32>,
        active: bool,
    ) -> Result<Vec<u8>, Refused> {
        let session = self.session(secret)?;
        if active {
            // It may be lost: the next look says it again.
            let _ = session.door.knocks.try_send(session.knock(What::Touch));
        }
        let mut shown = session.sees.shown.clone();
        let changed = shown.wait_for(|shown| Some(shown.version) != seen);
        if let Ok(Err(_)) = tokio::time::timeout(STATE_WAIT, changed).await {
            // The daemon let go of the request without a last word.
            return Err(Refused::Gone);
        }
        // Somebody may have opened it elsewhere in the meantime.
        let session = self.session(secret)?;
        Ok(session.screen(*shown.borrow()))
    }

    /// Opens what the person typed and hands it to the daemon.
    pub(crate) async fn submit(&self, secret: &str, message: &Sealed) -> Result<(), Refused> {
        let session = self.session(secret)?;
        let (stage, plain) = session.read(message)?;
        let values = match stage {
            Stage::Login { .. } => seal::unpack_login(&plain),
            Stage::Code { min, max, .. } => seal::unpack_code(&plain, min, max),
            _ => return Err(Refused::Stale),
        }
        .ok_or(Refused::Invalid)?;
        let (reply, answer) = oneshot::channel();
        let submitted = What::Submit {
            version: message.version,
            values,
            reply,
        };
        session.pass(submitted).await?;
        match answer.await {
            Ok(true) => Ok(()),
            Ok(false) => Err(Refused::Stale),
            Err(_) => Err(Refused::Gone),
        }
    }

    /// The tab, as soon as it is not scene `seen` any more, or after a while as it is.
    pub(crate) async fn scene(&self, secret: &str, seen: Option<u64>) -> Result<Scene, Refused> {
        let session = self.session(secret)?;
        let mut scene = session.sees.scene.clone();
        let mut shown = session.sees.shown.clone();
        if shown.borrow_and_update().stage != Stage::View {
            return Err(Refused::Stale);
        }
        tokio::select! {
            biased;
            _ = shown.wait_for(|shown| shown.stage != Stage::View) => return Err(Refused::Stale),
            changed = scene.wait_for(|scene| Some(scene.number) != seen) => {
                drop(changed.map_err(|_| Refused::Stale)?);
            }
            () = tokio::time::sleep(STATE_WAIT) => {}
        }
        // Somebody may have opened it elsewhere in the meantime.
        let session = self.session(secret)?;
        Ok(session.sees.scene.borrow().clone())
    }

    /// Opens what the person did in the tab and hands it to the daemon, once and in order.
    pub(crate) async fn act(&self, secret: &str, message: &Sealed) -> Result<(), Refused> {
        let session = self.session(secret)?;
        let (stage, plain) = session.read(message)?;
        if stage != Stage::View {
            return Err(Refused::Stale);
        }
        let acts = seal::unpack_acts(&plain).ok_or(Refused::Invalid)?;
        if session.acted.fetch_max(acts.seq, Ordering::Relaxed) >= acts.seq {
            return Err(Refused::Stale);
        }
        session.pass(What::Act(acts.acts)).await
    }

    /// The person gives the tab back.
    pub(crate) async fn done(&self, secret: &str) -> Result<(), Refused> {
        self.session(secret)?.pass(What::Done).await
    }

    /// The person stops it.
    pub(crate) async fn close(&self, secret: &str) -> Result<(), Refused> {
        self.session(secret)?.pass(What::Close).await
    }

    fn session(&self, secret: &str) -> Result<Arc<Session>, Refused> {
        self.held()
            .sessions
            .get(&digest(secret))
            .filter(|session| session.ends > Instant::now())
            .cloned()
            .ok_or(Refused::Gone)
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.shared
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl Held {
    fn forget_old(&mut self) {
        let now = Instant::now();
        self.tickets.retain(|_, ticket| ticket.ends > now);
        self.sessions.retain(|_, session| session.ends > now);
    }
}

impl Session {
    fn screen(&self, shown: Shown) -> Vec<u8> {
        let screen = Screen {
            request: &self.door.request,
            session: &self.id,
            site: &self.door.site,
            name: &self.door.name,
            version: shown.version,
            stage: shown.stage,
        };
        // Only strings and numbers: it cannot fail, and an empty description opens nothing.
        serde_json::to_vec(&screen).unwrap_or_default()
    }

    /// What a message typed for the screen as it is now says, and which screen that is.
    fn read(&self, message: &Sealed) -> Result<(Stage, Zeroizing<Vec<u8>>), Refused> {
        let shown = *self.sees.shown.borrow();
        if shown.version != message.version {
            return Err(Refused::Stale);
        }
        let plain = self.key.open(message, &self.screen(shown));
        Ok((shown.stage, plain.ok_or(Refused::Invalid)?))
    }

    fn knock(&self, what: What) -> Knock {
        Knock {
            session: self.id.clone(),
            what,
        }
    }

    async fn pass(&self, what: What) -> Result<(), Refused> {
        let sent = self.door.knocks.send(self.knock(what)).await;
        sent.map_err(|_| Refused::Gone)
    }
}

fn secret() -> Result<String, getrandom::Error> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// A name for a session that is no secret.
fn public_id() -> Result<String, getrandom::Error> {
    let mut bytes = [0_u8; 8];
    getrandom::fill(&mut bytes)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn digest(secret: &str) -> [u8; 32] {
    Sha256::digest(secret.as_bytes()).into()
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn wall_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, millis)
}
