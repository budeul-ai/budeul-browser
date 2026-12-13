//! The `Input` domain: input as the browser gets it from a person's devices.

use serde::Serialize;

use super::{Empty, protocol};

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum MouseEventType {
    MouseMoved,
    MousePressed,
    MouseReleased,
    /// Chromium requires both deltas, including the stationary axis on a one-axis wheel.
    MouseWheel {
        delta_x: f64,
        delta_y: f64,
    },
}

/// Coordinates are CSS pixels in the viewport of the session's root frame.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchMouseEvent {
    #[serde(flatten)]
    pub kind: MouseEventType,
    pub x: f64,
    pub y: f64,
    /// `left` or `none`.
    pub button: &'static str,
    /// The buttons held down during the event, as a bit mask: 1 is the left one.
    pub buttons: u8,
    pub click_count: u8,
}
protocol!(command DispatchMouseEvent = "Input.dispatchMouseEvent" => Empty);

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

#[cfg(test)]
mod tests {
    use super::{DispatchMouseEvent, MouseEventType};
    use serde_json::json;

    #[test]
    fn only_wheel_events_include_deltas_even_when_both_are_zero() {
        let params = |kind| {
            json!(DispatchMouseEvent {
                kind,
                x: 7.0,
                y: 9.0,
                button: "none",
                buttons: 0,
                click_count: 0,
            })
        };
        for (kind, name) in [
            (MouseEventType::MouseMoved, "mouseMoved"),
            (MouseEventType::MousePressed, "mousePressed"),
            (MouseEventType::MouseReleased, "mouseReleased"),
        ] {
            let message = params(kind);
            assert_eq!(message["type"], name);
            assert!(message.get("deltaX").is_none());
            assert!(message.get("deltaY").is_none());
        }
        for (delta_x, delta_y) in [(0.0, 0.0), (0.0, 42.5), (-4.0, 0.0), (3.25, -1.5)] {
            let message = params(MouseEventType::MouseWheel { delta_x, delta_y });
            assert_eq!(message["type"], "mouseWheel");
            assert_eq!(message["deltaX"], delta_x);
            assert_eq!(message["deltaY"], delta_y);
        }
    }
}
