//! The two sides speak Chromium's NUL-delimited protocol. Each writer runs
//! independently so a stalled workspace cannot pin the common dispatcher.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use nb_cdp::Transport;
use nb_cdp::frame::FrameReader;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use tokio::io::AsyncWriteExt;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::task::{AbortHandle, JoinHandle};

use super::{Client, Message};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Envelope<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<&'a str>,
    #[serde(borrow, skip_serializing_if = "Option::is_none")]
    pub params: Option<&'a RawValue>,
    #[serde(borrow, skip_serializing_if = "Option::is_none")]
    pub result: Option<&'a RawValue>,
    #[serde(borrow, skip_serializing_if = "Option::is_none")]
    pub error: Option<&'a RawValue>,
}

struct Queued {
    bytes: Vec<u8>,
    _budget: OwnedSemaphorePermit,
}

pub(super) struct Link {
    tx: mpsc::Sender<Queued>,
    budget: Arc<Semaphore>,
    reader: AbortHandle,
    writer: Option<JoinHandle<()>>,
}

impl Link {
    pub fn start<T: Transport>(
        pipe: T,
        owner: Client,
        inbox: &mpsc::Sender<Message>,
        limit: usize,
    ) -> io::Result<Self> {
        let (read, mut write) = pipe.into_halves()?;
        let (tx, mut queue) = mpsc::channel::<Queued>(1024);
        let incoming = inbox.clone();
        let reader = tokio::spawn(async move {
            let mut stream = FrameReader::new(read, limit);
            while let Ok(Some(frame)) = stream.next().await {
                if incoming.send(Message::Packet(owner, frame)).await.is_err() {
                    return;
                }
            }
            let _ = incoming.send(Message::Closed(owner)).await;
        })
        .abort_handle();
        let failed = inbox.clone();
        let writer = tokio::spawn(async move {
            while let Some(item) = queue.recv().await {
                if write.write_all(&item.bytes).await.is_err()
                    || write.write_all(&[0]).await.is_err()
                {
                    let _ = failed.send(Message::Closed(owner)).await;
                    break;
                }
            }
        });
        // Allow one maximum-size snapshot plus the events around it. Message
        // count alone would allow hundreds of large pending replies per client.
        let budget = Arc::new(Semaphore::new(limit + 1024 * 1024));
        Ok(Self {
            tx,
            budget,
            reader,
            writer: Some(writer),
        })
    }

    pub fn send(&self, bytes: Vec<u8>) -> io::Result<()> {
        let stalled = || io::Error::other("CDP writer closed or stalled");
        let size = u32::try_from(bytes.len()).map_err(|_| stalled())?;
        let permit = Arc::clone(&self.budget)
            .try_acquire_many_owned(size)
            .map_err(|_| stalled())?;
        self.tx
            .try_send(Queued {
                bytes,
                _budget: permit,
            })
            .map_err(|_| stalled())
    }

    /// Only an orderly workspace close has a final acknowledgement to flush.
    /// Once the Link drops, the writer sees EOF after that last message.
    pub fn finish(&mut self) {
        if let Some(mut task) = self.writer.take() {
            tokio::spawn(async move {
                if tokio::time::timeout(Duration::from_secs(1), &mut task)
                    .await
                    .is_err()
                {
                    task.abort();
                }
            });
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.reader.abort();
        if let Some(task) = &self.writer {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    #[tokio::test(start_paused = true)]
    async fn a_stalled_writer_is_bounded_and_terminated_on_drop_or_after_drain() {
        const LIMIT: usize = 1024 * 1024;
        for graceful in [false, true] {
            let (pipe, mut client) = tokio::io::duplex(4);
            let (tx, _rx) = mpsc::channel(4);
            let mut link = Link::start(pipe, 1, &tx, LIMIT).unwrap();
            let writer = link.writer.as_ref().unwrap().abort_handle();
            let reader = link.reader.clone();
            link.send(vec![b'a'; LIMIT]).unwrap();
            tokio::task::yield_now().await;
            link.send(vec![b'b'; LIMIT]).unwrap();
            assert!(link.send(vec![b'c']).is_err());
            if graceful {
                link.finish();
            }
            drop(link);
            tokio::task::yield_now().await;
            if graceful {
                assert!(!writer.is_finished());
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            let mut buf = Vec::new();
            tokio::time::timeout(Duration::from_millis(50), client.read_to_end(&mut buf))
                .await
                .unwrap()
                .unwrap();
            assert!(buf.len() <= 4);
            assert!(reader.is_finished() && writer.is_finished());
        }
    }
}
