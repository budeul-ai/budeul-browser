//! Does a real site take a login that the daemon types? Opens the site's login page in a new
//! temporary profile, asks on the terminal for the name and the password without showing
//! them, signs in once the way the daemon does, and prints what the tab showed.
//!
//! For the owner of the account, by hand: no test runs it and it is in no package. With
//! `--look` it types nothing and only says whether the rule fits the page.
//!
//!     cargo run -p nb-driver --example signin_probe -- \
//!       --rules qa/secure-input/rules/naver.json --url https://nid.naver.com/nidlogin.login

use std::io::{BufRead, Write};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use nb_api::Secret;
use nb_cdp::{Cdp, CdpOptions, ChromiumPipe};
use nb_driver::signin::{Entered, Entry, Limits, Rules, Screen, Seen};
use nb_driver::{AgentOnly, Cancel, Counters, Driver, Options};
use serde_json::{Value, json};
use tokio::process::Command;

type Any = Box<dyn std::error::Error>;

#[cfg(target_os = "macos")]
const CHROME: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
#[cfg(not(target_os = "macos"))]
const CHROME: &str = "/usr/bin/chromium";

/// The page's fields, buttons and headings by name, to write a rule from. No values.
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

fn ask(prompt: &str, hidden: bool) -> Result<Secret, Any> {
    print!("{prompt}: ");
    std::io::stdout().flush()?;
    let echo = |on: &str| std::process::Command::new("stty").arg(on).status();
    if hidden {
        echo("-echo")?;
    }
    let mut line = String::new();
    let read = std::io::stdin().lock().read_line(&mut line);
    if hidden {
        echo("echo")?;
        println!();
    }
    read?;
    let text = line.trim_end_matches(['\r', '\n']).to_owned();
    if text.is_empty() {
        return Err("nothing was typed".into());
    }
    Ok(Secret::new(text))
}

async fn outline(cdp: &Cdp, at: &str) -> Result<String, Any> {
    let targets: Value = cdp
        .call_raw(None, "Target.getTargets", &json!({}))
        .await?
        .decode()?;
    let page = targets["targetInfos"].as_array().and_then(|infos| {
        infos
            .iter()
            .find(|info| info["type"] == "page" && info["url"].as_str() == Some(at))
    });
    let Some(page) = page else {
        return Ok("the tab is gone".to_owned());
    };
    let attach = json!({"targetId": page["targetId"], "flatten": true});
    let attached: Value = cdp
        .call_raw(None, "Target.attachToTarget", &attach)
        .await?
        .decode()?;
    let session = attached["sessionId"].as_str().unwrap_or_default().into();
    let ask = json!({"expression": OUTLINE, "returnByValue": true});
    let answer: Value = cdp
        .call_raw(Some(&session), "Runtime.evaluate", &ask)
        .await?
        .decode()?;
    Ok(answer["result"]["value"].as_str().unwrap_or("?").to_owned())
}

#[tokio::main]
async fn main() -> Result<(), Any> {
    let mut args = std::env::args().skip(1);
    let (mut rules, mut url, mut chrome, mut look) = (None, None, CHROME.to_owned(), false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--rules" => rules = args.next(),
            "--url" => url = args.next(),
            "--chrome" => chrome = args.next().ok_or("--chrome PATH")?,
            "--look" => look = true,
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

    let profile = std::env::temp_dir().join(format!("budeul-signin-probe-{}", std::process::id()));
    let mut command = Command::new(chrome);
    command
        .args([
            "--remote-debugging-pipe",
            "--no-first-run",
            "--no-default-browser-check",
        ])
        .args([
            "--password-store=basic",
            "--use-mock-keychain",
            "--window-size=1280,800",
        ])
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg("about:blank")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let pipe = ChromiumPipe::attach(&mut command)?;
    let mut browser = command.spawn()?;
    drop(command);
    let cdp = Cdp::start(pipe, &CdpOptions::default())?;
    let options = Options {
        downloads_dir: profile.join("downloads"),
        ..Options::default()
    };
    let driver = Driver::new(options, Arc::new(AgentOnly), Counters::default());
    driver.attach_workspace(&cdp).await?;
    let result = run(&driver, &cdp, &rules, &url, look).await;
    let _ = cdp.call_raw(None, "Browser.close", &json!({})).await;
    let _ = tokio::time::timeout(Duration::from_secs(5), browser.wait()).await;
    std::fs::remove_dir_all(&profile)?;
    println!("the temporary profile was deleted");
    result
}

async fn run(driver: &Driver, cdp: &Cdp, rules: &Rules, url: &str, look: bool) -> Result<(), Any> {
    let cancel = Cancel::new();
    let goto = serde_json::from_value(json!({"steps": [{"do": "goto", "url": url}]}))?;
    let call = nb_api::new_call_id("probe")?;
    let (went, _) = driver.act(&call, &goto, &cancel).await;
    if let Some(error) = went.error {
        return Err(error.to_string().into());
    }
    let here = || {
        driver
            .tabs()
            .first()
            .map(|tab| tab.url.clone())
            .unwrap_or_default()
    };
    let found = driver.signin(rules, &cancel).await;
    println!(
        "screen: {:?}",
        found
            .as_ref()
            .map(|(_, screen)| *screen)
            .map_err(|why| *why)
    );
    let Ok((mut signin, mut screen)) = found else {
        println!("  {}", outline(cdp, &here()).await?);
        return Ok(());
    };
    if look {
        return Ok(());
    }
    println!(
        "This signs in to {} once, with what you type here.",
        signin.origin()
    );
    for _ in 0..3 {
        let entry = match screen {
            Screen::Login => Entry::Login {
                username: ask("name (not shown)", true)?,
                password: ask("password (not shown)", true)?,
            },
            Screen::Code(_) => Entry::Code(ask("code", false)?),
            Screen::Approve => {
                println!("approve it on your phone …");
                println!("after the approval: {:?}", signin.approved(&cancel).await);
                break;
            }
        };
        let entered = signin.enter(&entry, &cancel).await;
        println!("after the submission: {entered:?}");
        let Entered::Sent(Seen::Screen(next)) = entered else {
            break;
        };
        if next == screen {
            break;
        }
        screen = next;
    }
    println!("cleaned: {:?}", signin.clean().await);
    println!("  {}", outline(cdp, &here()).await?);
    Ok(())
}
