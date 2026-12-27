//! Exercise the embedded skill through the packaged CLI, with no desktop,
//! daemon, inherited credentials, or access to the user's skill directories.
use std::fs;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const CLI: &str = env!("CARGO_BIN_EXE_budeul-browser");
const VERSION: &str = env!("CARGO_PKG_VERSION");
const PREVIOUS: &[u8] = include_bytes!("../compat/skill-v0.1.txt");
const V020: &[u8] = include_bytes!("../compat/skill-v0.2.0.txt");
const SKILL: &[u8] = include_bytes!("../../../skills/budeul-browser/SKILL.md");
const GUIDE: &str = include_str!("../../../skills/budeul-browser/guide.md");
const CODEX: &str = ".agents/skills/budeul-browser/SKILL.md";
const CLAUDE: &str = ".claude/skills/budeul-browser/SKILL.md";

struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        let id = nb_api::new_call_id("skill").expect("test id");
        let path = std::env::temp_dir()
            .canonicalize()
            .expect("absolute temporary directory")
            .join(format!("{id} 테스트"));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .expect("fresh home");
        Self(path)
    }

    fn command(&self) -> Command {
        let mut cli = Command::new(CLI);
        cli.env_clear()
            .env("HOME", &self.0)
            .current_dir(&self.0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cli
    }

    fn check(&self, args: &[&str], code: i32, expected: &[(&str, &str, bool)]) {
        let output = self
            .command()
            .args(["--json", "skill"])
            .args(args)
            .output()
            .expect("CLI");
        let rows = report(&output, code);
        assert_eq!(rows.len(), expected.len(), "{args:?}: {rows:?}");
        for &(target, status, changed) in expected {
            let path = self.0.join(match target {
                "codex" => CODEX,
                "claude" => CLAUDE,
                _ => unreachable!(),
            });
            let row = json!({"target":target, "path":path, "status":status, "changed":changed});
            assert!(
                rows.contains(&row),
                "{args:?}: expected {row}, got {rows:?}"
            );
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn report(output: &Output, code: i32) -> Vec<Value> {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    let mut result: Value = serde_json::from_slice(&output.stdout).expect("JSON skill report");
    assert_eq!(result["version"], VERSION);
    let Value::Array(rows) = result["targets"].take() else {
        panic!("expected target array: {output:?}")
    };
    rows
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().expect("parent")).expect("create fixture directory");
    fs::write(path, bytes).expect("write fixture");
}

#[test]
fn guide_and_missing_status_work_offline_without_creating_any_files() {
    let home = Home::new();
    let output = home
        .command()
        .env(
            "BUDEUL_BROWSER_TOKEN_FILE",
            home.0.join("nonexistent-token"),
        )
        .arg("skill")
        .output()
        .expect("skill guide");
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).expect("UTF-8 guide");
    assert!(text.contains(VERSION));
    assert!(text.contains(GUIDE.trim()));
    let missing = [("codex", "missing", false), ("claude", "missing", false)];
    home.check(&["status"], 1, &missing);
    assert_eq!(fs::read_dir(&home.0).expect("home").count(), 0);
    home.check(&["uninstall"], 0, &missing);
    assert_eq!(fs::read_dir(&home.0).expect("home").count(), 0);
}

#[test]
fn install_and_uninstall_are_selective_and_repeatable() {
    let home = Home::new();
    let codex = home.0.join(CODEX);
    let claude = home.0.join(CLAUDE);
    home.check(
        &["install", "--target", "codex"],
        0,
        &[("codex", "installed", true)],
    );
    assert!(!home.0.join(".claude").exists());
    assert_eq!(fs::read(&codex).expect("Codex skill"), SKILL);
    let first = fs::metadata(&codex).expect("installed file");
    home.check(
        &["status"],
        1,
        &[("codex", "installed", false), ("claude", "missing", false)],
    );
    home.check(
        &["install"],
        0,
        &[("codex", "installed", false), ("claude", "installed", true)],
    );
    assert_eq!(fs::read(&claude).expect("Claude skill"), SKILL);
    let unchanged = [
        ("codex", "installed", false),
        ("claude", "installed", false),
    ];
    home.check(&["status"], 0, &unchanged);
    home.check(&["install", "--target", "all"], 0, &unchanged);
    let after = fs::metadata(&codex).expect("untouched file");
    assert_eq!(after.ino(), first.ino());
    assert_eq!(after.modified().unwrap(), first.modified().unwrap());

    let notes = claude.with_file_name("notes.md");
    write(&notes, b"my notes");
    home.check(
        &["uninstall", "--target", "claude"],
        0,
        &[("claude", "missing", true)],
    );
    home.check(
        &["status", "--target", "codex"],
        0,
        &[("codex", "installed", false)],
    );
    assert!(!claude.exists());
    home.check(
        &["uninstall"],
        0,
        &[("codex", "missing", true), ("claude", "missing", false)],
    );
    assert!(!codex.exists());
    assert_eq!(fs::read(&notes).unwrap(), b"my notes");
}

#[test]
fn only_unchanged_previous_launchers_are_updated() {
    let home = Home::new();
    let codex = home.0.join(CODEX);
    let claude = home.0.join(CLAUDE);
    write(&codex, PREVIOUS);
    write(&claude, PREVIOUS);
    let old = [("codex", "outdated", false), ("claude", "outdated", false)];
    home.check(&["status"], 1, &old);
    assert_eq!(fs::read(&codex).unwrap(), PREVIOUS);
    let rows = concurrent(&home, &["install"; 4]);
    assert_eq!(rows.iter().filter(|r| r["changed"] == true).count(), 2);
    for path in [&codex, &claude] {
        assert_eq!(fs::read(path).unwrap(), SKILL);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }
    write(&codex, PREVIOUS);
    home.check(
        &["uninstall", "--target", "codex"],
        0,
        &[("codex", "missing", true)],
    );
    assert!(!codex.exists());
    assert_eq!(fs::read(claude).unwrap(), SKILL);
}

#[test]
fn both_released_skill_versions_upgrade_together_without_overwriting_an_edit() {
    let home = Home::new();
    let codex = home.0.join(CODEX);
    let claude = home.0.join(CLAUDE);
    write(&codex, PREVIOUS);
    let mut custom = V020.to_vec();
    custom[0] = b'!';
    write(&claude, &custom);
    home.check(
        &["install"],
        1,
        &[("codex", "outdated", false), ("claude", "conflict", false)],
    );
    assert_eq!(fs::read(&codex).unwrap(), PREVIOUS);
    assert_eq!(fs::read(&claude).unwrap(), custom);
    write(&claude, V020);
    home.check(
        &["status"],
        1,
        &[("codex", "outdated", false), ("claude", "outdated", false)],
    );
    home.check(
        &["install"],
        0,
        &[("codex", "installed", true), ("claude", "installed", true)],
    );
    for path in [&codex, &claude] {
        assert_eq!(fs::read(path).unwrap(), SKILL);
    }
    home.check(
        &["install"],
        0,
        &[
            ("codex", "installed", false),
            ("claude", "installed", false),
        ],
    );
}

#[test]
fn an_edited_or_linked_legacy_file_stops_both_upgrades() {
    let home = Home::new();
    let codex = home.0.join(CODEX);
    let claude = home.0.join(CLAUDE);
    write(&codex, PREVIOUS);
    let mut edited = PREVIOUS.to_vec();
    edited[0] = b'!';
    write(&claude, &edited);
    let blocked = [("codex", "outdated", false), ("claude", "conflict", false)];
    for command in ["install", "uninstall"] {
        home.check(&[command], 1, &blocked);
        assert_eq!(fs::read(&codex).unwrap(), PREVIOUS);
        assert_eq!(fs::read(&claude).unwrap(), edited);
    }
    write(&claude, PREVIOUS);
    fs::hard_link(&claude, home.0.join("other-file")).unwrap();
    home.check(&["install"], 1, &blocked);
    assert_eq!(fs::read(&codex).unwrap(), PREVIOUS);
    assert_eq!(fs::metadata(&claude).unwrap().nlink(), 2);
}

#[test]
fn a_conflict_on_the_second_target_prevents_writes_to_either_target() {
    let home = Home::new();
    let user = home.0.join(CLAUDE);
    // A local edit can leave the file exactly as long as the bundled entry.
    let mut personal = SKILL.to_vec();
    personal[0] = b'!';
    write(&user, &personal);
    let conflict = ("claude", "conflict", false);
    for op in ["status", "install", "uninstall"] {
        home.check(&[op], 1, &[("codex", "missing", false), conflict]);
        assert!(!home.0.join(".agents").exists());
    }
    home.check(
        &["install", "--target", "codex"],
        0,
        &[("codex", "installed", true)],
    );
    home.check(
        &["uninstall", "--target", "all"],
        1,
        &[("codex", "installed", false), conflict],
    );
    assert_eq!(fs::read(home.0.join(CODEX)).unwrap(), SKILL);
    assert_eq!(fs::read(user).unwrap(), personal);
}

#[test]
fn read_only_second_destination_cannot_cause_a_partial_install_or_removal() {
    let home = Home::new();
    let parent = home.0.join(".claude/skills");
    fs::create_dir_all(&parent).unwrap();
    let conflict = ("claude", "conflict", false);
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o500)).unwrap();
    home.check(&["install"], 1, &[("codex", "missing", false), conflict]);
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!home.0.join(".agents").exists());
    assert!(!home.0.join(CLAUDE).exists());

    home.check(
        &["install"],
        0,
        &[("codex", "installed", true), ("claude", "installed", true)],
    );
    let dir = parent.join("budeul-browser");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
    home.check(
        &["uninstall"],
        1,
        &[("codex", "installed", false), conflict],
    );
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    for path in [CODEX, CLAUDE] {
        assert_eq!(fs::read(home.0.join(path)).unwrap(), SKILL);
    }
}

#[test]
fn a_hard_link_and_a_file_in_place_of_a_directory_are_preserved() {
    let home = Home::new();
    let codex = home.0.join(CODEX);
    let original = codex.with_file_name("original.md");
    write(&original, SKILL);
    fs::hard_link(&original, &codex).unwrap();
    let blocker = home.0.join(".claude/skills");
    write(&blocker, b"preserve");
    let conflicts = [("codex", "conflict", false), ("claude", "conflict", false)];
    for op in ["status", "install", "uninstall"] {
        home.check(&[op], 1, &conflicts);
        assert_eq!(fs::metadata(&codex).unwrap().nlink(), 2);
        assert_eq!(fs::read(&original).unwrap(), SKILL);
        assert_eq!(fs::read(&blocker).unwrap(), b"preserve");
    }
}

#[test]
fn a_fifo_is_a_conflict_without_waiting_for_a_writer() {
    let home = Home::new();
    let pipe = home.0.join(CODEX);
    fs::create_dir_all(pipe.parent().unwrap()).unwrap();
    nix::unistd::mkfifo(&pipe, nix::sys::stat::Mode::S_IRUSR).unwrap();
    let mut child = home
        .command()
        .args(["--json", "skill", "install", "--target", "codex"])
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("skill install blocked on a FIFO");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let rows = report(&child.wait_with_output().unwrap(), 1);
    assert_eq!(
        rows,
        [json!({"target":"codex","path":pipe,"status":"conflict","changed":false})]
    );
    assert!(fs::symlink_metadata(pipe).unwrap().file_type().is_fifo());
}

#[test]
fn a_link_at_any_level_is_a_conflict_even_when_it_points_to_an_exact_copy() {
    for component in [
        ".claude",
        ".claude/skills",
        ".claude/skills/budeul-browser",
        CLAUDE,
    ] {
        let home = Home::new();
        let link = home.0.join(component);
        let destination = home.0.join("elsewhere");
        let mut victim = destination.clone();
        for part in Path::new(CLAUDE).strip_prefix(component).unwrap() {
            victim.push(part);
        }
        write(&victim, SKILL);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(&destination, &link).unwrap();
        for op in ["status", "install", "uninstall"] {
            home.check(
                &[op, "--target", "claude"],
                1,
                &[("claude", "conflict", false)],
            );
            assert_eq!(fs::read_link(&link).unwrap(), destination);
            assert_eq!(fs::read(&victim).unwrap(), SKILL);
        }
        fs::remove_file(&victim).unwrap();
        home.check(
            &["install", "--target", "claude"],
            1,
            &[("claude", "conflict", false)],
        );
        assert!(!victim.exists());
        assert_eq!(fs::read_link(link).unwrap(), destination);
    }
}

fn concurrent(home: &Home, actions: &[&str]) -> Vec<Value> {
    let children: Vec<_> = actions
        .iter()
        .map(|&op| {
            home.command()
                .args(["--json", "skill", op])
                .spawn()
                .expect("start CLI")
        })
        .collect();
    let replies: Vec<_> = children
        .into_iter()
        .map(|child| child.wait_with_output().expect("collect CLI"))
        .collect();
    replies
        .iter()
        .flat_map(|output| report(output, 0))
        .collect()
}

#[test]
fn opposing_commands_leave_both_targets_installed_or_both_missing() {
    for _ in 0..4 {
        let home = Home::new();
        let rows = concurrent(&home, &["install", "uninstall"]);
        assert_eq!(
            home.0.join(CODEX).try_exists().unwrap(),
            home.0.join(CLAUDE).try_exists().unwrap(),
            "split installation: {rows:?}"
        );
    }
}

#[test]
fn concurrent_cli_calls_change_each_target_only_once() {
    let home = Home::new();
    for (op, status) in [("install", "installed"), ("uninstall", "missing")] {
        let rows = concurrent(&home, &[op; 6]);
        for target in ["codex", "claude"] {
            let selected: Vec<_> = rows.iter().filter(|r| r["target"] == target).collect();
            assert_eq!(selected.len(), 6);
            assert!(selected.iter().all(|r| r["status"] == status));
            assert_eq!(selected.iter().filter(|r| r["changed"] == true).count(), 1);
        }
        for path in [home.0.join(CODEX), home.0.join(CLAUDE)] {
            if op == "install" {
                assert_eq!(fs::read(path).unwrap(), SKILL);
            } else {
                assert!(!path.exists());
            }
        }
    }
}
