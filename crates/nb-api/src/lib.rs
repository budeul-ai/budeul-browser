//! The contract of the budeul-browser daemon: what callers send, what comes back, the stable
//! error codes, and the ordinary and public site tools as a model sees them.
//!
//! Tool calls go to `POST /v1/tools/{tool}` as a [`ToolRequest`] and come back as a
//! [`ToolResponse`]: `text` is what the model reads, `data` the same result for programs. The
//! control plane (state, control, live view tokens, preflight, approvals, events, traces) is in
//! [`control`]; `GET /v1/info` and `GET /healthz` are in [`info`].

pub mod control;
mod error;
mod ids;
pub mod info;
pub mod mcp;
mod schema;
mod secret;
pub mod shape;
pub mod site;
mod text;
pub mod tools;
pub mod view;
#[cfg(unix)]
pub mod workspace;

pub use error::{ApiError, ErrorCode, ErrorResponse};
pub use ids::{ApprovalId, CallId, Ref, SnapshotId, TabId, new_call_id};
pub use schema::{ToolSpec, tool_specs};
pub use secret::{Credentials, Secret};
pub use text::{Elapsed, NotShown, PageChar, PageText, Quoted, Utc, page_char, write_page_char};
pub use tools::{ToolName, ToolRequest, ToolResponse};
