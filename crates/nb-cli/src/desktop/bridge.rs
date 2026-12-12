//! The native UI keeps a child for the selected profile only. One line in, one line
//! out. Never place someone's text, navigation or page pixels on argv or on disk.
use std::io::{self, BufRead, Write};
use std::time::Duration;

use nb_cli::client::{Answer, Endpoint};
use serde_json::{Value, json};

use super::Result;

pub(super) async fn serve(endpoint: &Endpoint) -> Result<()> {
    let mut output = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line?;
        let request = serde_json::from_str::<Value>(&line);
        let answer = match request.as_ref().ok().and_then(|value| value["op"].as_str()) {
            Some("frame") => {
                let previous = request
                    .as_ref()
                    .ok()
                    .and_then(|value| value["previous"].as_str())
                    .filter(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()));
                let path = previous.map_or_else(
                    || "/v1/desktop/frame".to_owned(),
                    |token| format!("/v1/desktop/frame?previous={token}"),
                );
                timed(endpoint.get(&path), 6).await
            }
            Some(_) => timed(endpoint.post("/v1/desktop/input", line.into_bytes()), 15).await,
            None => None,
        };
        if let Some(answer) = answer {
            if answer.status.is_success() {
                output.write_all(&answer.body)?;
            } else {
                let error = serde_json::from_slice::<nb_api::ErrorResponse>(&answer.body)
                    .map_or_else(
                        |_| json!({"error":"Workspace unavailable"}),
                        |body| json!({"error":body.error.message, "code":body.error.code}),
                    );
                write!(output, "{error}")?;
            }
        } else {
            output.write_all(br#"{"error":"Workspace unavailable"}"#)?;
        }
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Ok(())
}

async fn timed<E>(
    request: impl Future<Output = std::result::Result<Answer, E>>,
    seconds: u64,
) -> Option<Answer> {
    tokio::time::timeout(Duration::from_secs(seconds), request)
        .await
        .ok()?
        .ok()
}
