//! The shape of what a caller sends, checked against the daemon's own types before this client
//! wraps it in a request. The daemon reads the whole request body at once, so its error for a
//! field it does not know ends "at line 1 column 108": a place in the body this client built, a
//! text the caller never wrote. Checked here, from the caller's own value, the error has no
//! position and an act's says which step. Act and find also use the argument checks shared
//! with the daemon; settings that depend on the running browser are checked there.

use crate::tools::{
    ActArgs, Arguments, ExtractArgs, FindArgs, RequestHelpArgs, SnapshotArgs, Step, Until,
};
use crate::{ApiError, ToolName};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// The arguments of a call of `tool`, as the daemon will read them.
pub fn arguments(tool: ToolName, arguments: &Value) -> Result<(), ApiError> {
    match tool {
        ToolName::Snapshot => typed::<SnapshotArgs>(arguments),
        ToolName::Act => act(arguments),
        ToolName::Find => FindArgs::deserialize(arguments)
            .map_err(|error| ApiError::invalid_argument(error.to_string()))?
            .check(),
        ToolName::Extract => typed::<ExtractArgs>(arguments),
        ToolName::RequestHelp => typed::<RequestHelpArgs>(arguments),
        ToolName::Plugin(_) if arguments.is_object() => Ok(()),
        ToolName::Plugin(_) => Err(ApiError::invalid_argument(
            "plugin arguments must be an object",
        )),
    }
}

/// An act's arguments: each step on its own first, so that the error names the step, then the
/// whole.
pub fn act(arguments: &Value) -> Result<(), ApiError> {
    validate_act(arguments).map_err(|mut error| {
        error.message.push_str(". 0 steps executed");
        error
    })
}

fn validate_act(arguments: &Value) -> Result<(), ApiError> {
    if let Some(steps) = arguments.get("steps").and_then(Value::as_array) {
        for (index, step) in steps.iter().enumerate() {
            Step::deserialize(step).map_err(|error| {
                let number = index + 1;
                let verb = step.get("do").and_then(Value::as_str);
                if verb == Some("upload") {
                    ApiError::invalid_argument(format!("step {number}: upload requires filename and content_base64 directly beside ref or role and name, no files array or paths"))
                } else if verb == Some("find") {
                    ApiError::invalid_argument(format!(
                        r#"step {number}: find is a separate tool. Call find with {{"text":"Search"}}"#
                    ))
                } else if verb == Some("diagnostics")
                    || verb.is_some_and(|op| crate::tools::DiagnosticOp::NAMES.contains(&op))
                    || (verb == Some("network") && step.get("latency_ms").is_some())
                {
                    ApiError::invalid_argument(format!(
                        r#"step {number}: use {{"do":"diagnostics","op":"reload_no_cache"}} or {{"do":"diagnostics","op":"reload_slow","latency_ms":300}} for one reload. The tab supplies the origin. For recording use op start, start_verbose, clear or stop"#
                    ))
                } else {
                    ApiError::invalid_argument(format!("step {number}: {error}"))
                }
            })?;
        }
    }
    if let Some(until) = arguments.get("until").filter(|value| !value.is_null())
        && (!until.is_object() || Until::deserialize(until).is_err())
    {
        return Err(ApiError::invalid_argument(Until::GUIDANCE));
    }
    ActArgs::deserialize(arguments)
        .map_err(|error| ApiError::invalid_argument(error.to_string()))?
        .check()
}

/// `value` read as a `T`; the error is serde's, which has no position when read from a value.
pub fn typed<T: DeserializeOwned>(value: &Value) -> Result<(), ApiError> {
    T::deserialize(value)
        .map(drop)
        .map_err(|error| ApiError::invalid_argument(error.to_string()))
}

#[cfg(test)]
mod tests {
    use crate::control::ApprovalRequest;
    use serde_json::json;

    use super::*;

    fn refused(tool: ToolName, value: &Value) -> String {
        arguments(tool, value).unwrap_err().to_string()
    }

    #[test]
    fn an_unknown_field_of_a_step_names_the_step_and_no_position() {
        let steps =
            json!({"steps": [{"do": "wait", "ms": 10}, {"do": "dialog", "action": "accept"}]});
        let text = refused(ToolName::Act, &steps);
        assert_eq!(
            text,
            "invalid_argument: step 2: unknown field `action`, expected `op` or `text`. 0 steps executed. The \
             arguments are not valid; fix what the message names and call again."
        );
        assert!(!text.contains("line") && !text.contains("column"), "{text}");
    }

    #[test]
    fn steps_and_arguments_that_are_not_known_are_refused_without_a_position() {
        for (tool, value, says) in [
            (
                ToolName::Act,
                json!({"steps": [{"do": "jump"}]}),
                "step 1: unknown variant `jump`",
            ),
            (
                ToolName::Act,
                json!({"steps": [{"ref": "e1"}]}),
                "step 1: missing field `do`",
            ),
            (
                ToolName::Act,
                json!({"steps": [], "stepz": 1}),
                "unknown field `stepz`",
            ),
            (
                ToolName::Act,
                json!({"steps": "click e1"}),
                "invalid type: string",
            ),
            (
                ToolName::Snapshot,
                json!({"mode": "everything"}),
                "unknown variant `everything`",
            ),
            (ToolName::Find, json!({"txt": "a"}), "unknown field `txt`"),
            (
                ToolName::Extract,
                json!({"what": "pictures"}),
                "unknown variant `pictures`",
            ),
            (
                ToolName::RequestHelp,
                json!({"reason": "sign_in"}),
                "missing field `message`",
            ),
        ] {
            let text = refused(tool, &value);
            assert!(text.starts_with("invalid_argument: "), "{value}: {text}");
            assert!(text.contains(says), "{value}: {text}");
            assert!(!text.contains(" at line "), "{value}: {text}");
        }
    }

    #[test]
    fn what_the_daemon_takes_passes() {
        for (tool, value) in [
            (ToolName::Snapshot, json!({})),
            (
                ToolName::Snapshot,
                json!({"mode": "full", "max_chars": 2000, "tab": "t2"}),
            ),
            (
                ToolName::Act,
                json!({"steps": [
                    {"do": "goto", "url": "https://example.com/"},
                    {"do": "click", "ref": "e12"},
                    {"do": "fill", "ref": "e7", "text": "홍길동"},
                    {"do": "press", "key": "Enter"},
                    {"do": "dialog", "op": "accept", "text": "네"},
                    {"do": "wait", "ms": 100}
                ], "until": {"text": "완료"}, "observe": "none", "approval": "nbt_0"}),
            ),
            (
                ToolName::Find,
                json!({"text": "제출", "role": "button", "limit": 5}),
            ),
            (ToolName::Extract, json!({"what": "table", "ref": "e40"})),
            (
                ToolName::RequestHelp,
                json!({"reason": "sign_in", "message": "로그인해 주세요"}),
            ),
        ] {
            assert_eq!(arguments(tool, &value), Ok(()), "{value}");
        }
    }

    #[test]
    fn a_rejected_batch_explains_how_to_fix_the_specific_call() {
        let steps = json!([{"do":"press","key":"Enter"}]);
        for (args, repair) in [
            (
                json!({"steps":[{"do":"reload_no_cache"}]}),
                r#"{"do":"diagnostics","op":"reload_no_cache"}"#,
            ),
            (
                json!({"steps":[{"do":"diagnostics","op":"reload_slow","latency_ms":400,"origin":"private text"}]}),
                r#"{"do":"diagnostics","op":"reload_slow","latency_ms":300}"#,
            ),
            (
                json!({"steps": steps, "until":"private text"}),
                r#"{"until":{"text":"Results"}}"#,
            ),
            (
                json!({"steps": steps, "until":{"gone":false}}),
                r#"{"until":{"text":"Results"}}"#,
            ),
            (
                json!({"steps": steps, "until":{"text":"Results","url":"*"}}),
                r#"{"until":{"text":"Results"}}"#,
            ),
            (
                json!({"steps":[{"do":"find", "text":"private text"}]}),
                r#"Call find with {"text":"Search"}"#,
            ),
            (
                json!({"steps":[], "tab":"t8"}),
                r#"call snapshot with {"tab":"t8"}"#,
            ),
            (json!({"steps":[]}), "call snapshot with {}"),
            (
                json!({"steps":[{"do":"tab","op":"focus"}]}),
                r#"{"do":"tab","op":"focus","id":"t2"}"#,
            ),
            (
                json!({"steps":[{"do":"scroll","to":"bottom","by":20}]}),
                r#"{"do":"scroll","to":"bottom"}"#,
            ),
        ] {
            let message = refused(ToolName::Act, &args);
            assert!(message.contains(repair), "{message}");
            assert!(message.contains("0 steps executed"), "{message}");
            assert!(!message.contains("private text"), "{message}");
        }
    }

    #[test]
    fn a_control_body_is_read_the_same_way() {
        let text = typed::<ApprovalRequest>(&json!({"approval_id": "1", "approved_by": "김철수"}))
            .unwrap_err()
            .to_string();
        assert!(text.contains("`1` is not an approval id"), "{text}");
        assert!(!text.contains(" at line "), "{text}");
    }
}
