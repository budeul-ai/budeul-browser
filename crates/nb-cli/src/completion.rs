//! Shell integration is read-only. Never invoke the launcher, connect to a
//! socket, or look at an open tab just because the user pressed Tab.
use std::env;
use std::ffi::OsString;
use std::io;

use clap::builder::{PossibleValue, PossibleValuesParser};
use clap::{Arg, Command, CommandFactory, Parser};
use clap_complete::engine::{ArgValueCandidates, CompletionCandidate};
use clap_complete::env::{Bash, EnvCompleter, Fish, Zsh};
use nb_api::workspace::Catalog;
use nb_cli::profiles::{self, Profile};

use crate::args::Cli;
use crate::steps::FORMS;
use crate::{Exit, Failure};

pub const SHELLS: [&str; 3] = ["bash", "zsh", "fish"];
const ENV: &str = "BUDEUL_BROWSER_COMPLETE";
const BIN: &str = "budeul-browser";
// Suggestions only. Web content may expose other roles.
const COMMON_ROLES: &[&str] = &[
    "button",
    "cell",
    "checkbox",
    "combobox",
    "dialog",
    "form",
    "heading",
    "link",
    "menuitem",
    "option",
    "radio",
    "row",
    "searchbox",
    "switch",
    "tab",
    "table",
    "textbox",
];

fn shell(name: &str) -> Option<&'static dyn EnvCompleter> {
    match name {
        "bash" => Some(&Bash),
        "zsh" => Some(&Zsh),
        "fish" => Some(&Fish),
        _ => None,
    }
}

pub fn register(name: &str) -> Result<Exit, Failure> {
    // Use a fixed executable name. No install path, environment value or
    // user data should be inserted in a script that will be sourced.
    let shell = shell(name).ok_or_else(|| Failure::usage("unknown shell"))?;
    shell
        .write_registration(ENV, BIN, BIN, BIN, &mut io::stdout().lock())
        .map_err(|e| Failure::unreachable(format!("cannot write completions: {e}")))?;
    Ok(Exit::Ok)
}

/// The shell passes its original words after a separate `--`. Only the
/// registered hook should enter this path, before clap or Tokio can run a command.
pub fn callback() -> Option<io::Result<()>> {
    let name = env::var(ENV).ok()?;
    let shell = shell(&name)?;
    let mut args = env::args_os().skip(1);
    if args.next()? != "--" {
        return None;
    }
    let mut words: Vec<_> = args.collect();
    if words.is_empty() {
        return Some(Ok(()));
    }
    let mut command = model(&mut words, &name);
    Some(shell.write_complete(
        &mut command,
        words,
        env::current_dir().ok().as_deref(),
        &mut io::stdout().lock(),
    ))
}

fn model(words: &mut [OsString], shell: &str) -> Command {
    let cursor = if shell == "fish" {
        words.len() - 1
    } else {
        env::var("_CLAP_COMPLETE_INDEX")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(words.len() - 1)
    };
    let profile = selected_profile(words);
    let cursor = cursor.min(words.len());
    let prefix = &mut words[..cursor];
    let mut command = Cli::command();
    // Free-form STEP consumes everything after its verb, including strings
    // like "--profile". Use the real parser to tell steps from option values.
    if let Some(tail) = step_tail(prefix) {
        return tail;
    }
    // The completion engine checks for subcommands before consuming option
    // values. A profile named "state" must not change the command being completed.
    let mut value = false;
    for word in prefix.iter_mut().skip(1) {
        if value {
            *word = "_".into();
            value = false;
        } else if let Some(flag) = word.to_str().and_then(|s| s.strip_prefix("--")) {
            value = command
                .get_arguments()
                .any(|a| a.get_long() == Some(flag) && a.get_action().takes_values());
        }
    }
    for name in ["act", "preflight"] {
        let forms = FORMS
            .iter()
            .map(|&(verb, form)| PossibleValue::new(verb).help(form));
        command = command.mut_subcommand(name, |c| {
            c.mut_arg("step", |a| a.value_parser(PossibleValuesParser::new(forms)))
        });
    }
    for (verb, field) in [("find", "role"), ("act", "until_role")] {
        command = command.mut_subcommand(verb, |c| {
            c.mut_arg(field, |a| {
                a.add(ArgValueCandidates::new(|| {
                    COMMON_ROLES
                        .iter()
                        .map(|&role| CompletionCandidate::new(role))
                        .collect::<Vec<_>>()
                }))
            })
        });
    }
    if let Some(profile) = profile {
        let workspaces = workspace_ids(profile.clone(), false);
        command = command
            .mut_arg("profile", |a| a.add(profile_ids(false)))
            .mut_arg("workspace", |a| a.add(workspaces.clone()))
            .mut_subcommand("profile", |c| {
                c.mut_subcommand("delete", |c| c.mut_arg("id", |a| a.add(profile_ids(true))))
            })
            .mut_subcommand("workspace", |mut c| {
                for sub in ["open", "close"] {
                    c = c.mut_subcommand(sub, |c| c.mut_arg("id", |a| a.add(workspaces.clone())));
                }
                c.mut_subcommand("delete", |c| {
                    c.mut_arg("id", |a| a.add(workspace_ids(profile, true)))
                })
            });
    }
    command
}

fn profile_ids(named_only: bool) -> ArgValueCandidates {
    ArgValueCandidates::new(move || {
        profiles::list()
            .unwrap_or_default()
            .into_iter()
            .filter(|id| !named_only || id != profiles::DEFAULT)
            .map(CompletionCandidate::new)
            .collect::<Vec<_>>()
    })
}

fn workspace_ids(profile: String, named_only: bool) -> ArgValueCandidates {
    ArgValueCandidates::new(move || {
        Profile::existing(&profile)
            .and_then(|p| Catalog::read(&p.data))
            .map_or_else(
                |_| Vec::new(),
                |catalog| {
                    catalog
                        .workspaces
                        .into_iter()
                        .filter(|w| !named_only || !w.id.is_default())
                        .map(|w| CompletionCandidate::new(w.id.to_string()))
                        .collect::<Vec<_>>()
                },
            )
    })
}

fn selected_profile(words: &[OsString]) -> Option<String> {
    if [
        "BUDEUL_BROWSER_SOCKET",
        "BUDEUL_BROWSER_TCP",
        "BUDEUL_BROWSER_RUN_DIR",
    ]
    .iter()
    .any(|key| env::var_os(key).is_some())
    {
        return None;
    }
    let mut profile =
        env::var_os("BUDEUL_BROWSER_PROFILE").unwrap_or_else(|| profiles::DEFAULT.into());
    let mut iter = words.iter().skip(1);
    while let Some(word) = iter.next() {
        let Some(word) = word.to_str() else { continue };
        match word.split_once('=').unwrap_or((word, "")).0 {
            "--socket" | "--tcp" | "--run-dir" => return None,
            "--profile" => {
                profile = if let Some(value) = word.strip_prefix("--profile=") {
                    value.into()
                } else {
                    iter.next()?.clone()
                };
            }
            "--" => break,
            _ => {}
        }
    }
    profile.into_string().ok()
}

/// No flags or additional verbs are valid after the first step word.
fn step_tail(prefix: &[OsString]) -> Option<Command> {
    let step = match Cli::try_parse_from(prefix).ok()?.command {
        crate::args::Command::Act(action) => action.step,
        crate::args::Command::Preflight(action) => action.step,
        _ => return None,
    };
    let command = Command::new(BIN).disable_help_flag(true);
    let (verb, args) = step.split_first()?;
    let options: &[&str] = match (verb.as_str(), args) {
        ("tab", []) => &["new", "focus", "close"],
        ("scroll", []) => &["top", "bottom", "by"],
        ("scroll", [target]) if target != "by" => &["in"],
        ("scroll", [by, pixels]) if by == "by" && pixels.parse::<i64>().is_ok() => &["in"],
        ("wait", []) => &["text", "gone", "--role", "--name"],
        ("dialog", []) => &["accept", "dismiss"],
        ("diagnostics", []) => nb_api::tools::DiagnosticOp::NAMES,
        _ => return Some(command),
    };
    Some(
        command.arg(
            Arg::new("operation")
                .num_args(1..)
                .value_parser(PossibleValuesParser::new(options.iter().copied())),
        ),
    )
}
