//! Who may do what inside the container. The agent's stand-in runs as nobody: it reaches the
//! tools through `agent.sock`, but not `control.sock`, the display or the VNC socket, and finds
//! no token, neither in its environment nor in the daemon's token files. The daemon's children
//! get none of its `NODEUL_BROWSER_*` variables, and its files and sockets have the modes that
//! say so. Only names, modes and "readable" are ever printed here, never a token or a cookie.

use nb_e2e::Session;

use crate::{AGENT_USER, exec};

fn out(output: &std::process::Output) -> String {
    format!(
        "exit {:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn nobody_reaches_the_tools_but_not_control_or_the_tokens() {
    let _s = Session::open("/index.html").await;
    let shot = exec(
        Some(AGENT_USER),
        &["nodeul-browser", "snapshot", "--max-chars", "1000"],
    )
    .await;
    assert!(shot.status.success(), "{}", out(&shot));
    assert!(
        String::from_utf8_lossy(&shot.stdout).contains("/index.html"),
        "{}",
        out(&shot)
    );

    for args in [
        &["nodeul-browser", "info"][..],
        &["nodeul-browser", "cancel"],
        &[
            "nodeul-browser",
            "--socket",
            "/run/nodeul-browser/control.sock",
            "snapshot",
        ],
    ] {
        let refused = exec(Some(AGENT_USER), args).await;
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert_eq!(
            refused.status.code(),
            Some(3),
            "{args:?}: {}",
            out(&refused)
        );
        assert!(
            stderr.contains("control.sock") && stderr.contains("ermission denied"),
            "{args:?}: {}",
            out(&refused)
        );
    }
    // Control calls keep the daemon's user.
    let info = exec(None, &["nodeul-browser", "info"]).await;
    assert!(info.status.success(), "{}", out(&info));

    let names = exec(Some(AGENT_USER), &["sh", "-c", "env | sed 's/=.*//'"]).await;
    let names = String::from_utf8_lossy(&names.stdout);
    let names: Vec<&str> = names.lines().collect();
    for variable in ["NODEUL_BROWSER_AGENT_TOKEN", "NODEUL_BROWSER_CONTROL_TOKEN"] {
        assert!(!names.contains(&variable), "{variable} is set: {names:?}");
        let file = format!("{variable}_FILE");
        assert!(
            names.contains(&file.as_str()),
            "{file} is not set: {names:?}"
        );
        let probe = format!("test -r \"${file}\" && echo readable || echo unreadable");
        let readable = exec(Some(AGENT_USER), &["sh", "-c", &probe]).await;
        assert_eq!(
            String::from_utf8_lossy(&readable.stdout).trim(),
            "unreadable",
            "nobody can read {file}"
        );
    }
}

/// The X display and VNC probe (probes/x11.py).
const X11_PROBE: &str = include_str!("probes/x11.py");

/// The probe's result for `what`: the rest of its line `what: result`.
fn probed<'a>(lines: &'a str, what: &str) -> &'a str {
    let prefix = format!("{what}: ");
    lines
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("no {what:?} in:\n{lines}"))
}

/// Nobody cannot open the display (no cookie, no abstract socket, no TCP), cannot
/// read the cookie, and cannot connect to the VNC or control socket; the daemon's user can
/// open the display with the cookie, so the probe can tell a success from a failure.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn nobody_cannot_reach_the_display_or_the_vnc_socket() {
    let _s = Session::open("/index.html").await;
    let nobody = exec(Some(AGENT_USER), &["python3", "-c", X11_PROBE]).await;
    assert!(nobody.status.success(), "{}", out(&nobody));
    let lines = String::from_utf8_lossy(&nobody.stdout).into_owned();
    let displays: Vec<&str> = probed(&lines, "displays").split(' ').collect();
    assert!(
        displays
            .iter()
            .all(|path| path.starts_with("/tmp/.X11-unix/X")),
        "no display socket:\n{lines}"
    );
    for path in &displays {
        let number = &path["/tmp/.X11-unix/X".len()..];
        let setup = probed(&lines, path);
        assert!(
            setup == "setup failed" || setup.starts_with("connect "),
            "{path} as nobody: {setup}\n{lines}"
        );
        assert!(
            probed(&lines, &format!("@{path}")).starts_with("connect "),
            "the abstract socket of {path} is open:\n{lines}"
        );
        let tcp: u32 = 6000
            + number
                .parse::<u32>()
                .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            probed(&lines, &format!("tcp {tcp}")),
            "connect ECONNREFUSED",
            "{lines}"
        );
    }
    assert_eq!(probed(&lines, "xauthority"), "EACCES", "{lines}");
    assert_eq!(probed(&lines, "vnc.sock"), "EACCES", "{lines}");
    assert_eq!(probed(&lines, "control.sock"), "EACCES", "{lines}");
    assert_eq!(probed(&lines, "agent.sock"), "connected", "{lines}");

    let owner = exec(None, &["python3", "-c", X11_PROBE, "--cookie"]).await;
    assert!(owner.status.success(), "{}", out(&owner));
    let lines = String::from_utf8_lossy(&owner.stdout).into_owned();
    assert_eq!(probed(&lines, "cookie"), "found", "{lines}");
    for path in &displays {
        assert_eq!(
            probed(&lines, &format!("{path} with the cookie")),
            "setup success",
            "{lines}"
        );
    }
}

/// The modes of the volume's directories and files, of the run directory, the
/// cookie and the sockets.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_volume_and_the_run_directory_are_the_daemons_alone() {
    let _s = Session::open("/index.html").await;
    let expected = [
        ("/data/profile", "700 browser"),
        ("/data/downloads", "700 browser"),
        ("/data/journal", "700 browser"),
        // The session's own acts were traced: the directory is there.
        ("/data/trace", "700 browser"),
        ("/run/nodeul-browser", "755 browser"),
        ("/run/nodeul-browser/xauthority", "600 browser"),
        ("/run/nodeul-browser/agent.sock", "666 browser"),
        ("/run/nodeul-browser/control.sock", "600 browser"),
        ("/run/nodeul-browser/vnc.sock", "600 browser"),
    ];
    let mut args = vec!["stat", "-c", "%n %a %U"];
    args.extend(expected.iter().map(|(path, _)| *path));
    let stat = exec(Some("0:0"), &args).await;
    assert!(stat.status.success(), "{}", out(&stat));
    let lines = String::from_utf8_lossy(&stat.stdout).into_owned();
    for (path, mode) in expected {
        assert!(
            lines.lines().any(|line| line == format!("{path} {mode}")),
            "{path} is not {mode}:\n{lines}"
        );
    }
    // Nothing under /data that others could read, write or enter, whatever the cases before
    // this one wrote there (downloads, the journal, the trace, Chromium's profile).
    let open = exec(
        Some("0:0"),
        &[
            "find",
            "/data",
            "-mindepth",
            "1",
            "-perm",
            "/077",
            "!",
            "-type",
            "l",
        ],
    )
    .await;
    assert!(open.status.success(), "{}", out(&open));
    assert!(
        open.stdout.is_empty(),
        "open to others under /data:\n{}",
        String::from_utf8_lossy(&open.stdout)
    );
}

/// The daemon starts Xvnc, openbox and Chromium (and Chromium its crash handler)
/// with none of its `NODEUL_BROWSER_*` variables. Read as the daemon's user, names only; the
/// daemon's own environment, which has them, shows that the probe reads what is there.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_daemons_children_get_none_of_its_variables() {
    let _s = Session::open("/index.html").await;
    let script = r#"
        for p in /proc/[0-9]*; do
          comm="$(cat "$p/comm" 2>/dev/null)" || continue
          case "$comm" in
            nodeul-browserd | Xvnc | openbox | chromium | chrome_crashpad) ;;
            *) continue ;;
          esac
          if names="$(tr '\0' '\n' <"$p/environ" 2>/dev/null)"; then
            echo "$comm readable $(printf '%s\n' "$names" | sed -n 's/^\(NODEUL_BROWSER_[A-Z_]*\)=.*/\1/p' | tr '\n' ' ')"
          else
            echo "$comm unreadable"
          fi
        done
    "#;
    let found = exec(None, &["sh", "-c", script]).await;
    assert!(found.status.success(), "{}", out(&found));
    let lines = String::from_utf8_lossy(&found.stdout).into_owned();
    let read = |comm: &str| -> Vec<&str> {
        lines
            .lines()
            .filter_map(|line| line.strip_prefix(&format!("{comm} readable")))
            .collect()
    };
    let daemon = read("nodeul-browserd");
    assert_eq!(daemon.len(), 1, "{lines}");
    assert!(
        daemon[0].contains("NODEUL_BROWSER_ALLOW_LOOPBACK"),
        "the daemon's own variables are not seen:\n{lines}"
    );
    for comm in ["Xvnc", "openbox", "chromium", "chrome_crashpad"] {
        let children = read(comm);
        assert!(!children.is_empty(), "no {comm} could be read:\n{lines}");
        for names in children {
            assert!(names.trim().is_empty(), "{comm} has {names}:\n{lines}");
        }
    }
}
