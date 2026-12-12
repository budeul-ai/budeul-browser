//! Tests drive the whole driver over a scripted browser.
//!
//! `testdata/pages/NAME.json` holds what Chromium said about a fixture page: its targets, each
//! session's frame tree, layout snapshot and accessibility trees (`testdata/record.py` writes
//! them). [`Recorded::open`] plays one back, so a test sees the driver attach to the tab, set
//! it up and capture it exactly as it would in the container.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use nb_api::Ref;
use nb_cdp::CdpOptions;
use nb_cdp::fake::{Answer, FakeBrowser, FakeEvent, Request};
use serde_json::{Value, json};

use crate::{AgentOnly, Cancel, Counters, Driver, Options, Policy};

pub(crate) struct Recorded {
    pub driver: Driver,
    pub browser: FakeBrowser,
    /// The recording, for tests that need a frame or node id from it.
    pub page: Arc<Value>,
}

/// Cargo runs tests from the package root. A cached binary can have been built
/// in another worktree, so never bake that checkout into reads or snapshot updates.
pub(crate) fn pages_dir() -> PathBuf {
    std::env::current_dir().unwrap().join("testdata/pages")
}

/// The styles `testdata/record.py` asks for with each layout box, in its order. Recordings
/// made before the last two were added hold four.
const RECORDED_STYLES: [&str; 6] = [
    "overflow-x",
    "overflow-y",
    "position",
    "cursor",
    "visibility",
    "-webkit-text-security",
];

/// The recorded layout snapshot with the styles `request` asks for, as the browser gives only
/// those.
fn snapshot_for(snapshot: &Value, request: &Request) -> Value {
    let asked: Vec<usize> = request.params["computedStyles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|name| RECORDED_STYLES.iter().position(|style| name == style))
        .collect();
    let mut snapshot = snapshot.clone();
    for document in snapshot["documents"].as_array_mut().unwrap() {
        for row in document["layout"]["styles"].as_array_mut().unwrap() {
            let recorded = row.as_array().unwrap();
            if recorded.len() == RECORDED_STYLES.len() {
                *row = asked
                    .iter()
                    .map(|&column| recorded[column].clone())
                    .collect();
            }
        }
    }
    snapshot
}

fn not_found(what: &str) -> Answer {
    Answer::Error {
        code: -32000,
        message: format!("{what} is not in the recording"),
    }
}

impl Recorded {
    /// A driver attached to a browser whose one tab shows the recorded page `name`.
    pub async fn open(name: &str) -> Self {
        Self::open_with(name, Options::default()).await
    }

    pub async fn open_with(name: &str, options: Options) -> Self {
        Self::open_under(name, options, Arc::new(AgentOnly)).await
    }

    /// The same with a policy of the test's own in the place of a person's say.
    pub async fn open_under(name: &str, options: Options, policy: Arc<dyn Policy>) -> Self {
        let path = pages_dir().join(format!("{name}.json"));
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let page: Arc<Value> = Arc::new(serde_json::from_str(&text).unwrap());
        let (cdp, browser) = FakeBrowser::connect(&CdpOptions::default());
        browser.answer_the_rest(Answer::Result(json!({})));

        let recording = Arc::clone(&page);
        browser.respond("Target.setAutoAttach", move |request: &Request| {
            let events = match request.session_id.as_deref() {
                None => vec![FakeEvent::new(
                    None,
                    "Target.attachedToTarget",
                    json!({
                        "sessionId": "page",
                        "targetInfo": recording["page"],
                        "waitingForDebugger": false,
                    }),
                )],
                Some(parent) => recording["iframes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|frame| frame["parent"] == parent)
                    .map(|frame| {
                        FakeEvent::new(
                            Some(parent),
                            "Target.attachedToTarget",
                            json!({
                                "sessionId": frame["session"],
                                "targetInfo": frame["target"],
                                "waitingForDebugger": false,
                            }),
                        )
                    })
                    .collect(),
            };
            (events, Answer::Result(json!({})))
        });
        let session_of = |recording: &Value, request: &Request| {
            let session = request.session_id.clone().unwrap_or_default();
            recording["sessions"].get(&session).cloned()
        };
        let recording = Arc::clone(&page);
        browser.respond("Page.getFrameTree", move |request: &Request| {
            let answer = session_of(&recording, request).map_or_else(
                || not_found("the session"),
                |session| Answer::Result(json!({"frameTree": session["frameTree"]})),
            );
            (Vec::new(), answer)
        });
        let recording = Arc::clone(&page);
        browser.respond("DOMSnapshot.captureSnapshot", move |request: &Request| {
            let answer = session_of(&recording, request).map_or_else(
                || not_found("the session"),
                |session| Answer::Result(snapshot_for(&session["snapshot"], request)),
            );
            (Vec::new(), answer)
        });
        let recording = Arc::clone(&page);
        browser.respond("Accessibility.getFullAXTree", move |request: &Request| {
            let frame = request.params["frameId"].as_str().unwrap_or_default();
            let answer = session_of(&recording, request)
                .and_then(|session| session["ax"].get(frame).cloned())
                .map_or_else(|| not_found("the frame"), Answer::Result);
            (Vec::new(), answer)
        });
        let recording = Arc::clone(&page);
        browser.respond("DOM.getFrameOwner", move |request: &Request| {
            let frame = &request.params["frameId"];
            let answer = recording["iframes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|iframe| &iframe["target"]["targetId"] == frame)
                .map_or_else(
                    || not_found("the frame"),
                    |iframe| Answer::Result(json!({"backendNodeId": iframe["owner"], "nodeId": 0})),
                );
            (Vec::new(), answer)
        });

        let driver = Driver::new(options, policy, Counters::default());
        driver.attach(&cdp).await.unwrap();
        Self {
            driver,
            browser,
            page,
        }
    }

    /// The text of a snapshot with these arguments.
    pub async fn snapshot(&self, arguments: Value) -> String {
        let arguments = serde_json::from_value(arguments).unwrap();
        let response = self.driver.snapshot(&arguments, &Cancel::new()).await;
        assert!(response.ok, "{}", response.text);
        response.text
    }

    /// A `find` with these arguments.
    pub async fn find(&self, arguments: Value) -> nb_api::ToolResponse<nb_api::tools::FindData> {
        let arguments = serde_json::from_value(arguments).unwrap();
        self.driver.find(&arguments, &Cancel::new()).await
    }

    /// An `extract` with these arguments.
    pub async fn extract(
        &self,
        arguments: Value,
    ) -> nb_api::ToolResponse<nb_api::tools::ExtractData> {
        let arguments = serde_json::from_value(arguments).unwrap();
        self.driver.extract(&arguments, &Cancel::new()).await
    }

    /// An `act` with these arguments, as the call `cancel` can stop.
    pub async fn act(
        &self,
        arguments: Value,
        cancel: &Cancel,
    ) -> nb_api::ToolResponse<nb_api::tools::ActData> {
        let arguments = serde_json::from_value(arguments).unwrap();
        self.driver.act(&call_id(), &arguments, cancel).await.0
    }

    /// Makes the scripted browser play the page's part in the steps of an `act`: an element
    /// has a handle and a box, a click at a point of that box reaches it, and the browser's
    /// accessibility tree names it as the recording does. What the page script says is
    /// `script`'s to decide: it gets the helper's name, the DOM id of the element the helper
    /// was called on (0 for the page as a whole) and the command, and answers with the
    /// helper's value; for a helper that returns an element, with that element's DOM id or
    /// null.
    pub fn play(&self, mut script: impl FnMut(&str, u64, &Request) -> Value + Send + 'static) {
        let browser = &self.browser;
        browser.answer(
            "Page.createIsolatedWorld",
            Answer::Result(json!({"executionContextId": 7})),
        );
        browser.respond("DOM.resolveNode", |request: &Request| {
            let node = request.params["backendNodeId"].as_u64().unwrap();
            let object = json!({"type": "object", "objectId": format!("node:{node}")});
            (Vec::new(), Answer::Result(json!({"object": object})))
        });
        let node_of = |object: &Value| -> u64 {
            let id = object.as_str().and_then(|id| id.strip_prefix("node:"));
            id.and_then(|id| id.parse().ok()).unwrap_or(0)
        };
        browser.respond("DOM.describeNode", move |request: &Request| {
            let node = node_of(&request.params["objectId"]);
            let described = json!({"node": {"nodeId": 0, "backendNodeId": node}});
            (Vec::new(), Answer::Result(described))
        });
        browser.respond("Runtime.callFunctionOn", move |request: &Request| {
            let declared = request.params["functionDeclaration"].as_str().unwrap();
            let helper = declared
                .split_once("__budeulBrowser.")
                .and_then(|(_, rest)| rest.split_once(".apply"))
                .map_or("", |(helper, _)| helper);
            let said = script(helper, node_of(&request.params["objectId"]), request);
            let by_value = request.params["returnByValue"] == json!(true);
            let result = match said.as_u64() {
                Some(node) if !by_value => {
                    json!({"type": "object", "objectId": format!("node:{node}")})
                }
                _ if !by_value => json!({"type": "object", "subtype": "null", "value": null}),
                _ => json!({"type": "object", "value": said}),
            };
            (Vec::new(), Answer::Result(json!({"result": result})))
        });
        // A click at any point of an element's box reaches that element.
        let asked = Arc::new(AtomicU64::new(0));
        let boxed = Arc::clone(&asked);
        browser.respond("DOM.getContentQuads", move |request: &Request| {
            let node = request.params["backendNodeId"].as_u64().unwrap();
            boxed.store(node, Ordering::Relaxed);
            let quads = json!({"quads": [[100, 100, 300, 100, 300, 130, 100, 130]]});
            (Vec::new(), Answer::Result(quads))
        });
        let view = json!({"pageX": 0, "pageY": 0, "clientWidth": 1280, "clientHeight": 800});
        browser.answer(
            "Page.getLayoutMetrics",
            Answer::Result(json!({"cssLayoutViewport": view})),
        );
        let frame = self.frame().to_owned();
        browser.respond("DOM.getNodeForLocation", move |_: &Request| {
            let node = asked.load(Ordering::Relaxed);
            let hit = json!({"backendNodeId": node, "frameId": frame, "nodeId": 0});
            (Vec::new(), Answer::Result(hit))
        });
        let recording = Arc::clone(&self.page);
        browser.respond(
            "Accessibility.getPartialAXTree",
            move |request: &Request| {
                let wanted = &request.params["backendNodeId"];
                let sessions = recording["sessions"].as_object().unwrap();
                let node = sessions
                    .values()
                    .flat_map(|session| session["ax"].as_object().unwrap().values())
                    .flat_map(|tree| tree["nodes"].as_array().unwrap())
                    .find(|node| &node["backendDOMNodeId"] == wanted);
                let nodes: Vec<&Value> = node.into_iter().collect();
                (Vec::new(), Answer::Result(json!({"nodes": nodes})))
            },
        );
    }

    /// Has the browser's accessibility tree say from now on that the element with the DOM
    /// id `node` is `role` with the name `name`, both when it is asked about the node and
    /// when the page is captured: what a page does that puts something else into the node
    /// of a ref.
    pub fn shows(&self, node: u64, role: &str, name: &str) {
        let role = json!({"type": "role", "value": role});
        let name = json!({"type": "computedString", "value": name});
        let patched = move |tree: &Value| {
            let mut tree = tree.clone();
            for entry in tree["nodes"].as_array_mut().unwrap() {
                if entry["backendDOMNodeId"] == node {
                    entry["role"] = role.clone();
                    entry["name"] = name.clone();
                }
            }
            tree
        };
        let recording = Arc::clone(&self.page);
        let patch = patched.clone();
        self.browser.respond(
            "Accessibility.getPartialAXTree",
            move |request: &Request| {
                let wanted = &request.params["backendNodeId"];
                let sessions = recording["sessions"].as_object().unwrap();
                let nodes: Vec<Value> = sessions
                    .values()
                    .flat_map(|session| session["ax"].as_object().unwrap().values())
                    .flat_map(|tree| patch(tree)["nodes"].as_array().unwrap().clone())
                    .filter(|entry| &entry["backendDOMNodeId"] == wanted)
                    .take(1)
                    .collect();
                (Vec::new(), Answer::Result(json!({"nodes": nodes})))
            },
        );
        let recording = Arc::clone(&self.page);
        self.browser
            .respond("Accessibility.getFullAXTree", move |request: &Request| {
                let frame = request.params["frameId"].as_str().unwrap_or_default();
                let session = request.session_id.clone().unwrap_or_default();
                let answer = recording["sessions"]
                    .get(&session)
                    .and_then(|session| session["ax"].get(frame))
                    .map_or_else(
                        || not_found("the frame"),
                        |tree| Answer::Result(patched(tree)),
                    );
                (Vec::new(), answer)
            });
        // A page that changed is not the snapshot the driver has: one more string in it.
        let recording = Arc::clone(&self.page);
        self.browser
            .respond("DOMSnapshot.captureSnapshot", move |request: &Request| {
                let session = request.session_id.clone().unwrap_or_default();
                let answer = recording["sessions"].get(&session).map_or_else(
                    || not_found("the session"),
                    |session| {
                        let mut snapshot = snapshot_for(&session["snapshot"], request);
                        let strings = snapshot["strings"].as_array_mut().unwrap();
                        strings.push(json!("changed"));
                        Answer::Result(snapshot)
                    },
                );
                (Vec::new(), answer)
            });
    }

    /// Has the layout snapshot say from now on that every box whose style was `from` has
    /// `to`: what a style rule does that shows a menu on hover. No node, attribute or box
    /// changes with it.
    pub fn restyle(&self, from: &str, to: &str) {
        let recording = Arc::clone(&self.page);
        let (from, to) = (from.to_owned(), to.to_owned());
        self.browser
            .respond("DOMSnapshot.captureSnapshot", move |request: &Request| {
                let Some(session) =
                    recording["sessions"].get(request.session_id.as_deref().unwrap_or_default())
                else {
                    return (Vec::new(), not_found("the session"));
                };
                let mut snapshot = session["snapshot"].clone();
                let strings = snapshot["strings"].as_array().unwrap();
                let index = |text: &str| strings.iter().position(|string| string == text);
                let (from, to) = (index(&from).unwrap(), index(&to).unwrap());
                for document in snapshot["documents"].as_array_mut().unwrap() {
                    for row in document["layout"]["styles"].as_array_mut().unwrap() {
                        for style in row.as_array_mut().unwrap() {
                            if *style == from {
                                *style = json!(to);
                            }
                        }
                    }
                }
                (Vec::new(), Answer::Result(snapshot_for(&snapshot, request)))
            });
    }

    /// The ref the first line of `outline` that contains `line` carries, and the DOM id of
    /// the element it names.
    pub fn ref_in(&self, outline: &str, line: &str) -> (Ref, u64) {
        let found = outline
            .lines()
            .find(|candidate| candidate.contains(line))
            .unwrap_or_else(|| panic!("no line with {line:?} in\n{outline}"));
        let (_, rest) = found.split_once("[ref=e").unwrap();
        let number: u64 = rest.split_once(']').unwrap().0.parse().unwrap();
        let state = self.driver.inner.lock();
        let tab = state.pick_tab(None).unwrap();
        let node = state.refs.resolve(Ref(number), tab).unwrap().node;
        (Ref(number), u64::try_from(node).unwrap())
    }

    /// The commands the driver sent that put something into the page, in order: each key
    /// that went down as `key X` and each text as `text X`. The key a text goes in under
    /// (`Process`) is not listed: it is part of how the text is sent.
    pub fn typed(&self) -> Vec<String> {
        let requests = self.browser.requests();
        let typed = requests.iter().filter_map(|request| {
            let params = &request.params;
            match request.method.as_str() {
                "Input.insertText" => Some(format!("text {}", params["text"].as_str()?)),
                "Input.dispatchKeyEvent"
                    if params["type"] != "keyUp" && params["key"] != "Process" =>
                {
                    Some(format!("key {}", params["key"].as_str()?))
                }
                _ => None,
            }
        });
        typed.collect()
    }

    /// The id of the page's top frame.
    pub fn frame(&self) -> &str {
        self.page["sessions"]["page"]["frameTree"]["frame"]["id"]
            .as_str()
            .unwrap()
    }

    /// How often the driver sent `method`.
    pub fn sent(&self, method: &str) -> usize {
        self.browser
            .requests()
            .iter()
            .filter(|request| request.method == method)
            .count()
    }
}

/// Compares `text` with the file `testdata/pages/{name}.txt`; with `NB_UPDATE_EXPECTED=1` it
/// writes the file instead, to be read before it is committed.
pub(crate) fn expect_text(name: &str, text: &str) {
    let path = pages_dir().join(format!("{name}.txt"));
    if std::env::var_os("NB_UPDATE_EXPECTED").is_some() {
        std::fs::write(&path, text).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!(
            "{}: {error}; run the test with NB_UPDATE_EXPECTED=1 to write it",
            path.display()
        )
    });
    assert!(
        expected == text,
        "{} differs from what the driver wrote:\n{text}",
        path.display()
    );
}

/// The lines of `text` that `keep` picks, each with its line break.
pub(crate) fn lines_of(text: &str, keep: impl Fn(&str) -> bool) -> String {
    let mut kept = String::new();
    for line in text.lines().filter(|line| keep(line)) {
        kept.push_str(line);
        kept.push('\n');
    }
    kept
}

/// Lets the driver's tasks run until nothing more happens by itself.
pub(crate) async fn settle() {
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

/// The id the calls of a test go by.
pub(crate) fn call_id() -> nb_api::CallId {
    nb_api::CallId::try_from("test-call".to_owned()).unwrap()
}
