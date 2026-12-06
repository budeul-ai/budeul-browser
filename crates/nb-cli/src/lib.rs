//! The client side of the nodeul-browser daemon: the HTTP client over its sockets, how its
//! answers are read, and the MCP server over stdio. The `nodeul-browser` binary is built on it,
//! and the end-to-end tests use its client.

pub mod client;
pub mod mcp;
pub mod profiles;
pub mod reply;
pub use nb_api::shape;
