//! The virtual display: Xvnc, which is an X server and a VNC server in one, and openbox, which
//! maximises the browser window. Xvnc serves VNC only on a Unix socket, without a password,
//! and no X or VNC port is opened on TCP.
//!
//! The X server takes only clients that present its cookie (MIT-MAGIC-COOKIE-1), which is in a
//! file only the daemon's user can read and which only the daemon's own children (openbox,
//! Chromium) are told of. Without it, anyone in the container could read the screen and send
//! keys and clicks to Chromium through XTEST. Xvnc listens on its filesystem socket only (no
//! abstract socket, no TCP).

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use command_fds::{CommandFdExt, FdMapping};
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::unix::pipe;
use tokio::process::{Child, Command};

use crate::child;
use crate::config::Config;

/// Written by the image; see `image/openbox.xml`.
const OPENBOX_CONFIG: &str = "/etc/nodeul-browser/openbox.xml";
/// How long Xvnc may take to start accepting clients.
const START_TIMEOUT: Duration = Duration::from_secs(10);
/// How long openbox and Xvnc get to exit after SIGTERM, both at once; part of the daemon's stop
/// (see `main.rs`).
const STOP_GRACE: Duration = Duration::from_secs(1);
/// The fd on which Xvnc reports its display number once it accepts clients.
const DISPLAYFD: i32 = 3;
/// The one authorization protocol Xvnc and Xlib share.
const COOKIE_NAME: &[u8] = b"MIT-MAGIC-COOKIE-1";
const COOKIE_LEN: usize = 16;
/// An Xauthority entry of this family matches any host, and an empty display number any display.
const FAMILY_WILD: u16 = 0xffff;
/// The cookie file is the daemon user's alone.
const AUTHORITY_MODE: u32 = 0o600;

#[derive(Debug, thiserror::Error)]
pub enum DisplayError {
    #[error("cannot start {program}: {source}")]
    Spawn {
        program: &'static str,
        source: io::Error,
    },
    #[error("cannot write the X authority file {path}: {source}")]
    Authority { path: PathBuf, source: io::Error },
    #[error("Xvnc did not report a display within {START_TIMEOUT:?}")]
    NotReady,
    #[error("Xvnc reported `{0}`, not a display number")]
    BadDisplay(String),
}

pub struct Display {
    client: Client,
    xvnc: Child,
    openbox: Child,
}

/// What a client of the display needs to connect: `DISPLAY` and `XAUTHORITY`.
#[derive(Debug, Clone)]
pub struct Client {
    /// Such as `:0`.
    name: String,
    /// The cookie file.
    authority: PathBuf,
}

impl Client {
    /// Lets `command` connect to the display.
    pub fn grant(&self, command: &mut Command) {
        command
            .env("DISPLAY", &self.name)
            .env("XAUTHORITY", &self.authority);
    }
}

impl Display {
    pub async fn start(config: &Config) -> Result<Self, DisplayError> {
        let spawn_error = |program| move |source| DisplayError::Spawn { program, source };
        let authority = config.x_authority();
        write_authority(&authority).map_err(|source| DisplayError::Authority {
            path: authority.clone(),
            source,
        })?;
        let (ready, ready_writer) = io::pipe().map_err(spawn_error("Xvnc"))?;
        let mut command = child::command("Xvnc");
        command
            .args(["-displayfd", &DISPLAYFD.to_string()])
            .args(["-geometry", &config.screen.to_string(), "-depth", "24"])
            .arg("-auth")
            .arg(&authority)
            .args(["-rfbport", "-1", "-SecurityTypes", "None"])
            .arg("-rfbunixpath")
            .arg(config.vnc_socket())
            .args([
                "-rfbunixmode",
                "0600",
                "-nolisten",
                "tcp",
                "-nolisten",
                "local",
                "-desktop",
                "nodeul-browser",
                // The clipboard goes one way: a person may paste in through the live view, and
                // nothing on the screen's clipboard or selection is sent to any viewer.
                "-SendCutText=0",
                "-SendPrimary=0",
                "-AcceptCutText=1",
                // No client of the display may change a setting while Xvnc runs: by default
                // `vncconfig -set SendCutText=1`, from anything that has the display's
                // cookie, turns the clipboard's way out back on.
                "-AllowOverride=",
                // The screen keeps the size the daemon gave it, whatever a viewer asks for.
                "-AcceptSetDesktopSize=0",
                // The socket is the daemon's alone (0600) and only the live view's relay
                // connects to it: connections of its that fail must not lock every viewer out.
                "-UseBlacklist=0",
            ]);
        command
            .fd_mappings(vec![FdMapping {
                parent_fd: ready_writer.into(),
                child_fd: DISPLAYFD,
            }])
            .map_err(|error| spawn_error("Xvnc")(io::Error::other(error)))?;
        let xvnc = command.spawn().map_err(spawn_error("Xvnc"))?;
        // The command holds the pipe's write end; Xvnc exiting early must end the read below.
        drop(command);
        let number = tokio::time::timeout(START_TIMEOUT, display_number(ready.into()))
            .await
            .map_err(|_| DisplayError::NotReady)??;
        let client = Client {
            name: format!(":{number}"),
            authority,
        };
        let mut command = child::command("openbox");
        command.args(["--config-file", OPENBOX_CONFIG, "--sm-disable"]);
        client.grant(&mut command);
        let openbox = command.spawn().map_err(spawn_error("openbox"))?;
        tracing::info!(display = %client.name, xvnc = xvnc.id(), openbox = openbox.id(), "display ready");
        Ok(Self {
            client,
            xvnc,
            openbox,
        })
    }

    pub fn client(&self) -> Client {
        self.client.clone()
    }

    /// Waits until Xvnc or openbox exits, and says which and how.
    pub async fn exited(&mut self) -> String {
        tokio::select! {
            status = self.xvnc.wait() => format!("Xvnc exited: {}", describe(status)),
            status = self.openbox.wait() => format!("openbox exited: {}", describe(status)),
        }
    }

    /// Stops both at once; at most [`STOP_GRACE`] and the kills after it.
    pub async fn stop(mut self) {
        tokio::join!(
            stop(&mut self.openbox, "openbox"),
            stop(&mut self.xvnc, "Xvnc")
        );
    }
}

/// Writes a new cookie to `path`, readable by this user only, in place of any file there.
fn write_authority(path: &Path) -> io::Result<()> {
    let mut cookie = [0; COOKIE_LEN];
    File::open("/dev/urandom")?.read_exact(&mut cookie)?;
    // Removed first, so the file is created with its mode and not opened with another one.
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(AUTHORITY_MODE)
        .open(path)?
        .write_all(&authority_entry(&cookie))
}

/// One entry of the Xauthority format (big-endian lengths before each field): family, address,
/// display number, protocol name, cookie. Xvnc's `-auth` takes the cookie of every entry; Xlib
/// takes this one for any display, since its family is wild and its number empty.
fn authority_entry(cookie: &[u8; COOKIE_LEN]) -> Vec<u8> {
    let mut entry = Vec::with_capacity(2 + 2 + 2 + 2 + COOKIE_NAME.len() + 2 + COOKIE_LEN);
    entry.extend(FAMILY_WILD.to_be_bytes());
    for field in [&[][..], &[][..], COOKIE_NAME, &cookie[..]] {
        // Every field here is far shorter than 64 KiB.
        entry.extend(u16::try_from(field.len()).unwrap_or(u16::MAX).to_be_bytes());
        entry.extend(field);
    }
    entry
}

/// Reads the line Xvnc writes to its display fd once it accepts clients.
async fn display_number(ready: OwnedFd) -> Result<u32, DisplayError> {
    let not_ready = |_| DisplayError::NotReady;
    let mut line = String::new();
    BufReader::new(pipe::Receiver::from_owned_fd(ready).map_err(not_ready)?)
        .read_line(&mut line)
        .await
        .map_err(not_ready)?;
    if line.is_empty() {
        return Err(DisplayError::NotReady);
    }
    line.trim()
        .parse()
        .map_err(|_| DisplayError::BadDisplay(line.trim().to_owned()))
}

/// SIGTERM, then SIGKILL if the process is still there after [`STOP_GRACE`].
async fn stop(child: &mut Child, program: &str) {
    if let Some(pid) = child.id().and_then(|pid| i32::try_from(pid).ok()) {
        let _ = kill(Pid::from_raw(pid), Signal::SIGTERM);
        if tokio::time::timeout(STOP_GRACE, child.wait()).await.is_ok() {
            return;
        }
        tracing::warn!(program, "did not exit after SIGTERM; killing it");
    }
    let _ = child.kill().await;
}

pub fn describe(status: io::Result<std::process::ExitStatus>) -> String {
    match status {
        Ok(status) => status.to_string(),
        Err(error) => format!("cannot wait for it: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::journal::tests::Scratch;

    #[test]
    fn the_cookie_entry_matches_any_display_in_the_xauthority_format() {
        let cookie = [7; COOKIE_LEN];
        let mut expected = vec![0xff, 0xff, 0, 0, 0, 0, 0, 18];
        expected.extend(b"MIT-MAGIC-COOKIE-1");
        expected.extend([0, 16]);
        expected.extend([7; 16]);
        assert_eq!(authority_entry(&cookie), expected);
    }

    #[test]
    fn the_cookie_file_is_new_each_time_and_only_its_owner_may_read_it() {
        let scratch = Scratch::new();
        let path = scratch.0.join("xauthority");
        // A file a previous run left, readable by everyone.
        std::fs::write(&path, b"old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_authority(&path).unwrap();
        let first = std::fs::read(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(first.len(), 8 + 18 + 2 + COOKIE_LEN);
        write_authority(&path).unwrap();
        assert_ne!(
            std::fs::read(&path).unwrap(),
            first,
            "a new cookie per start"
        );
    }
}
