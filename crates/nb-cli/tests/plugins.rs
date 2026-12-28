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
fn directory_and_git_require_the_canonical_manifest() {
    let home = Home::new();
    let url = format!("file://{}", home.0.display());
    let file = home.0.join("plugin.json");
    let rules = include_bytes!("../../../qa/site-plugins/data/places.json");
    fs::write(&file, rules).unwrap();
    // Neither a stale companion nor a newer one may override plugin.json.
    for name in ["plugin.v2.json", "plugin.v3.json"] {
        fs::write(home.0.join(name), rules).unwrap();
    }
    home.git(&["add", "plugin.json", "plugin.v2.json", "plugin.v3.json"]);
    home.git(&["commit", "-qm", "manifest"]);
    let checked = home.json(&["check", "plugin.json"]);
    assert_eq!(home.json(&["check", "."]), checked);
    let installed = home.json(&["install", &url]);
    assert_eq!(installed["plugins"][0]["sha256"], checked["sha256"]);

    fs::remove_file(&file).unwrap();
    home.git(&["commit", "-qam", "missing manifest"]);
    home.cli(&["check", "."], false);
    home.cli(&["update", "sample-places"], false);
    symlink("plugin.v2.json", &file).unwrap();
    home.git(&["add", "plugin.json"]);
    home.git(&["commit", "-qm", "link"]);
    home.cli(&["check", "."], false);
    home.cli(&["update", "sample-places"], false);
    assert_eq!(
        home.json(&["describe", "sample-places"])["plugins"][0]["sha256"],
        checked["sha256"]
    );
}

#[test]
fn an_existing_local_install_can_switch_to_the_same_package_directory() {
    let home = Home::new();
    let old = home.0.join("plugin.v2.json");
    fs::write(
        &old,
        include_bytes!("../../../qa/site-plugins/data/places.json"),
    )
    .unwrap();
    home.json(&["install", "./plugin.v2.json"]);
    fs::rename(&old, home.0.join("plugin.json")).unwrap();
    let info = home.json(&["install", "."]);
    assert!(
        info["plugins"][0]["source"]["file"]
            .as_str()
            .unwrap()
            .ends_with("/plugin.json")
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

#[test]
fn upgrading_one_manifest_reviews_new_permissions_and_retains_local_rollback() {
    let home = Home::new();
    let url = format!("file://{}", home.0.display());
    let mut rules: Value =
        serde_json::from_slice(include_bytes!("../../../qa/site-plugins/data/places.json"))
            .unwrap();
    rules["version"] = json!("1.1.1");
    rules["engine_api"] = json!(2);
    rules["visit"] =
        serde_json::from_slice(include_bytes!("../../../qa/site-plugins/data/visit.json")).unwrap();
    fs::write(home.0.join("plugin.json"), rules.to_string()).unwrap();
    home.git(&["add", "plugin.json"]);
    home.git(&["commit", "-qm", "base"]);
    home.json(&["install", &url]);
    let old = home.json(&["check", "plugin.json"]);
    rules["version"] = json!("1.2.0");
    rules["engine_api"] = json!(3);
    rules["search"]["scroll_limit"] = json!(1);
    rules["visit"]["order_menu"] =
        serde_json::from_slice(include_bytes!("../../../qa/site-plugins/data/order.json")).unwrap();
    let file = home.0.join("plugin.json");
    fs::write(&file, rules.to_string()).unwrap();
    home.git(&["add", "plugin.json"]);
    home.git(&["commit", "-qm", "provider"]);
    let checked = home.json(&["check", "."]);
    assert_eq!(checked["engine_api"], 3);
    assert_eq!(home.json(&["check", "plugin.json"]), checked);
    let denied = home.cli(&["update", "sample-places"], false);
    let review = String::from_utf8_lossy(&denied.stderr);
    assert!(review.contains("https://menu.example") && review.contains("scroll_limit"));
    let new = home.json(&[
        "update",
        "sample-places",
        "--approve-scope",
        checked["sha256"].as_str().unwrap(),
    ]);
    assert_eq!(new["plugins"][0]["version"], "1.2.0");
    // Returning to an earlier visit rule set can require a separate review.
    let reverted = home.json(&[
        "rollback",
        "sample-places",
        "--approve-scope",
        old["sha256"].as_str().unwrap(),
    ]);
    assert_eq!(reverted["plugins"][0]["version"], "1.1.1");
    fs::write(&file, "{}").unwrap();
    home.git(&["commit", "-qam", "invalid manifest"]);
    home.cli(&["check", "."], false);
    home.cli(&["update", "sample-places"], false);
}
