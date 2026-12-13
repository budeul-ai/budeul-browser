//! Where messages travel: Chromium's pipe, a desktop app's Unix stream,
//! or an in-memory stream in tests. All use the same NUL-terminated JSON.

use std::io;
use std::os::fd::OwnedFd;

use command_fds::{CommandFdExt, FdMapping};
use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, ReadHalf, WriteHalf};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf, pipe};

/// A byte stream in each direction between the client and a browser.
pub trait Transport {
    type Read: AsyncRead + Unpin + Send + 'static;
    type Write: AsyncWrite + Unpin + Send + 'static;

    fn into_halves(self) -> io::Result<(Self::Read, Self::Write)>;
}

/// The client's ends of the two pipes behind `--remote-debugging-pipe`: Chromium reads
/// commands on its fd 3 and writes answers and events on its fd 4.
pub struct ChromiumPipe {
    to_browser: OwnedFd,
    from_browser: OwnedFd,
}

impl ChromiumPipe {
    /// Creates both pipes and makes `command` hand the browser's ends to the child as fds 3
    /// and 4.
    ///
    /// `command` holds the browser's ends until it is dropped. Drop it right after spawning:
    /// while this process still holds them, the browser exiting does not close the pipe.
    pub fn attach(command: &mut tokio::process::Command) -> io::Result<Self> {
        let (browser_reads, to_browser) = io::pipe()?;
        let (from_browser, browser_writes) = io::pipe()?;
        command
            .fd_mappings(vec![
                FdMapping {
                    parent_fd: browser_reads.into(),
                    child_fd: 3,
                },
                FdMapping {
                    parent_fd: browser_writes.into(),
                    child_fd: 4,
                },
            ])
            .map_err(io::Error::other)?;
        Ok(Self {
            to_browser: to_browser.into(),
            from_browser: from_browser.into(),
        })
    }
}

impl Transport for ChromiumPipe {
    type Read = pipe::Receiver;
    type Write = pipe::Sender;

    /// Needs a Tokio runtime: the pipes are registered with its reactor.
    fn into_halves(self) -> io::Result<(Self::Read, Self::Write)> {
        Ok((
            pipe::Receiver::from_owned_fd(self.from_browser)?,
            pipe::Sender::from_owned_fd(self.to_browser)?,
        ))
    }
}

impl Transport for UnixStream {
    type Read = OwnedReadHalf;
    type Write = OwnedWriteHalf;

    fn into_halves(self) -> io::Result<(Self::Read, Self::Write)> {
        Ok(self.into_split())
    }
}

impl Transport for DuplexStream {
    type Read = ReadHalf<DuplexStream>;
    type Write = WriteHalf<DuplexStream>;

    fn into_halves(self) -> io::Result<(Self::Read, Self::Write)> {
        Ok(tokio::io::split(self))
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    #[tokio::test]
    async fn gives_the_child_fd_3_to_read_and_fd_4_to_write() {
        let mut command = tokio::process::Command::new("/bin/sh");
        command.args(["-c", "cat <&3 >&4"]);
        let pipe = ChromiumPipe::attach(&mut command).unwrap();
        let mut child = command.spawn().unwrap();
        drop(command);
        let (mut from_child, mut to_child) = pipe.into_halves().unwrap();
        to_child.write_all(b"{\"id\":1}\0").await.unwrap();
        drop(to_child);
        let mut echoed = Vec::new();
        from_child.read_to_end(&mut echoed).await.unwrap();
        assert_eq!(echoed, b"{\"id\":1}\0");
        assert!(child.wait().await.unwrap().success());
    }
}
