//! Only operate on the temporary data root owned by Home.
use super::*;

fn deny(h: &Home, args: &[&str]) {
    rejected(
        &h.command(CLI, args)
            .output()
            .expect("run invalid owner command"),
    );
}

#[test]
fn single_and_batch_delete_only_registered_directories_after_review() {
    let h = Home::new();
    for id in ["default", "other"] {
        h.helper(&["create", id]);
        h.helper(&[
            "create-workspace",
            id,
            "one",
            "--name",
            "서울",
            "--thread-id",
            "external",
        ]);
        h.helper(&["create-workspace", id, "two", "--name", "서울"]);
        for folder in [
            "native-profile",
            "journal",
            "workspaces/one/downloads",
            "workspaces/two/trace",
            "workspaces/unknown",
        ] {
            let path = h.profile(id).join(folder);
            mkdir(&path);
            fs::write(path.join("fixture"), "retain").unwrap();
        }
    }
    let root = h.profile("default");
    let plan = h.cli(&["workspace", "delete", "one"]);
    assert_eq!(plan["deleted"], false);
    assert_eq!(plan["count"], 1);
    assert!(!plan.to_string().contains("external"));
    let token = plan["confirm"].as_str().unwrap();
    deny(
        &h,
        &[
            "--profile",
            "other",
            "workspace",
            "delete",
            "one",
            "--confirm",
            token,
        ],
    );
    deny(&h, &["workspace", "delete-closed", "--confirm", token]);
    deny(&h, &["workspace", "delete", "two", "--confirm", token]);
    assert!(root.join("workspaces/one/downloads/fixture").exists());
    let done = h.cli(&["workspace", "delete", "one", "--confirm", token]);
    assert_eq!(done["deleted"], true);
    assert!(done.get("confirm").is_none());
    assert!(!root.join("workspaces/one").exists());
    assert!(root.join("workspaces/two/trace/fixture").exists());
    deny(&h, &["workspace", "open", "one"]);
    deny(&h, &["workspace", "create", "one"]);
    deny(&h, &["workspace", "delete", "one", "--confirm", token]);
    let batch = h.cli(&["workspace", "delete-closed"]);
    let next = h.cli(&["workspace", "ensure", "--thread-id", "external"]);
    assert_ne!(next["workspace"], "one");
    deny(
        &h,
        &[
            "workspace",
            "delete-closed",
            "--confirm",
            batch["confirm"].as_str().unwrap(),
        ],
    );
    assert!(root.join("workspaces/two").exists());
    assert_eq!(h.cli(&["workspace", "delete-closed", "--yes"])["count"], 2);
    assert_eq!(h.cli(&["workspace", "delete-closed", "--yes"])["count"], 0);
    assert!(!root.join("workspaces/two").exists());
    assert_eq!(h.cli(&["workspace", "list"]).as_array().unwrap().len(), 1);
    for name in [
        "native-profile/fixture",
        "journal/fixture",
        "workspaces/unknown/fixture",
    ] {
        assert!(root.join(name).exists() && h.profile("other").join(name).exists());
    }
    assert!(
        h.profile("other")
            .join("workspaces/one/downloads/fixture")
            .exists()
    );
    assert_eq!(
        h.cli(&["--profile", "other", "workspace", "list"])
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn old_addresses_and_confirmations_cannot_target_new_lifetimes() {
    let h = Home::new();
    h.helper(&["create", "demo", "--agent-instance-id", "owner"]);
    let ensure = || {
        h.cli(&[
            "--profile",
            "demo",
            "workspace",
            "ensure",
            "--thread-id",
            "thread",
        ])
    };
    let first = ensure();
    let id = first["workspace"].as_str().unwrap();
    h.cli(&["--profile", "demo", "workspace", "delete", id, "--yes"]);
    assert_ne!(ensure()["workspace"], id);
    let preview = h.cli(&["profile", "delete", "demo"]);
    let dir = h.profile("demo");
    mkdir(&dir.join("native-profile"));
    deny(
        &h,
        &[
            "profile",
            "delete",
            "demo",
            "--confirm",
            preview["confirm"].as_str().unwrap(),
        ],
    );
    let plan = h.cli(&["profile", "delete", "demo"]);
    let token = plan["confirm"].as_str().unwrap();
    h.cli(&["profile", "delete", "demo", "--confirm", token]);
    assert!(!dir.exists());
    h.helper(&["create", "demo", "--agent-instance-id", "owner"]);
    deny(&h, &["profile", "delete", "demo", "--confirm", token]);
    assert_eq!(h.cli(&["profile", "list"]), json!(["demo"]));
    assert!(!dir.join("native-profile").exists());
    h.cli(&["profile", "delete", "demo", "--yes"]);
    assert_eq!(h.cli(&["profile", "list"]), json!([]));
}

#[test]
fn links_selectors_and_leases_cannot_expand_a_deletion() {
    let h = Home::new();
    h.helper(&["create", "default"]);
    h.helper(&["create", "test"]);
    h.helper(&["create-workspace", "test", "alpha"]);
    h.helper(&["create-workspace", "test", "beta"]);
    for args in [
        &["workspace", "delete", "default", "--yes"][..],
        &["profile", "delete", "default", "--yes"],
        &["profile", "delete", "../test", "--yes"],
        &["--profile", "test", "profile", "delete", "other", "--yes"],
        &[
            "--workspace",
            "alpha",
            "workspace",
            "delete-closed",
            "--yes",
        ],
        &["--socket", "/missing", "profile", "delete", "test", "--yes"],
        &[
            "--tcp",
            "127.0.0.1:1",
            "workspace",
            "delete-closed",
            "--yes",
        ],
        &[
            "--run-dir",
            "/missing",
            "profile",
            "delete",
            "test",
            "--yes",
        ],
        &["mcp", "--management"],
        &[
            "--profile",
            "test",
            "--workspace",
            "alpha",
            "mcp",
            "--management",
        ],
    ] {
        deny(&h, args);
    }
    let root = h.profile("test");
    let lease = nb_cli::profiles::private_file(&root.join("daemon.lock"), true).unwrap();
    lease.lock().unwrap();
    deny(&h, &["profile", "delete", "test", "--yes"]);
    deny(
        &h,
        &["--profile", "test", "workspace", "delete-closed", "--yes"],
    );
    drop(lease);
    let guard = fs::File::open(&root).unwrap();
    guard.lock_shared().unwrap();
    deny(&h, &["profile", "delete", "test", "--yes"]);
    drop(guard);
    let victim = h.profile("default");
    fs::write(victim.join("file"), b"retain").unwrap();
    symlink(&victim, root.join("workspaces")).unwrap();
    deny(
        &h,
        &["--profile", "test", "workspace", "delete-closed", "--yes"],
    );
    fs::remove_file(root.join("workspaces")).unwrap();
    let alpha = root.join("workspaces/alpha");
    let beta = root.join("workspaces/beta");
    mkdir(&alpha);
    symlink(&victim, &beta).unwrap();
    deny(
        &h,
        &["--profile", "test", "workspace", "delete-closed", "--yes"],
    );
    assert!(alpha.is_dir());
    fs::remove_file(&beta).unwrap();
    symlink(&victim, alpha.join("outside")).unwrap();
    h.cli(&["--profile", "test", "workspace", "delete-closed", "--yes"]);
    assert!(!alpha.exists());
    assert_eq!(fs::read(victim.join("file")).unwrap(), b"retain");
    symlink(&victim, root.join("native-profile")).unwrap();
    h.cli(&["profile", "delete", "test", "--yes"]);
    assert!(victim.join("file").exists());
    symlink(&victim, &root).unwrap();
    deny(&h, &["profile", "delete", "test", "--yes"]);
}
