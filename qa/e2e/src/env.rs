//! Where the daemon under test is, from the variables `scripts/e2e.sh` sets.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use hyper::StatusCode;
use nb_cli::client::{Endpoint, Token};

/// The fixture site's origins inside the container (qa/fixtures/site/README.md).
pub const ORIGIN_A: &str = "http://127.0.0.1:18080";
pub const ORIGIN_B: &str = "http://localhost:18081";

/// A path on `ORIGIN_A`.
#[must_use]
pub fn a(path: &str) -> String {
    format!("{ORIGIN_A}{path}")
}

/// A path on `ORIGIN_B`.
#[must_use]
pub fn b(path: &str) -> String {
    format!("{ORIGIN_B}{path}")
}

const HOW_TO_RUN: &str = "the end-to-end tests run under scripts/e2e.sh, which starts the daemon \
                          and sets NODEUL_BROWSER_E2E_URL and NODEUL_BROWSER_E2E_TOKENS";

/// The daemon's TCP listener, reached with the agent token, the control token, or none.
pub struct Env {
    /// `host:port` of the listener.
    pub address: String,
    pub agent: Endpoint,
    pub control: Endpoint,
    pub anonymous: Endpoint,
    /// The container, for the tests that restart it.
    pub container: Option<String>,
}

/// The environment of this test process; the first call reads it.
pub fn env() -> &'static Env {
    static ENV: OnceLock<Env> = OnceLock::new();
    ENV.get_or_init(Env::from_variables)
}

impl Env {
    fn from_variables() -> Self {
        let address = std::env::var("NODEUL_BROWSER_E2E_URL").expect(HOW_TO_RUN);
        let tokens = std::env::var_os("NODEUL_BROWSER_E2E_TOKENS").expect(HOW_TO_RUN);
        let tokens = std::fs::read_to_string(&tokens)
            .unwrap_or_else(|error| panic!("cannot read the token file: {error}"));
        let token = |name: &str| {
            let token = tokens
                .lines()
                .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
                .unwrap_or_else(|| panic!("the token file has no {name}"));
            Token::new(token)
        };
        let endpoint = |token| {
            Endpoint::tcp(&address, token)
                .unwrap_or_else(|error| panic!("NODEUL_BROWSER_E2E_URL: {error}"))
        };
        Self {
            agent: endpoint(Some(token("NODEUL_BROWSER_AGENT_TOKEN"))),
            control: endpoint(Some(token("NODEUL_BROWSER_CONTROL_TOKEN"))),
            anonymous: endpoint(None),
            container: std::env::var("NODEUL_BROWSER_E2E_CONTAINER").ok(),
            address,
        }
    }

    /// Waits until the browser is attached and running: `GET /readyz` answers 200.
    pub async fn wait_ready(&self, within: Duration) {
        let deadline = Instant::now() + within;
        let mut last = String::from("no answer yet");
        while Instant::now() < deadline {
            match self.ready().await {
                Ok(true) => return,
                Ok(false) => "not ready".clone_into(&mut last),
                Err(error) => last = error,
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the daemon was not ready within {within:?}: {last}");
    }

    async fn ready(&self) -> Result<bool, String> {
        let readyz = self
            .anonymous
            .get("/readyz")
            .await
            .map_err(|error| error.to_string())?;
        match readyz.status {
            StatusCode::OK => Ok(true),
            StatusCode::SERVICE_UNAVAILABLE => Ok(false),
            other => Err(format!("/readyz answered {other}")),
        }
    }
}
