use std::sync::atomic::AtomicU32;
use std::time::Instant as StdInstant;

use nb_api::Secret;
use nb_api::control::ControlState;
use nb_api::tools::SiteSeen;
use nb_api::view::{Act, Scene};
use nb_driver::signin::{Cleaned, Digits, Entered, Entry, NotSent, Screen, Seen};
use nb_input::{Ended, Entry as Sees, Knock, Note, Shown, Stage, Values};
use tokio::sync::oneshot;

use super::clerk::Hands;
use super::*;
use crate::browser::BrowserState;
use crate::control::Releaser;
use crate::journal::tests::Scratch;

const APP: &str = "https://chat.example.com";
const CODE: Screen = Screen::Code(Digits { min: 6, max: 6 });

/// Hands that do what the test says and count.
struct Fake {
    entered: VecDeque<Entered>,
    /// How long the site takes.
    slow: Duration,
    cleans: Cleaned,
    looks: Option<Screen>,
    /// What the tab shows when the person is done with it.
    now: Option<Seen>,
    scene: watch::Sender<Scene>,
    count: Arc<Count>,
}

#[derive(Default)]
struct Count {
    enters: AtomicU32,
    cleared: AtomicU32,
    cleans: AtomicU32,
    acts: AtomicU32,
}

fn read(count: &AtomicU32) -> u32 {
    count.load(Ordering::Relaxed)
}

impl Hands for Fake {
    async fn enter(&mut self, _: &Entry, cancel: &Cancel) -> Entered {
        self.count.enters.fetch_add(1, Ordering::Relaxed);
        tokio::select! {
            () = tokio::time::sleep(self.slow) => {
                self.entered.pop_front().expect("another submission")
            }
            () = cancel.cancelled() => Entered::Sent(Seen::Cancelled),
        }
    }

    async fn approved(&mut self, _: &Cancel) -> Seen {
        tokio::time::sleep(Duration::from_secs(400)).await;
        Seen::LeftLogin
    }

    async fn clear_secret(&mut self) {
        self.count.cleared.fetch_add(1, Ordering::Relaxed);
    }

    fn clean(&mut self) -> impl Future<Output = Cleaned> + Send {
        self.count.cleans.fetch_add(1, Ordering::Relaxed);
        std::future::ready(self.cleans)
    }

    fn look(&mut self, _: &Cancel) -> impl Future<Output = Option<Screen>> + Send {
        std::future::ready(self.looks)
    }

    fn view(&mut self) -> Option<watch::Receiver<Scene>> {
        Some(self.scene.subscribe())
    }

    fn act(&mut self, _: Act) -> impl Future<Output = ()> + Send {
        self.count.acts.fetch_add(1, Ordering::Relaxed);
        std::future::ready(())
    }

    fn now(&mut self) -> impl Future<Output = Option<Seen>> + Send {
        std::future::ready(self.now)
    }
}

struct Bench {
    app: AppState,
    input: Inputs,
    events: tokio::sync::broadcast::Receiver<Arc<DaemonEvent>>,
    count: Arc<Count>,
    id: String,
    _volume: Scratch,
}

/// A workspace whose agent asked for a sign-in, and what the site will do.
fn asked(screen: impl Into<Option<Screen>>, entered: &[Entered]) -> Bench {
    asked_with(screen, entered, |_| {})
}

fn asked_with(
    screen: impl Into<Option<Screen>>,
    entered: &[Entered],
    change: impl FnOnce(&mut Fake),
) -> Bench {
    let volume = Scratch::new();
    let rules = volume.0.join("rules.json");
    let site = r#"{"version": 1, "sites": [{"name": "시험", "login": {
        "origin": "https://login.example", "path": "/in", "username": [{"id": "id"}],
        "password": [{"id": "pw"}], "submit": [{"id": "go"}]}}]}"#;
    std::fs::create_dir_all(&volume.0).unwrap();
    std::fs::write(&rules, site).unwrap();
    let (data, rules) = (volume.0.display().to_string(), rules.display().to_string());
    let config = Config::from_lookup(|name| {
        Some(match name {
            "BUDEUL_BROWSER_MULTI_WORKSPACE" => "1".to_owned(),
            "BUDEUL_BROWSER_DATA_DIR" => data.clone(),
            "BUDEUL_BROWSER_INPUT_LISTEN" => "127.0.0.1:0".to_owned(),
            "BUDEUL_BROWSER_INPUT_URL" => "https://input.example.com".to_owned(),
            "BUDEUL_BROWSER_INPUT_PARENTS" => APP.to_owned(),
            "BUDEUL_BROWSER_INPUT_RULES" => rules.clone(),
            _ => return None,
        })
    })
    .unwrap();
    std::fs::create_dir_all(config.journal_dir()).unwrap();
    let input = Inputs::new(&config, config.input.as_ref().unwrap()).unwrap();
    let (_, browser) = watch::channel(BrowserState::default());
    let mut app = AppState::open(Arc::new(config), browser, StdInstant::now()).unwrap();
    app.input = Some(input.clone());
    input.tell(app.events.clone());
    let events = app.events.listen();
    let count = Arc::new(Count::default());
    let mut hands = Fake {
        entered: entered.iter().copied().collect(),
        slow: Duration::from_secs(1),
        cleans: Cleaned::Cleared,
        looks: None,
        now: None,
        scene: watch::Sender::new(Scene::default()),
        count: Arc::clone(&count),
    };
    change(&mut hands);
    let site = ("https://login.example".to_owned(), "시험".to_owned());
    let pending = input
        .begin(
            &app,
            HelpReason::SignIn,
            "로그인해 주세요",
            site,
            hands,
            screen.into(),
        )
        .unwrap();
    let HelpData::Pending {
        request_id,
        stage: InputStage::Waiting,
        ..
    } = pending
    else {
        panic!("{pending:?}");
    };
    Bench {
        app,
        input,
        events,
        count,
        id: request_id,
        _volume: volume,
    }
}

impl Bench {
    fn state(&self) -> ControlState {
        self.app.control.state()
    }

    fn knock(&self) -> mpsc::Sender<Knock> {
        self.input.by_id(&self.id).unwrap().knocks.clone()
    }

    /// The person opens it. `None` when they are turned away.
    async fn open(&self, session: &str) -> Option<watch::Receiver<Shown>> {
        Some(self.enter(session).await?.shown)
    }

    async fn enter(&self, session: &str) -> Option<Sees> {
        let (reply, answer) = oneshot::channel();
        let knock = Knock::Open {
            session: session.to_owned(),
            user: "김철수".to_owned(),
            reply,
        };
        self.knock().send(knock).await.unwrap();
        answer.await.ok()
    }

    async fn send(&self, session: &str, version: u32, values: Values) -> bool {
        let (reply, answer) = oneshot::channel();
        let knock = Knock::Submit {
            session: session.to_owned(),
            version,
            values,
            reply,
        };
        self.knock().send(knock).await.unwrap();
        answer.await.unwrap()
    }

    /// Types what is asked for now, and returns the next screen that asks or ends.
    async fn submit(&self, shown: &mut watch::Receiver<Shown>) -> Stage {
        let now = *shown.borrow_and_update();
        let values = match now.stage {
            Stage::Login { .. } => login(),
            Stage::Code { .. } => Values::Code(Secret::new("482913".to_owned())),
            other => panic!("{other:?} asks for nothing"),
        };
        assert!(self.send("s1", now.version, values).await);
        next(shown).await
    }

    async fn status(&self) -> Result<HelpData, ApiError> {
        let workspace = WorkspaceId::default();
        self.input
            .status(&workspace, &self.id, &Cancel::new())
            .await
    }
}

fn login() -> Values {
    Values::Login {
        username: Secret::new("달토끼".to_owned()),
        password: Secret::new("나무".to_owned()),
    }
}

async fn next(shown: &mut watch::Receiver<Shown>) -> Stage {
    let waited = shown.wait_for(|shown| shown.stage != Stage::Working);
    waited.await.unwrap().stage
}

fn site_of(data: &HelpData) -> Option<SiteSeen> {
    match data {
        HelpData::HandedBack { by, site, .. } => {
            assert_eq!(by, "김철수");
            *site
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn the_agent_goes_on_after_the_person_signed_in() {
    let mut bench = asked(Screen::Login, &[Entered::Sent(Seen::LeftLogin)]);
    assert_eq!(bench.state(), ControlState::HelpRequested);
    let listed = bench.input.list();
    assert_eq!((listed.len(), listed[0].name.as_str()), (1, "시험"));

    let mut shown = bench.open("s1").await.unwrap();
    assert_eq!(bench.state(), ControlState::Human);
    let refused = bench.app.control.take(Some("other"), None).unwrap_err();
    assert_eq!(refused.code, ErrorCode::WrongState);
    let refused = bench
        .app
        .control
        .release(Releaser::Scope(None), None)
        .unwrap_err();
    assert_eq!(
        refused.code,
        ErrorCode::WrongState,
        "only the sign-in's own end gives it back"
    );
    assert!(bench.app.control.admit(ToolName::Snapshot).is_err());
    assert!(matches!(
        bench.status().await,
        Ok(HelpData::Pending {
            stage: InputStage::Open,
            ..
        })
    ));

    let ended = bench.submit(&mut shown).await;
    assert_eq!(
        ended,
        Stage::Ended {
            how: Ended::LeftLoginPage
        }
    );
    assert_eq!(bench.state(), ControlState::Agent);
    assert_eq!(
        site_of(&bench.status().await.unwrap()),
        Some(SiteSeen::LeftLoginPage)
    );
    assert_eq!(
        (read(&bench.count.enters), read(&bench.count.cleans)),
        (1, 1)
    );
    assert_eq!(bench.input.list(), []);
    // The result was read; the next browser call is still told that somebody had the tab.
    let span = bench.app.control.handed_back().unwrap();
    assert!(
        span.held && span.by.as_deref() == Some("김철수"),
        "{span:?}"
    );
    let mut changes = 0;
    while let Ok(event) = bench.events.try_recv() {
        changes += u32::from(event.name() == "input_changed");
    }
    assert_eq!(changes, 3, "asked, opened, ended");
}

#[tokio::test(start_paused = true)]
async fn nobody_opens_it() {
    let bench = asked(Screen::Login, &[]);
    for _ in 0..29 {
        let status = bench.status().await.unwrap();
        assert!(matches!(
            status,
            HelpData::Pending {
                stage: InputStage::Waiting,
                ..
            }
        ));
    }
    // The thirtieth look and the limit end in the same instant: either may come first.
    let _ = bench.status().await;
    let ended = bench.status().await.unwrap();
    assert_eq!(ended, HelpData::NobodyCame { waited_ms: 600_000 });
    assert_eq!(bench.state(), ControlState::Agent);
    assert!(bench.input.ticket(&bench.id, "u1", APP).is_err());
}

#[tokio::test(start_paused = true)]
async fn the_app_ends_it() {
    let bench = asked(Screen::Login, &[]);
    bench.input.cancel(&bench.id).unwrap();
    assert!(matches!(
        bench.status().await,
        Ok(HelpData::Declined { .. })
    ));
    assert_eq!(bench.state(), ControlState::Agent);
    assert!(bench.input.cancel(&bench.id).is_err(), "it has ended");

    // Also while it is open: what was typed is cleared first.
    let bench = asked(Screen::Login, &[]);
    let mut shown = bench.open("s1").await.unwrap();
    bench.input.cancel(&bench.id).unwrap();
    shown
        .wait_for(|shown| matches!(shown.stage, Stage::Ended { .. }))
        .await
        .unwrap();
    assert!(matches!(
        bench.status().await,
        Ok(HelpData::Declined { .. })
    ));
    assert_eq!(
        (read(&bench.count.enters), read(&bench.count.cleans)),
        (0, 1)
    );
}

#[tokio::test(start_paused = true)]
async fn stopping_before_and_after_something_was_sent() {
    let bench = asked(Screen::Login, &[]);
    let mut shown = bench.open("s1").await.unwrap();
    let close = || Knock::Close {
        session: "s1".to_owned(),
    };
    bench.knock().send(close()).await.unwrap();
    shown
        .wait_for(|shown| shown.stage == Stage::Ended { how: Ended::Closed })
        .await
        .unwrap();
    assert!(matches!(
        bench.status().await,
        Ok(HelpData::Declined { .. })
    ));

    let bench = asked(Screen::Login, &[]);
    let mut shown = bench.open("s1").await.unwrap();
    let version = shown.borrow().version;
    assert!(bench.send("s1", version, login()).await);
    bench.knock().send(close()).await.unwrap();
    assert_eq!(next(&mut shown).await, Stage::Ended { how: Ended::Closed });
    // The site may have let them in: the agent looks, and is not told that nothing happened.
    assert_eq!(
        site_of(&bench.status().await.unwrap()),
        Some(SiteSeen::Unknown)
    );
    assert_eq!(read(&bench.count.cleans), 1);
}

#[tokio::test(start_paused = true)]
async fn three_tries_and_no_more() {
    let again = Entered::Sent(Seen::Screen(Screen::Login));
    let bench = asked(Screen::Login, &[again; 3]);
    let mut shown = bench.open("s1").await.unwrap();
    for tries_left in [2, 1] {
        let stage = bench.submit(&mut shown).await;
        assert_eq!(
            stage,
            Stage::Login {
                tries_left,
                note: Some(Note::Again)
            }
        );
    }
    assert_eq!(
        bench.submit(&mut shown).await,
        Stage::Ended {
            how: Ended::StillOnLoginPage
        }
    );
    assert_eq!(
        site_of(&bench.status().await.unwrap()),
        Some(SiteSeen::StillOnLoginPage)
    );
    assert_eq!(
        (read(&bench.count.enters), read(&bench.count.cleared)),
        (3, 2)
    );
}

#[tokio::test(start_paused = true)]
async fn a_code_and_an_approval_come_in_the_same_request() {
    let steps = [
        Entered::Sent(Seen::Screen(CODE)),
        Entered::Sent(Seen::Screen(CODE)),
        Entered::Sent(Seen::Screen(Screen::Approve)),
    ];
    let bench = asked(Screen::Login, &steps);
    let mut shown = bench.open("s1").await.unwrap();
    let code = |tries_left, note| Stage::Code {
        min: 6,
        max: 6,
        tries_left,
        note,
    };
    assert_eq!(bench.submit(&mut shown).await, code(3, None));
    assert_eq!(bench.submit(&mut shown).await, code(2, Some(Note::Again)));
    assert_eq!(bench.submit(&mut shown).await, Stage::Approve);
    // 400 s for the phone: longer than somebody may do nothing elsewhere.
    let ended =
        shown.wait_for(|shown| shown.stage != Stage::Approve && shown.stage != Stage::Working);
    assert_eq!(
        ended.await.unwrap().stage,
        Stage::Ended {
            how: Ended::LeftLoginPage
        }
    );
    assert_eq!(
        site_of(&bench.status().await.unwrap()),
        Some(SiteSeen::LeftLoginPage)
    );
    assert_eq!(read(&bench.count.enters), 3);
}

#[tokio::test(start_paused = true)]
async fn it_ends_after_five_idle_minutes_and_fifteen_in_all() {
    let began = tokio::time::Instant::now();
    let bench = asked(Screen::Login, &[]);
    let mut shown = bench.open("s1").await.unwrap();
    shown
        .wait_for(|shown| {
            shown.stage
                == Stage::Ended {
                    how: Ended::Expired,
                }
        })
        .await
        .unwrap();
    assert_eq!(began.elapsed(), Duration::from_mins(5));
    let ended = bench.status().await.unwrap();
    assert!(
        matches!(
            ended,
            HelpData::LeftIdle {
                idle_ms: 300_000,
                ..
            }
        ),
        "{ended:?}"
    );
    assert_eq!(
        (bench.state(), read(&bench.count.cleans)),
        (ControlState::Agent, 1)
    );

    // Typing keeps it open and opening it again does too, but not for longer than it lasts.
    let began = tokio::time::Instant::now();
    let bench = asked(Screen::Login, &[]);
    let _first = bench.open("s1").await.unwrap();
    for minute in 0..14 {
        tokio::time::sleep(Duration::from_mins(1)).await;
        if minute == 7 {
            bench.open("s1").await.unwrap();
        }
        let touch = Knock::Touch {
            session: "s1".to_owned(),
        };
        bench.knock().send(touch).await.unwrap();
    }
    while bench.state() == ControlState::Human {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    assert_eq!(began.elapsed().as_secs(), 15 * 60 + 1);
}

#[tokio::test(start_paused = true)]
async fn the_last_place_it_was_opened_in_is_the_one_that_counts() {
    let bench = asked(Screen::Login, &[Entered::Sent(Seen::LeftLogin)]);
    let first = bench.open("s0").await.unwrap();
    let before = first.borrow().version;
    let mut second = bench.open("s1").await.unwrap();
    // A message typed before it was opened again, and one from the first place.
    assert!(!bench.send("s1", before, login()).await);
    let now = second.borrow().version;
    assert!(!bench.send("s0", now, login()).await);
    bench
        .knock()
        .send(Knock::Close {
            session: "s0".to_owned(),
        })
        .await
        .unwrap();
    assert_eq!(read(&bench.count.enters), 0);
    assert_eq!(
        bench.submit(&mut second).await,
        Stage::Ended {
            how: Ended::LeftLoginPage
        }
    );
}

#[tokio::test(start_paused = true)]
async fn a_page_that_changed_is_looked_at_again_before_another_try() {
    let steps = [
        Entered::NotSent(NotSent::Busy),
        Entered::NotSent(NotSent::Changed),
        Entered::Sent(Seen::LeftLogin),
    ];
    let bench = asked_with(Screen::Login, &steps, |hands| {
        hands.looks = Some(Screen::Login);
    });
    let mut shown = bench.open("s1").await.unwrap();
    for note in [Note::Busy, Note::Unsent] {
        let stage = bench.submit(&mut shown).await;
        assert_eq!(
            stage,
            Stage::Login {
                tries_left: 3,
                note: Some(note)
            }
        );
    }
    assert_eq!(
        bench.submit(&mut shown).await,
        Stage::Ended {
            how: Ended::LeftLoginPage
        }
    );

    // It is no screen that is registered any more: the person gets the tab itself.
    let bench = asked(Screen::Login, &[Entered::NotSent(NotSent::Changed)]);
    let mut shown = bench.open("s1").await.unwrap();
    assert_eq!(bench.submit(&mut shown).await, Stage::View);
}

#[tokio::test(start_paused = true)]
async fn a_screen_no_rule_knows_goes_on_in_the_tab_itself() {
    let seen = [
        (Seen::PersonCheck, Seen::LeftLogin, SiteSeen::LeftLoginPage),
        (Seen::Unknown, Seen::PersonCheck, SiteSeen::PersonCheck),
        (
            Seen::Unknown,
            Seen::Screen(Screen::Login),
            SiteSeen::StillOnLoginPage,
        ),
    ];
    for (check, now, site) in seen {
        let bench = asked_with(Screen::Login, &[Entered::Sent(check)], |hands| {
            hands.now = Some(now);
        });
        let mut shown = bench.open("s1").await.unwrap();
        assert_eq!(bench.submit(&mut shown).await, Stage::View, "{check:?}");
        assert_eq!(bench.state(), ControlState::Human);
        assert_eq!(read(&bench.count.cleans), 0, "the site may still need it");
        // Another place of the same person does nothing here.
        bench.knock().send(press("s0")).await.unwrap();
        bench.knock().send(press("s1")).await.unwrap();
        bench.knock().send(done("s0")).await.unwrap();
        bench.knock().send(done("s1")).await.unwrap();
        assert_eq!(
            next_after_view(&mut shown).await,
            Stage::Ended { how: Ended::Done }
        );
        assert_eq!(site_of(&bench.status().await.unwrap()), Some(site));
        assert_eq!(
            (read(&bench.count.acts), read(&bench.count.cleans)),
            (2, 1),
            "two acts of one place"
        );
        assert_eq!(bench.state(), ControlState::Agent);
    }
}

#[tokio::test(start_paused = true)]
async fn a_page_that_is_no_sign_in_is_shown_as_it_is() {
    let scene = watch::Sender::new(Scene::default());
    let ask = || {
        let scene = scene.clone();
        asked_with(None, &[], |hands| hands.scene = scene)
    };
    // They only looked around in it, and turned it down.
    let bench = ask();
    assert!(bench.input.list()[0].view);
    let mut sees = bench.enter("s1").await.unwrap();
    assert_eq!(next(&mut sees.shown).await, Stage::View);
    scene.send_modify(|scene| scene.number = 5);
    sees.scene
        .wait_for(|scene| scene.number == 5)
        .await
        .unwrap();
    let close = || Knock::Close {
        session: "s1".to_owned(),
    };
    let (x, y) = (1.0, 1.0);
    let looked = Knock::Act {
        session: "s1".to_owned(),
        acts: vec![
            Act::Move { x, y },
            Act::Wheel {
                x,
                y,
                dx: 0.0,
                dy: 90.0,
            },
        ],
    };
    bench.knock().send(looked).await.unwrap();
    bench.knock().send(close()).await.unwrap();
    assert_eq!(
        next_after_view(&mut sees.shown).await,
        Stage::Ended { how: Ended::Closed }
    );
    let ended = bench.status().await;
    assert!(matches!(ended, Ok(HelpData::Declined { .. })), "{ended:?}");

    // Something was: the agent has to look, and no sign-in is spoken of.
    for end in [close(), done("s1")] {
        let bench = ask();
        let mut shown = bench.open("s1").await.unwrap();
        assert_eq!(next(&mut shown).await, Stage::View);
        bench.knock().send(press("s1")).await.unwrap();
        bench.knock().send(end).await.unwrap();
        next_after_view(&mut shown).await;
        assert_eq!(site_of(&bench.status().await.unwrap()), None);
        assert_eq!(bench.state(), ControlState::Agent);
    }

    // Looking is not doing: five minutes without an act end it.
    let began = tokio::time::Instant::now();
    let bench = ask();
    let mut shown = bench.open("s1").await.unwrap();
    assert_eq!(next(&mut shown).await, Stage::View);
    assert_eq!(
        next_after_view(&mut shown).await,
        Stage::Ended {
            how: Ended::Expired
        }
    );
    assert_eq!(began.elapsed(), Duration::from_mins(5));
}

fn press(session: &str) -> Knock {
    let (x, y) = (1.0, 1.0);
    Knock::Act {
        session: session.to_owned(),
        acts: vec![
            Act::Press { x, y, clicks: 1 },
            Act::Release { x, y, clicks: 1 },
        ],
    }
}

fn done(session: &str) -> Knock {
    Knock::Done {
        session: session.to_owned(),
    }
}

async fn next_after_view(shown: &mut watch::Receiver<Shown>) -> Stage {
    let waited = shown.wait_for(|shown| !matches!(shown.stage, Stage::Working | Stage::View));
    waited.await.unwrap().stage
}

#[tokio::test(start_paused = true)]
async fn a_tab_that_cannot_be_cleared_never_goes_back() {
    let bench = asked_with(Screen::Login, &[Entered::Sent(Seen::LeftLogin)], |hands| {
        hands.cleans = Cleaned::Failed;
    });
    let mut shown = bench.open("s1").await.unwrap();
    assert_eq!(
        bench.submit(&mut shown).await,
        Stage::Ended { how: Ended::Failed }
    );
    bench.app.workspace_quit.notified().await;
    assert_eq!(bench.state(), ControlState::Human);
    let gone = bench.status().await.unwrap_err();
    assert_eq!(gone.code, ErrorCode::BrowserRestarted);
}

#[tokio::test(start_paused = true)]
async fn a_request_belongs_to_one_workspace_and_one_person() {
    let bench = asked(Screen::Login, &[]);
    // Asking again, as after a lost answer, is the same request.
    let again = bench
        .input
        .ask(&bench.app, HelpReason::SignIn, "다시", &Cancel::new())
        .await;
    assert!(matches!(again, Ok(HelpData::Pending { request_id, .. }) if request_id == bench.id));
    assert_eq!(bench.input.list().len(), 1);

    let ticket = |user: &str, parent: &str| bench.input.ticket(&bench.id, user, parent);
    assert_eq!(
        ticket("u1", "https://evil.example").unwrap_err().code,
        ErrorCode::Forbidden
    );
    assert_eq!(
        ticket("u1", APP).unwrap().url,
        "https://input.example.com/input/v1/"
    );
    assert_eq!(ticket("u2", APP).unwrap_err().code, ErrorCode::Forbidden);
    assert!(ticket("u1", APP).is_ok(), "the same person opens it again");

    let other = "ws-other".parse::<WorkspaceId>().unwrap();
    let code = async |workspace: &WorkspaceId, id: &str| {
        let cancel = Cancel::new();
        let status = bench.input.status(workspace, id, &cancel).await;
        status.unwrap_err().code
    };
    assert_eq!(code(&other, &bench.id).await, ErrorCode::NotFound);
    let boot = bench.id.split('-').nth(1).unwrap();
    let mine = WorkspaceId::default();
    assert_eq!(
        code(&mine, &format!("help-{boot}-99")).await,
        ErrorCode::NotFound
    );
    assert_eq!(
        code(&mine, "help-00000000-1").await,
        ErrorCode::BrowserRestarted
    );
}

#[tokio::test(start_paused = true)]
async fn it_ends_with_its_workspace() {
    let bench = asked(Screen::Login, &[]);
    let shown = bench.open("s1").await.unwrap();
    bench.input.leave(&WorkspaceId::default());
    tokio::task::yield_now().await;
    assert!(shown.has_changed().is_err(), "the page is told");
    assert_eq!(
        bench.status().await.unwrap_err().code,
        ErrorCode::BrowserRestarted
    );
    assert_eq!(bench.input.list(), []);
}
