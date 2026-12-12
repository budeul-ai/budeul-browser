//! Sizing the active desktop tab to fit the app's content view.

use serde::Serialize;

use super::{Empty, protocol};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetDeviceMetricsOverride {
    pub width: u32,
    pub height: u32,
    pub device_scale_factor: f64,
    pub mobile: bool,
}
protocol!(command SetDeviceMetricsOverride = "Emulation.setDeviceMetricsOverride" => Empty);
