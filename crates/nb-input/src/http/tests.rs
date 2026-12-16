use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hpke::aead::AesGcm128;
use hpke::kdf::HkdfSha256;
use hpke::kem::DhP256HkdfSha256;
use hpke::{Deserializable, Kem, OpModeS, Serializable};
use nb_api::view::{Act, Picture, Scene};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, watch};
use tower::ServiceExt;

use crate::seal::{ACTS_BLOCK, CODE_LEN, LOGIN_LEN};
use crate::{Door, Ended, Entry, Input, Knock, Note, Shown, Stage, Values, router};

const OWN: &str = "https://input.example.com";
const APP: &str = "https://chat.example.com";

const LOGIN: Stage = Stage::Login {
    tries_left: 3,
    note: None,
};

/// The area with one request, whose clerk is the test.
struct Bench {
    input: Input,
    router: Router,
    door: Door,
    knocks: mpsc::Receiver<Knock>,
    shown: watch::Sender<Shown>,
    scene: watch::Sender<Scene>,
}

fn bench() -> Bench {
    let input = Input::new(OWN.to_owned(), vec![APP.to_owned()]);
    let (tx, knocks) = mpsc::channel(8);
    Bench {
        router: router(input.clone()),
        input,
        door: Door {
            request: "help-ab-1".to_owned(),
            site: "https://login.example".to_owned(),
            name: "시험".to_owned(),
            knocks: tx,
        },
        knocks,
        shown: watch::channel(Shown {
            version: 1,
            stage: LOGIN,
        })
        .0,
        scene: watch::Sender::new(Scene::default()),
    }
}

impl Bench {
    fn ticket(&self) -> String {
        self.input
            .issue(self.door.clone(), "u1", APP)
            .unwrap()
            .ticket
    }

    async fn post(&self, path: &str, session: Option<&str>, body: Value) -> Response {
        self.post_from(path, session, Some(OWN), body).await
    }

    async fn post_from(
        &self,
        path: &str,
        session: Option<&str>,
        origin: Option<&str>,
        body: Value,
    ) -> Response {
        let mut request = Request::post(format!("/input/v1/{path}"));
        if let Some(session) = session {
            request = request.header("authorization", format!("Bearer {session}"));
        }
        if let Some(origin) = origin {
            request = request.header("origin", origin);
        }
        let request = request.body(Body::from(body.to_string())).unwrap();
        self.router.clone().oneshot(request).await.unwrap()
    }

    async fn get(&self, path: &str, session: Option<&str>) -> Response {
        let mut request = Request::get(format!("/input/v1/{path}"));
        if let Some(session) = session {
            request = request.header("authorization", format!("Bearer {session}"));
        }
        let request = request.body(Body::empty()).unwrap();
        self.router.clone().oneshot(request).await.unwrap()
    }

    /// Opens the area; the clerk lets the person in.
    async fn enter(&mut self) -> (String, Vec<u8>) {
        let ticket = self.ticket();
        let body = json!({"ticket": ticket, "parent": APP});
        let sees = Entry {
            shown: self.shown.subscribe(),
            scene: self.scene.subscribe(),
        };
        let opened = {
            let opening = self.router.clone().oneshot(
                Request::post("/input/v1/open")
                    .header("origin", OWN)
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            );
            let letting = async {
                let Some(Knock::Open { user, reply, .. }) = self.knocks.recv().await else {
                    panic!("an open");
                };
                assert_eq!(user, "u1");
                reply.send(sees).unwrap();
            };
            tokio::join!(opening, letting).0.unwrap()
        };
        assert_eq!(opened.status(), StatusCode::OK);
        let opened: Value = serde_json::from_slice(&bytes(opened).await).unwrap();
        let key = URL_SAFE_NO_PAD
            .decode(opened["public_key"].as_str().unwrap())
            .unwrap();
        (opened["session"].as_str().unwrap().to_owned(), key)
    }

    async fn screen(&self, session: &str) -> Vec<u8> {
        let state = self.get("state", Some(session)).await;
        assert_eq!(state.status(), StatusCode::OK);
        bytes(state).await
    }
}

async fn bytes(response: Response) -> Vec<u8> {
    to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec()
}

fn packed(len: usize, values: &[&str]) -> Vec<u8> {
    let mut plain = Vec::new();
    for value in values {
        plain.extend(u16::try_from(value.len()).unwrap().to_be_bytes());
        plain.extend(value.as_bytes());
    }
    plain.resize(len, 0);
    plain
}

/// What the page sends for a screen.
fn sealed(key: &[u8], screen: &[u8], plain: &[u8]) -> Value {
    let key = <DhP256HkdfSha256 as Kem>::PublicKey::from_bytes(key).unwrap();
    let (sender, sealed) = hpke::single_shot_seal::<AesGcm128, HkdfSha256, DhP256HkdfSha256>(
        &OpModeS::Base,
        &key,
        b"budeul-secure-input/1",
        plain,
        screen,
    )
    .unwrap();
    let version: Value = serde_json::from_slice(screen).unwrap();
    json!({
        "version": version["version"],
        "enc": URL_SAFE_NO_PAD.encode(sender.to_bytes()),
        "ct": URL_SAFE_NO_PAD.encode(sealed),
    })
}

#[tokio::test]
async fn a_login_reaches_the_daemon_once() {
    let mut bench = bench();
    let (session, key) = bench.enter().await;
    let screen = bench.screen(&session).await;
    let said: Value = serde_json::from_slice(&screen).unwrap();
    assert_eq!(
        (&said["kind"], &said["site"], &said["tries_left"]),
        (&json!("login"), &json!("https://login.example"), &json!(3))
    );
    let message = sealed(&key, &screen, &packed(LOGIN_LEN, &["달토끼", "나무 7!"]));
    let router = bench.router.clone();
    let submitting = {
        let request = Request::post("/input/v1/submit")
            .header("origin", OWN)
            .header("authorization", format!("Bearer {session}"))
            .body(Body::from(message.to_string()))
            .unwrap();
        router.oneshot(request)
    };
    let taking = async {
        let Some(Knock::Submit {
            version: 1,
            values,
            reply,
            ..
        }) = bench.knocks.recv().await
        else {
            panic!("a submission");
        };
        let Values::Login { username, password } = values else {
            panic!("a login");
        };
        assert_eq!(
            (username.expose(), password.expose()),
            ("달토끼", "나무 7!")
        );
        bench.shown.send_replace(Shown {
            version: 2,
            stage: Stage::Working,
        });
        reply.send(true).unwrap();
    };
    let (sent, ()) = tokio::join!(submitting, taking);
    assert_eq!(sent.unwrap().status(), StatusCode::NO_CONTENT);

    // The same message again, as it was and renamed: nothing reaches the daemon.
    let again = bench.post("submit", Some(&session), message.clone()).await;
    assert_eq!(again.status(), StatusCode::CONFLICT);
    bench.shown.send_replace(Shown {
        version: 3,
        stage: Stage::Login {
            tries_left: 2,
            note: Some(Note::Again),
        },
    });
    let mut renamed = message;
    renamed["version"] = json!(3);
    let renamed = bench.post("submit", Some(&session), renamed).await;
    assert_eq!(renamed.status(), StatusCode::BAD_REQUEST);
    assert!(bench.knocks.try_recv().is_err());
}

#[tokio::test]
async fn only_what_was_typed_for_the_screen_is_taken() {
    let mut bench = bench();
    let (session, key) = bench.enter().await;
    let screen = bench.screen(&session).await;
    let good = packed(LOGIN_LEN, &["a", "b"]);

    let mut tampered = sealed(&key, &screen, &good);
    let ct = tampered["ct"].as_str().unwrap().to_owned();
    let flipped = if ct.starts_with('A') { "B" } else { "A" };
    tampered["ct"] = json!(format!("{flipped}{}", &ct[1..]));
    let other_screen = String::from_utf8(screen.clone())
        .unwrap()
        .replace("login.example", "evil.example");
    for (what, message) in [
        ("a changed message", tampered),
        ("another site", sealed(&key, other_screen.as_bytes(), &good)),
        (
            "another kind",
            sealed(&key, &screen, &packed(CODE_LEN, &["482913"])),
        ),
        (
            "an empty password",
            sealed(&key, &screen, &packed(LOGIN_LEN, &["a", ""])),
        ),
        (
            "more than it takes",
            json!({"version": 1, "enc": "", "ct": "", "x": 1}),
        ),
        ("no message", json!({"version": 1, "enc": "!", "ct": ""})),
    ] {
        let refused = bench.post("submit", Some(&session), message).await;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{what}");
    }
    let message = sealed(&key, &screen, &good);
    for origin in [
        None,
        Some(APP),
        Some("null"),
        Some("https://input.example.com.evil.example"),
    ] {
        let refused = bench
            .post_from("submit", Some(&session), origin, message.clone())
            .await;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{origin:?}");
    }
    let refused = bench.post("submit", None, message.clone()).await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    assert!(bench.knocks.try_recv().is_err(), "the daemon was told");
}

#[tokio::test(start_paused = true)]
async fn a_ticket_opens_once_for_a_minute_in_the_app_it_was_made_for() {
    let mut bench = bench();
    let open = |ticket: &str, parent: &str| json!({"ticket": ticket, "parent": parent});
    // Another page, and then the right one: the ticket was spent.
    let ticket = bench.ticket();
    for parent in ["https://evil.example", APP] {
        let refused = bench.post("open", None, open(&ticket, parent)).await;
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED, "{parent}");
    }
    let replaced = bench.ticket();
    let _newer = bench.ticket();
    let refused = bench.post("open", None, open(&replaced, APP)).await;
    assert_eq!(
        refused.status(),
        StatusCode::UNAUTHORIZED,
        "a newer ticket was made"
    );
    let late = bench.ticket();
    tokio::time::advance(Duration::from_secs(61)).await;
    let refused = bench.post("open", None, open(&late, APP)).await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED, "late");
    for guess in ["", "x", "help-ab-1"] {
        let refused = bench.post("open", None, open(guess, APP)).await;
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    }
    assert!(bench.knocks.try_recv().is_err());
    // The clerk turns the person away: no session.
    let ticket = bench.ticket();
    let (refused, ()) = tokio::join!(
        bench.router.clone().oneshot(
            Request::post("/input/v1/open")
                .header("origin", OWN)
                .body(Body::from(open(&ticket, APP).to_string()))
                .unwrap()
        ),
        async { drop(bench.knocks.recv().await) }
    );
    assert_eq!(refused.unwrap().status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test(start_paused = true)]
async fn the_state_waits_for_a_change_and_ends_with_the_request() {
    let mut bench = bench();
    let (first, _) = bench.enter().await;
    let began = tokio::time::Instant::now();
    let same = bench.get("state?seen=1", Some(&first)).await;
    assert_eq!(same.status(), StatusCode::OK);
    assert_eq!(began.elapsed(), Duration::from_secs(20));
    // Opened somewhere else: the first place is told.
    let (second, _) = bench.enter().await;
    let gone = bench.get("state", Some(&first)).await;
    assert_eq!(gone.status(), StatusCode::UNAUTHORIZED);
    // What the person does is passed on.
    let typed = bench.get("state?active=1", Some(&second)).await;
    assert_eq!(typed.status(), StatusCode::OK);
    assert!(matches!(bench.knocks.try_recv(), Ok(Knock::Touch { .. })));
    let closed = bench.post("close", Some(&second), json!({})).await;
    assert_eq!(closed.status(), StatusCode::NO_CONTENT);
    assert!(matches!(bench.knocks.try_recv(), Ok(Knock::Close { .. })));
    // The last word stays to be read after the daemon has let go.
    bench.shown.send_replace(Shown {
        version: 9,
        stage: Stage::Ended { how: Ended::Closed },
    });
    let Bench { router, shown, .. } = bench;
    drop(shown);
    let last = router
        .oneshot(
            Request::get("/input/v1/state?seen=8")
                .header("authorization", format!("Bearer {second}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let last: Value = serde_json::from_slice(&bytes(last).await).unwrap();
    assert_eq!(
        (&last["kind"], &last["how"]),
        (&json!("ended"), &json!("closed"))
    );
}

fn acts(seq: u64, acts: &Value) -> Vec<u8> {
    let mut plain = json!({"seq": seq, "acts": acts}).to_string().into_bytes();
    plain.resize(plain.len().next_multiple_of(ACTS_BLOCK), 0);
    plain
}

/// What is told of the tab, and its picture.
fn read_scene(body: &[u8]) -> (Value, Vec<u8>) {
    let (length, rest) = body.split_at(4);
    let length = u32::from_be_bytes(length.try_into().unwrap()) as usize;
    let (about, jpeg) = rest.split_at(length);
    (serde_json::from_slice(about).unwrap(), jpeg.to_vec())
}

#[tokio::test(start_paused = true)]
async fn the_tab_is_shown_only_while_the_person_has_it() {
    let mut bench = bench();
    let (session, _) = bench.enter().await;
    let refused = bench.get("scene", Some(&session)).await;
    assert_eq!(refused.status(), StatusCode::CONFLICT, "fields are shown");
    let draw = |number| Scene {
        number,
        site: "https://shop.example".to_owned(),
        picture: Some(Picture {
            number: 4,
            width: 1280.0,
            height: 713.0,
            jpeg: b"a picture".as_slice().into(),
        }),
        ..Scene::default()
    };
    bench.scene.send_replace(draw(7));
    let view = |version| Shown {
        version,
        stage: Stage::View,
    };
    bench.shown.send_replace(view(2));
    let seen = bench.get("scene", Some(&session)).await;
    assert_eq!(seen.headers()["cache-control"], "no-store");
    let (about, jpeg) = read_scene(&bytes(seen).await);
    assert_eq!(
        (&about["number"], &about["site"], &about["picture"]["width"]),
        (&json!(7), &json!("https://shop.example"), &json!(1280.0))
    );
    assert_eq!(jpeg, b"a picture");
    // Something else changed: the picture is not sent again.
    bench.scene.send_replace(draw(8));
    let seen = bench.get("scene?seen=7&picture=4", Some(&session)).await;
    let (about, jpeg) = read_scene(&bytes(seen).await);
    assert!(about["number"] == 8 && jpeg.is_empty());
    // Nothing changes: the answer comes after a while, as it was.
    let began = tokio::time::Instant::now();
    let same = bench.get("scene?seen=8&picture=4", Some(&session)).await;
    assert_eq!(same.status(), StatusCode::OK);
    assert_eq!(began.elapsed(), Duration::from_secs(20));
    for stranger in [None, Some("x")] {
        let refused = bench.get("scene", stranger).await;
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    }
    // It ends while the page waits.
    let (waited, ()) = tokio::join!(bench.get("scene?seen=8&picture=4", Some(&session)), async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        bench.shown.send_replace(Shown {
            version: 3,
            stage: Stage::Ended { how: Ended::Done },
        });
    });
    assert_eq!(waited.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn what_is_done_in_the_tab_arrives_once_and_in_order() {
    let mut bench = bench();
    let (session, key) = bench.enter().await;
    let press = json!([{"do": "press", "x": 1.5, "y": 2.0}, {"do": "text", "text": "삼천이백"}]);
    let screen = bench.screen(&session).await;
    let early = sealed(&key, &screen, &acts(1, &press));
    let refused = bench.post("act", Some(&session), early).await;
    assert_eq!(refused.status(), StatusCode::CONFLICT, "fields are shown");

    bench.shown.send_replace(Shown {
        version: 2,
        stage: Stage::View,
    });
    let screen = bench.screen(&session).await;
    let message = sealed(&key, &screen, &acts(1, &press));
    let taken = bench.post("act", Some(&session), message.clone()).await;
    assert_eq!(taken.status(), StatusCode::NO_CONTENT);
    let Some(Knock::Act { acts: done, .. }) = bench.knocks.recv().await else {
        panic!("acts");
    };
    assert!(matches!(
        done[0],
        Act::Press {
            x: 1.5,
            y: 2.0,
            clicks: 1
        }
    ));
    assert!(matches!(&done[1], Act::Text { text } if text.expose() == "삼천이백"));
    // The same message again, another of the same number, and one of a lower number.
    for (seq, again) in [(1, message), (1, Value::Null), (0, Value::Null)] {
        let again = match again {
            Value::Null => sealed(&key, &screen, &acts(seq, &press)),
            same => same,
        };
        let refused = bench.post("act", Some(&session), again).await;
        assert_eq!(refused.status(), StatusCode::CONFLICT, "{seq}");
    }
    let other_screen = String::from_utf8(screen.clone())
        .unwrap()
        .replace("login.example", "evil.example");
    for (what, message) in [
        (
            "another screen",
            sealed(&key, other_screen.as_bytes(), &acts(2, &press)),
        ),
        (
            "a login",
            sealed(&key, &screen, &packed(LOGIN_LEN, &["a", "b"])),
        ),
        (
            "an unknown act",
            sealed(&key, &screen, &acts(2, &json!([{"do": "goto"}]))),
        ),
    ] {
        let refused = bench.post("act", Some(&session), message).await;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{what}");
    }
    let next = sealed(&key, &screen, &acts(2, &press));
    let refused = bench
        .post_from("act", Some(&session), Some(APP), next.clone())
        .await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "another origin");
    assert!(bench.knocks.try_recv().is_err(), "the daemon was told");
    let taken = bench.post("act", Some(&session), next).await;
    assert_eq!(taken.status(), StatusCode::NO_CONTENT);
    assert!(matches!(bench.knocks.try_recv(), Ok(Knock::Act { .. })));

    let done = bench.post("done", Some(&session), json!({})).await;
    assert_eq!(done.status(), StatusCode::NO_CONTENT);
    assert!(matches!(bench.knocks.try_recv(), Ok(Knock::Done { .. })));
}

#[tokio::test]
async fn serves_its_own_files_and_nothing_else() {
    let bench = bench();
    let page = bench.get("", None).await;
    let policy = page.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(
        policy.ends_with("frame-ancestors https://chat.example.com"),
        "{policy}"
    );
    assert!(
        policy.starts_with("default-src 'none'") && !policy.contains("unsafe"),
        "{policy}"
    );
    for path in [
        "",
        "app.js",
        "seal.js",
        "view.js",
        "style.css",
        "hpke-core.js",
        "hpke-license.txt",
        "nothing",
    ] {
        let response = bench.get(path, None).await;
        assert_eq!(
            response.status() == StatusCode::OK,
            path != "nothing",
            "{path}"
        );
        for (name, value) in [
            ("cache-control", "no-store"),
            ("x-content-type-options", "nosniff"),
            ("referrer-policy", "no-referrer"),
        ] {
            assert_eq!(response.headers()[name], value, "{path}");
        }
        assert!(!response.headers().contains_key("set-cookie"));
    }
    for path in [
        "/",
        "/v1/state",
        "/mcp",
        "/healthz",
        "/input/v1/../v1/state",
    ] {
        let request = Request::get(path).body(Body::empty()).unwrap();
        let response = bench.router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
    let huge = bench
        .post(
            "open",
            None,
            json!({"ticket": "x".repeat(9000), "parent": APP}),
        )
        .await;
    assert_eq!(huge.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

/// `vendor/README.md` says where it is from and how it was made.
#[test]
fn the_vendored_library_is_the_one_that_was_reviewed() {
    use std::fmt::Write;
    let digest = Sha256::digest(include_bytes!("../../vendor/hpke-core.js"));
    let hex = digest.iter().fold(String::new(), |mut hex, byte| {
        write!(hex, "{byte:02x}").unwrap();
        hex
    });
    assert!(
        include_str!("../../vendor/README.md").contains(&hex),
        "{hex}"
    );
}
