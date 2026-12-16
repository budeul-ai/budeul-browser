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
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, watch};
use tower::ServiceExt;

use crate::seal::{CODE_LEN, LOGIN_LEN};
use crate::{Door, Ended, Input, Knock, Note, Shown, Stage, Values, router};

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
        let shown = self.shown.subscribe();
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
                reply.send(shown).unwrap();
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
