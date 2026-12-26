//! The steps of `budeul-browser act`: one step in short words, JSON on the command line, or
//! JSON on stdin. The daemon checks the steps; this only shapes them.

use std::io::Read;

use serde_json::{Map, Value, json};

/// The short forms, as `act --help` lists them.
pub const FORMS: &[(&str, &str)] = &[
    ("goto", "goto URL"),
    ("click", "click REF  or  click --role ROLE --name NAME"),
    (
        "upload",
        "upload REF FILE  or  upload --role ROLE --name NAME FILE",
    ),
    ("pointer", "pointer SNAPSHOT_ID X Y [TO_X TO_Y]"),
    (
        "fill",
        "fill REF TEXT  or  fill --role ROLE --name NAME TEXT",
    ),
    ("type", "type TEXT"),
    ("press", "press KEY"),
    (
        "select",
        "select REF OPTION  or  select --role ROLE --name NAME OPTION",
    ),
    ("check", "check REF  or  check --role ROLE --name NAME"),
    (
        "uncheck",
        "uncheck REF  or  uncheck --role ROLE --name NAME",
    ),
    ("hover", "hover REF  or  hover --role ROLE --name NAME"),
    (
        "scroll",
        "scroll top|bottom|REF [in REF]  or  scroll by PIXELS [in REF]",
    ),
    ("back", "back"),
    ("forward", "forward"),
    ("reload", "reload"),
    (
        "diagnostics",
        "diagnostics start|start_verbose|clear|stop|reload_no_cache  or  diagnostics reload_slow [MS]",
    ),
    (
        "wait",
        "wait MS  or  wait text TEXT  or  wait gone REF  or  wait --role ROLE --name NAME",
    ),
    (
        "tab",
        "tab new [URL]  or  tab focus TAB  or  tab close [TAB]",
    ),
    ("dialog", "dialog accept [TEXT]  or  dialog dismiss"),
];

/// The `act` arguments the words give: an object with `steps`, and anything else a full JSON
/// argument object carried. `stdin` is read only for `-`, or when there are no words and stdin
/// is not a terminal.
pub fn arguments(
    words: &[String],
    stdin: &mut dyn Read,
    stdin_is_terminal: bool,
) -> Result<Map<String, Value>, String> {
    match words {
        [] if stdin_is_terminal => Err(
            "act needs a step, such as `act click e12`, JSON steps, or JSON on stdin".to_owned(),
        ),
        [] => from_stdin(stdin),
        [dash] if dash == "-" => from_stdin(stdin),
        [first, ..] if first.starts_with(['{', '[']) => {
            let values = words
                .iter()
                .map(|word| {
                    // Malformed input can contain cookie values and form data.
                    serde_json::from_str(word).map_err(|error| format!("step is not JSON: {error}"))
                })
                .collect::<Result<Vec<Value>, _>>()?;
            from_json(values)
        }
        words => {
            let mut arguments = Map::new();
            arguments.insert("steps".to_owned(), json!([short(words)?]));
            Ok(arguments)
        }
    }
}

fn from_stdin(stdin: &mut dyn Read) -> Result<Map<String, Value>, String> {
    let mut text = String::new();
    stdin
        .read_to_string(&mut text)
        .map_err(|error| format!("cannot read stdin: {error}"))?;
    let value =
        serde_json::from_str(&text).map_err(|error| format!("stdin is not JSON: {error}"))?;
    from_json(vec![value])
}

/// Steps from JSON values: a step object, an array of them, or one whole argument object.
fn from_json(values: Vec<Value>) -> Result<Map<String, Value>, String> {
    if let [Value::Object(whole)] = values.as_slice()
        && whole.contains_key("steps")
    {
        return Ok(whole.clone());
    }
    let mut steps = Vec::new();
    for value in values {
        match value {
            Value::Object(step) if step.contains_key("do") => steps.push(Value::Object(step)),
            Value::Array(items) => steps.extend(items),
            Value::Object(_) => {
                return Err(
                    "a JSON object is a step with \"do\", or the only argument, with \"steps\""
                        .to_owned(),
                );
            }
            other => return Err(format!("`{other}` is not a step")),
        }
    }
    let mut arguments = Map::new();
    arguments.insert("steps".to_owned(), Value::Array(steps));
    Ok(arguments)
}

fn upload(mut step: Value, path: &str) -> Result<Value, String> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use std::os::unix::fs::OpenOptionsExt;
    let path = std::path::Path::new(path);
    let name = path
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .ok_or("upload needs a filename")?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > 524_288 {
        return Err("expected a regular file up to 512 KiB".into());
    }
    let mut data = Vec::new();
    file.take(524_289)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() > 524_288 {
        return Err("upload exceeds 512 KiB".into());
    }
    step["filename"] = json!(name);
    step["content_base64"] = json!(STANDARD.encode(data));
    Ok(step)
}

fn pointer(id: &str, x: &str, y: &str, end: &[&str]) -> Result<Value, String> {
    let pixel = |s: &str| s.parse::<u32>().map_err(|_| usage("pointer"));
    let mut step = json!({"do":"pointer","snapshot_id":id,"x":pixel(x)?,"y":pixel(y)?});
    match end {
        [] => {}
        [u, v] => step["to"] = json!([pixel(u)?, pixel(v)?]),
        _ => return Err(usage("pointer")),
    }
    Ok(step)
}

/// One step from its short form.
fn short(words: &[String]) -> Result<Value, String> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    if let [
        verb @ ("click" | "upload" | "fill" | "select" | "check" | "uncheck" | "hover" | "wait"),
        "--role" | "--name",
        ..,
    ] = words.as_slice()
    {
        let (role, name, tail) = match &words[1..] {
            ["--role", role, "--name", name, rest @ ..]
            | ["--name", name, "--role", role, rest @ ..] => (*role, *name, rest),
            _ => return Err(usage(verb)),
        };
        let mut step = json!({"do": verb, "role": role, "name": name});
        match (*verb, tail) {
            ("upload", [path]) => return upload(step, path),
            ("fill", [text]) => step["text"] = json!(text),
            ("select", [option]) => step["option"] = json!(option),
            ("check" | "uncheck", []) => {
                step["do"] = json!("check");
                step["checked"] = json!(*verb == "check");
            }
            ("click" | "hover" | "wait", []) => {}
            _ => return Err(usage(verb)),
        }
        return Ok(step);
    }
    let step = match words.as_slice() {
        ["upload", reference, path] => return upload(json!({"do":"upload","ref":reference}), path),
        ["pointer", id, x, y, tail @ ..] => return pointer(id, x, y, tail),
        ["goto", url] => json!({"do": "goto", "url": url}),
        [verb @ ("click" | "hover"), target] => json!({"do": verb, "ref": target}),
        ["fill", target, text] => json!({"do": "fill", "ref": target, "text": text}),
        ["type", text] => json!({"do": "type", "text": text}),
        ["press", key] => json!({"do": "press", "key": key}),
        ["select", target, option] => json!({"do": "select", "ref": target, "option": option}),
        ["check", target] => json!({"do": "check", "ref": target, "checked": true}),
        ["uncheck", target] => json!({"do": "check", "ref": target, "checked": false}),
        ["scroll", rest @ ..] => scroll(rest)?,
        [verb @ ("back" | "forward" | "reload")] => json!({"do": verb}),
        ["diagnostics", op] if nb_api::tools::DiagnosticOp::NAMES.contains(op) => {
            json!({"do": "diagnostics", "op": op})
        }
        ["diagnostics", "reload_slow", ms] => {
            json!({"do":"diagnostics","op":"reload_slow","latency_ms":number::<u16>(ms)?})
        }
        ["wait", "text", text] => json!({"do": "wait", "text": text}),
        ["wait", "gone", target] => json!({"do": "wait", "gone": target}),
        ["wait", ms] => json!({"do": "wait", "ms": number::<u64>(ms)?}),
        ["tab", "new"] => json!({"do": "tab", "op": "new"}),
        ["tab", "new", url] => json!({"do": "tab", "op": "new", "url": url}),
        ["tab", "focus", id] => json!({"do": "tab", "op": "focus", "id": id}),
        ["tab", "close"] => json!({"do": "tab", "op": "close"}),
        ["tab", "close", id] => json!({"do": "tab", "op": "close", "id": id}),
        ["dialog", "accept"] => json!({"do": "dialog", "op": "accept"}),
        ["dialog", "accept", text] => json!({"do": "dialog", "op": "accept", "text": text}),
        ["dialog", "dismiss"] => json!({"do": "dialog", "op": "dismiss"}),
        [verb, ..] => return Err(usage(verb)),
        [] => return Err(usage("")),
    };
    Ok(step)
}

fn scroll(words: &[&str]) -> Result<Value, String> {
    let (words, within) = match words {
        [head @ .., "in", target] => (head, Some(*target)),
        _ => (words, None),
    };
    let mut step = match words {
        ["by", pixels] => json!({"do": "scroll", "by": number::<i64>(pixels)?}),
        [to] => json!({"do": "scroll", "to": to}),
        _ => return Err(usage("scroll")),
    };
    if let Some(target) = within {
        step["ref"] = json!(target);
    }
    Ok(step)
}

fn number<T: std::str::FromStr>(word: &str) -> Result<T, String> {
    word.parse()
        .map_err(|_| format!("`{word}` is not a whole number"))
}

fn usage(verb: &str) -> String {
    if let Some((_, form)) = FORMS.iter().find(|(name, _)| *name == verb) {
        format!("usage: act {form} (quote a text that has spaces)")
    } else {
        let verbs: Vec<&str> = FORMS.iter().map(|(name, _)| *name).collect();
        format!(
            "`{verb}` is not a step; the steps are {}, or JSON",
            verbs.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &[&str]) -> Vec<String> {
        text.iter().map(|word| (*word).to_owned()).collect()
    }

    fn one(text: &[&str]) -> Value {
        let arguments = arguments(&words(text), &mut std::io::empty(), true).unwrap();
        assert_eq!(arguments.len(), 1, "{arguments:?}");
        let steps = arguments["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 1);
        steps[0].clone()
    }

    #[test]
    fn named_steps_use_the_same_wire_shape_as_mcp() {
        for verb in ["click", "hover", "check", "uncheck", "fill", "select"] {
            let mut args = vec![verb, "--role", "button", "--name", "상품 선택"];
            if matches!(verb, "fill" | "select") {
                args.push("-5");
            }
            let mut expected = json!({"do":verb,"role":"button","name":"상품 선택"});
            match verb {
                "check" | "uncheck" => {
                    expected["do"] = json!("check");
                    expected["checked"] = json!(verb == "check");
                }
                "select" => expected["option"] = json!("-5"),
                "fill" => expected["text"] = json!("-5"),
                _ => {}
            }
            assert_eq!(one(&args), expected);
            args[1..5].rotate_left(2);
            assert_eq!(one(&args), expected);
        }
        assert!(short(&words(&["click", "--name", "검색"])).is_err());
        assert!(
            short(&words(&[
                "click", "e1", "--role", "button", "--name", "검색"
            ]))
            .is_err()
        );
    }

    #[test]
    fn pointer_requires_whole_pixel_pairs() {
        assert_eq!(
            one(&["pointer", "s1", "10", "20"]),
            json!({"do":"pointer","snapshot_id":"s1","x":10,"y":20})
        );
        assert_eq!(
            one(&["pointer", "s2", "1", "2", "10", "20"])["to"],
            json!([10, 20])
        );
        assert!(short(&words(&["pointer", "s2", "1", "2", "3"])).is_err());
        assert!(short(&words(&["pointer", "s2", "-1", "2"])).is_err());
    }

    #[test]
    fn short_forms_become_steps() {
        let cases = [
            (
                vec!["goto", "http://127.0.0.1:18080/"],
                json!({"do": "goto", "url": "http://127.0.0.1:18080/"}),
            ),
            (vec!["click", "e12"], json!({"do": "click", "ref": "e12"})),
            (vec!["hover", "e3"], json!({"do": "hover", "ref": "e3"})),
            (
                vec!["fill", "e7", "홍 길동"],
                json!({"do": "fill", "ref": "e7", "text": "홍 길동"}),
            ),
            (
                vec!["fill", "e7", "-5"],
                json!({"do": "fill", "ref": "e7", "text": "-5"}),
            ),
            (vec!["type", "서울"], json!({"do": "type", "text": "서울"})),
            (
                vec!["press", "Enter"],
                json!({"do": "press", "key": "Enter"}),
            ),
            (
                vec!["select", "e8", "부산"],
                json!({"do": "select", "ref": "e8", "option": "부산"}),
            ),
            (
                vec!["check", "e9"],
                json!({"do": "check", "ref": "e9", "checked": true}),
            ),
            (
                vec!["uncheck", "e9"],
                json!({"do": "check", "ref": "e9", "checked": false}),
            ),
            (
                vec!["scroll", "bottom"],
                json!({"do": "scroll", "to": "bottom"}),
            ),
            (vec!["scroll", "e40"], json!({"do": "scroll", "to": "e40"})),
            (
                vec!["scroll", "by", "-300"],
                json!({"do": "scroll", "by": -300}),
            ),
            (
                vec!["scroll", "bottom", "in", "e5"],
                json!({"do": "scroll", "to": "bottom", "ref": "e5"}),
            ),
            (
                vec!["scroll", "by", "90", "in", "e5"],
                json!({"do": "scroll", "by": 90, "ref": "e5"}),
            ),
            (vec!["back"], json!({"do": "back"})),
            (vec!["forward"], json!({"do": "forward"})),
            (vec!["reload"], json!({"do": "reload"})),
            (vec!["wait", "500"], json!({"do": "wait", "ms": 500})),
            (
                vec!["wait", "text", "결과 3건"],
                json!({"do": "wait", "text": "결과 3건"}),
            ),
            (
                vec!["wait", "gone", "e4"],
                json!({"do": "wait", "gone": "e4"}),
            ),
            (vec!["tab", "new"], json!({"do": "tab", "op": "new"})),
            (
                vec!["tab", "new", "http://x.test/"],
                json!({"do": "tab", "op": "new", "url": "http://x.test/"}),
            ),
            (
                vec!["tab", "focus", "t2"],
                json!({"do": "tab", "op": "focus", "id": "t2"}),
            ),
            (vec!["tab", "close"], json!({"do": "tab", "op": "close"})),
            (
                vec!["tab", "close", "t3"],
                json!({"do": "tab", "op": "close", "id": "t3"}),
            ),
            (
                vec!["dialog", "accept"],
                json!({"do": "dialog", "op": "accept"}),
            ),
            (
                vec!["dialog", "accept", "김버들"],
                json!({"do": "dialog", "op": "accept", "text": "김버들"}),
            ),
            (
                vec!["dialog", "dismiss"],
                json!({"do": "dialog", "op": "dismiss"}),
            ),
        ];
        for (text, step) in cases {
            assert_eq!(one(&text), step, "{text:?}");
        }
    }

    #[test]
    fn diagnostic_steps_accept_latency_only_for_a_slow_reload() {
        for op in nb_api::tools::DiagnosticOp::NAMES {
            assert_eq!(
                one(&["diagnostics", op]),
                json!({"do":"diagnostics","op":op})
            );
        }
        assert_eq!(
            one(&["diagnostics", "reload_slow", "350"]),
            json!({"do":"diagnostics","op":"reload_slow","latency_ms":350})
        );
        assert!(short(&words(&["diagnostics", "start", "350"])).is_err());
        assert!(short(&words(&["diagnostics", "reload_slow", "fast"])).is_err());
    }

    #[test]
    fn wrong_short_forms_say_the_right_form() {
        for (text, message) in [
            (
                vec!["fill", "e7", "two", "words"],
                "usage: act fill REF TEXT",
            ),
            (vec!["click"], "usage: act click REF"),
            (vec!["scroll", "by", "x"], "`x` is not a whole number"),
            (vec!["wait", "soon"], "`soon` is not a whole number"),
            (vec!["tab", "split"], "usage: act tab new [URL]"),
            (
                vec!["diagnostics", "whatever"],
                "usage: act diagnostics start",
            ),
            (
                vec!["fly", "e1"],
                "`fly` is not a step; the steps are goto, click",
            ),
        ] {
            let error = arguments(&words(&text), &mut std::io::empty(), true).unwrap_err();
            assert!(error.starts_with(message), "{text:?}: {error}");
        }
        let error = arguments(&[], &mut std::io::empty(), true).unwrap_err();
        assert!(error.contains("act needs a step"), "{error}");
    }

    #[test]
    fn json_steps_come_from_arguments_or_stdin() {
        let joined = arguments(
            &words(&[
                r#"{"do":"fill","ref":"e1","text":"a"}"#,
                r#"[{"do":"press","key":"Enter"}]"#,
            ]),
            &mut std::io::empty(),
            true,
        )
        .unwrap();
        assert_eq!(
            Value::Object(joined),
            json!({"steps": [
                {"do": "fill", "ref": "e1", "text": "a"},
                {"do": "press", "key": "Enter"}
            ]})
        );
        let whole = r#"{"steps":[{"do":"back"}],"until":{"text":"x"},"observe":"none"}"#;
        for (given, terminal) in [(vec!["-"], true), (vec![], false)] {
            let read = arguments(&words(&given), &mut whole.as_bytes(), terminal).unwrap();
            assert_eq!(
                Value::Object(read),
                serde_json::from_str::<Value>(whole).unwrap()
            );
        }
        let error = arguments(&words(&["{nope"]), &mut std::io::empty(), true).unwrap_err();
        assert!(error.contains("is not JSON"), "{error}");
        let private = r#"[{"do":"cookie","value":"private-marker""#;
        let error = arguments(&words(&[private]), &mut std::io::empty(), true).unwrap_err();
        assert!(!error.contains("private-marker"));
        let error =
            arguments(&words(&[r#"{"url":"x"}"#]), &mut std::io::empty(), true).unwrap_err();
        assert!(error.contains("\"do\""), "{error}");
    }
}
