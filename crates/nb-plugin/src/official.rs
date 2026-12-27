//! A small trust baseline, never a bundled copy of the plugin.
use nb_api::site::Site;
use serde::Deserialize;
use std::{collections::BTreeMap, sync::LazyLock};

pub(crate) const REPOSITORY: &str = "https://github.com/budeul-ai/budeul-browser-plugins.git";

#[derive(Deserialize)]
struct Release {
    baseline: String,
    #[serde(default)]
    previous: Vec<String>,
    legacy: String,
}

static OFFICIAL: LazyLock<BTreeMap<Site, Release>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../plugins/official.json"))
        .expect("official release digests")
});

pub(crate) fn legacy(site: Site, hash: &str) -> bool {
    OFFICIAL.get(&site).is_some_and(|v| v.legacy == hash)
}

pub(crate) fn trusted(site: Site, hash: &str) -> bool {
    OFFICIAL.get(&site).is_some_and(|v| {
        v.baseline == hash || v.legacy == hash || v.previous.iter().any(|d| d == hash)
    })
}
