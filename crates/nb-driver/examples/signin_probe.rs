//! Does a rule fit a site's login page? Opens the page in a new temporary profile and prints
//! which registered screen the daemon would see, and the page's fields, buttons and headings to
//! write a rule from. Types nothing. No test runs it and it is in no package.
//!
//!     cargo run -p nb-driver --example signin_probe -- \
//!       --rules qa/secure-input/rules/sites.json --url https://github.com/login

#[path = "../tests/signin/chrome.rs"]
mod chrome;

use chrome::{Any, Chrome};
use nb_driver::Cancel;
use nb_driver::signin::{Limits, Rules};
use serde_json::json;

#[cfg(target_os = "macos")]
const CHROME: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
#[cfg(not(target_os = "macos"))]
const CHROME: &str = "/usr/bin/chromium";

/// Names and labels, no values.
const OUTLINE: &str = r"(() => {
  const seen = (el) => el.checkVisibility() && el.getBoundingClientRect().width > 1;
  const text = (el) => (el.innerText || el.value || '').replace(/\s+/g, ' ').trim().slice(0, 40);
  const line = (kind, el, words) => `${kind} id=${el.id || '-'} name=${el.name || '-'} type=${el.type || '-'} ${words}`;
  return [location.origin + location.pathname,
    ...[...document.querySelectorAll('input')].filter(seen).map((el) => line('input', el, el.placeholder)),
    ...[...document.querySelectorAll('button,[role=button],input[type=submit]')].filter(seen).slice(0, 12).map((el) => line('button', el, text(el))),
    ...[...document.querySelectorAll('h1,h2,h3')].filter(seen).slice(0, 8).map((el) => line('heading', el, text(el))),
  ].join('\n  ');
})()";

#[tokio::main]
async fn main() -> Result<(), Any> {
    let mut args = std::env::args().skip(1);
    let (mut rules, mut url, mut program) = (None, None, CHROME.to_owned());
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--rules" => rules = args.next(),
            "--url" => url = args.next(),
            "--chrome" => program = args.next().ok_or("--chrome PATH")?,
            other => return Err(format!("unknown option {other}").into()),
        }
    }
    let limits = Limits {
        loopback: false,
        strict: &|_| false,
    };
    let text = std::fs::read_to_string(rules.ok_or("--rules FILE is needed")?)?;
    let rules = Rules::parse(&text, &limits)?;
    let url = url.ok_or("--url URL is needed")?;

    let chrome = Chrome::start(&program, &[], "probe", false).await?;
    let cancel = Cancel::new();
    let goto = serde_json::from_value(json!({"steps": [{"do": "goto", "url": url}]}))?;
    let call = nb_api::new_call_id("probe")?;
    let (went, _) = chrome.driver.act(&call, &goto, &cancel).await;
    if let Some(error) = went.error {
        return Err(error.to_string().into());
    }
    let found = chrome.driver.signin(&rules, &cancel).await;
    println!("screen: {:?}", found.map(|(_, screen)| screen));
    let here = chrome.driver.tabs().first().map(|tab| tab.url.clone());
    let tab = chrome.tab(|url| Some(url) == here.as_deref()).await?;
    let outline = chrome.evaluate(&tab, OUTLINE).await?;
    println!("  {}", outline.as_str().unwrap_or("?"));
    Ok(())
}
