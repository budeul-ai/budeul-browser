//! One tab as a person sees and uses it from the conversation (design §8.9): what the input
//! area shows of it, and what the person does there.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::tools::OpenDialog;
use crate::{Secret, TabId};

/// The most characters one [`Act::Text`] carries.
pub const MAX_TEXT_CHARS: usize = 1_000;

/// What there is to see. `number` grows with every change.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Scene {
    pub number: u64,
    /// The origin of the page, as the browser says it and not the page.
    pub site: String,
    pub tabs: Vec<SceneTab>,
    /// A dialog of the page. The picture does not have it, and the page waits for its answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dialog: Option<OpenDialog>,
    /// The entries of the drop-down list the person opened, which the picture does not have.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<SceneItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<Picture>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SceneTab {
    pub id: TabId,
    pub title: String,
    pub shown: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneItem {
    pub text: String,
    pub disabled: bool,
    pub selected: bool,
}

/// The tab as it is drawn. `width` and `height` are CSS pixels, which [`Act`] counts in too.
#[derive(Clone, Serialize)]
pub struct Picture {
    /// Another number, another picture.
    pub number: u64,
    pub width: f64,
    pub height: f64,
    #[serde(skip)]
    pub jpeg: Arc<Vec<u8>>,
}

/// Without the picture itself, which may show anything.
impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({})", self.number)
    }
}

/// One thing a person does. There is no address to type, no shortcut and no other button:
/// what the page and its links offer is all there is.
#[derive(Debug, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Act {
    Press {
        x: f64,
        y: f64,
        /// 2 for the second press of a double click.
        clicks: u8,
    },
    Move {
        x: f64,
        y: f64,
    },
    Release {
        x: f64,
        y: f64,
        clicks: u8,
    },
    Wheel {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
    },
    /// Finished text: what an input method composed is sent when it is done.
    Text {
        text: Secret,
    },
    Key {
        key: ViewKey,
        #[serde(default)]
        shift: bool,
    },
    /// The entry of [`Scene::items`].
    Choose {
        item: u16,
    },
    /// The answer to [`Scene::dialog`].
    Answer {
        accept: bool,
        #[serde(default)]
        text: Option<Secret>,
    },
    /// Another of [`Scene::tabs`].
    Tab {
        tab: TabId,
    },
}

impl Act {
    /// Whether it only looks around, which leaves the page as it was.
    #[must_use]
    pub fn looks(&self) -> bool {
        match self {
            Self::Move { .. } | Self::Wheel { .. } | Self::Tab { .. } => true,
            Self::Press { .. }
            | Self::Release { .. }
            | Self::Text { .. }
            | Self::Key { .. }
            | Self::Choose { .. }
            | Self::Answer { .. } => false,
        }
    }
}

/// The keys a person may send beside text.
#[derive(Debug, Clone, Copy, Deserialize)]
pub enum ViewKey {
    Enter,
    Tab,
    Backspace,
    Delete,
    Escape,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Home,
    End,
    PageUp,
    PageDown,
}

impl ViewKey {
    /// The DOM's name of the key.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Enter => "Enter",
            Self::Tab => "Tab",
            Self::Backspace => "Backspace",
            Self::Delete => "Delete",
            Self::Escape => "Escape",
            Self::ArrowUp => "ArrowUp",
            Self::ArrowDown => "ArrowDown",
            Self::ArrowLeft => "ArrowLeft",
            Self::ArrowRight => "ArrowRight",
            Self::Home => "Home",
            Self::End => "End",
            Self::PageUp => "PageUp",
            Self::PageDown => "PageDown",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_page_sends_and_says_nothing_of_the_text() {
        let acts: Vec<Act> = serde_json::from_str(
            r#"[{"do":"press","x":1.5,"y":2,"clicks":1},{"do":"text","text":"나무아래"},
                {"do":"key","key":"Tab","shift":true},{"do":"choose","item":0},
                {"do":"answer","accept":true},{"do":"tab","tab":"t2"}]"#,
        )
        .unwrap();
        let shown = format!("{acts:?}");
        assert!(
            shown.contains("Text") && !shown.contains("나무아래"),
            "{shown}"
        );
        for wrong in [
            r#"{"do":"navigate","url":"https://example.com"}"#,
            r#"{"do":"key","key":"F12"}"#,
            r#"{"do":"key","key":"Tab","control":true}"#,
        ] {
            assert!(serde_json::from_str::<Act>(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_scene_describes_its_picture_without_it() {
        let scene = Scene {
            number: 4,
            site: "https://shop.example".to_owned(),
            picture: Some(Picture {
                number: 2,
                width: 1280.0,
                height: 713.0,
                jpeg: Arc::new(vec![1, 2, 3]),
            }),
            ..Scene::default()
        };
        let json = serde_json::to_value(&scene).unwrap();
        assert_eq!(
            json["picture"],
            serde_json::json!({"number": 2, "width": 1280.0, "height": 713.0})
        );
        assert!(json.get("dialog").is_none() && !format!("{scene:?}").contains("[1"));
    }
}
