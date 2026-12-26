//! The tab through its picture: what a person sees of it and does there.

use std::sync::Arc;

use nb_api::view::{Act, Scene};
use nb_driver::view::View;
use tokio::sync::watch;

use super::*;

/// The places of the fixture's question.
const RECEIPT: (f64, f64) = (160.0, 320.0);
const ANSWER: (f64, f64) = (160.0, 380.0);
const UNIT: (f64, f64) = (160.0, 440.0);
const CHECK: (f64, f64) = (160.0, 500.0);
const CLOSE: (f64, f64) = (160.0, 320.0);

struct Person {
    view: View,
    scenes: watch::Receiver<Scene>,
}

impl Person {
    async fn at(bench: &Bench) -> Self {
        let (scene, scenes) = watch::channel(Scene::default());
        let view = bench.chrome.driver.view(scene).unwrap();
        let mut person = Self { view, scenes };
        person
            .sees("a picture", |scene| scene.picture.is_some())
            .await;
        person
    }

    async fn sees(&mut self, what: &str, is: impl Fn(&Scene) -> bool) -> Scene {
        let now = self.scenes.clone();
        let seen = timeout(Duration::from_secs(10), self.scenes.wait_for(is)).await;
        seen.unwrap_or_else(|_| panic!("never saw {what}: {:?}", now.borrow()))
            .unwrap()
            .clone()
    }

    async fn does(&self, act: Value) {
        self.view
            .act(serde_json::from_value::<Act>(act).unwrap())
            .await;
    }

    async fn clicks(&self, (x, y): (f64, f64)) {
        self.does(json!({"do": "move", "x": x, "y": y})).await;
        self.does(json!({"do": "press", "x": x, "y": y, "clicks": 1}))
            .await;
        self.does(json!({"do": "release", "x": x, "y": y, "clicks": 1}))
            .await;
    }

    async fn types(&self, text: &str) {
        self.does(json!({"do": "text", "text": text})).await;
    }
}

async fn until(bench: &Bench, expression: &str) {
    for _ in 0..50 {
        if bench.evaluate(expression).await == json!(true) {
            return;
        }
        sleep(Duration::from_millis(100)).await;
    }
    panic!("never: {expression}");
}

fn number(scene: &Scene) -> u64 {
    scene.picture.as_ref().map_or(0, |picture| picture.number)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a browser: qa/secure-input/driver.sh"]
async fn a_person_passes_a_check_that_no_rule_knows() {
    let bench = bench("puzzle").await;
    let (mut signin, _) = bench.start().await.unwrap();
    let entered = signin.enter(&login(WORD), &Cancel::new()).await;
    assert_eq!(entered, Entered::Sent(Seen::Unknown));

    let mut person = Person::at(&bench).await;
    let scene = person
        .sees("the question", |scene| !scene.tabs.is_empty())
        .await;
    assert_eq!(scene.site, format!("http://127.0.0.1:{}", bench.port));
    let picture = scene.picture.unwrap();
    assert!(picture.jpeg.starts_with(&[0xff, 0xd8]), "a JPEG");
    assert!((picture.width - 1280.0).abs() < 1.0, "{}", picture.width);

    // The receipt opens in a tab of its own, which is shown until it closes itself.
    person.clicks(RECEIPT).await;
    let both = person
        .sees("the receipt", |scene| {
            scene.picture.is_some()
                && scene.tabs.len() == 2
                && scene.tabs[1].shown
                && scene.tabs[1].title == "영수증"
        })
        .await;
    let question = both.tabs[0].id;
    person.does(json!({"do": "tab", "tab": question})).await;
    person
        .sees("the question again", |scene| scene.tabs[0].shown)
        .await;
    person
        .does(json!({"do": "tab", "tab": both.tabs[1].id}))
        .await;
    let before = number(&both);
    person
        .sees("the receipt's picture", |scene| {
            scene.tabs.len() == 2 && scene.tabs[1].shown && number(scene) > before
        })
        .await;
    person.clicks(CLOSE).await;
    person
        .sees("only the question", |scene| {
            scene.picture.is_some() && scene.tabs.len() == 1 && scene.tabs[0].id == question
        })
        .await;

    person.clicks(ANSWER).await;
    person.types("삼천이백일").await;
    person.does(json!({"do": "key", "key": "Backspace"})).await;
    until(
        &bench,
        "document.getElementById('answer').value === '삼천이백'",
    )
    .await;

    // An open list is told, since the picture does not have it.
    person.clicks(UNIT).await;
    let list = person.sees("the list", |scene| scene.items.is_some()).await;
    let items = list.items.unwrap();
    assert_eq!(items.len(), 3);
    assert!(items[0].selected && items[1].text == "원");
    person.does(json!({"do": "choose", "item": 1})).await;
    person.sees("no list", |scene| scene.items.is_none()).await;
    until(&bench, "document.getElementById('unit').value === '원'").await;

    // The page asks whether to send it, and waits for the answer.
    person.clicks(CHECK).await;
    let asked = person
        .sees("the dialog", |scene| scene.dialog.is_some())
        .await;
    assert_eq!(asked.dialog.unwrap().message, "이 답을 보낼까요?");
    person.does(json!({"do": "answer", "accept": false})).await;
    person
        .sees("no dialog", |scene| scene.dialog.is_none())
        .await;
    assert_eq!(bench.sent().await, ["login+"], "it was not sent");
    person.clicks(CHECK).await;
    person
        .sees("the dialog", |scene| scene.dialog.is_some())
        .await;
    person.does(json!({"do": "answer", "accept": true})).await;
    person
        .sees("no dialog", |scene| scene.dialog.is_none())
        .await;
    until(&bench, "document.title === '내 정보'").await;

    drop(person);
    assert_eq!(signin.now().await, Seen::LeftLogin);
    assert_eq!(signin.clean().await, Cleaned::Cleared);
    assert_eq!(bench.sent().await, ["login+", "answer+"]);
    assert!(bench.page().await.contains("예약하기"));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a browser: qa/secure-input/driver.sh"]
async fn the_pictures_go_on_where_the_tab_goes() {
    let bench = bench("plain").await;
    let mut person = Person::at(&bench).await;
    // Another site is another process of the browser, and then there is a way back.
    let there = format!("http://localhost:{}", bench.other_port);
    let here = format!("http://127.0.0.1:{}", bench.port);
    for origin in [&there, &here, &there] {
        let before = number(&person.scenes.borrow());
        let url = format!("{origin}/signin/plain/login");
        bench.act(json!([{"do": "goto", "url": url}])).await;
        person
            .sees("the other site", |scene| {
                scene.site == *origin && number(scene) > before
            })
            .await;
        // What is typed there is seen there.
        sleep(Duration::from_millis(500)).await;
        let before = number(&person.scenes.borrow_and_update());
        until(&bench, "document.getElementById('id') !== null").await;
        let place = "(() => { const box = document.getElementById('id').getBoundingClientRect(); \
                     return [box.x + 20, box.y + box.height / 2]; })()";
        let place = bench.evaluate(place).await;
        person
            .clicks((place[0].as_f64().unwrap(), place[1].as_f64().unwrap()))
            .await;
        person.types("moon").await;
        until(&bench, "document.getElementById('id').value === 'moon'").await;
        person
            .sees("what was typed", |scene| number(scene) > before)
            .await;
    }
    // Nothing is sent to a point beside the picture.
    person
        .does(json!({"do": "press", "x": -1.0, "y": 5000.0, "clicks": 1}))
        .await;
    person.types("x").await;
    until(&bench, "document.getElementById('id').value === 'moonx'").await;

    let scenes = person.scenes.clone();
    drop(person);
    sleep(Duration::from_millis(300)).await;
    let last = number(&scenes.borrow());
    bench.goto("/signin/plain/home").await;
    assert_eq!(number(&scenes.borrow()), last, "nobody looks");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a browser: qa/secure-input/driver.sh"]
async fn a_page_that_never_rests_sends_some_pictures_and_always_its_last() {
    let bench = bench("plain").await;
    let mut person = Person::at(&bench).await;
    sleep(Duration::from_millis(500)).await;
    let jpeg = |scene: &Scene| Arc::clone(&scene.picture.as_ref().unwrap().jpeg);
    let resting = jpeg(&person.scenes.borrow_and_update());
    // Another colour over the page with every frame the browser draws, then the page again.
    let moves = "(() => { const cover = document.createElement('div'); \
                 cover.style.cssText = 'position:fixed;inset:0;z-index:9'; \
                 document.body.append(cover); const until = performance.now() + 2000; \
                 const step = (now) => { if (now > until) return cover.remove(); \
                 cover.style.background = `hsl(${now % 360} 90% 40%)`; \
                 requestAnimationFrame(step); }; requestAnimationFrame(step); })()";
    bench.evaluate(moves).await;
    let (begun, mut pictures) = (Instant::now(), 0);
    while begun.elapsed() < Duration::from_secs(3) {
        if let Ok(Ok(())) = timeout(Duration::from_millis(100), person.scenes.changed()).await {
            person.scenes.borrow_and_update();
            pictures += 1;
        }
    }
    assert!((10..=52).contains(&pictures), "{pictures} in two seconds");
    assert!(jpeg(&person.scenes.borrow()) == resting, "the last picture");
}
