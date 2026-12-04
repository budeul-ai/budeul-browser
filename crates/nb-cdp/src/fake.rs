//! A scripted browser for tests. It sits on the other end of an in-memory pipe, answers
//! commands from a script, records them, and sends events when told to.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, DuplexStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::frame::{Frame, FrameReader};
use crate::{Cdp, CdpOptions};

/// How the fake answers one method.
#[derive(Debug, Clone)]
pub enum Answer {
    Result(Value),
    /// An error answer, as Chromium gives for bad parameters.
    Error {
        code: i64,
        message: String,
    },
    /// The command's own parameters as its result.
    Echo,
    /// No answer at all, so the caller's timeout decides.
    Silent,
}

/// An event the fake sends.
#[derive(Debug, Clone)]
pub struct FakeEvent {
    session_id: Option<String>,
    method: String,
    params: Value,
}

impl FakeEvent {
    #[must_use]
    pub fn new(session_id: Option<&str>, method: &str, params: Value) -> Self {
        Self {
            session_id: session_id.map(str::to_owned),
            method: method.to_owned(),
            params,
        }
    }

    fn to_message(&self) -> Vec<u8> {
        let mut event = json!({"method": self.method, "params": self.params});
        if let Some(session_id) = &self.session_id {
            event["sessionId"] = json!(session_id);
        }
        message(&event)
    }
}

/// A command the fake received.
#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub session_id: Option<String>,
    pub params: Value,
}

/// Decides, per command, which events go out and then which answer.
type Responder = Box<dyn FnMut(&Request) -> (Vec<FakeEvent>, Answer) + Send>;

#[derive(Default)]
struct Script {
    /// Per method: events to send first, then the answer.
    responders: HashMap<String, Responder>,
    /// The answer to a method no responder was set for; `None` fails it as Chromium does.
    fallback: Option<Answer>,
    requests: Vec<Request>,
}

/// The browser end. Dropping it closes the pipe, as a browser that exits would.
pub struct FakeBrowser {
    script: Arc<Mutex<Script>>,
    unprompted: mpsc::UnboundedSender<Vec<u8>>,
    task: JoinHandle<()>,
}

impl FakeBrowser {
    /// Starts the fake and a client connected to it. Needs a Tokio runtime.
    #[must_use]
    pub fn connect(options: &CdpOptions) -> (Cdp, FakeBrowser) {
        let (client_end, browser_end) = tokio::io::duplex(256 * 1024);
        let script = Arc::new(Mutex::new(Script::default()));
        let (unprompted, queue) = mpsc::unbounded_channel();
        let task = tokio::spawn(serve(browser_end, Arc::clone(&script), queue));
        let (read, write) = tokio::io::split(client_end);
        let cdp = Cdp::from_halves(read, write, options);
        (
            cdp,
            FakeBrowser {
                script,
                unprompted,
                task,
            },
        )
    }

    /// Answers every later call of `method` with `answer`.
    pub fn answer(&self, method: &str, answer: Answer) {
        self.answer_after(method, Vec::new(), answer);
    }

    /// Sends `events` and then `answer` for every later call of `method`, the way Chromium
    /// sends events a command caused ahead of its answer.
    pub fn answer_after(&self, method: &str, events: Vec<FakeEvent>, answer: Answer) {
        self.respond(method, move |_| (events.clone(), answer.clone()));
    }

    /// Lets `responder` decide the events and the answer of every later call of `method`, for
    /// answers that depend on the parameters or change from call to call.
    pub fn respond(
        &self,
        method: &str,
        responder: impl FnMut(&Request) -> (Vec<FakeEvent>, Answer) + Send + 'static,
    ) {
        lock(&self.script)
            .responders
            .insert(method.to_owned(), Box::new(responder));
    }

    /// Answers every method without a responder with `answer` instead of "not found".
    pub fn answer_the_rest(&self, answer: Answer) {
        lock(&self.script).fallback = Some(answer);
    }

    /// Sends an event now.
    pub fn emit(&self, session_id: Option<&str>, method: &str, params: Value) {
        self.send_raw(&FakeEvent::new(session_id, method, params).to_message());
    }

    /// Writes `bytes` to the pipe as they are; they should end with a NUL.
    pub fn send_raw(&self, bytes: &[u8]) {
        // The task only stops when this value is dropped.
        let _ = self.unprompted.send(bytes.to_vec());
    }

    /// The commands received so far, oldest first.
    #[must_use]
    pub fn requests(&self) -> Vec<Request> {
        lock(&self.script).requests.clone()
    }

    /// Closes the pipe, as a browser that exits does.
    pub fn close(self) {}
}

impl Drop for FakeBrowser {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(
    stream: DuplexStream,
    script: Arc<Mutex<Script>>,
    mut unprompted: mpsc::UnboundedReceiver<Vec<u8>>,
) {
    let (read, mut write) = tokio::io::split(stream);
    let mut commands = FrameReader::new(read, usize::MAX);
    loop {
        let outgoing = tokio::select! {
            command = commands.next() => match command {
                Ok(Some(Frame::Message(command))) => respond(&mut lock(&script), &command),
                _ => return,
            },
            Some(bytes) = unprompted.recv() => vec![bytes],
        };
        for bytes in outgoing {
            if write.write_all(&bytes).await.is_err() {
                return;
            }
        }
    }
}

/// The messages that answer one command, in the order they go out.
fn respond(script: &mut Script, command: &[u8]) -> Vec<Vec<u8>> {
    let Ok(command) = serde_json::from_slice::<Value>(command) else {
        return Vec::new();
    };
    let method = command["method"].as_str().unwrap_or_default().to_owned();
    let session_id = command["sessionId"].as_str().map(str::to_owned);
    let params = command.get("params").cloned().unwrap_or_else(|| json!({}));
    let request = Request {
        method,
        session_id: session_id.clone(),
        params: params.clone(),
    };
    let (events, answer) = if let Some(responder) = script.responders.get_mut(&request.method) {
        responder(&request)
    } else {
        let unknown = || Answer::Error {
            code: -32601,
            message: format!("'{}' wasn't found", request.method),
        };
        (Vec::new(), script.fallback.clone().unwrap_or_else(unknown))
    };
    script.requests.push(request);
    let mut outgoing: Vec<Vec<u8>> = events.iter().map(FakeEvent::to_message).collect();
    let mut answer = match answer {
        Answer::Result(result) => json!({"id": command["id"], "result": result}),
        Answer::Echo => json!({"id": command["id"], "result": params}),
        Answer::Error { code, message } => {
            json!({"id": command["id"], "error": {"code": code, "message": message}})
        }
        Answer::Silent => return outgoing,
    };
    if let Some(session_id) = session_id {
        answer["sessionId"] = json!(session_id);
    }
    outgoing.push(message(&answer));
    outgoing
}

fn message(value: &Value) -> Vec<u8> {
    let mut bytes = value.to_string().into_bytes();
    bytes.push(0);
    bytes
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
