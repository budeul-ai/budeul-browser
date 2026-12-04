//! index.html: links to every fixture page, read with `extract links`.

use nb_e2e::Session;
use serde_json::json;

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn extract_links_gives_each_link_its_name_and_address() {
    let s = Session::open("/index.html").await;
    let links = s.extract(json!({"what": "links"})).await;
    let text = links.text().to_owned();
    links.ok();
    for (name, path) in [
        ("문의 양식 (POST)", "/forms/form-post.html"),
        ("아주 긴 페이지", "/outline/long-page.html"),
        ("SPA (pushState)", "/nav/spa.html"),
    ] {
        assert!(
            text.lines()
                .any(|line| line.contains(name) && line.contains(path)),
            "no line with {name:?} and {path:?} in:\n{text}"
        );
    }
}
