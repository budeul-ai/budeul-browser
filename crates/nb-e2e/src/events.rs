//! The daemon's event stream, subscribed with the control token.

use std::time::Duration;

use nb_api::control::DaemonEvent;
use nb_cli::client::{EventStream, StreamItem};

use crate::env::env;

pub struct Events {
    stream: EventStream,
}

impl Events {
    /// Subscribes and waits for `: subscribed`, so that every event after this returns is
    /// heard.
    pub async fn subscribe() -> Self {
        let stream = env()
            .control
            .events()
            .await
            .unwrap_or_else(|error| panic!("GET /v1/events: {error}"))
            .unwrap_or_else(|answer| {
                panic!(
                    "GET /v1/events: HTTP {}: {}",
                    answer.status,
                    String::from_utf8_lossy(&answer.body)
                )
            });
        let mut events = Self { stream };
        match tokio::time::timeout(Duration::from_secs(5), events.stream.next()).await {
            Ok(Ok(Some(StreamItem::Comment(comment)))) if comment == "subscribed" => events,
            other => panic!("the stream did not start with `: subscribed`: {other:?}"),
        }
    }

    /// The next event (comments skipped), or `None` when none comes `within`.
    pub async fn next(&mut self, within: Duration) -> Option<DaemonEvent> {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            let item = tokio::time::timeout_at(deadline, self.stream.next())
                .await
                .ok()?
                .unwrap_or_else(|error| panic!("the event stream: {error}"))
                .unwrap_or_else(|| panic!("the daemon ended the event stream"));
            if let StreamItem::Event { name, data } = item {
                let event: DaemonEvent = serde_json::from_str(&data)
                    .unwrap_or_else(|error| panic!("event {name}: not nb-api ({error}): {data}"));
                assert_eq!(event.name(), name, "the event line names its type: {data}");
                return Some(event);
            }
        }
    }

    /// The first event `matches` accepts within `within`, skipping others; fails the test when
    /// none comes. Returns it with the events skipped before it.
    pub async fn wait_for(
        &mut self,
        what: &str,
        within: Duration,
        matches: impl Fn(&DaemonEvent) -> bool,
    ) -> (DaemonEvent, Vec<DaemonEvent>) {
        let deadline = tokio::time::Instant::now() + within;
        let mut skipped = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            match self.next(left).await {
                Some(event) if matches(&event) => return (event, skipped),
                Some(event) => skipped.push(event),
                None => panic!("no {what} within {within:?}; heard {skipped:#?}"),
            }
        }
    }

    /// Every event that comes within `within`.
    pub async fn drain(&mut self, within: Duration) -> Vec<DaemonEvent> {
        let deadline = tokio::time::Instant::now() + within;
        let mut heard = Vec::new();
        while let Some(event) = self
            .next(deadline.saturating_duration_since(tokio::time::Instant::now()))
            .await
        {
            heard.push(event);
        }
        heard
    }
}
