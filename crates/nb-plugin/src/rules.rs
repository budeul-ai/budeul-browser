//! Small data language: no URLs supplied by callers, scripts, regexes or callbacks.
use crate::invalid;
use nb_api::site::{Binding, Site};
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
    #[serde(default)]
    pub login_origins: Vec<String>,
    pub search: Search,
    pub detail: Detail,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visit: Option<VisitRules>,
}

/// Only a verified menu tab can initiate a transition to this provider.
/// Product links supply evidence but are never activated.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OrderMenu {
    pub origin: String,
    pub menu_path: String,
    pub query_keys: Vec<String>,
    pub thumbnail: String,
    pub order_count: String,
    pub pickup: String,
    pub dine_in: String,
    pub channel_selector: String,
    pub pickup_notice: String,
    pub badges: Vec<String>,
}

impl OrderMenu {
    fn valid(&self) -> bool {
        let menu = &self.menu_path;

        let segment = |s: &str, key: &str| s.split('/').filter(|p| *p == key).count() == 1;
        segment(menu, "{id}")
            && segment(menu, "{store}")
            && path(&menu.replace("{id}", "1").replace("{store}", "2"))
            && labels(&self.query_keys)
            && self.query_keys.iter().all(|key| {
                key.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            })
            && self.pickup != self.dine_in
            && [
                &self.pickup,
                &self.dine_in,
                &self.channel_selector,
                &self.pickup_notice,
                &self.thumbnail,
                &self.order_count,
            ]
            .into_iter()
            .all(|v| legal(v) && v.trim() == v)
            && labels(&self.badges)
    }
}

/// Extension to a verified places binding. Directions stay on the map origin.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VisitRules {
    pub viewport_key: String,
    pub panel_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_menu: Option<OrderMenu>,
    pub menu_tab: String,
    pub menu_paths: Vec<String>,
    pub menu_badges: Vec<String>,
    pub menu_headings: Vec<String>,
    pub directions_path: String,
    pub directions_button: String,
    pub modes: String,
    pub walking_tab: String,
    pub start_field: String,
    pub end_field: String,
    pub place_option: String,
    pub station_category: String,
    pub station_suffix: String,
    pub recommended: String,
    pub route_detail: String,
    pub close_detail: String,
}

impl VisitRules {
    fn valid(&self) -> bool {
        self.viewport_key != self.panel_key
            && [&self.viewport_key, &self.panel_key].iter().all(|key| {
                legal(key) && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            })
            && labels(&self.menu_paths)
            && self.menu_paths.iter().all(|v| {
                v.split('/').filter(|s| *s == "{id}").count() == 1 && path(&v.replace("{id}", "1"))
            })
            && labels(&self.menu_badges)
            && labels(&self.menu_headings)
            && path(&self.directions_path)
            && !self.directions_path.ends_with('/')
            && self.start_field != self.end_field
            && [
                &self.menu_tab,
                &self.directions_button,
                &self.modes,
                &self.walking_tab,
                &self.start_field,
                &self.end_field,
                &self.place_option,
                &self.station_category,
                &self.station_suffix,
                &self.recommended,
                &self.route_detail,
                &self.close_detail,
            ]
            .into_iter()
            .all(|v| legal(v) && v.trim() == v)
    }
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Search {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll_limit: Option<u8>,
    pub binding: String,
    #[serde(default)]
    pub top_path: Option<String>,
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
    #[serde(default)]
    pub top_path: Option<String>,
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
    #[serde(default)]
    pub from_origin: String,
    #[serde(default)]
    pub from_store: String,
    #[serde(default)]
    pub to_origin: String,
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
    p.binding() == Binding::Products
        && routes.len() <= 64
        && routes.iter().all(|route| {
            p.detail.origins.contains(&route.from_origin)
                && p.detail.origins.contains(&route.to_origin)
                && legal(&route.from_store)
                && route
                    .from_store
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                && legal(&route.store)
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

pub(crate) fn legal(s: &str) -> bool {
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
        || raw.len() > 2048
        || raw
            .split_once("://")
            .is_some_and(|(_, tail)| tail.split('/').next().is_some_and(|a| a.contains('@')))
        || raw.contains('\\')
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
        || !(u.scheme() == "https" && !u.host_str().is_some_and(|h| h.contains('*'))
            || loopback
                && u.scheme() == "http"
                && u.host_str() == Some("127.0.0.1")
                && u.port().is_some())
    {
        return Err(invalid("plugin origin denied"));
    }
    Ok(u)
}
fn top_template(value: &str, detail: bool) -> bool {
    value.split('/').filter(|v| *v == "{query}").count() == 1
        && value.split('/').filter(|v| *v == "{id}").count() == usize::from(detail)
        && path(&value.replace("{query}", "q").replace("{id}", "1"))
}

impl Package {
    #[must_use]
    pub fn binding(&self) -> Binding {
        if self.search.binding == "frame_query_new_document" {
            Binding::Places
        } else {
            Binding::Products
        }
    }

    pub fn parse(bytes: &[u8], loopback: bool) -> io::Result<Self> {
        if bytes.len() > 64 * 1024 {
            return Err(invalid("oversized rules"));
        }
        let mut p: Self =
            serde_json::from_slice(bytes).map_err(|_| invalid("invalid site rules"))?;
        version(&p.version)?;
        let start = checked_url(&p.start, loopback)?;
        if start.query().is_some()
            || start.fragment().is_some()
            || !path(start.path())
            || !matches!((p.engine_api, &p.visit), (1, None) | (2, Some(_)) | (3, _))
            || p.search.scroll_limit.is_some_and(|v| !(1..=3).contains(&v))
            || (p.engine_api == 3)
                != (p.search.scroll_limit.is_some()
                    || p.visit.as_ref().is_some_and(|v| v.order_menu.is_some()))
        {
            return Err(invalid("incompatible site rules"));
        }
        // Previously installed v1 objects have no explicit container paths or route origins.
        // Only the exact former release bytes may use that compatibility layout.
        if crate::official::legacy(p.id, &crate::digest(bytes)) {
            if p.binding() == Binding::Places {
                p.search.top_path = Some(format!("{}/search/{{query}}", start.path()));
                p.detail.top_path = Some(format!("{}/search/{{query}}/place/{{id}}", start.path()));
            } else if let [to, from] = p.detail.origins.as_slice() {
                for route in &mut p.detail.brand_routes {
                    route.from_origin.clone_from(from);
                    route.to_origin.clone_from(to);
                    route.from_store = "main".into();
                }
            }
        }
        if p.login_origins.len() > 8
            || p.login_origins.iter().any(|s| {
                !checked_url(s, loopback).is_ok_and(|u| u.origin().ascii_serialization() == *s)
            })
        {
            return Err(invalid("invalid login origin"));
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
        if let Some(order) = p.visit.as_ref().and_then(|v| v.order_menu.as_ref()) {
            let service = checked_url(&order.origin, loopback)?;
            if !order.valid()
                || service.origin().ascii_serialization() != order.origin
                || p.login_origins.contains(&order.origin)
                || (service.scheme() == "https"
                    && (origins.contains(&order.origin) || service.origin() == start.origin()))
            {
                return Err(invalid("invalid menu provider or path"));
            }
            origins.insert(&order.origin);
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
        p.validate_binding()?;
        Ok(p)
    }

    fn validate_binding(&self) -> io::Result<()> {
        let s = &self.search;
        let d = &self.detail;
        let (ok, fields, store_count): (bool, &[&str], usize) = match self.binding() {
            Binding::Places => (
                s.binding == "frame_query_new_document"
                    && d.binding == "place_path_frame_match"
                    && s.top_path
                        .as_deref()
                        .is_some_and(|v| top_template(v, false))
                    && d.top_path.as_deref().is_some_and(|v| top_template(v, true))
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
            Binding::Products => (
                s.binding == "top_query_heading_new_document"
                    && d.binding == "product_path_seller_match"
                    && s.top_path.is_none()
                    && d.top_path.is_none()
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
            || self.visit.as_ref().is_some_and(|v| {
                self.binding() != Binding::Places
                    || v.viewport_key == s.query_key
                    || v.panel_key == s.query_key
                    || !v.valid()
            })
            || !validate_routes(self)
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
        Ok(())
    }

    pub(crate) fn expands(&self, prior: &Self) -> bool {
        self.start != prior.start
            || self.search.scroll_limit > prior.search.scroll_limit
            || self.visit.is_some() && self.visit != prior.visit
            || self.binding() != prior.binding()
            || self.search.top_path != prior.search.top_path
            || self.detail.top_path != prior.detail.top_path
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
