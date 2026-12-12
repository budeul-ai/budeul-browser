//! live/live.html through the live view (`/v1/live`, RFB over a WebSocket): the token travels as a
//! subprotocol, input reaches the page only from a controller that holds the browser, the
//! relay refuses what it does not take, each token has its own cap on connections, the
//! clipboard goes in (Korean too) and never out and is emptied at a hand-back, and live tokens
//! expire, closing their connections. The first case is also the proof that a left click
//! reaches a field that does not take the focus by itself (the Openbox `Frame` context grabbed
//! every press before; image/openbox.xml).

use std::time::{Duration, Instant};

use nb_api::ErrorCode;
use nb_api::control::LiveRole;
use nb_e2e::control::{self, LiveToken, live_token, take_with};
use nb_e2e::live::{
    CLIPBOARD_CAPS, CLIPBOARD_NOTIFY, CLIPBOARD_PEEK, CLIPBOARD_PROVIDE, CLIPBOARD_REQUEST,
    CLIPBOARD_TEXT, CONTROL_L, Carry, Ended, Rfb, click_and_type, connect, connect_with,
};
use nb_e2e::{Session, env, field_value};
use serde_json::json;

use crate::container;

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_controller_clicks_and_types_through_the_live_view_and_nobody_else_can() {
    let s = Session::open("/live/live.html").await;
    let at = s.point("입력란 위치: ").await;
    s.sees("포커스: 없음").await;
    let viewer = live_token(LiveRole::Viewer, "보는 사람", None).await;
    let controller = live_token(LiveRole::Controller, "김철수", None).await;
    let mut watching = Rfb::open(viewer.token()).await;
    let mut person = Rfb::open(controller.token()).await;
    assert_eq!(
        (person.width, person.height, person.name.as_str()),
        (1280, 800, "budeul-browser")
    );

    // While the agent has the browser, nobody's input goes through.
    click_and_type(&mut person, at, "x").await;
    click_and_type(&mut watching, at, "y").await;
    // A viewer may not take it.
    let refused = control::control_with(&viewer.bearer, "take", &json!({}))
        .await
        .expect_err("a viewer takes");
    assert_eq!((refused.status, refused.code), (403, ErrorCode::Forbidden));
    // Input that got through would reach the page a moment after Xvnc took it.
    s.lacks("포커스: 라이브 입력").await;
    s.sees("마우스 클릭: 0").await;

    take_with(&controller).await;
    click_and_type(&mut watching, at, "v").await;
    click_and_type(&mut person, at, "abc").await;
    // The relay asks the daemon per message; the viewer's stayed dropped, the connection open.
    watching.round_trip().await;
    control::control_with(&controller.bearer, "release", &json!({}))
        .await
        .unwrap_or_else(|refusal| panic!("release: {refusal:?}"));

    // The page has the input a moment after Xvnc took it.
    for shown in ["포커스: 라이브 입력", "마우스 클릭: 1", "키: a b c"] {
        s.sees(shown).await;
    }
    assert_eq!(
        field_value(&s.page_text().await, "라이브 입력"),
        "abc",
        "only the holder's keys are in the field"
    );
}

/// What the relay closes on, and the reason it gives.
fn refused_messages() -> Vec<(Vec<u8>, String)> {
    // Extended clipboard messages: flags and nothing else.
    let extended = |flags: u32| {
        [
            vec![6, 0, 0, 0, 0xff, 0xff, 0xff, 0xfc],
            flags.to_be_bytes().to_vec(),
        ]
        .concat()
    };
    let flags_refused = |flags: u32| {
        format!(
            "extended clipboard flags {flags:#010x}: only capabilities, and a notify or provide \
             of text, are taken"
        )
    };
    vec![
        (vec![9_u8; 16], "message type 9 is not allowed".to_owned()),
        (
            vec![251, 0, 0, 0, 0, 0, 0, 0],
            "message type 251 is not allowed".to_owned(),
        ),
        (
            vec![6, 0, 0, 0, 0xff, 0xff, 0xff, 0xfe, 0, 0],
            "an extended clipboard message of 2 bytes is shorter than its flags".to_owned(),
        ),
        (
            extended(CLIPBOARD_REQUEST | CLIPBOARD_TEXT),
            flags_refused(CLIPBOARD_REQUEST | CLIPBOARD_TEXT),
        ),
        (extended(CLIPBOARD_PEEK), flags_refused(CLIPBOARD_PEEK)),
        (
            extended(CLIPBOARD_PROVIDE | 2),
            flags_refused(CLIPBOARD_PROVIDE | 2),
        ),
        (
            vec![6, 0, 0, 0, 0, 1, 0, 1],
            "ClientCutText of 65537 bytes is longer than 65536 bytes".to_owned(),
        ),
    ]
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_relay_closes_on_what_it_does_not_take() {
    let _s = Session::open("/live/live.html").await;
    for (message, reason) in refused_messages() {
        // A token each: a viewer token has two connections, and a closed one frees its place
        // only when the server has seen it end.
        let viewer = live_token(LiveRole::Viewer, "검사", None).await;
        let mut rfb = Rfb::open(viewer.token()).await;
        rfb.send(&message).await;
        assert_eq!(
            rfb.ending(Duration::from_secs(5)).await,
            Ended::Closed { code: 1008, reason },
            "after {:?}",
            &message[..message.len().min(8)]
        );
    }
    let viewer = live_token(LiveRole::Viewer, "검사", None).await;
    let mut rfb = Rfb::open(viewer.token()).await;
    rfb.send_text("hello").await;
    let ended = rfb.ending(Duration::from_secs(5)).await;
    assert!(
        matches!(ended, Ended::Closed { code: 1003, .. }),
        "a text message: {ended}"
    );
    // Asking for ExtendedDesktopSize gets plain updates.
    let viewer = live_token(LiveRole::Viewer, "검사", None).await;
    let mut rfb = Rfb::open(viewer.token()).await;
    rfb.encodings(&[0, -308, -223]).await;
    rfb.round_trip().await;
    assert!(
        !rfb.seen.encodings.contains(&-308),
        "{:?}",
        rfb.seen.encodings
    );
    // Without a known token there is no WebSocket; without an upgrade, no live view.
    assert_eq!(connect(&"0".repeat(64)).await.err(), Some(401));
    let plain = viewer
        .bearer
        .get("/v1/live")
        .await
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        plain.status,
        400,
        "{}",
        String::from_utf8_lossy(&plain.body)
    );
    let state = viewer
        .bearer
        .get("/v1/live/state")
        .await
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(state.status, 200);
    let state: serde_json::Value = serde_json::from_slice(&state.body).unwrap_or_default();
    assert_eq!(
        (&state["role"], &state["holds_input"]),
        (&json!("viewer"), &json!(false))
    );
}

/// Opens a connection with `token` and says how it went: `Ok` or the HTTP status.
async fn tries(token: &str) -> Result<Rfb, u16> {
    match connect(token).await {
        Ok(ws) => {
            drop(ws);
            Ok(Rfb::open(token).await)
        }
        Err(status) => Err(status),
    }
}

/// Waits until the server has seen the earlier connections of `token` end, so that a new one
/// is taken again; at most 5 s.
async fn opens_again(token: &str) -> Rfb {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match connect(token).await {
            Ok(ws) => {
                drop(ws);
                tokio::time::sleep(Duration::from_millis(100)).await;
                return Rfb::open(token).await;
            }
            Err(status) if Instant::now() < deadline => {
                assert!(status == 503 || status == 409, "{status}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err(status) => panic!("still {status} 5 s after the connections closed"),
        }
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn each_live_token_has_its_own_cap_and_viewers_leave_a_place_for_a_controller() {
    let _s = Session::open("/live/live.html").await;
    // A viewer token has two connections, a controller token one: the third and the second
    // are 409 wrong_state, whatever places are free.
    let a = live_token(LiveRole::Viewer, "가", None).await;
    let mut open = vec![Rfb::open(a.token()).await, Rfb::open(a.token()).await];
    assert_eq!(
        connect(a.token()).await.err(),
        Some(409),
        "a viewer's third"
    );
    let controller = live_token(LiveRole::Controller, "김철수", None).await;
    let first = Rfb::open(controller.token()).await;
    assert_eq!(
        connect(controller.token()).await.err(),
        Some(409),
        "a controller's second"
    );
    drop(first);
    // Viewers get 7 of the 8 places; the 8th stays for a controller.
    for label in ["나", "다", "라"] {
        let viewer = live_token(LiveRole::Viewer, label, None).await;
        for _ in 0..2 {
            match tries(viewer.token()).await {
                Ok(rfb) => open.push(rfb),
                Err(status) => {
                    assert_eq!((open.len(), status), (7, 503), "the eighth viewer");
                }
            }
        }
    }
    assert_eq!(open.len(), 7, "viewers hold 7 places");
    open.push(opens_again(controller.token()).await);
    let other = live_token(LiveRole::Controller, "박영희", None).await;
    assert_eq!(
        connect(other.token()).await.err(),
        Some(503),
        "a ninth connection"
    );
    // Opening more did not push the first out: each still gets the whole screen.
    for rfb in &mut open {
        rfb.round_trip().await;
        assert!(rfb.seen.pixels >= 1280 * 800, "{:?}", rfb.seen);
    }
    drop(open);
    // Closed connections free their places at once or nearly.
    drop(opens_again(other.token()).await);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_clipboard_goes_in_and_never_out() {
    let s = Session::open("/live/live.html").await;
    let at = s.point("입력란 위치: ").await;
    let viewer = live_token(LiveRole::Viewer, "보는 사람", None).await;
    let mut watching = Rfb::open(viewer.token()).await;
    watching.round_trip().await;
    s.click("button", "클립보드에 복사").await;
    s.sees("복사했습니다").await;
    assert_eq!(watching.watch(Duration::from_secs(3)).await, None);
    assert!(
        watching.seen.cut_texts.is_empty(),
        "the page's copy reached a viewer: {:?}",
        watching.seen.cut_texts
    );

    let controller = live_token(LiveRole::Controller, "김철수", None).await;
    let mut person = Rfb::open(controller.token()).await;
    take_with(&controller).await;
    person.cut_text("pasted in").await;
    click_and_type(&mut person, at, "").await;
    person.chord(&[CONTROL_L, u32::from('v')]).await;
    person.round_trip().await;
    // Xvnc forgets a client's clipboard when its connection closes: keep it until the page
    // has the text.
    tokio::time::sleep(Duration::from_secs(1)).await;
    control::control_with(&controller.bearer, "release", &json!({}))
        .await
        .unwrap_or_else(|refusal| panic!("release: {refusal:?}"));
    s.sees("붙여넣기: 1").await;
    assert_eq!(
        field_value(&s.page_text().await, "라이브 입력"),
        "pasted in"
    );
    drop(person);
    assert_eq!(watching.seen.cut_texts, Vec::<Vec<u8>>::new());
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn live_tokens_expire_and_the_log_keeps_none() {
    let _s = Session::open("/live/live.html").await;
    let viewer = a_viewer_connection_ends_at_expiry().await;
    let short = a_holder_stays_until_it_hands_back().await;
    // An expired token that holds nothing cannot take.
    let late = live_token(LiveRole::Controller, "늦은 사람", Some(1)).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let refused = control::control_with(&late.bearer, "take", &json!({}))
        .await
        .expect_err("a take with an expired token");
    assert_eq!(refused.status, 401, "{refused:?}");
    bad_live_token_bodies_are_refused().await;
    the_log_holds_none_of(&[&viewer, &short, &late]).await;
}

/// A viewer's connection ends when its token does, and the token opens nothing after.
async fn a_viewer_connection_ends_at_expiry() -> LiveToken {
    let viewer = live_token(LiveRole::Viewer, "잠깐 보는 사람", Some(3)).await;
    let mut watching = Rfb::open(viewer.token()).await;
    let opened = Instant::now();
    let ended = watching.ending(Duration::from_secs(10)).await;
    let after = opened.elapsed();
    assert_eq!(
        ended,
        Ended::Closed {
            code: 1008,
            reason: "the live token expired".to_owned()
        }
    );
    assert!(after < Duration::from_secs(5), "closed after {after:?}");
    assert_eq!(
        connect(viewer.token()).await.err(),
        Some(401),
        "an expired token"
    );
    viewer
}

/// A controller that holds the browser keeps its connection past expiry, so that it can still
/// hand back; the connection ends then.
async fn a_holder_stays_until_it_hands_back() -> LiveToken {
    let short = live_token(LiveRole::Controller, "잠깐", Some(3)).await;
    let mut kept = Rfb::open(short.token()).await;
    take_with(&short).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    kept.round_trip().await;
    assert_eq!(
        connect(short.token()).await.err(),
        Some(401),
        "an expired token opens nothing"
    );
    control::control_with(&short.bearer, "release", &json!({}))
        .await
        .unwrap_or_else(|refusal| {
            panic!("release with an expired token whose connection is open: {refusal:?}")
        });
    let released = Instant::now();
    let ended = kept.ending(Duration::from_secs(5)).await;
    assert_eq!(
        ended,
        Ended::Closed {
            code: 1008,
            reason: "the live token expired".to_owned()
        }
    );
    assert!(
        released.elapsed() < Duration::from_secs(3),
        "closed {:?} after the hand-back",
        released.elapsed()
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let state = short
            .bearer
            .get("/v1/live/state")
            .await
            .unwrap_or_else(|error| panic!("{error}"));
        if state.status == 401 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the expired token still works with no connection"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    short
}

/// Bodies `/v1/live-tokens` refuses with 400.
async fn bad_live_token_bodies_are_refused() {
    for (body, why) in [
        (json!({"role": "viewer", "label": "a", "ttl_s": 0}), "ttl 0"),
        (
            json!({"role": "viewer", "label": "a", "ttl_s": 3601}),
            "ttl over an hour",
        ),
        (json!({"role": "viewer", "label": ""}), "no label"),
        (
            json!({"role": "viewer", "label": "가".repeat(81)}),
            "a label over 80",
        ),
        (json!({"role": "owner", "label": "a"}), "no such role"),
    ] {
        let answer = env()
            .control
            .post("/v1/live-tokens", body.to_string().into_bytes())
            .await
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            answer.status,
            400,
            "{why}: {}",
            String::from_utf8_lossy(&answer.body)
        );
    }
}

/// The daemon's log holds none of `tokens`.
async fn the_log_holds_none_of(tokens: &[&LiveToken]) {
    let output = tokio::process::Command::new("podman")
        .args(["logs", &container()])
        .output()
        .await
        .unwrap_or_else(|error| panic!("podman logs: {error}"));
    let log = [output.stdout, output.stderr].concat();
    let log = String::from_utf8_lossy(&log);
    for token in tokens {
        assert!(
            !log.contains(token.token()),
            "the daemon's log holds a live token"
        );
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_live_token_travels_as_a_subprotocol_and_never_in_the_address() {
    let _s = Session::open("/live/live.html").await;
    let viewer = live_token(LiveRole::Viewer, "보는 사람", None).await;
    let (ws, headers) = connect_with(viewer.token(), Carry::Protocol)
        .await
        .unwrap_or_else(|status| panic!("the protocol form: HTTP {status}"));
    drop(ws);
    let answered: Vec<_> = headers
        .iter()
        .filter(|(name, _)| name == "sec-websocket-protocol")
        .map(|(_, value)| value.as_str())
        .collect();
    assert_eq!(answered, ["binary"], "the server answers binary only");
    assert!(
        headers
            .iter()
            .all(|(_, value)| !value.contains(viewer.token())),
        "a response header holds the token"
    );
    // The address is no place for a token any more; the protocol needs binary beside it.
    let other = live_token(LiveRole::Viewer, "주소", None).await;
    assert_eq!(
        connect_with(other.token(), Carry::Query).await.err(),
        Some(401),
        "a token in the query"
    );
    assert_eq!(
        connect_with(other.token(), Carry::ProtocolAlone)
            .await
            .err(),
        Some(400),
        "the token protocol without binary"
    );
    // Clients that are not browsers may send it as a bearer token.
    let (ws, _) = connect_with(other.token(), Carry::Bearer)
        .await
        .unwrap_or_else(|status| panic!("the bearer form: HTTP {status}"));
    drop(ws);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_korean_paste_arrives_whole() {
    let s = Session::open("/live/live.html").await;
    let at = s.point("입력란 위치: ").await;
    let controller = live_token(LiveRole::Controller, "김철수", None).await;
    let mut person = Rfb::open(controller.token()).await;
    take_with(&controller).await;
    click_and_type(&mut person, at, "").await;
    assert!(
        person.paste_utf8("붙여넣은 글").await,
        "Xvnc did not ask for the text"
    );
    // The page has to read the clipboard before the connection goes (Xvnc forgets it then).
    tokio::time::sleep(Duration::from_secs(1)).await;
    control::control_with(&controller.bearer, "release", &json!({}))
        .await
        .unwrap_or_else(|refusal| panic!("release: {refusal:?}"));
    s.sees("붙여넣기: 1").await;
    assert_eq!(
        field_value(&s.page_text().await, "라이브 입력"),
        "붙여넣은 글"
    );
    // Nothing went the other way: no clipboard of the page's reached the person.
    assert!(
        person.seen.cut_texts.is_empty(),
        "a ServerCutText reached the person"
    );
    assert!(
        person
            .seen
            .clipboard
            .iter()
            .filter(|&&flags| flags & CLIPBOARD_CAPS == 0)
            .all(|flags| flags & (CLIPBOARD_PROVIDE | CLIPBOARD_NOTIFY) == 0),
        "Xvnc sent a notify or a provide (its capabilities aside): {:x?}",
        person.seen.clipboard
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_agent_finds_the_clipboard_empty_after_a_hand_back() {
    let s = Session::open("/live/live.html").await;
    let at = s.point("입력란 위치: ").await;
    let controller = live_token(LiveRole::Controller, "김철수", None).await;
    let mut person = Rfb::open(controller.token()).await;
    take_with(&controller).await;
    // The person's clipboard is the display's while they hold it: their own paste shows it.
    person.cut_text("clip-wipe-check").await;
    click_and_type(&mut person, at, "").await;
    person.chord(&[CONTROL_L, u32::from('v')]).await;
    person.round_trip().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    // The connection stays open across the hand-back: what Xvnc forgets at a close is not
    // what is checked here.
    control::control_with(&controller.bearer, "release", &json!({}))
        .await
        .unwrap_or_else(|refusal| panic!("release: {refusal:?}"));
    s.sees("붙여넣기: 1").await;
    assert_eq!(
        field_value(&s.page_text().await, "라이브 입력"),
        "clip-wipe-check"
    );
    let field = s.ref_of("textbox", "라이브 입력").await;
    s.run(json!([
        {"do": "fill", "ref": field, "text": ""},
        {"do": "press", "key": "Control+V"}
    ]))
    .await;
    person.round_trip().await;
    // A paste that came late would show within a second.
    s.lacks("clip-wipe-check").await;
    let page = s.page_text().await;
    assert_eq!(
        field_value(&page, "라이브 입력"),
        "",
        "the agent pasted what the person had copied"
    );
}
