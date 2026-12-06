//! The `Browser` domain.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use super::{Empty, protocol};

#[derive(Debug, Default, Serialize)]
pub struct GetVersion {}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub protocol_version: String,
    /// For example `Chrome/156.0.8078.114`.
    pub product: String,
    pub revision: String,
    pub user_agent: String,
    pub js_version: String,
}
protocol!(command GetVersion = "Browser.getVersion" => Version);

/// The native window containing this target, from the browser process even if
/// the renderer is paused during auto-attach.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GetWindowForTarget<'a> {
    pub target_id: &'a str,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetWindow {
    pub window_id: i64,
}
protocol!(command GetWindowForTarget<'_> = "Browser.getWindowForTarget" => TargetWindow);

/// Closes the browser the way a person quitting it would: profile data is written out first.
#[derive(Debug, Default, Serialize)]
pub struct Close {}
protocol!(command Close = "Browser.close" => Empty);

/// Where downloads go, and whether the browser reports them.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetDownloadBehavior<'a> {
    /// `allow` keeps the file name the page suggests.
    pub behavior: &'a str,
    pub download_path: &'a str,
    pub events_enabled: bool,
}
protocol!(command SetDownloadBehavior<'_> = "Browser.setDownloadBehavior" => Empty);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadWillBegin<'a> {
    pub frame_id: &'a str,
    #[serde(borrow)]
    pub suggested_filename: Cow<'a, str>,
}
protocol!(event DownloadWillBegin<'a> = "Browser.downloadWillBegin");
