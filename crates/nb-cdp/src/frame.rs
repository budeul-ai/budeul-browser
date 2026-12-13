//! The pipe's framing: every message is a JSON text followed by one NUL byte, in both
//! directions. JSON escapes a NUL inside a string, so a raw NUL only ever ends a message.

use bytes::{Buf, Bytes, BytesMut};
use tokio::io::{AsyncRead, AsyncReadExt};

/// Free buffer space asked for before each read. Chromium writes in 64 KiB packets.
const READ_CHUNK: usize = 64 * 1024;
/// How much of the start of a message over the limit is kept, to say what was dropped.
const HEAD: usize = 256;

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("the pipe closed in the middle of a message")]
    Truncated,
    #[error("cannot read the pipe: {0}")]
    Io(#[from] std::io::Error),
}

/// What the stream held up to a NUL.
#[derive(Debug, PartialEq, Eq)]
pub enum Frame {
    /// A message without its NUL.
    Message(Bytes),
    /// A message over the limit, which was read past and not kept: its first bytes and its
    /// length.
    Skipped { head: Bytes, bytes: usize },
}

/// A message over the limit that is being read past.
struct Skip {
    head: Bytes,
    bytes: usize,
}

/// Splits a byte stream into messages. Each message is handed out as a view of the read buffer,
/// so reading copies nothing and allocates only when the buffer has to grow. A message over
/// the limit is not an error of the stream: it is read past up to its NUL in chunks that are
/// thrown away, so it costs no memory beyond the limit, and the messages after it are read as
/// ever.
pub struct FrameReader<R> {
    inner: R,
    buf: BytesMut,
    /// How much of `buf` is known to hold no NUL, so a long message is searched only once.
    scanned: usize,
    max_message: usize,
    skipping: Option<Skip>,
}

impl<R: AsyncRead + Unpin> FrameReader<R> {
    pub fn new(inner: R, max_message: usize) -> Self {
        Self {
            inner,
            buf: BytesMut::with_capacity(READ_CHUNK),
            scanned: 0,
            max_message,
            skipping: None,
        }
    }

    /// The next message, or `None` once the stream has ended between messages.
    pub async fn next(&mut self) -> Result<Option<Frame>, FrameError> {
        loop {
            if let Some(skip) = &mut self.skipping {
                if let Some(found) = memchr::memchr(0, &self.buf) {
                    self.buf.advance(found + 1);
                    let Skip { head, bytes } = self.skipping.take().unwrap_or(Skip {
                        head: Bytes::new(),
                        bytes: 0,
                    });
                    return Ok(Some(Frame::Skipped {
                        head,
                        bytes: bytes + found,
                    }));
                }
                skip.bytes += self.buf.len();
                self.buf.clear();
            } else if let Some(found) = memchr::memchr(0, &self.buf[self.scanned..]) {
                let end = self.scanned + found;
                self.scanned = 0;
                // The read which exceeded the limit can also contain the NUL
                // and the start of another message.
                if end > self.max_message {
                    let head = Bytes::copy_from_slice(&self.buf[..HEAD.min(end)]);
                    // Do not pin the oversized allocation in the next message.
                    self.buf = BytesMut::from(&self.buf[end + 1..]);
                    return Ok(Some(Frame::Skipped { head, bytes: end }));
                }
                let mut message = self.buf.split_to(end + 1);
                message.truncate(end);
                return Ok(Some(Frame::Message(message.freeze())));
            } else {
                self.scanned = self.buf.len();
                if self.scanned > self.max_message {
                    // Give the large buffer back and go on in small ones.
                    let head = Bytes::copy_from_slice(&self.buf[..HEAD.min(self.buf.len())]);
                    self.skipping = Some(Skip {
                        head,
                        bytes: self.scanned,
                    });
                    self.buf = BytesMut::with_capacity(READ_CHUNK);
                    self.scanned = 0;
                }
            }
            self.buf.reserve(READ_CHUNK);
            if self.inner.read_buf(&mut self.buf).await? == 0 {
                return if self.buf.is_empty() && self.skipping.is_none() {
                    Ok(None)
                } else {
                    Err(FrameError::Truncated)
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::io;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    use tokio::io::ReadBuf;

    use super::*;

    /// Hands out its chunks one read at a time, as a pipe may.
    struct Chunks(VecDeque<Vec<u8>>);

    impl Chunks {
        fn new(chunks: &[&[u8]]) -> Self {
            Self(chunks.iter().map(|chunk| chunk.to_vec()).collect())
        }
    }

    impl AsyncRead for Chunks {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            if let Some(mut chunk) = self.0.pop_front() {
                let taken = chunk.len().min(buf.remaining());
                buf.put_slice(&chunk[..taken]);
                if taken < chunk.len() {
                    self.0.push_front(chunk.split_off(taken));
                }
            }
            Poll::Ready(Ok(()))
        }
    }

    async fn all(reader: &mut FrameReader<Chunks>) -> Vec<Bytes> {
        let mut messages = Vec::new();
        while let Some(frame) = reader.next().await.unwrap() {
            match frame {
                Frame::Message(message) => messages.push(message),
                Frame::Skipped { .. } => panic!("a message was skipped"),
            }
        }
        messages
    }

    fn message(bytes: &[u8]) -> Frame {
        Frame::Message(Bytes::copy_from_slice(bytes))
    }

    #[tokio::test]
    async fn joins_a_message_split_across_reads() {
        let mut reader = FrameReader::new(
            Chunks::new(&[b"{\"id\":", b"1,\"res", b"ult\":{}}\0"]),
            1024,
        );
        assert_eq!(
            all(&mut reader).await,
            vec![&b"{\"id\":1,\"result\":{}}"[..]]
        );
    }

    #[tokio::test]
    async fn splits_several_messages_in_one_read() {
        let mut reader = FrameReader::new(Chunks::new(&[b"{\"a\":1}\0{\"b\":2}\0{\"c\":"]), 1024);
        assert_eq!(reader.next().await.unwrap().unwrap(), message(b"{\"a\":1}"));
        assert_eq!(reader.next().await.unwrap().unwrap(), message(b"{\"b\":2}"));
        assert!(matches!(reader.next().await, Err(FrameError::Truncated)));
    }

    #[tokio::test]
    async fn reads_a_multi_megabyte_message() {
        let text = format!(
            "{{\"id\":7,\"result\":{{\"text\":\"{}\"}}}}",
            "가".repeat(2_000_000)
        );
        let mut bytes = text.clone().into_bytes();
        bytes.push(0);
        bytes.extend_from_slice(b"{}\0");
        let chunks: Vec<&[u8]> = bytes.chunks(READ_CHUNK).collect();
        let mut reader = FrameReader::new(Chunks::new(&chunks), 64 * 1024 * 1024);
        let messages = all(&mut reader).await;
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].len(), text.len());
        assert_eq!(messages[0], text.as_bytes());
        assert_eq!(messages[1], &b"{}"[..]);
    }

    /// A message over the limit is read past, with its start and its length told, and the
    /// messages around it arrive as ever. Its bytes are not kept: the buffer stays small.
    #[tokio::test]
    async fn reads_past_a_message_over_the_limit_and_carries_on() {
        let mut big = br#"{"id":41,"result":{"text":""#.to_vec();
        big.resize(5 * READ_CHUNK + 17, b'x');
        let length = big.len();
        let mut bytes = b"{\"a\":1}\0".to_vec();
        bytes.extend_from_slice(&big);
        bytes.extend_from_slice(b"\0{\"b\":2}\0");
        let chunks: Vec<&[u8]> = bytes.chunks(1_000).collect();
        let mut reader = FrameReader::new(Chunks::new(&chunks), 4_096);
        assert_eq!(reader.next().await.unwrap().unwrap(), message(b"{\"a\":1}"));
        let Frame::Skipped { head, bytes } = reader.next().await.unwrap().unwrap() else {
            panic!("the message over the limit was handed out");
        };
        assert_eq!(bytes, length);
        assert!(head.starts_with(br#"{"id":41,"#));
        assert!(head.len() <= HEAD);
        assert!(
            reader.buf.capacity() <= 2 * READ_CHUNK,
            "{}",
            reader.buf.capacity()
        );
        assert_eq!(reader.next().await.unwrap().unwrap(), message(b"{\"b\":2}"));
        assert!(reader.next().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn enforces_the_bound_when_the_delimiter_is_in_the_same_read() {
        let mut reader = FrameReader::new(Chunks::new(&[b"1234\0abcde\0ok\0"]), 4);
        assert_eq!(reader.next().await.unwrap().unwrap(), message(b"1234"));
        assert!(matches!(
            reader.next().await.unwrap(),
            Some(Frame::Skipped { bytes: 5, .. })
        ));
        assert_eq!(reader.next().await.unwrap().unwrap(), message(b"ok"));
    }

    #[tokio::test]
    async fn the_tail_after_an_oversized_message_releases_the_large_allocation() {
        let limit = 16 * READ_CHUNK;
        let mut data = vec![b'x'; limit + 1];
        data.extend_from_slice(b"\0ok\0");
        let mut reader = FrameReader::new(Chunks::new(&[&data]), limit);
        assert!(matches!(
            reader.next().await.unwrap(),
            Some(Frame::Skipped { bytes, .. }) if bytes == limit + 1
        ));
        assert!(reader.buf.capacity() <= READ_CHUNK);
        assert_eq!(reader.next().await.unwrap().unwrap(), message(b"ok"));
    }

    #[tokio::test]
    async fn a_stream_that_ends_inside_a_message_over_the_limit_is_truncated() {
        let mut reader = FrameReader::new(Chunks::new(&[&[b'x'; 100]]), 64);
        assert!(matches!(reader.next().await, Err(FrameError::Truncated)));
    }

    #[tokio::test]
    async fn ends_cleanly_between_messages() {
        let mut reader = FrameReader::new(Chunks::new(&[b"{}\0"]), 1024);
        assert_eq!(all(&mut reader).await.len(), 1);
        assert!(reader.next().await.unwrap().is_none());
    }
}
