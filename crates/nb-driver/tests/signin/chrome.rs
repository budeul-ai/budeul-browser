//! A real browser with a new temporary profile, for the tests here and for
//! `examples/signin_probe.rs`.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use nb_cdp::{Cdp, CdpOptions, ChromiumPipe};
use nb_driver::{AgentOnly, Counters, Driver, Options};
use serde_json::{Value, json};
use tokio::process::{Child, Command};

pub type Any = Box<dyn std::error::Error>;

pub struct Chrome {
    pub cdp: Cdp,
    pub driver: Driver,
    process: Child,
    profile: PathBuf,
}

impl Chrome {
    /// Starts `program` with the further arguments `more`. `name` tells its profile apart.
    pub async fn start(
        program: &str,
        more: &[&str],
        name: &str,
        allow_loopback: bool,
    ) -> Result<Self, Any> {
        let profile = std::env::temp_dir().join(format!("nb-signin-{}-{name}", std::process::id()));
        let mut command = Command::new(program);
        command
            .args([
                "--remote-debugging-pipe",
                "--no-first-run",
                "--no-default-browser-check",
                "--password-store=basic",
                "--use-mock-keychain",
                "--window-size=1280,800",
            ])
            .args(more)
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let pipe = ChromiumPipe::attach(&mut command)?;
        let process = command.spawn()?;
        drop(command);
        let cdp = Cdp::start(pipe, &CdpOptions::default())?;
        let options = Options {
            allow_loopback,
            downloads_dir: profile.join("downloads"),
            ..Options::default()
        };
        let driver = Driver::new(options, Arc::new(AgentOnly), Counters::default());
        let chrome = Self {
            cdp,
            driver,
            process,
            profile,
        };
        let attached = chrome.driver.attach_workspace(&chrome.cdp);
        tokio::time::timeout(Duration::from_secs(30), attached).await??;
        Ok(chrome)
    }

    /// The target of the tab whose address is one that `is`.
    pub async fn tab(&self, is: impl Fn(&str) -> bool) -> Result<String, Any> {
        let found = self.ask(None, "Target.getTargets", json!({})).await?;
        let mut tabs = found["targetInfos"].as_array().into_iter().flatten();
        let tab = tabs.find(|tab| tab["type"] == "page" && tab["url"].as_str().is_some_and(&is));
        let id = tab.and_then(|tab| tab["targetId"].as_str());
        Ok(id.ok_or("the tab is gone")?.to_owned())
    }

    /// What a script of the page in the tab `target` would see.
    pub async fn evaluate(&self, target: &str, expression: &str) -> Result<Value, Any> {
        let attach = json!({"targetId": target, "flatten": true});
        let attached = self.ask(None, "Target.attachToTarget", attach).await?;
        let session = attached["sessionId"].as_str().ok_or("no session")?;
        let ask = json!({"expression": expression, "returnByValue": true});
        let mut answer = self.ask(Some(session), "Runtime.evaluate", ask).await?;
        Ok(answer["result"]["value"].take())
    }

    async fn ask(&self, to: Option<&str>, method: &str, params: Value) -> Result<Value, Any> {
        let session = to.map(Into::into);
        let answer = self.cdp.call_raw(session.as_ref(), method, &params).await?;
        Ok(answer.decode()?)
    }
}

impl Drop for Chrome {
    fn drop(&mut self) {
        let _ = self.process.start_kill();
        let _ = std::fs::remove_dir_all(&self.profile);
    }
}
