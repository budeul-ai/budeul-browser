//! The `Runtime` domain.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::{Empty, protocol};

/// Lets a target that `Target.setAutoAttach` paused at its start run.
#[derive(Debug, Default, Serialize)]
pub struct RunIfWaitingForDebugger {}
protocol!(command RunIfWaitingForDebugger = "Runtime.runIfWaitingForDebugger" => Empty);

/// Reports the session's JavaScript worlds as they come and go. Bindings reach new worlds only
/// while this is on.
#[derive(Debug, Default, Serialize)]
pub struct Enable {}
protocol!(command Enable = "Runtime.enable" => Empty);

/// A JavaScript world of a frame: the page's own, or an isolated one with a name.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionContextCreated<'a> {
    #[serde(borrow)]
    pub context: ExecutionContextDescription<'a>,
}
protocol!(event ExecutionContextCreated<'a> = "Runtime.executionContextCreated");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionContextDescription<'a> {
    pub id: ExecutionContextId,
    /// Empty for the page's own world; the world's name for an isolated one.
    #[serde(borrow, default)]
    pub name: Cow<'a, str>,
    #[serde(borrow)]
    pub aux_data: Option<ContextAuxData<'a>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextAuxData<'a> {
    pub frame_id: Option<&'a str>,
    #[serde(default)]
    pub is_default: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionContextDestroyed {
    pub execution_context_id: ExecutionContextId,
}
protocol!(event ExecutionContextDestroyed = "Runtime.executionContextDestroyed");

/// Gives scripts in the worlds named `execution_context_name` a function `name(text)`; each
/// call arrives as [`BindingCalled`]. It reaches worlds created later only while
/// [`Enable`] is on.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddBinding<'a> {
    pub name: &'a str,
    pub execution_context_name: &'a str,
}
protocol!(command AddBinding<'_> = "Runtime.addBinding" => Empty);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BindingCalled<'a> {
    pub name: &'a str,
    pub execution_context_id: Option<ExecutionContextId>,
    #[serde(borrow)]
    pub payload: Cow<'a, str>,
}
protocol!(event BindingCalled<'a> = "Runtime.bindingCalled");

pub type ExecutionContextId = i64;

/// Runs `function_declaration` with `this` set to the object `object_id`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallFunctionOn<'a> {
    pub function_declaration: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_id: Option<&'a str>,
    /// Without an object: the world to run in, with `this` its global object.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_context_id: Option<ExecutionContextId>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    pub arguments: &'a [CallArgument<'a>],
    /// The result as JSON instead of a handle.
    pub return_by_value: bool,
    pub await_promise: bool,
    /// Handles the call creates are released together with this group.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_group: Option<&'a str>,
}

/// An argument: a JSON value, or an object the browser holds.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CallArgument<'a> {
    Value(serde_json::Value),
    ObjectId(&'a str),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Evaluated {
    pub result: RemoteObject,
    pub exception_details: Option<ExceptionDetails>,
}
protocol!(command CallFunctionOn<'_> = "Runtime.callFunctionOn" => Evaluated);

/// A value from the page: JSON when it was asked for by value, else a handle.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteObject {
    pub value: Option<Box<RawValue>>,
    pub object_id: Option<String>,
    /// `node` for a DOM node, `null` for null.
    pub subtype: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExceptionDetails {
    pub text: String,
    pub exception: Option<ExceptionObject>,
}

#[derive(Debug, Deserialize)]
pub struct ExceptionObject {
    pub description: Option<String>,
}

/// Lets the page collect the objects a group of handles kept alive.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseObjectGroup<'a> {
    pub object_group: &'a str,
}
protocol!(command ReleaseObjectGroup<'_> = "Runtime.releaseObjectGroup" => Empty);
