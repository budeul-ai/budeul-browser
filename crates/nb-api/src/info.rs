//! `GET /healthz` and `GET /v1/info`.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserStatus {
    /// Not connected yet: the display or Chromium is starting.
    Starting,
    Running,
    /// Chromium exited and is about to be started again.
    Restarting,
    Stopping,
}

impl fmt::Display for BrowserStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            BrowserStatus::Starting => "starting",
            BrowserStatus::Running => "running",
            BrowserStatus::Restarting => "restarting",
            BrowserStatus::Stopping => "stopping",
        })
    }
}

/// `GET /healthz`: answers as soon as the daemon serves, on every listener, without a token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthResponse {
    pub ok: bool,
    pub browser: BrowserStatus,
}

/// `GET /v1/info`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InfoResponse {
    pub daemon: DaemonInfo,
    pub browser: BrowserInfo,
    pub screen: Screen,
    /// The browser's interface language, such as `ko`.
    pub language: String,
    /// The IANA time zone the browser runs in, such as `Asia/Seoul`.
    pub time_zone: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonInfo {
    pub version: String,
    pub uptime_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserInfo {
    pub status: BrowserStatus,
    /// What `Browser.getVersion` said; absent until the browser first answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<BrowserVersion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// Since this browser process answered its first command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uptime_ms: Option<u64>,
    /// How often the browser was started again after it exited on its own.
    pub restarts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserVersion {
    /// For example `Chrome/156.0.8078.114`.
    pub product: String,
    pub protocol_version: String,
    pub revision: String,
    pub user_agent: String,
    pub js_version: String,
}

/// The size of the virtual display and the browser window, in pixels: `1280x800`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screen {
    pub width: u32,
    pub height: u32,
}

impl fmt::Display for Screen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

impl FromStr for Screen {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let size = |part: &str| {
            part.parse::<u32>()
                .ok()
                .filter(|n| (320..=7_680).contains(n))
        };
        text.split_once('x')
            .and_then(|(width, height)| {
                Some(Screen {
                    width: size(width)?,
                    height: size(height)?,
                })
            })
            .ok_or_else(|| {
                format!("`{text}` is not a screen size such as 1280x800 (320 to 7680 per side)")
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_screen_sizes() {
        assert_eq!(
            "1280x800".parse(),
            Ok(Screen {
                width: 1280,
                height: 800
            })
        );
        for bad in [
            "1280",
            "1280x",
            "x800",
            "1280X800",
            "0x0",
            "100000x800",
            "-1x800",
        ] {
            assert!(bad.parse::<Screen>().is_err(), "{bad}");
        }
    }

    #[test]
    fn info_without_a_browser_leaves_its_fields_out() {
        let info = InfoResponse {
            daemon: DaemonInfo {
                version: "0.1.0".to_owned(),
                uptime_ms: 5,
            },
            browser: BrowserInfo {
                status: BrowserStatus::Starting,
                version: None,
                pid: None,
                uptime_ms: None,
                restarts: 0,
            },
            screen: Screen {
                width: 1280,
                height: 800,
            },
            language: "ko".to_owned(),
            time_zone: "Asia/Seoul".to_owned(),
        };
        let json = serde_json::to_value(&info).unwrap();
        assert_eq!(
            json["browser"],
            serde_json::json!({"status": "starting", "restarts": 0})
        );
        assert_eq!(
            json["screen"],
            serde_json::json!({"width": 1280, "height": 800})
        );
        assert_eq!(serde_json::from_value::<InfoResponse>(json).unwrap(), info);
    }
}
