//! One Chromium-shaped peer, multiple real nb-cdp clients. No browser or network.
use std::fs;
use std::time::Duration;

use nb_cdp::protocol::browser::Close;
use nb_cdp::{Cdp, Events, SessionId};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::time::timeout;

use super::ServerMux;
use crate::journal::tests::Scratch;

const SHORT: Duration = Duration::from_millis(100);
struct Peer {
    io: BufReader<DuplexStream>,
    mux: ServerMux,
    root: Scratch,
}

struct Workspace {
    cdp: Cdp,
    events: Events,
}

fn attach(target: &str, sid: &str) -> Value {
    json!({"method":"Target.attachedToTarget","params":{
        "sessionId":sid,"waitingForDebugger":false,
        "targetInfo":{"type":"page","targetId":target,"url":"about:blank","title":""}
    }})
}

async fn attach_to_browser(cdp: &Cdp) {
    cdp.call_raw(
        None,
        "Target.setAutoAttach",
        &json!({
            "autoAttach":true,"waitForDebuggerOnStart":true,"flatten":true
        }),
    )
    .await
    .unwrap();
}

impl Peer {
    async fn new() -> Self {
        Self::limited(nb_cdp::CdpOptions::default().max_message_bytes).await
    }

    async fn limited(limit: usize) -> Self {
        let root = Scratch::new();
        let (pipe, browser) = tokio::io::duplex(32768);
        let mux = ServerMux::start_limited(pipe, root.0.join("incoming"), limit, false).unwrap();
        let mut peer = Self {
            io: BufReader::new(browser),
            mux,
            root,
        };
        let anchor = peer.request("Target.createTarget").await;
        peer.reply(&anchor, json!({"targetId":"anchor"})).await;
        let auto = peer.request("Target.setAutoAttach").await;
        peer.send(attach("anchor", "sentinel")).await;
        // A restored target is not an initial tab of the first or default workspace.
        peer.send(attach("restored", "unrelated")).await;
        assert_eq!(
            peer.request("Target.closeTarget").await["params"]["targetId"],
            "restored"
        );
        peer.reply(&auto, json!({})).await;
        let downloads = peer.request("Browser.setDownloadBehavior").await;
        assert_eq!(downloads["params"]["behavior"], "allowAndName");
        peer.reply(&downloads, json!({})).await;
        peer
    }

    async fn open(&self, id: &str) -> Workspace {
        let cdp = self
            .mux
            .connect(id.parse().unwrap(), self.root.0.join(id))
            .await
            .unwrap();
        let events = cdp.subscribe_all();
        Workspace { cdp, events }
    }

    async fn send(&mut self, msg: Value) {
        let mut bytes = msg.to_string().into_bytes();
        bytes.push(0);
        self.io.write_all(&bytes).await.unwrap();
    }

    async fn reply(&mut self, request: &Value, result: Value) {
        let mut answer = json!({"id":request["id"],"result":result});
        if let Some(session) = request.get("sessionId") {
            answer["sessionId"] = session.clone();
        }
        self.send(answer).await;
    }

    async fn request(&mut self, method: &str) -> Value {
        let mut bytes = Vec::new();
        timeout(SHORT, self.io.read_until(0, &mut bytes))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(bytes.pop(), Some(0));
        let command: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(command["method"], method, "{command}");
        command
    }

    async fn connected(&mut self, id: &str, sid: &str) -> Workspace {
        let mut ws = self.open(id).await;
        tokio::join!(attach_to_browser(&ws.cdp), async {
            let create = self.request("Target.createTarget").await;
            self.send(attach(id, sid)).await;
            self.reply(&create, json!({"targetId":id})).await;
        });
        let first = ws.events.next().await.unwrap();
        assert_eq!(first.method(), "Target.attachedToTarget");
        assert_eq!(
            first.params::<Value>().unwrap()["targetInfo"]["targetId"],
            id
        );
        ws
    }
}

#[tokio::test(start_paused = true)]
async fn overlapping_creates_and_matching_client_ids_are_routed_by_their_actual_targets() {
    let mut browser = Peer::new().await;
    let mut left = browser.open("left").await;
    let mut right = browser.open("right").await;
    let first = tokio::spawn({
        let c = left.cdp.clone();
        async move { attach_to_browser(&c).await }
    });
    let create1 = browser.request("Target.createTarget").await;
    let second = tokio::spawn({
        let c = right.cdp.clone();
        async move { attach_to_browser(&c).await }
    });
    let create2 = browser.request("Target.createTarget").await;
    assert_ne!(create1["id"], create2["id"]);
    let mut pending = attach("right", "R");
    pending["params"]["waitingForDebugger"] = json!(true);
    browser.send(pending).await;
    browser.reply(&create2, json!({"targetId":"right"})).await;
    let resume = browser.request("Runtime.runIfWaitingForDebugger").await;
    assert_eq!(resume["sessionId"], "R");
    browser.reply(&create1, json!({"targetId":"left"})).await;
    browser.send(attach("left", "L")).await;
    first.await.unwrap();
    second.await.unwrap();
    for (ws, id) in [(&mut left, "L"), (&mut right, "R")] {
        let event = ws.events.next().await.unwrap().params::<Value>().unwrap();
        assert_eq!(event["sessionId"], id);
        assert_eq!(event["waitingForDebugger"], false);
    }

    let l = SessionId::new("L");
    let r = SessionId::new("R");
    let empty = json!({});
    let (a, b, ()) = tokio::join!(
        left.cdp.call_raw(Some(&l), "Page.getLayoutMetrics", &empty),
        right
            .cdp
            .call_raw(Some(&r), "Page.getLayoutMetrics", &empty),
        async {
            let first = browser.request("Page.getLayoutMetrics").await;
            let second = browser.request("Page.getLayoutMetrics").await;
            for command in [&second, &first] {
                browser
                    .reply(command, json!({"session":command["sessionId"]}))
                    .await;
            }
        }
    );
    assert_eq!(a.unwrap().decode::<Value>().unwrap()["session"], "L");
    assert_eq!(b.unwrap().decode::<Value>().unwrap()["session"], "R");
    assert!(
        left.cdp
            .call_raw(Some(&r), "Page.getFrameTree", &empty)
            .await
            .is_err()
    );
    for method in [
        "Target.closeTarget",
        "Target.getTargetInfo",
        "Browser.getWindowForTarget",
    ] {
        assert!(
            left.cdp
                .call_raw(None, method, &json!({"targetId":"right"}))
                .await
                .is_err()
        );
    }
    for method in [
        "Browser.close",
        "Target.attachToTarget",
        "Target.createTarget",
        "Target.getTargets",
    ] {
        assert!(left.cdp.call_raw(Some(&l), method, &empty).await.is_err());
    }
    assert!(
        left.cdp
            .call_raw(None, "Target.getTargets", &empty)
            .await
            .is_err()
    );
    assert!(
        timeout(SHORT, browser.io.read_until(0, &mut Vec::new()))
            .await
            .is_err()
    );
}

#[tokio::test(start_paused = true)]
async fn nested_frames_and_popups_have_a_single_owner_and_detaching_revokes_descendants() {
    let mut browser = Peer::new().await;
    let mut left = browser.connected("left", "L").await;
    let mut right = browser.connected("right", "R").await;
    let mut child = attach("frame", "F");
    child["params"]["targetInfo"]["type"] = json!("iframe");
    child["sessionId"] = json!("L");
    browser.send(child).await;
    let mut popup = attach("popup", "P");
    popup["params"]["targetInfo"]["openerFrameId"] = json!("frame");
    browser.send(popup).await;
    browser
        .send(json!({"method":"Page.loadEventFired","sessionId":"F","params":{}}))
        .await;
    browser
        .send(json!({"method":"Page.loadEventFired","sessionId":"P","params":{}}))
        .await;
    browser
        .send(json!({"method":"Page.loadEventFired","sessionId":"R","params":{}}))
        .await;
    assert_eq!(left.events.next().await.unwrap().session(), Some("L"));
    assert_eq!(left.events.next().await.unwrap().session(), None);
    assert_eq!(left.events.next().await.unwrap().session(), Some("F"));
    assert_eq!(left.events.next().await.unwrap().session(), Some("P"));
    assert_eq!(right.events.next().await.unwrap().session(), Some("R"));
    let mut unknown = attach("unknown", "X");
    unknown["params"]["targetInfo"]["openerId"] = json!("absent");
    browser.send(unknown).await;
    assert_eq!(
        browser.request("Target.closeTarget").await["params"]["targetId"],
        "unknown"
    );
    browser.send(json!({"method":"Target.detachedFromTarget","params":{"sessionId":"L","targetId":"left"}})).await;
    assert_eq!(
        left.events.next().await.unwrap().method(),
        "Target.detachedFromTarget"
    );
    let f = SessionId::new("F");
    assert!(
        left.cdp
            .call_raw(Some(&f), "Page.getLayoutMetrics", &json!({}))
            .await
            .is_err()
    );
    browser
        .send(json!({"method":"Page.loadEventFired","sessionId":"F","params":{}}))
        .await;
    assert!(timeout(SHORT, left.events.next()).await.is_err());
    assert!(timeout(SHORT, right.events.next()).await.is_err());
}

#[tokio::test(start_paused = true)]
async fn closing_a_workspace_never_closes_chromium_or_delivers_late_replies_to_its_replacement() {
    let mut browser = Peer::new().await;
    let old = browser.connected("first", "A").await;
    let second = browser.connected("second", "B").await;
    let id = SessionId::new("A");
    let request = json!({});
    let delayed = old
        .cdp
        .call_raw(Some(&id), "Page.getLayoutMetrics", &request);
    tokio::pin!(delayed);
    assert!(timeout(SHORT, &mut delayed).await.is_err());
    let late = browser.request("Page.getLayoutMetrics").await;
    old.cdp.call(None, &Close {}).await.unwrap();
    assert_eq!(
        browser.request("Target.closeTarget").await["params"]["targetId"],
        "first"
    );
    assert!(delayed.await.is_err());
    let new = browser.connected("first", "A2").await;
    let id = SessionId::new("A2");
    let pending = new
        .cdp
        .call_raw(Some(&id), "Page.getLayoutMetrics", &request);
    tokio::pin!(pending);
    assert!(timeout(SHORT, &mut pending).await.is_err());
    let actual = browser.request("Page.getLayoutMetrics").await;
    browser.reply(&late, json!({"old":true})).await;
    assert!(timeout(SHORT, &mut pending).await.is_err());
    browser.reply(&actual, json!({"new":true})).await;
    assert_eq!(
        pending.await.unwrap().decode::<Value>().unwrap(),
        json!({"new":true})
    );
    let (result, ()) = tokio::join!(
        second.cdp.call_raw(None, "Browser.getVersion", &request),
        async {
            let get = browser.request("Browser.getVersion").await;
            browser.reply(&get, json!({"ok":true})).await;
        }
    );
    assert!(result.is_ok());
    let mux = browser.mux.clone();
    let (stop, ()) = tokio::join!(mux.shutdown(), async {
        browser.request("Browser.close").await;
        assert!(timeout(SHORT, mux.closed()).await.is_err());
        browser.io.shutdown().await.unwrap();
    });
    stop.unwrap();
    mux.closed().await;
}

#[tokio::test(start_paused = true)]
async fn downloads_cannot_overwrite_or_cross_workspace_paths() {
    let mut browser = Peer::new().await;
    let mut left = browser.connected("left", "L").await;
    let mut right = browser.connected("right", "R").await;
    let root = browser.root.0.clone();
    fs::write(root.join("left/file.txt"), b"kept").unwrap();
    for (owner, guid, name) in [("left", "a1", "file.txt"), ("right", "b2", "../unsafe")] {
        fs::write(root.join("incoming").join(guid), owner).unwrap();
        browser
            .send(json!({"method":"Browser.downloadWillBegin","params":{
                "guid":guid,"frameId":owner,"suggestedFilename":name
            }}))
            .await;
        browser
            .send(json!({"method":"Browser.downloadProgress","params":{
                "guid":guid,"state":"completed"
            }}))
            .await;
    }
    for (client, guid) in [(&mut left, "a1"), (&mut right, "b2")] {
        let data = client
            .events
            .next()
            .await
            .unwrap()
            .params::<Value>()
            .unwrap();
        assert_eq!(data["guid"], guid);
        assert!(timeout(SHORT, client.events.next()).await.is_err());
    }
    assert_eq!(fs::read(root.join("left/file.txt")).unwrap(), b"kept");
    assert_eq!(fs::read(root.join("left/a1")).unwrap(), b"left");
    assert_eq!(fs::read(root.join("right/b2")).unwrap(), b"right");
    assert!(!root.join("unsafe").exists());
    browser
        .send(json!({"method":"Browser.downloadWillBegin","params":{
            "guid":"c3","frameId":"unknown","suggestedFilename":"other.txt"
        }}))
        .await;
    browser.request("Browser.cancelDownload").await;
}

#[tokio::test(start_paused = true)]
async fn a_browser_disconnect_closes_every_virtual_pipe() {
    let mut browser = Peer::new().await;
    let mut client = browser.connected("one", "X").await;
    let partial = browser.root.0.join("incoming/a1.crdownload");
    fs::write(&partial, b"partial").unwrap();
    browser
        .send(json!({"method":"Browser.downloadWillBegin","params":{
            "guid":"a1","frameId":"one","suggestedFilename":"partial.txt"
        }}))
        .await;
    client.events.next().await.unwrap();
    browser.io.shutdown().await.unwrap();
    timeout(SHORT, browser.mux.closed()).await.unwrap();
    assert!(
        timeout(SHORT, client.events.next())
            .await
            .unwrap()
            .is_none()
    );
    assert!(!partial.exists());
}

#[tokio::test(start_paused = true)]
async fn explicit_disconnect_revokes_all_clones_and_allows_a_fresh_generation() {
    let mut browser = Peer::new().await;
    let mut left = browser.connected("left", "L").await;
    let mut right = browser.connected("right", "R").await;
    let clone = left.cdp.clone();
    left.cdp.disconnect();
    assert_eq!(
        browser.request("Target.closeTarget").await["params"]["targetId"],
        "left"
    );
    assert!(timeout(SHORT, left.events.next()).await.unwrap().is_none());
    let mut fresh = browser.connected("left", "L2").await;
    assert!(clone.call(None, &Close {}).await.is_err());
    for sid in ["L", "L2", "R"] {
        browser
            .send(json!({"method":"Page.loadEventFired","sessionId":sid,"params":{}}))
            .await;
    }
    assert_eq!(fresh.events.next().await.unwrap().session(), Some("L2"));
    assert_eq!(right.events.next().await.unwrap().session(), Some("R"));
}

#[tokio::test(start_paused = true)]
async fn late_completion_after_cancel_cleans_only_the_original_download() {
    let mut browser = Peer::new().await;
    let mut left = browser.connected("left", "L").await;
    let mut right = browser.connected("right", "R").await;
    let root = browser.root.0.clone();
    let staging = root.join("incoming");
    for (frame, guid, ws) in [("left", "a1", &mut left), ("right", "b2", &mut right)] {
        fs::write(staging.join(format!("{guid}.crdownload")), frame).unwrap();
        browser
            .send(json!({"method":"Browser.downloadWillBegin","params":{
                "guid":guid,"frameId":frame,"suggestedFilename":"file.txt"
            }}))
            .await;
        assert_eq!(
            ws.events.next().await.unwrap().params::<Value>().unwrap()["guid"],
            guid
        );
    }
    left.cdp.call(None, &Close {}).await.unwrap();
    browser.request("Target.closeTarget").await;
    assert_eq!(
        browser.request("Browser.cancelDownload").await["params"]["guid"],
        "a1"
    );
    assert!(!staging.join("a1.crdownload").exists());
    let mut replacement = browser.connected("left", "L2").await;
    fs::write(staging.join("a1"), "late").unwrap();
    fs::write(staging.join("c3"), "unknown").unwrap();
    // A repeated start cannot reassign an already registered transfer.
    browser
        .send(json!({"method":"Browser.downloadWillBegin","params":{
            "guid":"a1","frameId":"right","suggestedFilename":"other.txt"
        }}))
        .await;
    for guid in ["a1", "c3", "../left"] {
        browser
            .send(json!({"method":"Browser.downloadProgress","params":{
                "guid":guid,"state":"completed","filePath":staging.join("b2.crdownload")
            }}))
            .await;
    }
    assert!(timeout(SHORT, replacement.events.next()).await.is_err());
    assert!(timeout(SHORT, right.events.next()).await.is_err());
    assert!(!staging.join("a1").exists());
    assert_eq!(fs::read(staging.join("b2.crdownload")).unwrap(), b"right");
    assert_eq!(fs::read(staging.join("c3")).unwrap(), b"unknown");
    assert!(!root.join("left/file.txt").exists());
    assert!(!root.join("right/other.txt").exists());
    browser
        .send(json!({"method":"Browser.downloadProgress","params":{
            "guid":"b2","state":"canceled"
        }}))
        .await;
    assert!(timeout(SHORT, right.events.next()).await.is_err());
    assert!(!staging.join("b2.crdownload").exists());
}

#[tokio::test(start_paused = true)]
async fn failed_download_finalization_preserves_existing_files_and_releases_staging() {
    let mut browser = Peer::new().await;
    let mut left = browser.connected("left", "L").await;
    let root = browser.root.0.clone();
    fs::write(root.join("left/original.txt"), b"first").unwrap();
    fs::write(root.join("left/a1"), b"second").unwrap();
    fs::write(root.join("incoming/a1"), b"third").unwrap();
    browser
        .send(json!({"method":"Browser.downloadWillBegin","params":{
            "guid":"a1","frameId":"left","suggestedFilename":"original.txt"
        }}))
        .await;
    browser
        .send(json!({"method":"Browser.downloadProgress","params":{
            "guid":"a1","state":"completed"
        }}))
        .await;
    left.events.next().await.unwrap();
    assert!(timeout(SHORT, left.events.next()).await.is_err());
    assert!(!root.join("incoming/a1").exists());
    assert_eq!(fs::read(root.join("left/original.txt")).unwrap(), b"first");
    assert_eq!(fs::read(root.join("left/a1")).unwrap(), b"second");
    left.cdp.call(None, &Close {}).await.unwrap();
    browser.request("Target.closeTarget").await;
    assert!(
        timeout(SHORT, browser.io.read_until(0, &mut Vec::new()))
            .await
            .is_err()
    );
}

#[tokio::test(start_paused = true)]
async fn stalled_or_detached_tabs_never_block_another_workspace() {
    let mut browser = Peer::new().await;
    let left = browser.connected("left", "L").await;
    let right = browser.connected("right", "R").await;
    let l = SessionId::new("L");
    let r = SessionId::new("R");
    let args = json!({});
    let blocked = left.cdp.call_raw(Some(&l), "Page.getLayoutMetrics", &args);
    tokio::pin!(blocked);
    assert!(timeout(SHORT, &mut blocked).await.is_err());
    let pending = browser.request("Page.getLayoutMetrics").await;
    let (answer, ()) = tokio::join!(
        right.cdp.call_raw(Some(&r), "Page.getFrameTree", &args),
        async {
            let other = browser.request("Page.getFrameTree").await;
            assert_eq!(other["sessionId"], "R");
            browser.reply(&other, json!({"tab":"right"})).await;
        }
    );
    assert_eq!(answer.unwrap().decode::<Value>().unwrap()["tab"], "right");
    // A reply marked for another session is discarded, even with the same command id.
    browser
        .send(json!({"id":pending["id"],"sessionId":"R","result":{"wrong":true}}))
        .await;
    assert!(blocked.await.is_err());
    let params = json!({"url":"about:blank"});
    let (created, ()) = tokio::join!(
        left.cdp.call_raw(None, "Target.createTarget", &params),
        async {
            let req = browser.request("Target.createTarget").await;
            browser.send(attach("discarded", "gone")).await;
            browser.send(json!({"method":"Target.detachedFromTarget","params":{"sessionId":"gone","targetId":"discarded"}})).await;
            browser.reply(&req, json!({"targetId":"discarded"})).await;
        }
    );
    assert!(created.is_err());
    let (mismatch, ()) = tokio::join!(
        left.cdp.call_raw(None, "Target.createTarget", &params),
        async {
            let req = browser.request("Target.createTarget").await;
            browser.reply(&req, json!({"targetId":"right"})).await;
        }
    );
    assert!(mismatch.is_err());
    assert!(
        timeout(SHORT, browser.io.read_until(0, &mut Vec::new()))
            .await
            .is_err()
    );
}

#[tokio::test(start_paused = true)]
async fn a_stalled_chromium_shutdown_has_a_deadline_and_reports_the_timeout() {
    let mut browser = Peer::new().await;
    let mux = browser.mux.clone();
    let (shutdown, _) = tokio::join!(mux.shutdown(), browser.request("Browser.close"));
    assert_eq!(shutdown.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
    mux.closed().await;
}

#[tokio::test(start_paused = true)]
async fn oversized_reply_fails_only_its_owner_and_preserves_the_next_frame() {
    let mut browser = Peer::limited(1024).await;
    let left = browser.connected("left", "L").await;
    let right = browser.connected("right", "R").await;
    let l = SessionId::new("L");
    let r = SessionId::new("R");
    let args = json!({});
    let (large, other, ()) = tokio::join!(
        left.cdp.call_raw(Some(&l), "Page.getLayoutMetrics", &args),
        right.cdp.call_raw(Some(&r), "Page.getLayoutMetrics", &args),
        async {
            let first = browser.request("Page.getLayoutMetrics").await;
            let second = browser.request("Page.getLayoutMetrics").await;
            let (left, right) = if first["sessionId"] == "L" {
                (first, second)
            } else {
                (second, first)
            };
            let mut bytes =
                json!({"id":left["id"],"result":{"value":"x".repeat(4096)},"sessionId":"L"})
                    .to_string()
                    .into_bytes();
            bytes.push(0);
            bytes.extend_from_slice(
                json!({"id":right["id"],"result":{"good":true},"sessionId":"R"})
                    .to_string()
                    .as_bytes(),
            );
            bytes.push(0);
            browser.io.write_all(&bytes).await.unwrap();
        }
    );
    assert!(large.unwrap_err().to_string().contains("size limit"));
    assert_eq!(other.unwrap().decode::<Value>().unwrap()["good"], true);
    let (again, ()) = tokio::join!(
        left.cdp.call_raw(Some(&l), "Page.getLayoutMetrics", &args),
        async {
            let request = browser.request("Page.getLayoutMetrics").await;
            browser.send(json!({"method":"Page.event","params":{"id":request["id"],"text":"x".repeat(2048)}})).await;
            browser.reply(&request, json!({"alive":true})).await;
        }
    );
    assert_eq!(again.unwrap().decode::<Value>().unwrap()["alive"], true);
}

#[test]
fn only_a_single_literal_origin_latency_rule_or_reset_can_reach_a_renderer() {
    use super::scoped_latency;
    let clear = json!({"offline":false,"matchedNetworkConditions":[]});
    assert!(scoped_latency(&clear));
    let mut args = clear;
    args["matchedNetworkConditions"] = json!([{
        "urlPattern":"http://127.0.0.1:8123/*","latency":200,
        "downloadThroughput":-1,"uploadThroughput":-1
    }]);
    assert!(scoped_latency(&args));
    for pattern in [
        "https://a.example/*",
        r"http://[\:\:1]:3210/*",
        r"https://[2001\:db8\:\:7]/*",
    ] {
        args["matchedNetworkConditions"][0]["urlPattern"] = json!(pattern);
        assert!(scoped_latency(&args));
    }
    for pattern in [
        "",
        "*",
        "file:///tmp/*",
        "http://*/x",
        "https://*.example/*",
        "http://[::1]:3210/*",
        r"http://[\:\:1]\:3210/*",
        r"http://[2001\:db8\:*]/*",
        r"https\://example.org/*",
        "https://a:port/*",
        "https://x.example/secret/*",
        "http://(name)/*",
    ] {
        let mut invalid = args.clone();
        invalid["matchedNetworkConditions"][0]["urlPattern"] = json!(pattern);
        assert!(!scoped_latency(&invalid));
    }
    for (key, value) in [
        ("latency", json!(2001)),
        ("latency", json!(0)),
        ("uploadThroughput", json!(10)),
        ("offline", json!(true)),
    ] {
        let mut invalid = args.clone();
        invalid["matchedNetworkConditions"][0][key] = value;
        assert!(!scoped_latency(&invalid));
    }
    args["offline"] = json!(true);
    assert!(!scoped_latency(&args));
    args["offline"] = json!(false);
    let extra = args["matchedNetworkConditions"][0].clone();
    args["matchedNetworkConditions"]
        .as_array_mut()
        .unwrap()
        .push(extra);
    assert!(!scoped_latency(&args));
}

#[test]
fn only_scoped_cookie_commands_can_reach_a_regular_renderer_session() {
    use super::{is_cookie_method, scoped_cookie_command};
    let url = "https://store.example/";
    for method in [
        "Network.clearBrowserCookies",
        "Storage.getCookies",
        "Network.getAllCookies",
    ] {
        assert!(!is_cookie_method(method));
    }
    assert!(scoped_cookie_command(
        "Network.getCookies",
        &json!({"urls":[url]})
    ));
    for args in [
        json!({}),
        json!({"urls":[]}),
        json!({"urls":[url,url]}),
        json!({"urls":["file:///private"]}),
        json!({"urls":[url],"browserContextId":"other"}),
    ] {
        assert!(
            !scoped_cookie_command("Network.getCookies", &args),
            "{args}"
        );
    }
    let mut delete = json!({"name":"theme","path":"/","url":url,"domain":"store.example"});
    assert!(scoped_cookie_command("Network.deleteCookies", &delete));
    delete["name"] = json!("");
    assert!(!scoped_cookie_command("Network.deleteCookies", &delete));
    assert!(!scoped_cookie_command(
        "Network.setCookie",
        &json!({"name":"theme","path":"/","value":"dark"})
    ));
}
