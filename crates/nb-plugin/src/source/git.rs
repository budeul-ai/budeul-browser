//! Fetch a single revision into an empty, private bare repository. No checkout,
//! submodules, repository-defined filters, LFS or installer scripts.
use super::{LIMIT, invalid};
use nix::{
    sys::signal::{Signal, killpg},
    unistd::Pid,
};
use std::{
    fs, io,
    os::unix::{fs::DirBuilderExt, process::CommandExt},
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(super) struct Fetch {
    dir: PathBuf,
    pub commit: String,
}

impl Drop for Fetch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Fetch {
    fn git(&self) -> Command {
        let mut command = Command::new("git");
        // Use the owner's normal HTTPS credential helper / SSH agent. Never
        // inherit a caller's repository, work tree or command-line config.
        for (key, _) in std::env::vars_os() {
            if key.as_encoded_bytes().starts_with(b"GIT_") {
                command.env_remove(key);
            }
        }
        command
            .current_dir(&self.dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ALLOW_PROTOCOL", "https:ssh")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "credential.interactive=false",
                "-c",
                "http.followRedirects=false",
                "-c",
                "fetch.fsckObjects=true",
                "-c",
                "protocol.ext.allow=never",
                "-c",
                "core.sshCommand=ssh -oBatchMode=yes -oStrictHostKeyChecking=yes",
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    fn bytes(&self, args: &[&str]) -> io::Result<Vec<u8>> {
        let output = self.git().args(args).output()?;
        if !output.status.success() || output.stdout.len() > LIMIT {
            return Err(invalid("cannot read a bounded Git object"));
        }
        Ok(output.stdout)
    }

    fn text(&self, args: &[&str]) -> io::Result<String> {
        Ok(String::from_utf8(self.bytes(args)?)
            .map_err(|_| invalid("invalid Git metadata"))?
            .trim_end()
            .to_owned())
    }

    pub fn new(url: &str, reference: &str) -> io::Result<Self> {
        let dir = std::env::temp_dir().join(
            nb_api::new_call_id("budeul-plugin")
                .map_err(io::Error::other)?
                .as_str(),
        );
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let mut git = Self {
            dir,
            commit: String::new(),
        };
        git.bytes(&["init", "--quiet", "--bare", "--template=", "."])?;
        let mut fetch = git.git();
        if url.starts_with("file:///") {
            fetch.env("GIT_ALLOW_PROTOCOL", "file");
        }
        let mut child = fetch
            .args([
                "fetch",
                "--quiet",
                "--no-tags",
                "--depth=1",
                "--no-recurse-submodules",
                "--no-auto-maintenance",
                "--",
                url,
                reference,
            ])
            .process_group(0)
            .stdout(Stdio::null())
            .spawn()?;
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(status) = child.try_wait()? {
                if !status.success() {
                    return Err(invalid(
                        "Git fetch failed; verify the URL, ref, SSH host key and non-interactive credentials",
                    ));
                }
                break;
            }
            if Instant::now() >= deadline {
                if let Ok(pid) = i32::try_from(child.id()) {
                    let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
                }
                let _ = child.kill();
                child.wait()?;
                return Err(invalid("Git fetch timed out"));
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        git.commit = git.text(&["rev-parse", "--verify", "FETCH_HEAD^{commit}"])?;
        Ok(git)
    }

    pub fn blob(&self, path: &str) -> io::Result<Vec<u8>> {
        let entry = self.text(&["ls-tree", "--full-tree", &self.commit, "--", path])?;
        if entry.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no plugin file at this Git revision; check --package",
            ));
        }
        let missing = || {
            invalid("expected a regular Git blob at plugin.json or action path; check --package")
        };
        let (meta, actual) = entry.split_once('\t').ok_or_else(missing)?;
        let mut parts = meta.split_whitespace();
        if actual != path
            || !matches!(parts.next(), Some("100644" | "100755"))
            || parts.next() != Some("blob")
        {
            return Err(missing());
        }
        let hash = parts.next().ok_or_else(missing)?;
        let size = self
            .text(&["cat-file", "-s", hash])?
            .parse::<usize>()
            .map_err(|_| missing())?;
        if size > LIMIT {
            return Err(invalid("Git blob exceeds 64 KiB"));
        }
        self.bytes(&["cat-file", "blob", hash])
    }
}
