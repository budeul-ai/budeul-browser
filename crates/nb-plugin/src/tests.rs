use super::*;
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(nb_api::new_call_id("rules").expect("id").as_str());
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .expect("temp");
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const PLACES: &[u8] = include_bytes!("../../../qa/site-plugins/data/places.json");
const PRODUCTS: &[u8] = include_bytes!("../../../qa/site-plugins/data/products.json");

#[test]
fn visits_are_an_explicit_places_capability() {
    let legacy = Manifest::parse(PLACES, false).unwrap();
    let tool = legacy.id().action(true);
    let params = json!({"item_ids":["place_a","place_b"],"menu":true,"walk_from":"A station"});
    assert!(legacy.invocation(tool, &params).is_err());
    let mut package: Value = serde_json::from_slice(PLACES).unwrap();
    let visit: Value =
        serde_json::from_slice(include_bytes!("../../../qa/site-plugins/data/visit.json")).unwrap();
    package["visit"] = visit.clone();
    assert!(Manifest::parse(&serde_json::to_vec(&package).unwrap(), false).is_err());
    package["engine_api"] = json!(2);
    let upgraded = Manifest::parse(&serde_json::to_vec(&package).unwrap(), false).unwrap();
    assert!(upgraded.expands(&legacy));
    assert_eq!(upgraded.names(), legacy.names());
    assert!(upgraded.invocation(tool, &params).is_ok());
    assert!(
        upgraded
            .invocation(legacy.id().action(false), &params)
            .is_err()
    );
    for (key, value) in [
        ("directions_path", json!("https://other.example/route")),
        ("directions_path", json!("/../route")),
        ("viewport_key", json!("query")),
        ("panel_key", json!("query")),
        ("panel_key", json!("view")),
        ("menu_paths", json!(["/view/{id}/{id}"])),
        ("start_field", json!("To")),
        ("menu_tab", json!("")),
        ("execute_script", json!("anything")),
    ] {
        let mut wrong = package.clone();
        wrong["visit"][key] = value;
        assert!(
            Manifest::parse(&serde_json::to_vec(&wrong).unwrap(), false).is_err(),
            "{key}"
        );
    }
    let mut shop: Value = serde_json::from_slice(PRODUCTS).unwrap();
    shop["engine_api"] = json!(2);
    shop["visit"] = visit;
    assert!(Manifest::parse(&serde_json::to_vec(&shop).unwrap(), false).is_err());
}

fn local(temp: &Temp, store: &Store, bytes: &[u8]) -> Site {
    let file = temp.0.join("plugin.json");
    fs::write(&file, bytes).expect("create plugin");
    store
        .install(file.to_str().expect("utf8"), None, None, None)
        .expect("install");
    Manifest::parse(bytes, false).expect("manifest").id()
}

#[test]
fn the_same_search_bindings_work_for_arbitrary_package_ids() {
    let mut names = BTreeSet::new();
    for bytes in [PLACES, PRODUCTS] {
        let p = Package::parse(bytes, false).expect("fixture");
        let site = p.id;
        for detail in [false, true] {
            let tool = site.action(detail);
            let spec = nb_api::site::spec(p.binding(), tool);
            assert_eq!(spec["name"], tool.as_str());
            assert!(names.insert(tool.as_str().to_owned()));
            let proof = &spec["outputSchema"]["oneOf"][0]["properties"]["verified_by"];
            if detail {
                assert_eq!(proof["const"], p.detail.binding);
            } else {
                assert_eq!(proof["enum"][0], p.search.binding);
            }
        }
    }
    assert_eq!(names.len(), 4);
}

#[test]
fn disable_does_not_wait_for_download_or_revive_old_pins() {
    let temp = Temp::new();
    let store = Store::new(temp.0.join("plugins"), false);
    let id = local(&temp, &store, PLACES);
    let action = id.action(false);

    let first = store.pin(action).expect("pinned");
    let held = store.lock("updates.lock").expect("ongoing metadata fetch");
    let (notify, wait) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            store.apply(id, Operation::Disable, None).expect("stop");
            notify.send(()).expect("signal");
        });
        let stopped = wait.recv_timeout(std::time::Duration::from_secs(3));
        drop(held);
        stopped.expect("stop must not block");
    });
    assert_eq!(store.recheck(action, &first), Err("plugin_disabled"));
    store.apply(id, Operation::Enable, None).expect("enable");
    assert_eq!(store.recheck(action, &first), Err("plugin_disabled"));
    assert!(store.pin(action).is_ok());
}

#[test]
fn tamper_is_visible_and_reinstall_restores_verified_bytes() {
    let temp = Temp::new();
    let store = Store::new(temp.0.join("plugins"), false);
    let id = local(&temp, &store, PRODUCTS);

    let pin = store.pin(id.action(false)).expect("pinned");
    fs::write(store.dir.join(pin.digest), b"{}").expect("tamper test blob");
    assert_eq!(
        store.describe(Some(id)).expect("report")["plugins"][0]["search"],
        "plugin_revoked"
    );
    assert!(store.pin(id.action(true)).is_err());
    local(&temp, &store, PRODUCTS);
    assert!(store.pin(id.action(true)).is_ok());
}

#[test]
fn rules_are_closed_and_expansions_are_explicit() {
    let original = Package::parse(PLACES, false).expect("packaged map");
    let mut update = original.clone();
    update.search.input_names = vec!["새 검색창".to_owned()];
    assert!(!update.expands(&original));
    update.search.paths.push("/other".to_owned());
    assert!(update.expands(&original));
    let mut value = json!(original);
    value["code"] = json!("no script");
    assert!(Package::parse(value.to_string().as_bytes(), false).is_err());
    for url in [
        "https://*.example/",
        "https://name@map.example/",
        "http://map.example:81/",
        "file:///tmp/site",
        "http://127.0.0.1:5000/",
        "javascript:alert(0)",
    ] {
        assert!(checked_url(url, false).is_err(), "{url}");
    }
    for v in [
        "1.0",
        "1.0.0.0",
        "0.00.1",
        "1.a.1",
        "1.0.0-dev",
        "4294967296.0.0",
    ] {
        assert!(version(v).is_err());
    }
}

fn workflow() -> Value {
    json!({
        "id":"acme-erp", "version":"1.0.0", "engine_api":1,
        "permissions":{"session":"authenticated","origins":["https://erp.example"],"actions":["navigate","read"]},
        "tools":[{"name":"get","description":"Get an order",
            "inputSchema":{"type":"object","properties":{"q":{"type":"string","maxLength":32,"minLength":1}},"required":["q"]},
            "steps":[{"do":"goto","url":"https://erp.example/orders","query":{"q":"${q}"}},
                     {"do":"extract","role":"table","name":"Orders","fields":{"name":"Name"},"query":{"q":"${q}"}}]
        }]
    })
}

#[test]
fn input_schema_drives_validation_and_url_encoding() {
    let package = Manifest::parse(workflow().to_string().as_bytes(), false).expect("manifest");
    let [name] = package.names()[..] else {
        panic!("one tool")
    };
    assert_eq!(name.as_str(), "acme_erp_get");
    assert!(!package.public());
    assert_eq!(
        package.spec(name).expect("spec")["inputSchema"]["additionalProperties"],
        false
    );
    for bad in [
        json!({"q":""}),
        json!({}),
        json!({"q":"x","other":0}),
        json!({"q":12}),
        json!({"q":"a\nb"}),
        json!({"q":"z".repeat(33)}),
    ] {
        assert!(package.invocation(name, &bad).is_err());
    }
    let query = "A+B&admin=1 / 한글";
    let Invocation::Workflow { steps, .. } = package
        .invocation(name, &json!({"q":query}))
        .expect("valid")
    else {
        panic!("workflow")
    };
    let workflow::Step::Goto { url, .. } = &steps[0] else {
        panic!("first step")
    };
    assert_eq!(
        url::Url::parse(url)
            .expect("url")
            .query_pairs()
            .collect::<Vec<_>>(),
        vec![("q".into(), query.into())]
    );
}

#[test]
fn unknown_scriptable_or_unscoped_steps_never_load() {
    for (pointer, value) in [
        (
            "/tools/0/steps/0/url",
            json!("https://other.example/orders"),
        ),
        ("/tools/0/steps/0/do", json!("eval")),
        ("/tools/0/steps/0/query/q", json!("${missing}")),
        ("/tools/0/steps/1/limit", json!(0)),
        ("/tools/0/inputSchema/properties/q/type", json!("object")),
        ("/tools/0/inputSchema/required", json!([])),
        ("/permissions/origins", json!(["https://erp.example/"])),
        ("/permissions/actions", json!(["read"])),
        (
            "/permissions/actions",
            json!(["navigate", "read", "cookies"]),
        ),
    ] {
        let mut manifest = workflow();
        if pointer.ends_with("/limit") {
            manifest["tools"][0]["steps"][1]["limit"] = json!(1);
        }
        *manifest.pointer_mut(pointer).expect("field") = value;
        assert!(
            Manifest::parse(manifest.to_string().as_bytes(), false).is_err(),
            "{pointer}"
        );
    }
}

#[test]
fn changes_require_review_and_reinstall_does_not_inherit_grants() {
    let temp = Temp::new();
    let store = Store::new(temp.0.join("plugins"), false);
    let mut packet = workflow();
    let id = local(&temp, &store, packet.to_string().as_bytes());
    let tool = id.tool("get").expect("tool");
    let first = store.pin(tool).expect("pin");
    packet["permissions"]["actions"] = json!(["navigate", "read", "click"]);
    let path = temp.0.join("plugin.json");
    fs::write(&path, packet.to_string()).expect("scope");
    assert!(
        store
            .apply(
                id,
                Operation::Update,
                Some(&digest(packet.to_string().as_bytes()))
            )
            .is_err()
    );
    packet["version"] = json!("1.1.0");
    fs::write(&path, packet.to_string()).expect("new version");
    assert!(store.apply(id, Operation::Update, None).is_err());
    store
        .apply(
            id,
            Operation::Update,
            Some(&digest(packet.to_string().as_bytes())),
        )
        .expect("approved");
    // Approving the update never grants its new actions to an older conversation.
    assert_eq!(store.recheck(tool, &first), Err("plugin_disabled"));
    let approved = store.pin(tool).expect("new conversation");
    assert_ne!(approved.installation, first.installation);
    store
        .apply(id, Operation::Rollback, None)
        .expect("rollback");
    assert_eq!(store.recheck(tool, &first), Err("plugin_disabled"));
    assert!(store.recheck(tool, &approved).is_ok());
    assert_ne!(store.pin(tool).expect("pin").revision, first.revision);
    store.uninstall(id).expect("uninstall");
    assert!(store.pin(tool).is_err());
    local(&temp, &store, workflow().to_string().as_bytes());
    assert_eq!(store.recheck(tool, &first), Err("plugin_disabled"));
    assert_ne!(
        store.pin(tool).expect("new").installation,
        first.installation
    );
}

#[test]
fn discovery_pins_each_manifest_once_without_a_cross_request_cache() {
    let temp = Temp::new();
    let store = Store::new(temp.0.join("plugins"), false);
    let id = local(&temp, &store, PLACES);
    let tools = store
        .prepare_tools(&[id], None)
        .expect("selection")
        .expect("tools")
        .names()
        .to_vec();
    let pins = store
        .resolve(&tools)
        .map(|(_, pin)| pin.expect("permitted"))
        .collect::<Vec<_>>();
    assert_eq!(pins.len(), 2);
    assert!(Arc::ptr_eq(&pins[0], &pins[1]));
    store.apply(id, Operation::Disable, None).expect("stop");
    assert!(
        store
            .resolve(&tools)
            .all(|(_, p)| matches!(p, Err("plugin_disabled")))
    );
}

#[test]
fn equivalent_names_cannot_capture_another_plugins_grant() {
    let temp = Temp::new();
    let store = Store::new(temp.0.join("plugins"), false);
    let mut packet = workflow();
    local(&temp, &store, packet.to_string().as_bytes());
    packet["id"] = json!("acme");
    packet["tools"][0]["name"] = json!("erp_get");
    let file = temp.0.join("second.json");
    fs::write(&file, packet.to_string()).expect("other");
    assert!(
        store
            .install(file.to_str().expect("utf8"), None, None, None)
            .is_err()
    );
}

#[test]
fn packing_is_repeatable_and_never_overwrites_a_file() {
    let temp = Temp::new();
    let store = Store::new(temp.0.join("plugins"), false);
    let mut packet = workflow();
    let steps = packet["tools"][0]
        .as_object_mut()
        .expect("tool")
        .remove("steps")
        .expect("steps");
    packet["tools"][0]["action"] = json!("actions/test.json");
    fs::create_dir(temp.0.join("actions")).expect("actions");
    fs::write(
        temp.0.join("actions/test.json"),
        json!({"steps":steps}).to_string(),
    )
    .expect("steps");
    fs::write(temp.0.join("plugin.json"), packet.to_string()).expect("manifest");
    let path = temp.0.join("offline.json");
    let info = store.pack(&temp.0, Some(&path)).expect("pack");
    assert_eq!(store.check(&path).expect("unpack"), info);
    assert_eq!(
        store
            .pack(&temp.0, Some(&path))
            .expect_err("overwrite")
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    fs::remove_file(temp.0.join("actions/test.json")).expect("go offline");
    let report = store
        .install(path.to_str().expect("path"), None, None, None)
        .expect("offline install");
    assert_eq!(report["plugins"][0]["sha256"], info["sha256"]);
}

#[test]
fn exported_workflow_schemas_cover_the_least_disclosing_success_and_stop_results() {
    let packet = Manifest::parse(workflow().to_string().as_bytes(), false).expect("manifest");
    let spec = packet.spec(packet.names()[0]).expect("spec");
    let schema = jsonschema::validator_for(&spec["outputSchema"]).expect("valid schema");
    for data in [
        json!({"status":"ok","items":[{"name":"Order"}],"truncated":false}),
        json!({"status":"plugin_disabled"}),
        json!({"status":"needs_user","reason":"sign_in"}),
        json!({"status":"layout_changed","plugin_version":"1.0.0","update":"unknown"}),
    ] {
        assert!(schema.is_valid(&data), "{data}");
    }
    for data in [
        json!({"status":"ok"}),
        json!({"status":"ok","items":[{"name":"Order","other":"secret"}],"truncated":false}),
        json!({"status":"plugin_disabled","items":[]}),
    ] {
        assert!(!schema.is_valid(&data), "{data}");
    }
}

#[test]
fn explicit_and_implicit_defaults_are_the_same_logical_call() {
    let mut packet = workflow();
    packet["tools"][0]["inputSchema"]["required"] = json!([]);
    packet["tools"][0]["inputSchema"]["properties"]["q"]["default"] = json!("all");
    let workflow = Manifest::parse(packet.to_string().as_bytes(), false).expect("workflow");
    let search = Manifest::parse(PLACES, false).expect("search");
    for (package, implicit, explicit, different) in [
        (
            workflow,
            json!({}),
            json!({"q":"all"}),
            json!({"q":"another"}),
        ),
        (
            search,
            json!({"query":"A"}),
            json!({"query":"A","limit":5}),
            json!({"query":"A","limit":3}),
        ),
    ] {
        let canonical = |args: &Value| {
            let action = package
                .invocation(package.names()[0], args)
                .expect("validated input");
            serde_json::to_vec(&action).expect("fingerprint")
        };
        assert_eq!(canonical(&implicit), canonical(&explicit));
        assert_ne!(canonical(&implicit), canonical(&different));
    }
}

#[test]
fn uninstall_only_removes_its_own_unmodified_objects() {
    let temp = Temp::new();
    let store = Store::new(temp.0.join("plugins"), false);
    let mut packet = workflow();
    let id = local(&temp, &store, packet.to_string().as_bytes());
    let tool = id.tool("get").expect("tool");
    let first = store.dir.join(store.pin(tool).expect("original").digest);
    // Neither a hash-shaped filename nor a valid blob constitutes ownership.
    let unrelated = store.dir.join("0".repeat(64));
    let other = store.dir.join(digest(PRODUCTS));
    fs::write(&unrelated, b"user file").expect("future file");
    fs::write(&other, PRODUCTS).expect("other package");
    for number in [1, 2] {
        packet["version"] = json!(format!("1.0.{number}"));
        fs::write(temp.0.join("plugin.json"), packet.to_string()).expect("updated source");
        store.apply(id, Operation::Update, None).expect("update");
    }
    let current = store.dir.join(store.pin(tool).expect("current").digest);
    let previous = store.dir.join(
        &store.catalog().expect("catalog").installed[&id]
            .previous
            .as_ref()
            .expect("rollback")
            .sha256,
    );
    assert!(previous.is_file() && current.is_file());
    fs::write(&current, b"replacement").expect("changed outside the store");
    store.uninstall(id).expect("remove");
    assert_eq!(
        fs::read(unrelated).expect("preserved user file"),
        b"user file"
    );
    assert_eq!(fs::read(other).expect("preserved foreign blob"), PRODUCTS);
    assert_eq!(
        fs::read(current).expect("preserved changed content"),
        b"replacement"
    );
    assert!(!first.exists() && !previous.exists());
    assert!(store.pin(tool).is_err());
}

#[test]
fn stopping_a_workflow_tool_keeps_unrelated_actions_available() {
    let temp = Temp::new();
    let store = Store::new(temp.0.join("plugins"), false);
    let mut packet = workflow();
    let mut second = packet["tools"][0].clone();
    packet["tools"][0]["name"] = json!("search");
    second["name"] = json!("detail");
    packet["tools"].as_array_mut().expect("tools").push(second);
    let id = local(&temp, &store, packet.to_string().as_bytes());
    let search = id.action(false);
    let detail = id.action(true);
    for (stopped, other) in [(search, detail), (detail, search)] {
        let mut catalog = store.catalog().expect("catalog");
        catalog.installed.get_mut(&id).expect("item").stopped =
            BTreeSet::from([stopped.as_str().to_owned()]);
        store.save(&catalog).expect("save");
        let entry = &store.describe(Some(id)).expect("describe")["plugins"][0];
        assert_eq!(entry["status"], "partial");
        assert_eq!(entry["tool_status"][stopped.as_str()], "plugin_disabled");
        assert_eq!(entry["tool_status"][other.as_str()], "enabled");
        assert_eq!(entry["available_tools"], json!([other]));
        assert_eq!(
            store
                .prepare_tools(&[id], None)
                .expect("grant")
                .expect("tools")
                .names(),
            [other]
        );
        assert!(store.pin(other).is_ok());
        assert_eq!(store.pin(stopped).expect_err("stopped"), "plugin_disabled");
    }
}

#[test]
fn stopping_search_in_a_paired_binding_also_stops_its_detail() {
    let temp = Temp::new();
    let store = Store::new(temp.0.join("plugins"), false);
    let id = local(&temp, &store, PLACES);
    let mut catalog = store.catalog().expect("catalog");
    catalog
        .installed
        .get_mut(&id)
        .expect("item")
        .stopped
        .insert(id.action(false).as_str().to_owned());
    store.save(&catalog).expect("save");
    assert_eq!(
        store.pin(id.action(true)).expect_err("dependent"),
        "plugin_disabled"
    );
    assert!(store.prepare_tools(&[id], None).is_err());
    let entry = &store.describe(Some(id)).expect("describe")["plugins"][0];
    assert_eq!(entry["status"], "plugin_disabled");
    assert_eq!(entry["available_tools"], json!([]));
}

#[test]
fn expansion_is_scoped_and_never_implicitly_enabled() {
    let mut value: Value = serde_json::from_slice(PLACES).unwrap();
    value["visit"] =
        serde_json::from_slice(include_bytes!("../../../qa/site-plugins/data/visit.json")).unwrap();
    value["engine_api"] = json!(2);
    let parse = |v: &Value| Manifest::parse(&serde_json::to_vec(v).unwrap(), false);
    let old = parse(&value).unwrap();
    let search = old.id().action(false);
    let request = json!({"query":"noodles","category":"food"});
    assert!(old.invocation(search, &request).is_err());
    value["search"]["scroll_limit"] = json!(1);
    assert!(parse(&value).is_err());
    value["engine_api"] = json!(3);
    let expanded = parse(&value).unwrap();
    assert!(expanded.expands(&old));
    assert!(expanded.invocation(search, &request).is_ok());
    for invalid in [json!(null), json!(""), json!(" foo"), json!("\n"), json!(1)] {
        assert!(
            expanded
                .invocation(search, &json!({"query":"food","category":invalid}))
                .is_err()
        );
    }
    value["visit"]["order_menu"] =
        serde_json::from_slice(include_bytes!("../../../qa/site-plugins/data/order.json")).unwrap();
    let provider = parse(&value).unwrap();
    assert!(provider.expands(&expanded));
    assert_eq!(provider.scope()["order_menu"]["read_only"], true);
    for (key, invalid) in [
        ("origin", "https://entry.example"),
        ("origin", "https://menu.example/path"),
        ("origin", "https://name@menu.example"),
        ("origin", "http://menu.example"),
        ("menu_path", "/catalog/{id}"),
        ("menu_path", "/menu/{store}/{id}/../buy"),
        ("pickup", "Dine in"),
    ] {
        let mut copy = value.clone();
        copy["visit"]["order_menu"][key] = json!(invalid);
        assert!(parse(&copy).is_err(), "{invalid}");
    }
    for n in [0, 4] {
        value["search"]["scroll_limit"] = json!(n);
        assert!(parse(&value).is_err());
    }
    let mut products: Value = serde_json::from_slice(PRODUCTS).unwrap();
    products["engine_api"] = json!(3);
    products["search"]["scroll_limit"] = json!(2);
    let shop = parse(&products).unwrap();
    assert!(shop.invocation(shop.id().action(false), &request).is_err());
    assert_eq!(shop.scope()["scroll_limit"], 2);
}

#[test]
fn api_three_discovery_matches_what_the_binding_accepts() {
    let mut p: Value = serde_json::from_slice(PLACES).unwrap();
    p["engine_api"] = json!(3);
    p["search"]["scroll_limit"] = json!(2);
    p["visit"] =
        serde_json::from_slice(include_bytes!("../../../qa/site-plugins/data/visit.json")).unwrap();
    p["visit"]["order_menu"] =
        serde_json::from_slice(include_bytes!("../../../qa/site-plugins/data/order.json")).unwrap();
    let package = Manifest::parse(&serde_json::to_vec(&p).unwrap(), false).unwrap();
    let id = package.id();
    let search = id.action(false);
    let detail = id.action(true);
    let spec = package.spec(detail).unwrap();
    let validate = jsonschema::validator_for(&spec["inputSchema"]).unwrap();
    for (args, valid) in [
        (
            json!({"item_id":"place_x","menu":true,"menu_limit":1}),
            true,
        ),
        (
            json!({"item_ids":["place_x","place_y"],"menu":true,"menu_limit":6}),
            true,
        ),
        (json!({"item_id":"place_x","menu_limit":1}), false),
        (
            json!({"item_id":"place_x","menu":false,"menu_limit":1}),
            false,
        ),
        (
            json!({"item_id":"place_x","menu":true,"menu_limit":7}),
            false,
        ),
        (
            json!({"item_id":"place_x","menu":true,"menu_limit":null}),
            false,
        ),
    ] {
        assert_eq!(validate.is_valid(&args), valid);
        assert_eq!(package.invocation(detail, &args).is_ok(), valid);
    }
    let spec = package.spec(search).unwrap();
    let schema = jsonschema::validator_for(&spec["outputSchema"]).unwrap();
    assert!(schema.is_valid(&json!({"status":"partial","query":"tea","verified_by":"frame_query_new_document","scope":"captured_rows","ads_skipped":1,"items":[],"scan":{"observed":8,"scrolls":2,"stop":"budget"}})));
    assert!(schema.is_valid(&json!({"status":"approval_required"})));
}
