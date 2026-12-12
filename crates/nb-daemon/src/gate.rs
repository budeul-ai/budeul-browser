//! The control state as the live view asks about it: whose input may reach the display.

use nb_api::control::LiveTokenId;
use nb_live::{InputGate, LiveView, TokenInfo};

use crate::control::Control;

impl InputGate for Control {
    fn may_send(&self, token: LiveTokenId) -> bool {
        Control::may_send(self, token)
    }

    fn input_seen(&self, token: LiveTokenId) {
        Control::input_seen(self, token);
    }

    fn view(&self, token: LiveTokenId) -> LiveView {
        let view = Control::view(self);
        LiveView {
            control: view.control,
            holds_input: view.holder_live_token == Some(token),
            holder: view.holder,
            help: view.help,
        }
    }

    fn opened(&self, token: &TokenInfo) {
        tracing::info!(live_token = token.id.0, role = ?token.role, "a live view opened");
        Control::connection_opened(self, token.id);
    }

    /// A person whose connection closed sends no input, and the browser goes back to the
    /// agent when that has lasted `BUDEUL_BROWSER_CONTROL_IDLE`; at once when their token
    /// has expired, because nobody comes back with that link.
    fn closed(&self, token: LiveTokenId) {
        tracing::info!(live_token = token.0, "a live view closed");
        Control::connection_closed(self, token);
    }
}
