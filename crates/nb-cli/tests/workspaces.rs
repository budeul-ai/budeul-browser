//! Installed CLI and helper on a private, disposable desktop home. No user
//! profiles or live browser are needed to exercise discovery and routing.
use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};

#[path = "workspaces/deletion.rs"]
mod deletion;

const CLI: &str = env!("CARGO_BIN_EXE_budeul-browser");
const HELPER: &str = env!("CARGO_BIN_EXE_budeul-browser-desktop");

struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        let path = std::env::temp_dir().join(nb_api::new_call_id("ws").expect("test id").as_str());
        mkdir(&path);
        Self(path)
    }

    fn command(&self, exe: &str, args: &[&str]) -> Command {
        let mut command = Command::new(exe);
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("BUDEUL_BROWSER_") {
                command.env_remove(key);
            }
        }
        command
            .env("BUDEUL_BROWSER_DESKTOP_HOME", self.0.join("data"))
            .args(args);
        command
    }

    fn helper(&self, args: &[&str]) -> Value {
        succeeded(&self.command(HELPER, args).output().expect("desktop helper"))
    }

    fn cli(&self, args: &[&str]) -> Value {
        let mut command = self.command(CLI, &["--json"]);
        succeeded(&command.args(args).output().expect("workspace CLI"))
    }

    fn profile(&self, name: &str) -> PathBuf {
        self.0.join("data/profiles").join(name)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn mkdir(dir: &Path) {
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(dir)
        .expect("private test directory");
}

fn succeeded(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("JSON command response")
}

fn rejected(output: &Output) {
    assert!(!output.status.success());
    assert_ne!(output.stderr, [] as [u8; 0]);
    assert_eq!(output.stdout, [] as [u8; 0]);
}

#[test]
fn linked_cli_finds_the_helper_in_the_app_bundle() {
    let home = Home::new();
    home.helper(&["create", "work"]);
    let link = home.0.join("budeul-browser");
    symlink(CLI, &link).expect("link to bundled CLI");
    let args = ["--json", "--profile", "work", "workspace", "list"];
    let output = home
        .command(link.to_str().expect("CLI path"), &args)
        .output()
        .expect("linked CLI");
    let list = succeeded(&output);
    assert_eq!(list[0]["profile"], "work");
    assert_eq!(list[0]["workspace"], "default");
}

#[test]
fn legacy_profile_keeps_default_layout_and_new_registrations_allocate_no_storage() {
    let home = Home::new();
    let data = home.profile("default");
    mkdir(&data);
    let hosts = home.helper(&["hosts"]);
    assert_eq!(hosts[0]["workspace"], "default");
    assert_eq!(hosts[0]["data"], json!(data));
    assert_eq!(hosts[0]["profile_data"], json!(data));
    let run = PathBuf::from(hosts[0]["run"].as_str().unwrap());
    assert!(!data.join("workspaces.json").exists());

    let entry = home.cli(&[
        "workspace",
        "create",
        "route",
        "--name",
        "서울 산책",
        "--thread-id",
        "room:7/thread-1",
    ]);
    assert_eq!(
        entry,
        json!({"profile":"default","workspace":"route","name":"서울 산책","thread_id":"room:7/thread-1"})
    );
    let after = home.helper(&["hosts"]);
    assert_eq!(after[0], hosts[0]);
    assert_eq!(after[1]["run"], json!(run.join("ws/route")));
    assert_eq!(after[1]["data"], json!(data.join("workspaces/route")));
    assert_eq!(after[1]["profile_data"], json!(data));
    assert!(!data.join("workspaces").exists());
    let list = home.cli(&["workspace", "list"]);
    assert_eq!(list, home.helper(&["workspaces"]));
    assert_eq!(list[0]["workspace"], "default");
    assert_eq!(list[1]["name"], "서울 산책");
    assert!(list[1].get("run").is_none());
    assert!(list[1].get("data").is_none());
    assert_eq!(list[1]["open"], false);
    assert_eq!(
        fs::metadata(data.join("workspaces.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

#[test]
fn instance_and_thread_registration_is_serialized_across_processes() {
    let home = Home::new();
    let race = |profiles: &[&str], args: &[&str]| {
        use std::process::Stdio;
        let children = profiles
            .iter()
            .map(|name| {
                home.command(HELPER, &[args[0], name])
                    .args(&args[1..])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap()
            })
            .collect::<Vec<_>>();
        children
            .into_iter()
            .filter_map(|mut child| child.wait().ok())
            .filter(std::process::ExitStatus::success)
            .count()
    };
    assert_eq!(
        race(
            &["first", "second"],
            &["create", "--agent-instance-id", "external/owner"]
        ),
        1
    );
    let winner = home.helper(&["list"]);
    let owner = winner[0].as_str().unwrap();
    home.helper(&["create", "other", "--agent-instance-id", "another"]);
    assert_eq!(
        race(
            &[owner, "other"],
            &["create-workspace", "shopping", "--thread-id", "same/thread"]
        ),
        2
    );

    let commands = (0..8)
        .map(|i| {
            home.command(
                HELPER,
                &[
                    "create-workspace",
                    owner,
                    &format!("job{i}"),
                    "--thread-id",
                    &format!("thread-{}", i % 4),
                ],
            )
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap()
        })
        .collect::<Vec<_>>();
    let succeeded = commands
        .into_iter()
        .map(|mut child| child.wait().unwrap())
        .filter(std::process::ExitStatus::success)
        .count();
    assert_eq!(succeeded, 4);
    let rows = home.cli(&["--profile", owner, "workspace", "list"]);
    assert_eq!(rows.as_array().unwrap().len(), 6);
    assert!(
        rows.as_array()
            .unwrap()
            .iter()
            .all(|row| row["agent_instance_id"] == "external/owner")
    );
}

#[test]
fn malformed_targets_and_links_never_fall_back_to_another_workspace() {
    let home = Home::new();
    home.helper(&["create", "default"]);
    home.helper(&["create-workspace", "default", "one"]);
    for args in [
        &["--workspace", "../one", "health"][..],
        &["--profile", "default", "--workspace", "missing", "mcp"],
        &["--workspace", "one", "--tcp", "127.0.0.1:1", "health"],
        &["--workspace", "one", "--socket", "/fake", "snapshot"],
        &[
            "--workspace",
            "one",
            "--run-dir",
            "/fake",
            "control",
            "take",
        ],
        &["--workspace", "one", "workspace", "close", "default"],
        &["--run-dir", "/fake", "workspace", "list"],
        &["workspace", "create", "default"],
        &["workspace", "create", "one"],
        &["workspace", "create", "three", "--name", " "],
    ] {
        rejected(&home.command(CLI, args).output().unwrap());
    }
    for args in [
        &["--workspace", "one", "health", "--socket", "/fake"][..],
        &[
            "--run-dir",
            "/fake",
            "workspace",
            "list",
            "--profile",
            "work",
        ],
        &["--profile", "work", "state", "--tcp", "127.0.0.1:1"],
    ] {
        let result = home.command(CLI, args).output().unwrap();
        assert_eq!(result.status.code(), Some(2), "{args:?}");
    }
    let data = home.profile("default");
    symlink(&home.0, data.join("workspaces")).unwrap();
    assert_eq!(home.helper(&["hosts"]).as_array().unwrap().len(), 1);
    let rows = home.helper(&["workspaces"]);
    assert_eq!(rows[0]["error"], Value::Null);
    assert!(rows[1]["error"].is_string());
    rejected(
        &home
            .command(HELPER, &["state", "default", "--workspace", "one"])
            .output()
            .unwrap(),
    );
    let catalog = data.join("workspaces.json");
    let original = home.0.join("actual");
    fs::rename(&catalog, &original).unwrap();
    symlink(&original, &catalog).unwrap();
    let before = fs::read(&original).unwrap();
    rejected(
        &home
            .command(HELPER, &["create-workspace", "default", "another"])
            .output()
            .unwrap(),
    );
    assert_eq!(before, fs::read(&original).unwrap());
    assert_eq!(home.helper(&["hosts"]), json!([]));
}

#[test]
fn concurrent_ensure_reuses_the_first_binding_and_does_not_open_it() {
    let home = Home::new();
    home.helper(&["create", "work", "--agent-instance-id", "agent-1"]);
    home.helper(&["create-workspace", "work", "thread-1"]);
    let args = [
        "--profile",
        "work",
        "workspace",
        "ensure",
        "--thread-id",
        "org/한글:123",
    ];
    let jobs = (0..8)
        .map(|i| {
            home.command(CLI, &args)
                .args(["--name", &format!("대화 {i}"), "--json"])
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect::<Vec<_>>();
    let mut results = jobs
        .into_iter()
        .map(|child| succeeded(&child.wait_with_output().unwrap()));
    let winner = results.next().unwrap();
    assert!(results.all(|row| row == winner));
    assert_eq!(winner["workspace"], "thread-2");
    assert_eq!(winner["thread_id"], "org/한글:123");
    assert_eq!(winner["agent_instance_id"], "agent-1");
    assert_eq!(home.cli(&args), winner);
    assert_eq!(
        home.command(CLI, &args).output().unwrap().stdout,
        b"thread-2\n"
    );
    let list = home.cli(&["--profile", "work", "workspace", "list"]);
    assert_eq!(list.as_array().unwrap().len(), 3);
    assert!(
        list.as_array()
            .unwrap()
            .iter()
            .all(|item| item["open"] == false)
    );
    assert!(!home.profile("work").join("workspaces").exists());
    let bad = home
        .command(CLI, &args)
        .args(["--workspace", "thread-2"])
        .output()
        .unwrap();
    rejected(&bad);
    let empty = home
        .command(HELPER, &["ensure-workspace", "work", "--thread-id", " "])
        .output()
        .unwrap();
    rejected(&empty);
}

mod routing {
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    use axum::http::StatusCode;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use tokio::net::UnixListener;
    use tokio::sync::Notify;
    use tokio::time::timeout;

    use super::*;

    struct Runtime(PathBuf);

    impl Drop for Runtime {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn setup(home: &Home) -> Runtime {
        home.helper(&["create", "work"]);
        home.helper(&["create-workspace", "work", "shopping"]);
        let hosts = home.helper(&["hosts"]);
        let root = PathBuf::from(hosts[0]["run"].as_str().expect("default run directory"));
        mkdir(root.parent().expect("private socket parent"));
        // Own only the new directory, never a preexisting session.
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .expect("exclusive run directory");
        let runtime = Runtime(root);
        mkdir(&runtime.0.join("ws/shopping"));
        runtime
    }

    fn serve(socket: &Path, router: Router) {
        let listener = UnixListener::bind(socket).expect("bind test socket");
        fs::set_permissions(socket, fs::Permissions::from_mode(0o600)).expect("private socket");
        tokio::spawn(async move { axum::serve(listener, router).await });
    }

    async fn run(command: Command) -> Output {
        timeout(
            Duration::from_secs(6),
            tokio::process::Command::from(command)
                .kill_on_drop(true)
                .output(),
        )
        .await
        .expect("workspace command timeout")
        .expect("CLI starts")
    }

    #[tokio::test]
    async fn cli_targets_and_preview_keys_do_not_depend_on_the_displayed_tab() {
        let home = Home::new();
        let runtime = setup(&home);
        let mut paths = Vec::new();
        for (dir, name) in [
            (runtime.0.clone(), "default"),
            (runtime.0.join("ws/shopping"), "shopping"),
        ] {
            serve(
                &dir.join("agent.sock"),
                Router::new().route(
                    "/v1/tools/snapshot",
                    post(move || async move {
                        Json(json!({"ok":true,"text":name,"data":null,"error":null}))
                    }),
                ),
            );
            serve(&dir.join("control.sock"),Router::new()
                .route("/v1/state",get(move || async move {Json(json!({
                    "control":"agent","since_ms":0,"browser":"running",
                    "tabs":[{"id":"t1","url":"https://example.org","title":name,"active":true}]
                }))}))
                .route("/v1/desktop/preview",get(move || async move {Json(json!({"id":"t1","jpeg":name}))})));
            paths.push(dir);
        }
        let default = run(home.command(CLI, &["--profile", "work", "snapshot"])).await;
        assert_eq!(default.stdout, b"default\n");
        let mut named = home.command(CLI, &["snapshot"]);
        named
            .env("BUDEUL_BROWSER_PROFILE", "work")
            .env("BUDEUL_BROWSER_WORKSPACE", "shopping");
        assert_eq!(run(named).await.stdout, b"shopping\n");
        let images = succeeded(&run(home.command(HELPER, &["overview"])).await);
        assert_eq!(images["work"]["jpeg"], "default");
        assert_eq!(images["work/shopping"]["jpeg"], "shopping");
        fs::remove_file(paths[1].join("agent.sock")).unwrap();
        symlink(paths[0].join("agent.sock"), paths[1].join("agent.sock")).unwrap();
        rejected(
            &run(home.command(
                CLI,
                &["--profile", "work", "--workspace", "shopping", "snapshot"],
            ))
            .await,
        );
    }

    #[tokio::test]
    async fn non_agent_workspaces_do_not_request_a_preview() {
        let home = Home::new();
        let runtime = setup(&home);
        let requests = Arc::new(AtomicUsize::new(0));
        for state in ["human", "help_requested", "paused"] {
            home.helper(&["create-workspace", "work", state]);
            let dir = runtime.0.join("ws").join(state);
            mkdir(&dir);
            let hits = requests.clone();
            serve(&dir.join("control.sock"), Router::new()
                .route("/v1/state", get(move || async move {
                    Json(json!({"control":state,"since_ms":0,"browser":"running",
                        "tabs":[{"id":"t1","url":"https://example.org","title":"test","active":true}]}))
                }))
                .route("/v1/desktop/preview", get(move || {
                    hits.fetch_add(1,Ordering::Relaxed);
                    async {StatusCode::NO_CONTENT}
                })));
        }
        let images = succeeded(&run(home.command(HELPER, &["overview"])).await);
        assert_eq!(images, json!({}));
        assert_eq!(requests.load(Ordering::Relaxed), 0);
    }

    fn mock_manager(
        home: &Home,
        runtime: &Runtime,
    ) -> (Arc<AtomicUsize>, Arc<AtomicBool>, Arc<Notify>) {
        let lease = fs::File::options()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(home.profile("work").join("daemon.lock"))
            .expect("create daemon lease");
        lease.lock().expect("acquire daemon lease");
        let calls = Arc::new(AtomicUsize::new(0));
        let closed = Arc::new(AtomicBool::new(false));
        let opened = Arc::new(Notify::new());
        let request_count = calls.clone();
        let terminated = closed.clone();
        let lease = Arc::new(lease);
        serve(
            &runtime.0.join("manager.sock"),
            Router::new()
                .route(
                    "/v1/workspaces/open",
                    post(move |Json(req): Json<Value>| {
                        let calls = request_count.clone();
                        async move {
                            if calls.fetch_add(1, Ordering::Relaxed) == 0 {
                                return StatusCode::SERVICE_UNAVAILABLE;
                            }
                            if req["workspace"] == "shopping" {
                                assert_eq!(req["mcp_port"], 17171);
                                assert_eq!(req["mcp_token_file"], "/private/agent");
                            } else {
                                assert_eq!(req["workspace"], "default");
                                assert!(req["mcp_port"].is_null());
                            }
                            StatusCode::OK
                        }
                    }),
                )
                .route(
                    "/v1/profile/quit",
                    post(move || {
                        let closed = terminated.clone();
                        let lease = lease.clone();
                        async move {
                            closed.store(true, Ordering::Relaxed);
                            lease.unlock().expect("release daemon lease");
                            StatusCode::NO_CONTENT
                        }
                    }),
                ),
        );
        (calls, closed, opened)
    }

    #[tokio::test]
    async fn slow_workspace_open_does_not_hold_up_its_sibling_and_only_bare_quit_stops_the_profile()
    {
        let home = Home::new();
        let runtime = setup(&home);
        let (calls, closed, opened) = mock_manager(&home, &runtime);
        let ready = Arc::new(Notify::new());
        let waiting = opened.clone();
        let socket = runtime.0.join("control.sock");
        let closing = socket.clone();
        serve(
            &socket,
            Router::new()
                .route("/readyz", get(|| async { StatusCode::OK }))
                .route(
                    "/v1/desktop/quit",
                    post(move || {
                        let closing = closing.clone();
                        async move {
                            fs::remove_file(closing).unwrap();
                            StatusCode::NO_CONTENT
                        }
                    }),
                ),
        );
        let start = ready.clone();
        serve(
            &runtime.0.join("ws/shopping/control.sock"),
            Router::new().route(
                "/readyz",
                get(move || {
                    let waiting = waiting.clone();
                    let start = start.clone();
                    async move {
                        waiting.notify_one();
                        start.notified().await;
                        StatusCode::OK
                    }
                }),
            ),
        );
        let slow = tokio::spawn(run(home.command(
            CLI,
            &[
                "--json",
                "--profile",
                "work",
                "workspace",
                "open",
                "shopping",
                "--mcp-port",
                "17171",
                "--mcp-token-file",
                "/private/agent",
            ],
        )));
        timeout(Duration::from_secs(4), opened.notified())
            .await
            .unwrap();
        let first = run(home.command(HELPER, &["open", "work"])).await;
        assert_eq!(succeeded(&first)["open"], true);
        assert!(!slow.is_finished());
        ready.notify_one();
        assert_eq!(succeeded(&slow.await.unwrap())["open"], true);
        assert_eq!(calls.load(Ordering::Relaxed), 3);
        let close = run(home.command(
            CLI,
            &[
                "--json",
                "--profile",
                "work",
                "workspace",
                "close",
                "default",
            ],
        ))
        .await;
        assert_eq!(succeeded(&close)["open"], false);
        assert!(!closed.load(Ordering::Relaxed));
        assert!(runtime.0.join("ws/shopping/control.sock").exists());
        assert_eq!(
            succeeded(&run(home.command(HELPER, &["quit", "work"])).await)["open"],
            false
        );
        assert!(closed.load(Ordering::Relaxed));
    }

    fn server(home: &Home, runtime: &Runtime, args: &[&str]) -> Command {
        let mut command = home.command(CLI, &[]);
        command.arg("--run-dir").arg(&runtime.0).args(args);
        command
    }

    #[tokio::test]
    async fn explicit_server_routes_use_only_the_named_directory_or_the_manager() {
        let home = Home::new();
        let runtime = setup(&home);
        let named = runtime.0.join("ws/shopping");
        let cli = |args: &[&str]| server(&home, &runtime, args);
        let incompatible = cli(&["--profile", "work", "workspace", "list"]);
        rejected(&run(incompatible).await);
        rejected(&run(cli(&["workspace", "list"])).await);
        let row =
            json!({"profile":"default","workspace":"shopping","name":"쇼핑","thread_id":"case/5"});
        let registered = row.clone();
        let listing = json!([row]);
        let ensured = row.clone();
        let control = named.join("control.sock");
        let closing = control.clone();
        serve(&runtime.0.join("manager.sock"), Router::new()
            .route("/v1/workspaces", get(move ||async move{ Json(listing) }))
            .route("/v1/workspaces/create", post(move |Json(body):Json<Value>| async move {
                assert_eq!(body,json!({"id":"shopping","name":"쇼핑","thread_id":"case/5"}));
                Json(registered)
            }))
            .route("/v1/workspaces/ensure", post(move |Json(body):Json<Value>| async move {
                assert_eq!(body["thread_id"],"case/5");
                Json(ensured)
            }))
            .route("/v1/workspaces/open", post(|Json(body):Json<Value>| async move {
                assert_eq!(body,json!({"workspace":"shopping","mcp_port":7311,"mcp_token_file":"/in/vm/agent"}));
                Json(json!({"open":true}))
            }))
            .route("/v1/workspaces/close",post(move |Json(body):Json<Value>| async move {
                assert_eq!(body,json!({"workspace":"shopping"}));
                fs::remove_file(closing).unwrap();
                Json(json!({"open":false}))
            })));
        let attempts = Arc::new(AtomicUsize::new(0));
        let polls = attempts.clone();
        serve(
            &control,
            Router::new().route(
                "/readyz",
                get(move || {
                    let polls = polls.clone();
                    async move {
                        if polls.fetch_add(1, Ordering::Relaxed) == 0 {
                            StatusCode::SERVICE_UNAVAILABLE
                        } else {
                            StatusCode::OK
                        }
                    }
                }),
            ),
        );
        let create = run(cli(&[
            "--json",
            "workspace",
            "create",
            "shopping",
            "--name",
            "쇼핑",
            "--thread-id",
            "case/5",
        ]))
        .await;
        assert_eq!(succeeded(&create), row);
        let list = run(cli(&["--json", "workspace", "list"])).await;
        assert_eq!(succeeded(&list), json!([row]));
        let ensure = run(cli(&["workspace", "ensure", "--thread-id", "case/5"])).await;
        assert_eq!(ensure.stdout, b"shopping\n");
        let opened = run(cli(&[
            "--json",
            "workspace",
            "open",
            "shopping",
            "--mcp-port",
            "7311",
            "--mcp-token-file",
            "/in/vm/agent",
        ]))
        .await;
        assert_eq!(succeeded(&opened), json!({"open":true}));
        assert_eq!(attempts.load(Ordering::Relaxed), 2);
        rejected(&run(cli(&["workspace", "close", "default"])).await);
        assert!(control.exists());
        let closed = run(cli(&["--json", "workspace", "close", "shopping"])).await;
        assert_eq!(succeeded(&closed), json!({"open":false}));
        assert!(!control.exists());
    }

    #[tokio::test]
    async fn server_agent_selection_does_not_fall_back_to_the_root_socket() {
        let home = Home::new();
        let runtime = setup(&home);
        let ctl = |args: &[&str]| server(&home, &runtime, args);
        let directory = runtime.0.join("ws/shopping");
        for (dir, marker) in [(&runtime.0, "main"), (&directory, "other")] {
            let socket = dir.join("agent.sock");
            serve(
                &socket,
                Router::new().route(
                    "/v1/tools/snapshot",
                    post(move || async move {
                        Json(json!({"ok":true,"text":marker,"data":null,"error":null}))
                    }),
                ),
            );
            // Agent sockets in the service allow an unprivileged CLI.
            fs::set_permissions(socket, fs::Permissions::from_mode(0o666)).unwrap();
        }
        assert_eq!(run(ctl(&["snapshot"])).await.stdout, b"main\n");
        assert_eq!(
            run(ctl(&["--workspace", "default", "snapshot"]))
                .await
                .stdout,
            b"main\n"
        );
        assert_eq!(
            run(ctl(&["--workspace", "shopping", "snapshot"]))
                .await
                .stdout,
            b"other\n"
        );
        rejected(&run(ctl(&["--workspace", "unknown", "snapshot"])).await);
        rejected(&run(ctl(&["--workspace", "unknown", "mcp"])).await);
        symlink(&runtime.0, runtime.0.join("ws/link")).unwrap();
        rejected(&run(ctl(&["--workspace", "link", "snapshot"])).await);
        let mut env = home.command(CLI, &["snapshot"]);
        env.env("BUDEUL_BROWSER_RUN_DIR", &runtime.0)
            .env("BUDEUL_BROWSER_WORKSPACE", "shopping");
        assert_eq!(run(env).await.stdout, b"other\n");
    }
}

#[test]
fn tab_completion_reads_only_local_ids_and_never_opens_workspaces() {
    let home = Home::new();
    for (profile, id) in [("default", "home"), ("state", "secret-work")] {
        home.helper(&["create", profile]);
        home.cli(&[
            "--profile",
            profile,
            "workspace",
            "create",
            id,
            "--name",
            "private name",
            "--thread-id",
            "private-thread",
        ]);
    }
    let complete = |words: &[&str], vars: &[(&str, &str)]| {
        let mut cmd = home.command(CLI, &["--", "budeul-browser"]);
        for &(key, value) in vars {
            cmd.env(key, value);
        }
        let result = cmd
            .args(words)
            .env("BUDEUL_BROWSER_COMPLETE", "bash")
            .env("_CLAP_COMPLETE_INDEX", words.len().to_string())
            .output()
            .unwrap();
        assert!(result.status.success() && result.stderr.is_empty());
        String::from_utf8(result.stdout).unwrap()
    };
    assert_eq!(complete(&["--profile", "s"], &[]), "state");
    assert_eq!(complete(&["profile", "delete", "s"], &[]), "state");
    assert_eq!(complete(&["profile", "delete", "def"], &[]), "");
    assert_eq!(complete(&["workspace", "delete", "def"], &[]), "");
    assert_eq!(
        complete(&["--profile", "state", "workspace", "delete", "se"], &[]),
        "secret-work"
    );
    assert_eq!(complete(&["--workspace", "h"], &[]), "home");
    assert_eq!(
        complete(&["--profile", "state", "workspace", "open", "se"], &[]),
        "secret-work"
    );
    assert_eq!(
        complete(&["--profile=state", "--workspace=se"], &[]),
        "--workspace=secret-work"
    );
    assert_eq!(
        complete(
            &["workspace", "close", "se"],
            &[("BUDEUL_BROWSER_PROFILE", "state")]
        ),
        "secret-work"
    );
    assert_eq!(
        complete(
            &["--profile", "default", "--workspace", "se"],
            &[("BUDEUL_BROWSER_PROFILE", "state")]
        ),
        ""
    );
    assert_eq!(
        complete(&["--profile", "missing", "--workspace", ""], &[]),
        ""
    );
    assert_eq!(
        complete(&["--run-dir", "/unused", "--profile", "s"], &[]),
        ""
    );
    assert_eq!(
        complete(
            &["--profile", "s"],
            &[("BUDEUL_BROWSER_TCP", "127.0.0.1:1")]
        ),
        ""
    );
    assert_eq!(complete(&["--socket=/unused", "--workspace", "h"], &[]), "");
    let ids = complete(&["--profile", "state", "--workspace", ""], &[]);
    assert_eq!(ids.lines().collect::<Vec<_>>(), ["default", "secret-work"]);
    for profile in ["state", "default"] {
        assert!(!home.profile(profile).join("workspaces").exists());
    }
    let rows = home.helper(&["workspaces"]);
    assert!(rows.as_array().unwrap().iter().all(|r| r["open"] == false));
}

#[test]
fn workspace_output_keeps_identifiers_copyable_and_never_styles_ensure() {
    let home = Home::new();
    home.helper(&["create", "default"]);
    let run = |args: &[&str]| {
        let result = home.command(CLI, args).output().unwrap();
        assert!(result.status.success(), "{result:?}");
        String::from_utf8(result.stdout).unwrap()
    };
    let id = run(&[
        "--color=always",
        "workspace",
        "ensure",
        "--thread-id",
        "demo",
        "--name",
        "조사",
    ]);
    assert_eq!(id, "thread-1\n");
    let plain = run(&["workspace", "list"]);
    assert!(plain.contains("default/thread-1\tclosed\t조사\n"));
    let human = run(&["workspace", "list", "--color=always"]);
    assert!(human.contains("Workspaces") && human.contains("Control") && human.contains("Tabs"));
    assert!(human.contains("\x1b[") && human.contains("조사") && human.contains("thread-1"));
    let json = run(&["workspace", "--color=always", "list", "--json"]);
    assert_eq!(
        serde_json::from_str::<Value>(&json).unwrap(),
        home.cli(&["workspace", "list"])
    );
}
