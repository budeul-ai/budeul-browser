//! Tickets and sessions, in this process's memory only.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use nb_api::view::Scene;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use crate::seal::{self, Key, Values};
use crate::{Entry, Knock, Shown, Stage};

/// How long a ticket opens the input area.
pub const TICKET_TTL: Duration = Duration::from_secs(60);
/// How long a session is remembered: longer than any request lasts once it is open.
const SESSION_TTL: Duration = Duration::from_mins(20);
/// How long one look at the state waits for a change.
const STATE_WAIT: Duration = Duration::from_secs(20);

/// The way to one sign-in request of the daemon.
#[derive(Clone)]
pub struct Door {
    pub request: String,
    /// The origin of the site's login page, for the person to read.
    pub site: String,
    /// What the operator calls the site.
    pub name: String,
    pub knocks: mpsc::Sender<Knock>,
}

/// A ticket just made. Its secret is here and nowhere else.
pub struct Issued {
    pub ticket: String,
    pub url: String,
    pub expires_at_ms: u64,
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
    sees: Entry,
    /// The number of the last message of acts that was taken.
    acted: Mutex<u64>,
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
    pub fn issue(&self, door: Door, user: &str, parent: &str) -> Result<Issued, getrandom::Error> {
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
        Ok(Issued {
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
        let knock = Knock::Open {
            session: id.clone(),
            user: ticket.user,
            reply,
        };
        let door = ticket.door;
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
                acted: Mutex::new(0),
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
            session.tell(Knock::Touch {
                session: session.id.clone(),
            });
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

    /// Opens what the person typed for version `version` and hands it to the daemon.
    pub(crate) async fn submit(
        &self,
        secret: &str,
        version: u32,
        sender: &[u8],
        sealed: &[u8],
    ) -> Result<(), Refused> {
        let session = self.session(secret)?;
        let shown = *session.sees.shown.borrow();
        if shown.version != version {
            return Err(Refused::Stale);
        }
        let plain = session
            .key
            .open(sender, sealed, &session.screen(shown))
            .ok_or(Refused::Invalid)?;
        let values: Values = match shown.stage {
            Stage::Login { .. } => seal::unpack_login(&plain),
            Stage::Code { min, max, .. } => seal::unpack_code(&plain, min, max),
            _ => return Err(Refused::Stale),
        }
        .ok_or(Refused::Invalid)?;
        let (reply, answer) = oneshot::channel();
        let knock = Knock::Submit {
            session: session.id.clone(),
            version,
            values,
            reply,
        };
        let sent = session.door.knocks.send(knock).await;
        sent.map_err(|_| Refused::Gone)?;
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
        let over = async {
            let left = shown.wait_for(|shown| shown.stage != Stage::View).await;
            drop(left);
        };
        tokio::select! {
            biased;
            () = over => return Err(Refused::Stale),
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
    pub(crate) async fn act(
        &self,
        secret: &str,
        version: u32,
        sender: &[u8],
        sealed: &[u8],
    ) -> Result<(), Refused> {
        let session = self.session(secret)?;
        let shown = *session.sees.shown.borrow();
        if shown.version != version || shown.stage != Stage::View {
            return Err(Refused::Stale);
        }
        let plain = session
            .key
            .open(sender, sealed, &session.screen(shown))
            .ok_or(Refused::Invalid)?;
        let acts = seal::unpack_acts(&plain).ok_or(Refused::Invalid)?;
        {
            let mut last = session.acted.lock().unwrap_or_else(PoisonError::into_inner);
            if acts.seq <= *last {
                return Err(Refused::Stale);
            }
            *last = acts.seq;
        }
        session
            .pass(Knock::Act {
                session: session.id.clone(),
                acts: acts.acts,
            })
            .await
    }

    /// The person gives the tab back.
    pub(crate) async fn done(&self, secret: &str) -> Result<(), Refused> {
        let session = self.session(secret)?;
        let id = session.id.clone();
        session.pass(Knock::Done { session: id }).await
    }

    /// The person stops it.
    pub(crate) async fn close(&self, secret: &str) -> Result<(), Refused> {
        let session = self.session(secret)?;
        let id = session.id.clone();
        session.pass(Knock::Close { session: id }).await
    }

    fn session(&self, secret: &str) -> Result<Arc<Session>, Refused> {
        let held = self.held();
        held.sessions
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

    async fn pass(&self, knock: Knock) -> Result<(), Refused> {
        let sent = self.door.knocks.send(knock).await;
        sent.map_err(|_| Refused::Gone)
    }

    /// Passes on what may be lost.
    fn tell(&self, knock: Knock) {
        let _ = self.door.knocks.try_send(knock);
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
