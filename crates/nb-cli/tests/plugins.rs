//! The public CLI is the only installer in this test. Use a real, disposable
//! Git remote so a ref update cannot accidentally read an uncommitted file.
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, symlink},
    path::PathBuf,
    process::{Command, Output, Stdio},
};

const CLI: &str = env!("CARGO_BIN_EXE_budeul-browser");

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Home {
    fn new() -> Self {
        let root = std::env::temp_dir()
            .canonicalize()
            .expect("temp")
            .join(nb_api::new_call_id("plugin-qa").expect("id").as_str());
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .expect("fresh home");
        let home = Self(root);
        home.git(&["init", "-q", "--initial-branch=main"]);
        home
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(&self.0)
            .env_clear()
            .env("HOME", &self.0)
            .env("PATH", std::env::var_os("PATH").expect("PATH"))
            .env("BUDEUL_BROWSER_DESKTOP_HOME", self.0.join("owner"))
            .env("BUDEUL_BROWSER_DATA_DIR", self.0.join("data"))
            .stdin(Stdio::null());
        command
    }

    fn git(&self, args: &[&str]) -> String {
        let result = self
            .command("git")
            .args([
                "-c",
                "user.name=Plugin QA",
                "-c",
                "user.email=qa@example.test",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args)
            .output()
            .expect("git");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout)
            .expect("UTF-8")
            .trim()
            .to_owned()
    }

    fn cli(&self, args: &[&str], ok: bool) -> Output {
        let result = self
            .command(CLI)
            .args(["--json", "plugin"])
            .args(args)
            .output()
            .expect("plugin");
        assert_eq!(
            result.status.success(),
            ok,
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_slice(&self.cli(args, true).stdout).expect("CLI JSON")
    }

    fn publish(&self, version: &str, name: &str, expanded: bool) -> String {
        let mut origins = vec!["https://company.example"];
        if expanded {
            origins.push("https://other.example");
        }
        let manifest = json!({
            "id":"team-portal","version":version,"engine_api":1,
            "permissions":{"origins":origins,"actions":["read","navigate"],"session":"authenticated"},
            "tools":[{"name":"summary","description":name,
                "inputSchema":{"type":"object","properties":{}},
                "steps":[{"do":"goto","url":"https://company.example/portal"},
                         {"do":"extract","role":"region","name":"Team","fields":{"name":"Manager"}}]}]
        });
        fs::write(self.0.join("plugin.json"), manifest.to_string()).expect("manifest");
        self.git(&["add", "plugin.json"]);
        self.git(&["commit", "-qm", version]);
        self.git(&["rev-parse", "HEAD"])
    }
}

#[test]
fn newer_place_variants_are_pinned_reviewed_and_never_silently_downgraded() {
    let home = Home::new();
    let url = format!("file://{}", home.0.display());
    let old = include_bytes!("../../../qa/site-plugins/data/places.json");
    let mut next: Value = serde_json::from_slice(old).unwrap();
    next["version"] = json!("1.1.0");
    next["engine_api"] = json!(2);
    next["visit"] =
        serde_json::from_slice(include_bytes!("../../../qa/site-plugins/data/visit.json")).unwrap();
    fs::write(home.0.join("plugin.json"), old).unwrap();
    home.git(&["add", "plugin.json"]);
    home.git(&["commit", "-qm", "v1"]);
    let legacy = home.json(&["install", &url]);
    assert_eq!(legacy["plugins"][0]["version"], "1.0.4");
    let variant = home.0.join("plugin.v2.json");
    fs::write(&variant, next.to_string()).unwrap();
    let checked = home.json(&["check", "."]);
    assert_eq!(checked["engine_api"], 2);
    assert_eq!(home.json(&["check", "plugin.json"])["engine_api"], 1);
    assert_eq!(
        home.json(&["update", "sample-places"])["plugins"][0]["version"],
        "1.0.4"
    );
    home.git(&["add", "plugin.v2.json"]);
    home.git(&["commit", "-qm", "v2"]);
    let error = home.cli(&["update", "sample-places"], false);
    assert!(String::from_utf8_lossy(&error.stderr).contains("directions_path"));
    let latest = home.json(&[
        "update",
        "sample-places",
        "--approve-scope",
        checked["sha256"].as_str().unwrap(),
    ]);
    assert_eq!(latest["plugins"][0]["version"], "1.1.0");
    let restored = home.json(&["rollback", "sample-places"]);
    assert_eq!(restored["plugins"][0]["version"], "1.0.4");
    for bad in [
        json!({}),
        json!({"engine_api":2,"version":"1.1.0","id":"other"}),
    ] {
        fs::write(&variant, bad.to_string()).unwrap();
        home.git(&["commit", "-qam", "broken companion"]);
        home.cli(&["check", "."], false);
        home.cli(&["update", "sample-places"], false);
    }
    fs::remove_file(&variant).unwrap();
    symlink("plugin.json", &variant).unwrap();
    home.git(&["commit", "-qam", "link"]);
    home.cli(&["check", "."], false);
    home.cli(&["update", "sample-places"], false);
    assert_eq!(
        home.json(&["describe", "sample-places"])["plugins"][0]["version"],
        "1.0.4"
    );
}

#[test]
fn root_install_update_rollback_and_uninstall_follow_the_selected_git_ref() {
    let home = Home::new();
    let url = format!("file://{}", home.0.display());
    let first = home.publish("1.0.0", "Summary", false);
    home.git(&["tag", "v1"]);
    let info = &home.json(&["install", &url, "--ref", "main"])["plugins"][0];
    assert_eq!(info["commit"], first);
    assert_eq!(info["official"], false);
    assert_eq!(info["tools"], json!(["team_portal_summary"]));
    let second = home.publish("1.0.1", "New summary", false);
    fs::write(home.0.join("plugin.json"), "invalid working copy").expect("uncommitted edit");
    assert_eq!(
        home.json(&["update", "team-portal"])["plugins"][0]["commit"],
        second
    );
    home.publish("1.0.1", "Different bytes", false);
    let same_version = home.json(&["check", "./plugin.json"]);
    home.cli(
        &[
            "update",
            "team-portal",
            "--approve-scope",
            same_version["sha256"].as_str().expect("digest"),
        ],
        false,
    );
    let reviewed = home.publish("1.1.0", "More origins", true);
    let candidate = home.json(&["check", "./plugin.json"]);
    let hash = candidate["sha256"].as_str().expect("digest");
    let refusal = home.cli(&["update", "team-portal"], false);
    let message = String::from_utf8(refusal.stderr).expect("review");
    for text in [
        reviewed.as_str(),
        hash,
        "https://other.example",
        "current",
        "proposed",
    ] {
        assert!(message.contains(text), "{message}");
    }
    // The branch moved between review and approval. Even if this candidate
    // needs no expansion, the old approval cannot authorize different bytes.
    home.publish("1.2.0", "Changed after review", false);
    home.cli(&["update", "team-portal", "--approve-scope", hash], false);
    let latest = home.publish("1.3.0", "New scope", true);
    home.cli(&["update", "team-portal", "--approve-scope", hash], false);
    let current = home.json(&["check", "./plugin.json"]);
    let approved = current["sha256"].as_str().expect("digest");
    assert_eq!(
        home.json(&["inspect", "team-portal"])["plugins"][0]["commit"],
        second
    );
    assert_eq!(
        home.json(&["update", "team-portal", "--approve-scope", approved])["plugins"][0]["commit"],
        latest
    );
    assert_eq!(
        home.json(&["rollback", "team-portal"])["plugins"][0]["commit"],
        second
    );
    home.cli(&["install", &url, "--ref", "v1"], false);
    home.json(&["uninstall", "team-portal"]);
    assert_eq!(home.json(&["list"])["plugins"], json!([]));
    assert_eq!(
        home.json(&["install", &url, "--ref", "v1"])["plugins"][0]["commit"],
        first
    );
}

#[test]
fn unsafe_sources_and_mixed_owner_agent_flags_fail_closed() {
    let home = Home::new();
    home.publish("1.0.0", "Summary", false);
    symlink("plugin.json", home.0.join("link.json")).expect("fixture");
    home.cli(&["install", "./link.json"], false);
    let output = home.cli(
        &[
            "install",
            "https://user:never-print-this@company.example/private",
        ],
        false,
    );
    for bytes in [&output.stderr, &output.stdout] {
        assert!(!String::from_utf8_lossy(bytes).contains("never-print-this"));
    }
    for args in [
        &[
            "--workspace",
            "default",
            "plugin",
            "install",
            "./plugin.json",
        ][..],
        &["--profile", "company", "plugin", "disable", "team-portal"],
        &[
            "workspace",
            "open",
            "w",
            "--plugins",
            "team-portal",
            "--tools",
            "team_portal_summary",
        ],
        &["plugin", "run", "request_help"],
    ] {
        let result = home.command(CLI).args(args).output().expect("CLI");
        assert_eq!(result.status.code(), Some(2), "{args:?}");
    }
    assert_eq!(home.json(&["list"])["plugins"], json!([]));
}
