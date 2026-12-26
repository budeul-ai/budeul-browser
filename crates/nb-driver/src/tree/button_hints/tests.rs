use crate::testkit::Recorded;
use nb_cdp::fake::Answer;
use serde_json::{Value, json};

/// The accessible names come from one-pixel labels. The visible text is
/// split over spans explicitly omitted from the accessibility tree.
async fn choices(change: impl FnOnce(&mut Value, &mut Value)) -> Recorded {
    let page = Recorded::open("form-post").await;
    let button = |id, backend| {
        json!({"nodeId":id,"role":{"value":"button"},"name":{"value":"오후 6시"},
               "backendDOMNodeId":backend})
    };
    let mut ax = json!({"nodes":[
        {"nodeId":"root","role":{"value":"RootWebArea"},"childIds":["a","b"]},
        button("a",101), button("b",107)
    ]});
    let strings = [
        "",
        page.frame(),
        "#document",
        "BUTTON",
        "SPAN",
        "#text",
        "visible",
        "none",
        "auto",
        "1",
        "hidden",
        "0",
        "static",
        "오전",
        "11:00",
        "오후",
        "12:30",
        "숨긴 문구",
        "aria-hidden",
        "true",
        "disc",
        "inset(50%)",
        "INPUT",
        "type",
        "password",
        "autocomplete",
        "one-time-code",
        "IFRAME",
    ];
    let visible = json!([6, 6, 12, 8, 6, 7, 9, 7, 8]);
    let clipped = json!([10, 10, 12, 8, 6, 7, 9, 7, 8]);
    let mut dom = json!({
        "frameId":1,"documentURL":0,"baseURL":0,"title":0,"contentHeight":600,
        "nodes":{
            "parentIndex":[-1,0,1,2,2,1,5,0,7,8,8,7,11],
            "nodeType":[9,1,1,3,3,1,3,1,1,3,3,1,3],
            "nodeName":[2,3,4,5,5,4,5,3,4,5,5,4,5],
            "nodeValue":[-1,-1,-1,13,14,-1,17,-1,-1,15,16,-1,17],
            "backendNodeId":[100,101,102,103,104,105,106,107,108,109,110,111,112],
            "attributes":[[],[],[18,19],[],[],[],[],[],[18,19],[],[],[],[]]
        },
        "layout":{
            "nodeIndex":[0,1,2,3,4,5,6,7,8,9,10,11,12],
            "styles":[[],visible,visible,visible,visible,clipped,visible,
                       visible,visible,visible,visible,clipped,visible],
            "bounds":[[0,0,800,600],
                [5,5,100,40],[8,8,90,20],[10,10,25,16],[43,10,44,16],[8,8,1,1],[8,8,58,16],
                [5,55,100,40],[8,58,90,20],[10,60,25,16],[43,60,44,16],[8,58,1,1],[8,58,58,16]]
        }
    });
    change(&mut dom, &mut ax);
    page.browser.answer(
        "DOMSnapshot.captureSnapshot",
        Answer::Result(json!({"strings":strings,"documents":[dom]})),
    );
    page.browser
        .answer("Accessibility.getFullAXTree", Answer::Result(ax));
    page
}

#[tokio::test]
async fn visible_choices_use_the_same_refs_and_names_in_find_and_snapshot() {
    let page = choices(|_, _| {}).await;
    let outline = page.snapshot(json!({"mode":"full"})).await;
    assert!(!outline.contains("숨긴 문구"), "{outline}");
    for (label, backend) in [("오전 11:00", 101), ("오후 12:30", 107)] {
        let hint = format!("hint=\"{label}\"");
        let (reference, target) = page.ref_in(&outline, &hint);
        assert_eq!(target, backend);
        let found = page.find(json!({"role":"button","text":label})).await;
        assert!(found.text.contains(&hint), "{}", found.text);
        let data = found.data.unwrap();
        assert_eq!(data.total, 1);
        assert_eq!(data.matches[0].name, "오후 6시");
        assert_eq!(data.matches[0].target, reference);
        let state = page.driver.inner.lock();
        let tab = state.pick_tab(None).unwrap();
        assert_eq!(
            &*state.refs.resolve(reference, tab).unwrap().name,
            "오후 6시"
        );
    }
    let original = page.find(json!({"text":"오후 6시"})).await;
    assert_eq!(original.data.unwrap().total, 2);
    let hidden = page.find(json!({"text":"숨긴 문구"})).await;
    assert_eq!(hidden.data.unwrap().total, 0);
    assert_eq!(page.sent("DOMSnapshot.captureSnapshot"), 1);
    assert_eq!(page.sent("Accessibility.getFullAXTree"), 1);
}

#[tokio::test]
async fn hidden_and_sensitive_descendants_never_supply_hints() {
    for (column, value) in [(4, 10), (5, 20), (6, 11), (7, 21)] {
        let page = choices(|doc, _| doc["layout"]["styles"][2][column] = json!(value)).await;
        let outline = page.snapshot(json!({"mode":"full"})).await;
        assert!(!outline.contains("hint="), "{outline}");
        assert_eq!(
            page.find(json!({"text":"11:00"})).await.data.unwrap().total,
            0
        );
    }
    for attrs in [json!([23, 24]), json!([25, 26])] {
        let page = choices(|doc, _| {
            doc["nodes"]["nodeName"][2] = json!(22);
            doc["nodes"]["attributes"][2] = attrs;
            doc["nodes"]["inputValue"] = json!({"index":[2],"value":[14]});
        })
        .await;
        let outline = page.snapshot(json!({"mode":"full"})).await;
        assert!(
            !outline.contains("11:00") && !outline.contains("hint="),
            "{outline}"
        );
    }
    // Never adopt a nested frame's fallback text as the containing button's label.
    let frame = choices(|doc, _| doc["nodes"]["nodeName"][2] = json!(27)).await;
    assert!(!frame.snapshot(json!({})).await.contains("hint="));
}

#[tokio::test]
async fn one_label_or_separate_areas_do_not_create_hints() {
    let same = choices(|doc, _| {
        doc["nodes"]["nodeValue"][9] = json!(13);
        doc["nodes"]["nodeValue"][10] = json!(14);
    })
    .await;
    assert!(!same.snapshot(json!({})).await.contains("hint="));
    let separate = choices(|_, ax| {
        ax["nodes"][0]["childIds"] = json!(["one", "two"]);
        for (id, child) in [("one", "a"), ("two", "b")] {
            ax["nodes"].as_array_mut().unwrap().push(json!({
                "nodeId":id,"role":{"value":"region"},"childIds":[child]
            }));
        }
    })
    .await;
    let outline = separate.snapshot(json!({"mode":"full"})).await;
    assert_eq!(outline.matches("button").count(), 2, "{outline}");
    assert!(!outline.contains("hint="), "{outline}");
}

/// A long set of choices, including those below a scroll container's edge.
/// Looking for the last label must work without first scrolling the page.
#[tokio::test]
async fn a_label_below_the_fold_remains_searchable_in_a_long_list() {
    check_time_choices(false).await;
}

#[tokio::test]
async fn a_carousel_can_reveal_later_buttons_without_native_scrolling() {
    check_time_choices(true).await;
}

async fn check_time_choices(horizontal: bool) {
    let page = Recorded::open("form-post").await;
    let mut strings = json!([
        page.frame(),
        "DIV",
        "BUTTON",
        "#text",
        "visible",
        "none",
        "auto",
        "1",
        "static",
        "hidden"
    ]);
    let normal = json!([4, 4, 8, 6, 4, 5, 7, 5, 6]);
    // The list itself sits inside a clipped dialog. Its outer clip must
    // apply to the viewport of the list, not the pre-scroll time labels.
    let mut nodes = json!({
        "parentIndex":[-1,0,1],"nodeType":[9,1,1],"nodeName":[-1,1,1],"nodeValue":[-1,-1,-1],
        "backendNodeId":[99,100,101],"attributes":[[],[],[]]
    });
    let overflow = if horizontal { 9 } else { 6 };
    let mut layout = json!({
        "nodeIndex":[0,1,2],"styles":[[],[9,9,8,6,4,5,7,5,6],[overflow,overflow,8,6,4,5,7,5,6]],
        "bounds":[[0,0,800,600],[0,0,400,200],[0,0,380,120]]
    });
    let mut ax = vec![json!({
        "nodeId":"root","role":{"value":"RootWebArea"},"childIds":[]
    })];
    for slot in 0..48 {
        let at = 3 + 2 * slot;
        let (x, y) = if horizontal {
            (124 * slot, 0)
        } else {
            (0, 40 * slot)
        };
        let label = format!("{:02}:{:02}", slot / 2, slot % 2 * 30);
        strings.as_array_mut().unwrap().push(json!(label));
        let id = slot.to_string();
        ax[0]["childIds"].as_array_mut().unwrap().push(json!(id));
        ax.push(json!({"nodeId":id,"role":{"value":"button"},
            "name":{"value":"Choose"},"backendDOMNodeId":99+at}));
        for (column, pair) in [
            ("parentIndex", json!([2, at])),
            ("nodeType", json!([1, 3])),
            ("nodeName", json!([2, 3])),
            ("nodeValue", json!([-1, 10 + slot])),
            ("backendNodeId", json!([99 + at, 100 + at])),
            ("attributes", json!([[], []])),
        ] {
            nodes[column]
                .as_array_mut()
                .unwrap()
                .extend_from_slice(pair.as_array().unwrap());
        }
        layout["nodeIndex"]
            .as_array_mut()
            .unwrap()
            .extend([json!(at), json!(at + 1)]);
        layout["styles"]
            .as_array_mut()
            .unwrap()
            .extend([normal.clone(), normal.clone()]);
        layout["bounds"]
            .as_array_mut()
            .unwrap()
            .extend([json!([10 + x, y, 120, 36]), json!([30 + x, y + 5, 70, 20])]);
    }
    page.browser.answer(
        "Accessibility.getFullAXTree",
        Answer::Result(json!({"nodes":ax})),
    );
    page.browser.answer(
        "DOMSnapshot.captureSnapshot",
        Answer::Result(json!({
            "strings":strings,"documents":[{
                "frameId":0,"documentURL":-1,"baseURL":-1,"title":-1,
                "nodes":nodes,"layout":layout,"contentHeight":600
            }]
        })),
    );
    let found = page
        .find(json!({"role":"button","text":"23:30","limit":1}))
        .await;
    let data = found.data.unwrap();
    assert_eq!(data.total, 1, "{}", found.text);
    let viewport = page.snapshot(json!({})).await;
    assert_eq!(
        viewport.matches("More same-name buttons").count(),
        1,
        "{viewport}"
    );
    let outline = page.snapshot(json!({"mode":"full"})).await;
    assert!(!outline.contains("More same-name buttons"));
    assert_eq!(outline.matches("hint=").count(), 48, "{outline}");
    assert_eq!(
        page.ref_in(&outline, "hint=\"23:30\""),
        (data.matches[0].target, 196)
    );
}
