//! Small data language: no URLs supplied by callers, scripts, regexes or callbacks.
use crate::invalid;
use nb_api::site::Site;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use url::Url;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub id: Site,
    pub version: String,
    pub engine_api: u32,
    pub start: String,
    #[serde(default)]
    pub landing_paths: Vec<String>,
    pub search: Search,
    pub detail: Detail,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Search {
    pub binding: String,
    pub input_role: String,
    pub input_names: Vec<String>,
    pub origin: String,
    pub paths: Vec<String>,
    #[serde(default)]
    pub frame_title: Option<String>,
    #[serde(default)]
    pub heading_suffix: Option<String>,
    #[serde(default)]
    pub list_heading: Option<String>,
    pub query_key: String,
    #[serde(default)]
    pub product_label_suffix: Option<String>,
    #[serde(default)]
    pub seller_badges: Vec<String>,
    pub ad_labels: Vec<String>,
    pub empty_labels: Vec<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Detail {
    pub binding: String,
    pub origins: Vec<String>,
    pub paths: Vec<String>,
    #[serde(default)]
    pub frame_title: Option<String>,
    pub fields: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub brand_routes: Vec<BrandRoute>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BrandRoute {
    pub store: String,
    pub listing_seller: String,
    pub detail_seller: String,
    pub brand_names: Vec<String>,
}

fn validate_routes(p: &Package) -> bool {
    let mut seen = BTreeSet::new();
    let routes = &p.detail.brand_routes;
    if routes.is_empty() {
        return true;
    }
    p.id == Site::Navershopping
        && routes.len() <= 64
        && routes.iter().all(|route| {
            legal(&route.store)
                && route
                    .store
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                && legal(&route.listing_seller)
                && legal(&route.detail_seller)
                && labels(&route.brand_names)
                && route.brand_names.iter().all(|brand| {
                    brand.chars().count() >= 2 && brand.chars().all(char::is_alphabetic)
                })
                && seen.insert((&route.store, &route.listing_seller))
        })
}

pub(crate) fn version(v: &str) -> io::Result<[u32; 3]> {
    if v.split('.').count() != 3 {
        return Err(invalid("invalid stable version"));
    }
    let v: Vec<_> = v
        .split('.')
        .filter_map(|p| p.parse::<u32>().ok().filter(|n| n.to_string() == p))
        .collect();
    v.try_into().map_err(|_| invalid("invalid stable version"))
}

pub(crate) fn bundled(id: Site) -> &'static [u8] {
    match id {
        Site::Navermap => include_bytes!("../../../plugins/navermap.json"),
        Site::Navershopping => include_bytes!("../../../plugins/navershopping.json"),
    }
}

fn legal(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)
}
fn labels(items: &[String]) -> bool {
    (1..=24).contains(&items.len()) && items.iter().all(|s| legal(s))
}
fn path(s: &str) -> bool {
    s.starts_with('/')
        && s.len() <= 180
        && !s.contains("//")
        && !s.contains("..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
}

pub fn checked_url(raw: &str, loopback: bool) -> io::Result<Url> {
    let u = Url::parse(raw).map_err(|_| invalid("invalid plugin address"))?;
    if !u.username().is_empty()
        || u.password().is_some()
        || u.cannot_be_a_base()
        || u.host_str().is_none()
        || !(u.scheme() == "https"
            && u.port().is_none()
            && matches!(
                u.host_str(),
                Some(
                    "map.naver.com"
                        | "pcmap.place.naver.com"
                        | "shopping.naver.com"
                        | "search.shopping.naver.com"
                        | "smartstore.naver.com"
                        | "brand.naver.com"
                )
            )
            || loopback
                && u.scheme() == "http"
                && u.host_str() == Some("127.0.0.1")
                && u.port().is_some())
    {
        return Err(invalid("plugin origin denied"));
    }
    Ok(u)
}
impl Package {
    pub fn parse(bytes: &[u8], loopback: bool) -> io::Result<Self> {
        if bytes.len() > 64 * 1024 {
            return Err(invalid("oversized rules"));
        }
        let p: Self = serde_json::from_slice(bytes).map_err(|_| invalid("invalid site rules"))?;
        version(&p.version)?;
        let start = checked_url(&p.start, loopback)?;
        if start.query().is_some()
            || start.fragment().is_some()
            || !path(start.path())
            || p.engine_api != 1
        {
            return Err(invalid("incompatible site rules"));
        }
        let s = &p.search;
        let d = &p.detail;
        let mut origins = BTreeSet::new();
        for origin in std::iter::once(&s.origin).chain(&d.origins) {
            if checked_url(origin, loopback)?
                .origin()
                .ascii_serialization()
                != *origin
            {
                return Err(invalid("expected an exact origin"));
            }
            origins.insert(origin);
        }
        if origins
            .iter()
            .any(|v| v.starts_with("http:") != (start.scheme() == "http"))
            || (start.scheme() == "http"
                && origins
                    .iter()
                    .any(|v| v.as_str() != start.origin().ascii_serialization()))
        {
            return Err(invalid("mixed fixture and public origins"));
        }
        if p.landing_paths.len() > 8
            || !p.landing_paths.iter().all(|v| path(v))
            || !labels(&s.input_names)
            || !labels(&s.paths)
            || !labels(&s.ad_labels)
            || !labels(&d.paths)
            || !labels(&d.origins)
            || !s.paths.iter().all(|p| path(p))
            || !legal(&s.query_key)
            || !s
                .query_key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || !s.empty_labels.is_empty() && !labels(&s.empty_labels)
            || d.fields.values().any(|v| !labels(v))
        {
            return Err(invalid("invalid site field or path"));
        }
        let (ok, fields, store_count): (bool, &[&str], usize) = match p.id {
            Site::Navermap => (
                s.binding == "frame_query_new_document"
                    && d.binding == "place_path_frame_match"
                    && s.input_role == "combobox"
                    && s.frame_title.as_deref().is_some_and(legal)
                    && d.frame_title.as_deref().is_some_and(legal)
                    && s.heading_suffix.is_none()
                    && s.list_heading.is_none()
                    && s.product_label_suffix.is_none()
                    && s.seller_badges.is_empty(),
                &["address", "hours", "group_seating"],
                0,
            ),
            Site::Navershopping => (
                s.binding == "top_query_heading_new_document"
                    && d.binding == "product_path_seller_match"
                    && s.input_role == "textbox"
                    && s.heading_suffix.as_deref().is_some_and(legal)
                    && s.list_heading.as_deref().is_some_and(legal)
                    && s.product_label_suffix.as_deref().is_some_and(legal)
                    && labels(&s.seller_badges)
                    && s.frame_title.is_none()
                    && d.frame_title.is_none(),
                &["option", "shipping", "price", "sold_out", "in_stock"],
                1,
            ),
        };
        if !ok
            || !validate_routes(&p)
            || d.fields.len() != fields.len()
            || fields.iter().any(|f| !d.fields.contains_key(*f))
            || !d.paths.iter().all(|v| {
                v.split('/').filter(|s| *s == "{id}").count() == 1
                    && v.split('/').filter(|s| *s == "{store}").count() == store_count
                    && path(&v.replace("{id}", "1").replace("{store}", "store"))
            })
        {
            return Err(invalid("unknown binding, field, or path template"));
        }
        Ok(p)
    }

    pub(crate) fn expands(&self, prior: &Self) -> bool {
        self.start != prior.start
            || self
                .landing_paths
                .iter()
                .any(|s| !prior.landing_paths.contains(s))
            || self
                .detail
                .brand_routes
                .iter()
                .any(|r| !prior.detail.brand_routes.contains(r))
            || self.search.origin != prior.search.origin
            || self.search.query_key != prior.search.query_key
            || !self
                .search
                .paths
                .iter()
                .all(|p| prior.search.paths.contains(p))
            || !self
                .detail
                .origins
                .iter()
                .all(|v| prior.detail.origins.contains(v))
            || !self
                .detail
                .paths
                .iter()
                .all(|p| prior.detail.paths.contains(p))
            || !prior
                .search
                .ad_labels
                .iter()
                .all(|v| self.search.ad_labels.contains(v))
            || !self
                .search
                .empty_labels
                .iter()
                .all(|v| prior.search.empty_labels.contains(v))
    }
}
