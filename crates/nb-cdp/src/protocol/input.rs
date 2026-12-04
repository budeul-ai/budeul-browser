//! The `Input` domain: input as the browser gets it from a person's devices.

use serde::Serialize;

use super::{Empty, protocol};

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MouseEventType {
    MouseMoved,
    MousePressed,
    MouseReleased,
    MouseWheel,
}

/// Coordinates are CSS pixels in the viewport of the session's root frame.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchMouseEvent {
    #[serde(rename = "type")]
    pub kind: MouseEventType,
    pub x: f64,
    pub y: f64,
    /// `left` or `none`.
    pub button: &'static str,
    /// The buttons held down during the event, as a bit mask: 1 is the left one.
    pub buttons: u8,
    pub click_count: u8,
    #[serde(skip_serializing_if = "is_zero")]
    pub delta_x: f64,
    #[serde(skip_serializing_if = "is_zero")]
    pub delta_y: f64,
}
protocol!(command DispatchMouseEvent = "Input.dispatchMouseEvent" => Empty);

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "the signature serde calls"
)]
fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyEventType {
    /// A key press that produces `text`.
    KeyDown,
    /// A key press that produces no text, such as an arrow key.
    RawKeyDown,
    KeyUp,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchKeyEvent<'a> {
    #[serde(rename = "type")]
    pub kind: KeyEventType,
    /// Alt 1, Control 2, Meta 4, Shift 8.
    pub modifiers: u8,
    /// The DOM `key`, such as `Enter` or `a`.
    pub key: &'a str,
    /// The DOM `code`, such as `Enter` or `KeyA`.
    pub code: &'a str,
    pub windows_virtual_key_code: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<&'a str>,
}
protocol!(command DispatchKeyEvent<'_> = "Input.dispatchKeyEvent" => Empty);

/// Inserts text into the focused element the way an input method commits it.
#[derive(Debug, Serialize)]
pub struct InsertText<'a> {
    pub text: &'a str,
}
protocol!(command InsertText<'_> = "Input.insertText" => Empty);

/// Sets the text an input method is composing in the focused element.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImeSetComposition<'a> {
    pub text: &'a str,
    pub selection_start: i32,
    pub selection_end: i32,
}
protocol!(command ImeSetComposition<'_> = "Input.imeSetComposition" => Empty);
