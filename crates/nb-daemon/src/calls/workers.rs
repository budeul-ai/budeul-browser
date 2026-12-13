//! Tasks owned by one workspace, including those that outlive their HTTP requests.

use std::sync::{Arc, Mutex, PoisonError};
use tokio::task::{JoinError, JoinSet};
use tokio::time::{Instant, timeout_at};

#[derive(Clone)]
pub(crate) struct Workers(Arc<Mutex<Option<JoinSet<()>>>>);

impl Workers {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(Some(JoinSet::new()))))
    }

    /// Registration and closing the group share a lock. A late request drops
    /// its ticket without starting a task behind the shutdown barrier.
    pub fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        let mut group = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tasks) = group.as_mut() {
            while let Some(result) = tasks.try_join_next() {
                report(result);
            }
            tasks.spawn(work);
        }
    }

    /// The HTTP listeners, calls and trace share a single shutdown deadline.
    /// On timeout, also wait for aborted futures to drop their tickets.
    pub async fn drain(&self, deadline: Instant) {
        let Some(mut tasks) = self.0.lock().unwrap_or_else(PoisonError::into_inner).take() else {
            return;
        };
        let drained = timeout_at(deadline, async {
            while let Some(result) = tasks.join_next().await {
                report(result);
            }
        })
        .await;
        if drained.is_err() {
            tracing::warn!(
                remaining = tasks.len(),
                "stopping unfinished workspace tasks"
            );
            tasks.shutdown().await;
        }
    }
}

fn report(result: Result<(), JoinError>) {
    if let Err(error) = result {
        tracing::error!(%error, "a workspace task failed");
    }
}
