//! One Chromium connection from the desktop application per workspace.
//! The daemon holds both profile leases and owns the 0700 run directory
//! before binding here. Only the accepted stream survives the rendezvous.

use std::fs;
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::PathBuf;

use nix::unistd::Uid;
use tokio::net::{UnixListener, UnixStream};

use crate::config::Config;

pub(super) async fn accept(config: &Config) -> io::Result<UnixStream> {
    let (listener, _socket) = bind(config.native_socket())?;
    loop {
        let (stream, _) = listener.accept().await?;
        if stream.peer_cred()?.uid() == Uid::effective().as_raw() {
            return Ok(stream);
        }
    }
}

pub(super) fn bind(path: PathBuf) -> io::Result<(UnixListener, SocketFile)> {
    // The run-directory lease excludes another live daemon. Recover its
    // predecessor's stale socket, preserving symlinks and unrelated files.
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_socket() && meta.uid() == Uid::effective().as_raw() => {
            fs::remove_file(&path)?;
        }
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "expected a socket owned by the daemon user",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let listener = UnixListener::bind(&path)?;
    let socket = SocketFile::track(path)?;
    fs::set_permissions(&socket.path, fs::Permissions::from_mode(0o600))?;
    Ok((listener, socket))
}

/// Remove only the socket we bound, including on timeout or cancellation.
pub(super) struct SocketFile {
    path: PathBuf,
    file: fs::Metadata,
}

impl SocketFile {
    pub(super) fn track(path: PathBuf) -> io::Result<Self> {
        let file = fs::symlink_metadata(&path)?;
        if !file.file_type().is_socket() || file.uid() != Uid::effective().as_raw() {
            return Err(io::Error::other(
                "desktop socket was replaced while binding",
            ));
        }
        Ok(Self { path, file })
    }
}

impl Drop for SocketFile {
    fn drop(&mut self) {
        if let Ok(current) = fs::symlink_metadata(&self.path)
            && current.file_type().is_socket()
            && (current.dev(), current.ino()) == (self.file.dev(), self.file.ino())
            && let Err(error) = fs::remove_file(&self.path)
        {
            tracing::warn!(%error, "could not remove desktop socket");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::sync::Arc;
    use std::time::Duration;

    use nb_api::info::BrowserStatus;
    use nb_driver::{AgentOnly, Counters, Driver, Options};
    use serde_json::{Value, json};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::sync::watch;
    use tokio::time::timeout;

    use super::*;
    use crate::browser::{BrowserState, supervise};
    use crate::dirs;
    use crate::journal::tests::Scratch;

    fn profile(temp: &Scratch) -> Arc<Config> {
        dirs::own(&temp.0, dirs::PRIVATE).unwrap();
        let config = Config::from_lookup(|name| match name {
            "BUDEUL_BROWSER_DESKTOP" | "BUDEUL_BROWSER_DESKTOP_NATIVE" => Some("1".into()),
            "BUDEUL_BROWSER_RUN_DIR" | "BUDEUL_BROWSER_DATA_DIR" => {
                Some(temp.0.to_str().unwrap().to_owned())
            }
            "BUDEUL_BROWSER_CHROMIUM" => Some("/no/browser/process".into()),
            _ => None,
        })
        .unwrap();
        Arc::new(config)
    }

    #[tokio::test]
    async fn preserves_non_sockets_and_any_file_replacing_a_pending_socket() {
        let temp = Scratch::new();
        let path = profile(&temp).native_socket();
        let keep = temp.0.join("keep");
        fs::write(&keep, "keep").unwrap();
        symlink(&keep, &path).unwrap();
        assert!(bind(path.clone()).is_err());
        assert_eq!(fs::read_link(&path).unwrap(), keep);
        fs::remove_file(&path).unwrap();
        drop(UnixListener::bind(&path).unwrap()); // stale after a crash
        let pending = bind(path.clone()).unwrap();
        fs::remove_file(&path).unwrap();
        fs::write(&path, "new").unwrap();
        drop(pending);
        assert!(bind(path.clone()).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }

    fn driver() -> Driver {
        Driver::new(
            Options {
                desktop: true,
                native: true,
                ..Options::default()
            },
            Arc::new(AgentOnly),
            Counters::default(),
        )
    }

    #[tokio::test(start_paused = true)]
    async fn missing_app_times_out_and_releases_its_socket() {
        let temp = Scratch::new();
        let config = profile(&temp);
        let (state, _seen) = watch::channel(BrowserState::default());
        let (_stop, shutdown) = watch::channel(false);
        let start = tokio::time::Instant::now();
        let error = supervise(config.clone(), None, driver(), state, shutdown)
            .await
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert_eq!(start.elapsed(), Duration::from_secs(30));
        assert!(!config.native_socket().exists());
    }

    struct App(BufReader<UnixStream>);

    impl App {
        async fn send(&mut self, message: Value) {
            let mut bytes = serde_json::to_vec(&message).unwrap();
            bytes.push(0);
            self.0.get_mut().write_all(&bytes).await.unwrap();
        }

        async fn next(&mut self) -> Value {
            let mut bytes = Vec::new();
            self.0.read_until(0, &mut bytes).await.unwrap();
            assert_eq!(bytes.pop(), Some(0));
            serde_json::from_slice(&bytes).unwrap()
        }

        async fn close_tab(&mut self) {
            self.send(json!({
                "method":"Target.detachedFromTarget","params":{"sessionId":"view"}
            }))
            .await;
        }

        async fn answer(&mut self, command: Value) {
            let result = match command["method"].as_str().unwrap() {
                "Browser.getVersion" => json!({
                    "protocolVersion":"1.3","product":"Chrome/161","revision":"0",
                    "userAgent":"test","jsVersion":"16"
                }),
                "Target.setAutoAttach" if command.get("sessionId").is_none() => {
                    self.send(json!({"method":"Target.attachedToTarget", "params":{
                        "sessionId":"view","waitingForDebugger":false,
                        "targetInfo":{"targetId":"page","type":"page","url":"about:blank","title":"First"}
                    }})).await;
                    json!({})
                }
                "Page.getFrameTree" => json!({
                    "frameTree":{"frame":{"id":"page", "url":"about:blank", "loaderId":"loaded"}}
                }),
                _ => json!({}),
            };
            self.send(json!({"id":command["id"], "result":result}))
                .await;
        }
    }

    enum End {
        Shutdown,
        LastTab,
        DuringSetup,
        Disconnect,
    }

    async fn connected(end: End) {
        let temp = Scratch::new();
        let config = profile(&temp);
        let path = config.native_socket();
        let driver = driver();
        let (state, mut seen) = watch::channel(BrowserState::default());
        let (stop, shutdown) = watch::channel(false);
        let supervisor = tokio::spawn(supervise(config, None, driver.clone(), state, shutdown));
        while !path.exists() {
            tokio::task::yield_now().await;
        }
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        let mut app = App(BufReader::new(UnixStream::connect(&path).await.unwrap()));
        loop {
            tokio::select! {
                version = seen.wait_for(|s| s.status == BrowserStatus::Running) => {
                    let state = version.unwrap();
                    assert!(state.pid.is_none() && state.cdp.is_some());
                    assert_eq!(state.restarts, 0);
                    break;
                }
                command = app.next() => {
                    let attaching = command["method"] == "Target.setAutoAttach";
                    app.answer(command).await;
                    if attaching && matches!(end, End::DuringSetup) {
                        app.close_tab().await;
                        break;
                    }
                }
            }
        }
        assert!(!path.exists());
        assert!(UnixStream::connect(&path).await.is_err());
        if !matches!(end, End::DuringSetup) {
            assert!(driver.tabs()[0].active);
        }
        match end {
            End::Shutdown => stop.send(true).unwrap(),
            End::LastTab => app.close_tab().await,
            End::DuringSetup => {}
            End::Disconnect => app.0.get_mut().shutdown().await.unwrap(),
        }
        if !matches!(end, End::Disconnect) {
            loop {
                // Already-queued setup commands can precede Browser.close.
                let command = app.next().await;
                let closing = command["method"] == "Browser.close";
                app.answer(command).await;
                if closing {
                    break;
                }
                assert!(matches!(end, End::DuringSetup));
            }
        }
        supervisor.await.unwrap().unwrap();
        assert_eq!(seen.borrow().status, BrowserStatus::Stopping);
        assert!(seen.borrow().cdp.is_none() && driver.tabs().is_empty());
    }

    #[tokio::test]
    async fn app_disconnect_quit_and_last_tab_end_only_the_connected_profile() {
        for end in [
            End::Disconnect,
            End::Shutdown,
            End::LastTab,
            End::DuringSetup,
        ] {
            timeout(Duration::from_secs(5), connected(end))
                .await
                .unwrap();
        }
    }
}
