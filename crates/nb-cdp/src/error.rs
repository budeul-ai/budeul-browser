use std::time::Duration;

/// Why a command did not produce its answer.
#[derive(Debug, thiserror::Error)]
pub enum CdpError {
    /// The pipe to the browser is closed, usually because the browser exited.
    #[error("the DevTools pipe is closed")]
    Closed,
    #[error("{method} got no answer within {after:?}")]
    Timeout { method: String, after: Duration },
    /// The session the command went to detached before it answered: its target closed, or
    /// its frame moved to another process. The browser never answers such a command.
    #[error("the session of {method} detached before it answered")]
    Detached { method: String },
    /// The answer was larger than the connection accepts and was not read.
    #[error("the answer to {method} was larger than {max} bytes and was dropped")]
    TooLarge { method: String, max: usize },
    /// The browser answered with an error.
    #[error("{method} failed: {message} (code {code})")]
    Protocol {
        method: String,
        code: i64,
        message: String,
    },
    #[error("cannot encode the parameters of {method}: {source}")]
    Encode {
        method: String,
        source: serde_json::Error,
    },
    #[error("cannot decode the answer to {method}: {source}")]
    Decode {
        method: String,
        source: serde_json::Error,
    },
}
