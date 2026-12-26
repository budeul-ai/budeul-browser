//! Fixed, isolated page helpers for human input and tab diagnostics.

use nb_cdp::protocol::page::CreateIsolatedWorld;
use nb_cdp::protocol::runtime::{CallArgument, CallFunctionOn, Evaluated};
use nb_cdp::{Cdp, CdpError, SessionId};
use serde_json::{Value, json};

/// A function of `(name, arguments)` that runs beside the page's own scripts, in a world that
/// they and the other scripts of the driver cannot see.
pub(crate) struct Script {
    pub world: &'static str,
    pub source: &'static str,
    /// Only helpers that explicitly return a Promise should opt into this.
    pub await_promise: bool,
}

impl Script {
    /// Calls it in the document that `frame` has now.
    pub(crate) async fn call(
        &self,
        cdp: &Cdp,
        session: &SessionId,
        frame: &str,
        name: &str,
        arguments: Value,
    ) -> Result<Evaluated, CdpError> {
        let world = CreateIsolatedWorld {
            frame_id: frame,
            world_name: self.world,
        };
        let world = cdp.call(Some(session), &world).await?;
        let call = CallFunctionOn {
            function_declaration: self.source,
            object_id: None,
            execution_context_id: Some(world.execution_context_id),
            arguments: &[
                CallArgument::Value(json!(name)),
                CallArgument::Value(arguments),
            ],
            return_by_value: true,
            await_promise: self.await_promise,
            object_group: None,
        };
        cdp.call(Some(session), &call).await
    }
}
