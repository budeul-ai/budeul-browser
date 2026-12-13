//! Exercise the CLI with isolated desktop profiles and a mock control socket.
use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use nb_api::workspace::{Catalog, WorkspaceSpec};
use nb_cli::profiles::Profile;
use serde_json::{Value, json};
use tokio::net::UnixListener;
use tokio::process::Command;

enum Seen {
    Native,
    Release(HeaderMap, Bytes),
}

struct Desktop {
    home: PathBuf,
    root: PathBuf,
    seen: Receiver<Seen>,
}

fn mkdir(path: &Path) {
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path)
        .expect("private directory");
}

impl Desktop {
    fn new(profile: &str, workspace: &str, native: Value, release: (StatusCode, Value)) -> Self {
        let home =
            std::env::temp_dir().join(nb_api::new_call_id("reclaim").expect("test id").as_str());
        let profile = Profile {
            data: home.join("profiles").join(profile),
        };
        mkdir(&profile.data);
        let mut catalog = Catalog::default();
        catalog.workspaces.push(WorkspaceSpec {
            id: "shopping".parse().expect("test workspace"),
            name: "Shopping".to_owned(),
            thread_id: None,
        });
        catalog.write(&profile.data).expect("test catalog");
        let root = profile.run_dir().expect("private run path");
        mkdir(root.parent().expect("socket parent"));
        // Only clean up an exclusively created test directory.
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .expect("exclusive run directory");
        let (tx, seen) = channel();
        let desktop = Self { home, root, seen };
        let path = profile
            .workspace(&workspace.parse().expect("workspace id"))
            .expect("registered workspace");
        mkdir(&path.run);
        let socket = path.run.join("control.sock");
        let listener = UnixListener::bind(&socket).expect("private socket");
        fs::set_permissions(socket, fs::Permissions::from_mode(0o600)).expect("socket permissions");
        let reads = tx.clone();
        let router = Router::new()
            .route(
                "/v1/desktop/native",
                get(move || async move {
                    reads.send(Seen::Native).expect("record read");
                    Json(native)
                }),
            )
            .route(
                "/v1/control/release",
                post(move |headers: HeaderMap, body: Bytes| async move {
                    tx.send(Seen::Release(headers, body))
                        .expect("record release");
                    (release.0, Json(release.1))
                }),
            );
        tokio::spawn(async move { axum::serve(listener, router).await });
        desktop
    }

    async fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_budeul-browser"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("BUDEUL_BROWSER_") {
                command.env_remove(key);
            }
        }
        command
            .env("BUDEUL_BROWSER_DESKTOP_HOME", &self.home)
            .envs(env.iter().copied())
            .args(args)
            .kill_on_drop(true);
        tokio::time::timeout(Duration::from_secs(6), command.output())
            .await
            .expect("CLI timeout")
            .expect("start CLI")
    }

    fn read_only(&self) {
        assert!(matches!(self.seen.try_recv(), Ok(Seen::Native)));
        assert!(
            self.seen.try_recv().is_err(),
            "unexpected mutation or retry"
        );
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
        let _ = fs::remove_dir_all(&self.home);
    }
}

fn human() -> Value {
    json!({"control":"human", "generation":"workspace-123", "turn":7, "tabs":[{"title":"private"}]})
}

fn released() -> (StatusCode, Value) {
    (
        StatusCode::OK,
        json!({"control":"agent", "last_human":"private"}),
    )
}

fn success(output: &Output, reclaimed: bool) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).expect("JSON result"),
        json!({"control":"agent", "reclaimed":reclaimed})
    );
}

fn rejected(output: &Output, code: i32) {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    assert_eq!(output.stdout, [] as [u8; 0]);
    assert_ne!(output.stderr, [] as [u8; 0]);
}

#[tokio::test]
async fn named_desktop_releases_only_the_observed_generation_and_turn() {
    let desktop = Desktop::new("work", "shopping", human(), released());
    let output = desktop
        .run(
            &[
                "--json",
                "--profile",
                "work",
                "--workspace",
                "shopping",
                "control",
                "reclaim",
                "--note",
                "Done",
            ],
            &[],
        )
        .await;
    success(&output, true);
    assert!(matches!(desktop.seen.try_recv(), Ok(Seen::Native)));
    let Seen::Release(headers, bytes) = desktop.seen.try_recv().unwrap() else {
        panic!("expected guarded release");
    };
    assert_eq!(headers["x-budeul-generation"], "workspace-123");
    assert_eq!(headers["x-budeul-turn"], "7");
    assert_eq!(headers["content-type"], "application/json");
    assert!(!headers.contains_key("authorization"));
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        json!({"by":"agent", "note":"Done"})
    );
    assert!(desktop.seen.try_recv().is_err());
}

#[tokio::test]
async fn already_agent_is_a_read_only_success_for_default_or_environment_selection() {
    let state = json!({"control":"agent","generation":"workspace-1","turn":0,"dialog":"private"});
    for (profile, id, env) in [
        ("default", "default", vec![]),
        (
            "work",
            "shopping",
            vec![
                ("BUDEUL_BROWSER_PROFILE", "work"),
                ("BUDEUL_BROWSER_WORKSPACE", "shopping"),
            ],
        ),
    ] {
        let desktop = Desktop::new(profile, id, state.clone(), released());
        success(
            &desktop.run(&["control", "reclaim", "--json"], &env).await,
            false,
        );
        desktop.read_only();
    }
}

#[tokio::test]
async fn pending_help_pause_and_incomplete_or_invalid_metadata_cannot_release() {
    for (native, code) in [
        (json!({"control":"paused","generation":"ws","turn":1}), 1),
        (
            json!({"control":"help_requested","generation":"ws","turn":1}),
            1,
        ),
        (json!({"control":"human","turn":7}), 3),
        (json!({"control":"human","generation":"ws"}), 3),
        (json!({"control":"human","generation":"ws","turn":0}), 3),
        (
            json!({"control":"human","generation":"bad\r\nheader","turn":7}),
            3,
        ),
    ] {
        let desktop = Desktop::new("default", "default", native, released());
        rejected(&desktop.run(&["control", "reclaim"], &[]).await, code);
        desktop.read_only();
    }
}

#[tokio::test]
async fn never_retries_or_claims_success_on_a_changed_session_or_owner() {
    for (status, body, code) in [
        (
            StatusCode::CONFLICT,
            json!({"error":{"code":"wrong_state","message":"control changed"}}),
            1,
        ),
        (StatusCode::OK, json!({"control":"human"}), 1),
        (StatusCode::OK, json!({"tabs":["private"]}), 3),
        (StatusCode::ACCEPTED, json!({"control":"agent"}), 3),
    ] {
        let desktop = Desktop::new("default", "default", human(), (status, body));
        rejected(
            &desktop.run(&["control", "reclaim", "--json"], &[]).await,
            code,
        );
        assert!(matches!(desktop.seen.try_recv(), Ok(Seen::Native)));
        let Seen::Release(_, bytes) = desktop.seen.try_recv().unwrap() else {
            panic!("expected one release");
        };
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap(),
            json!({"by":"agent"})
        );
        assert!(desktop.seen.try_recv().is_err());
    }
}

#[tokio::test]
async fn text_output_calls_for_a_fresh_snapshot_and_excludes_private_metadata() {
    let desktop = Desktop::new("default", "shopping", human(), released());
    let output = desktop
        .run(
            &[
                "--workspace",
                "shopping",
                "control",
                "reclaim",
                "--by",
                "agent",
            ],
            &[],
        )
        .await;
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("snapshot"));
    assert!(!text.contains("private"));
}

#[tokio::test]
async fn rejects_transport_overrides_live_tokens_and_other_identities_before_reading() {
    let desktop = Desktop::new("default", "default", human(), released());
    for (flag, value) in [
        ("--socket", "agent.sock"),
        ("--run-dir", "/unused"),
        ("--tcp", "127.0.0.1:0"),
        ("--live-token", "1"),
        ("--by", "desktop"),
        ("--note", "가".repeat(501).as_str()),
        ("--workspace", "unregistered"),
    ] {
        rejected(
            &desktop.run(&["control", "reclaim", flag, value], &[]).await,
            2,
        );
    }
    for key in [
        "BUDEUL_BROWSER_SOCKET",
        "BUDEUL_BROWSER_RUN_DIR",
        "BUDEUL_BROWSER_TCP",
    ] {
        rejected(
            &desktop
                .run(&["control", "reclaim"], &[(key, "unused")])
                .await,
            2,
        );
    }
    assert!(desktop.seen.try_recv().is_err());
}
