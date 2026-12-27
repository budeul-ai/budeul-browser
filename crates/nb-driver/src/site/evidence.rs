//! Evidence is owned by the committed document. Frame titles are only locators.
use super::{Failure, Observation, Result, Row, fields};
use crate::{
    Inner,
    capture::Capture,
    tree::{Node, Tree, flag},
};
use nb_api::{TabId, site::Binding};
use nb_plugin::Package;
use percent_encoding::percent_decode_str;
use serde_json::Value;
use url::Url;

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Document {
    pub id: String,
    pub number: u64,
    pub loader: String,
    pub url: Url,
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Proof {
    pub top: Document,
    pub list: Document,
    pub rows: Vec<String>,
    pub ads: usize,
}
pub(super) struct Page {
    pub capture: Box<Capture>,
    pub top: Document,
    loaded: bool,
    frames: Vec<Option<Document>>,
}
pub(super) struct Listing {
    pub proof: Proof,
    pub rows: Vec<Row>,
    pub empty: bool,
}

fn web(raw: &str) -> Result<Url> {
    let u = Url::parse(raw).map_err(|_| Failure("unverified_query"))?;
    if !u.username().is_empty() || u.password().is_some() {
        return Err(Failure("origin_denied"));
    }
    Ok(u)
}

pub(super) fn query(u: &Url, key: &str, value: &str) -> bool {
    let mut fields = u.query_pairs().filter(|(k, _)| k == key);
    fields.next().is_some_and(|(_, v)| v == value) && fields.next().is_none()
}

fn one_index(matches: impl Iterator<Item = usize>) -> Result<usize> {
    let mut matches = matches;
    let hit = matches.next().ok_or(Failure("layout_changed"))?;
    if matches.next().is_some() {
        return Err(Failure("ambiguous"));
    }
    Ok(hit)
}

/// A centre/zoom update can race a place click. This classification permits
/// a new *read* only. The next input goes through the full URL check again.
pub(super) fn viewport_change(old: &Url, new: &str, keys: &[&str]) -> bool {
    let Ok(next) = web(new) else { return false };
    if &next == old
        || old[..url::Position::AfterPath] != next[..url::Position::AfterPath]
        || old.fragment() != next.fragment()
    {
        return false;
    }
    let rest = |u: &Url| {
        u.query_pairs()
            .filter(|(k, _)| !keys.contains(&k.as_ref()))
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect::<Vec<_>>()
    };
    let slots = |u: &Url, key: &str| {
        u.query_pairs()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
            .collect::<Vec<_>>()
    };
    let mut changed = false;
    for key in keys {
        let a = slots(old, key);
        let b = slots(&next, key);
        if a.len() > 1 || b.len() > 1 {
            return false;
        }
        changed |= a != b;
    }
    changed && rest(old) == rest(&next)
}

fn controls(page: &Page, frame: u16) -> impl Iterator<Item = &Node> {
    let nodes = page.nodes();
    nodes.iter().enumerate().filter_map(move |(index, n)| {
        // A zoom redraw changes the passive map scale. Distances in the
        // directions panel, including all text in route cards, still bind.
        if frame == 0
            && n.role == "text"
            && !n.has(flag::CONTROL | flag::REFABLE)
            && super::visit::is_scale(n.said())
            && ancestor(nodes, index, "application")
        {
            return None;
        }
        (n.frame == frame
            && !n.has(flag::UNDRAWN)
            && (n.has(flag::CONTROL)
                || matches!(
                    n.role.as_ref(),
                    "text" | "listitem" | "heading" | "option" | "tab"
                )))
        .then_some(n)
    })
}

fn same_label(a: &Node, b: &Node) -> bool {
    a.role == b.role
        && a.name == b.name
        && a.said() == b.said()
        && a.value == b.value
        && a.href == b.href
        && a.anchor == b.anchor
        && (a.flags ^ b.flags)
            & (flag::DISABLED
                | flag::READONLY
                | flag::SECRET
                | flag::AD
                | flag::SELECTED
                | flag::FOCUSED
                | flag::UNDRAWN
                | flag::REFABLE)
            == 0
}
fn child(tree: &Tree, i: usize) -> std::ops::Range<usize> {
    i + 1..tree.nodes[i].end as usize
}

impl Page {
    fn same_target(&self, i: usize, fresh: &Self, keys: &[&str]) -> Result<usize> {
        let stale = Failure("stale_result");
        if self.top.number != fresh.top.number
            || self.top.loader != fresh.top.loader
            || self.top.id != fresh.top.id
            || self.capture.stamp.input != fresh.capture.stamp.input
            || (self.top.url != fresh.top.url
                && !viewport_change(&self.top.url, fresh.top.url.as_str(), keys))
        {
            tracing::debug!(stage = "map_document_changed", "site verification");
            return Err(stale);
        }
        let prior = &self.nodes()[i];
        let source = self.frames[usize::from(prior.frame)]
            .as_ref()
            .ok_or(stale)?;
        let frame = if prior.frame == 0 {
            0
        } else {
            let pos = fresh
                .frames
                .iter()
                .position(|f| f.as_ref() == Some(source))
                .ok_or(stale)?;
            u16::try_from(pos).map_err(|_| stale)?
        };
        one_index(fresh.nodes().iter().enumerate().filter_map(|(index, n)| {
            (n.frame == frame && n.backend == prior.backend && same_label(prior, n))
                .then_some(index)
        }))
        .map_err(|_| {
            tracing::debug!(stage = "map_target_changed", "site verification");
            stale
        })
    }

    // Map tiles, labels and autocomplete results change while the user types.
    // Only the unique, already identified search input may ignore that churn.
    pub(super) fn rebind_search(
        &self,
        i: usize,
        fresh: &Self,
        keys: &[&str],
        p: &Package,
    ) -> Result<usize> {
        let index = self.same_target(i, fresh, keys)?;
        let field = &self.nodes()[i];
        if field.frame != 0 || fresh.search_input(p, Some(field.backend)) != Ok(index) {
            return Err(Failure("stale_result"));
        }
        Ok(index)
    }

    pub(super) fn rebind(&self, i: usize, fresh: &Self, keys: &[&str]) -> Result<usize> {
        let index = self.same_target(i, fresh, keys)?;
        let stale = Failure("stale_result");
        let prior = &self.nodes()[i];
        let mut after = controls(fresh, fresh.nodes()[index].frame);
        for before in controls(self, prior.frame) {
            if !after.next().is_some_and(|n| same_label(before, n)) {
                tracing::debug!(stage = "map_controls_changed", "site verification");
                return Err(stale);
            }
        }
        if after.next().is_some() {
            tracing::debug!(stage = "map_controls_added", "site verification");
            return Err(stale);
        }
        Ok(index)
    }

    pub fn new(
        inner: &Inner,
        tab: TabId,
        capture: Box<Capture>,
        visitor: bool,
        login_origins: &[String],
    ) -> Result<Self> {
        let tree = &capture.tree;
        if tree.check().is_some() {
            return Err(Failure("page_check"));
        }
        if tree.asks_for_a_secret()
            || tree.nodes.iter().any(|n| {
                n.has(flag::SECRET) && n.has(flag::FILLED)
                    || matches!(
                        n.said(),
                        "로그인이 필요합니다" | "로그인이 필요합니다." | "로그인 후 이용해 주세요."
                    )
            })
        {
            return Err(Failure("needs_user"));
        }
        if visitor
            && tree
                .nodes
                .iter()
                .any(|n| n.said() == "로그아웃" && matches!(n.role.as_ref(), "link" | "button"))
        {
            return Err(Failure("unexpected_session"));
        }
        if capture.unstable || tree.truncated {
            tracing::debug!(stage = "unstable_capture", "site verification");
            return Err(Failure("unverified_query"));
        }
        let state = inner.lock();
        let live = state.tabs.get(&tab).ok_or(Failure("stale_result"))?;
        // Even at the same URL a table can change while Chromium reads its
        // accessibility tree. Only a fresh read can supply evidence.
        if live.dialog.is_some()
            || !live.stamp.same_structure(&capture.stamp)
            || live.stamp.input != capture.stamp.input
        {
            tracing::debug!(stage = "changed_during_capture", "site verification");
            return Err(Failure("unverified_query"));
        }
        let top = live.main_frame().ok_or(Failure("unverified_query"))?;
        let top_url = web(&top.url)?;
        if login_origins.contains(&top_url.origin().ascii_serialization()) {
            return Err(Failure("needs_user"));
        }
        if top.pending || top.refused || top.loader.is_empty() {
            return Err(Failure("unverified_query"));
        }
        let frames = tree
            .frames
            .iter()
            .map(|tf| {
                let f = live.frames.get(&tf.id)?;
                if f.pending
                    || f.refused
                    || f.doc != tf.doc
                    || f.loader.is_empty()
                    || (tf.id != live.main && f.parent.as_ref() != Some(&live.main))
                {
                    return None;
                }
                Some(Document {
                    id: tf.id.to_string(),
                    number: tf.doc,
                    loader: f.loader.to_string(),
                    url: web(&f.url).ok()?,
                })
            })
            .collect::<Vec<_>>();
        let doc = frames
            .first()
            .and_then(Clone::clone)
            .filter(|d| d.id == live.main.as_ref() && d.url == top_url)
            .ok_or(Failure("unverified_query"))?;
        let loaded = top.loaded;
        drop(state);
        Ok(Self {
            capture,
            loaded,
            top: doc,
            frames,
        })
    }

    pub fn nodes(&self) -> &[Node] {
        &self.capture.tree.nodes
    }

    /// A map button wrapped in an anchor can only point at its own listing
    /// (a fragment is allowed). A product link must stay on its verified path.
    pub fn check_link(&self, p: &Package, i: usize, href: &str) -> Result<()> {
        let node = &self.nodes()[i];
        let mut url = web(href)?;
        match p.binding() {
            Binding::Products => {
                let expected = node
                    .href
                    .as_deref()
                    .and_then(|s| Url::parse(s).ok())
                    .and_then(|u| product_key(p, &u))
                    .ok_or(Failure("origin_denied"))?;
                if product_key(p, &url) != Some(expected) {
                    return Err(Failure("origin_denied"));
                }
            }
            Binding::Places => {
                let mut source = self.frames[usize::from(node.frame)]
                    .as_ref()
                    .ok_or(Failure("stale_result"))?
                    .url
                    .clone();
                source.set_fragment(None);
                url.set_fragment(None);
                if node.role == "tab"
                    && let Some(visit) = &p.visit
                    && node.said() == visit.menu_tab
                    && source.origin() == url.origin()
                    && p.detail
                        .origins
                        .contains(&source.origin().ascii_serialization())
                    && p.detail.paths.iter().any(|path| {
                        parse_path(path, &source)
                            .is_some_and(|home| menu_path(visit, &url, home.id))
                    })
                {
                    return Ok(());
                }
                if source != url {
                    return Err(Failure("origin_denied"));
                }
            }
        }
        Ok(())
    }

    pub fn field(&self, p: &Package) -> Result<usize> {
        self.search_input(p, None)
    }

    /// A placeholder may disappear on input. Consider an unnamed control
    /// only when it is the focused original. Still count any named matches.
    pub(super) fn search_input(&self, p: &Package, known: Option<i64>) -> Result<usize> {
        let start = web(&p.start)?;
        if self.top.url.as_str() == "about:blank" {
            return Err(Failure("unverified_query"));
        }
        if self.top.url.origin() != start.origin() {
            return Err(Failure("origin_denied"));
        }
        if self.top.url.path() != start.path()
            && !p
                .landing_paths
                .iter()
                .any(|path| path == self.top.url.path())
        {
            return Err(Failure("layout_changed"));
        }
        one_index(self.nodes().iter().enumerate().filter_map(|(i, n)| {
            (n.frame == 0
                && n.role == p.search.input_role
                && (p.search.input_names.iter().any(|k| k == n.name.as_ref())
                    || (known == Some(n.backend)
                        && n.name.is_empty()
                        && n.has(flag::FOCUSED)
                        && n.value.as_deref().is_some_and(|v| !v.is_empty())))
                && n.has(flag::REFABLE)
                && !n.has(flag::SECRET | flag::DISABLED | flag::READONLY | flag::UNDRAWN))
            .then_some(i)
        }))
    }

    pub(super) fn panel(&self, name: &str, hosts: &[String]) -> Result<(u16, &Document)> {
        let tree = &self.capture.tree;
        let owner = one_index(self.nodes().iter().enumerate().filter_map(|(i, n)| {
            (n.frame == 0 && n.role == "iframe" && n.name.as_ref() == name).then_some(i)
        }))?;
        let index = child(tree, owner)
            .find_map(|i| {
                let f = tree.nodes[i].frame;
                (f != 0).then_some(f)
            })
            .ok_or(Failure("unverified_query"))?;
        let doc = self
            .frames
            .get(usize::from(index))
            .and_then(Option::as_ref)
            .ok_or(Failure("unverified_query"))?;
        if doc.url.as_str() == "about:blank" {
            return Err(Failure("unverified_query"));
        }
        if !hosts.contains(&doc.url.origin().ascii_serialization()) {
            return Err(Failure("origin_denied"));
        }
        Ok((index, doc))
    }

    fn shopping_list(&self, p: &Package, q: &str) -> Result<usize> {
        let search = &p.search;
        let nodes = self.nodes();
        let heading = format!(
            "{q}{}",
            search.heading_suffix.as_deref().unwrap_or_default()
        );
        let title = one_index(nodes.iter().enumerate().filter_map(|(i, n)| {
            (n.frame == 0 && n.role == "heading" && n.level == 2 && n.name.as_ref() == heading)
                .then_some(i)
        }))
        .map_err(|_| Failure("unverified_query"))?;
        let mut inputs = nodes.iter().filter(|n| {
            n.frame == 0
                && n.role == search.input_role
                && search.input_names.iter().any(|v| v == n.name.as_ref())
        });
        if inputs.next().and_then(|n| n.value.as_deref()) != Some(q) || inputs.next().is_some() {
            return Err(Failure("unverified_query"));
        }
        let label = one_index(
            nodes
                .iter()
                .enumerate()
                .skip(title + 1)
                .filter_map(|(i, n)| {
                    (n.frame == 0
                        && n.role == "heading"
                        && n.level == 3
                        && Some(n.name.as_ref()) == search.list_heading.as_deref())
                    .then_some(i)
                }),
        )?;
        let end = nodes
            .iter()
            .enumerate()
            .skip(label + 1)
            .find_map(|(i, n)| (n.frame == 0 && n.role == "heading" && n.level <= 3).then_some(i))
            .unwrap_or(nodes.len());
        one_index((label + 1..end).filter(|&i| {
            nodes[i].frame == 0
                && (nodes[i].role == "list" || nodes[i].has(flag::ONLY_IN_LIST))
                && !ancestor(nodes, i, "listitem")
                && !ancestor(nodes, i, "list")
        }))
    }

    fn list_document(&self, p: &Package, q: &str) -> Result<(u16, &Document)> {
        let s = &p.search;
        let (frame, doc) = match p.binding() {
            Binding::Places => {
                if self.top.url.origin() != web(&p.start)?.origin() {
                    return Err(Failure("origin_denied"));
                }
                let (frame, doc) = self.panel(
                    s.frame_title.as_deref().unwrap_or_default(),
                    std::slice::from_ref(&s.origin),
                )?;
                if top_path(&self.top.url, s.top_path.as_deref(), q).is_none() {
                    return Err(Failure("unverified_query"));
                }
                (frame, doc)
            }
            Binding::Products => (0, &self.top),
        };
        if doc.url.origin().ascii_serialization() != s.origin {
            return Err(Failure("origin_denied"));
        }
        if !s.paths.iter().any(|path| path == doc.url.path()) {
            return Err(Failure("layout_changed"));
        }
        if !query(&doc.url, &s.query_key, q) {
            return Err(Failure("unverified_query"));
        }
        Ok((frame, doc))
    }

    pub fn listing(&self, p: &Package, q: &str) -> Result<Listing> {
        let (frame, doc) = self.list_document(p, q)?;
        let s = &p.search;
        let nodes = self.nodes();
        let empty = nodes.iter().any(|n| {
            n.frame == frame
                && !n.has(flag::UNDRAWN | flag::SECRET)
                && s.empty_labels.iter().any(|e| e == n.said())
        });
        let parent = match p.binding() {
            Binding::Places => None,
            Binding::Products => Some(self.shopping_list(p, q)?),
        };
        let mut rows = Vec::new();
        let mut keys = Vec::new();
        let mut ads = 0;
        let mut seen = 0;
        let mut owner = None;
        for (i, node) in nodes.iter().enumerate() {
            if node.frame != frame
                || (node.role != "listitem" && !node.has(flag::ONLY_IN_ROW))
                || node.has(flag::UNDRAWN)
                || parent.is_some_and(|pos| {
                    node.parent as usize != pos && !(i == pos && node.has(flag::ONLY_IN_LIST))
                })
                || ancestor(nodes, i, "listitem")
            {
                continue;
            }
            if seen >= 100 {
                break;
            }
            let range = if node.has(flag::ONLY_IN_ROW) {
                i..node.end as usize
            } else {
                child(&self.capture.tree, i)
            };
            if range.clone().any(|j| nodes[j].frame != frame) {
                continue;
            }
            if node.has(flag::AD)
                || range.clone().any(|j| {
                    let child = &nodes[j];
                    child.has(flag::AD)
                        || s.ad_labels.iter().any(|a| a == child.said())
                        || p.binding() == Binding::Products
                            && child.role == "link"
                            && fields::sponsored_link(child.said(), &s.ad_labels)
                })
            {
                ads += 1;
                keys.push(format!("ad:{}", node.backend));
                continue;
            }
            seen += 1;
            let row = match p.binding() {
                Binding::Places => fields::place(nodes, range),
                Binding::Products => fields::product(p, nodes, range),
            };
            if let Some(row) = row {
                if owner.replace(node.parent).is_some_and(|n| n != node.parent) {
                    return Err(Failure("ambiguous"));
                }
                keys.push(row.identity.clone());
                rows.push(row);
            } else {
                keys.push(format!("unresolved:{}", node.backend));
            }
        }
        if empty && !keys.is_empty() {
            return Err(Failure("unverified_query"));
        }
        if !empty && rows.is_empty() && (ads == 0 || seen > 0) {
            return Err(Failure("layout_changed"));
        }
        Ok(Listing {
            proof: Proof {
                top: self.top.clone(),
                list: doc.clone(),
                rows: keys,
                ads,
            },
            rows,
            empty,
        })
    }

    pub fn detail(&self, p: &Package, q: &str, row: &Row) -> Result<Observation<Value>> {
        match p.binding() {
            Binding::Places => self.place_detail(p, q, row),
            Binding::Products => self.product_detail(p, row),
        }
    }

    pub(super) fn visible_fields(&self, frame: u16) -> Vec<&Node> {
        self.nodes()
            .iter()
            .filter(|n| n.frame == frame && !n.has(flag::UNDRAWN | flag::SECRET))
            .collect()
    }

    pub(super) fn place_id(&self, p: &Package, query: &str) -> Option<&str> {
        if self.top.url.origin() != web(&p.start).ok()?.origin() {
            return None;
        }
        let pattern = p.detail.top_path.as_deref()?;
        if pattern.split('/').count() != self.top.url.path().split('/').count() {
            return None;
        }
        match top_path(&self.top.url, Some(pattern), query)? {
            Top::Entry(id) => Some(id),
            Top::List => None,
        }
    }

    fn place_detail(&self, p: &Package, q: &str, row: &Row) -> Result<Observation<Value>> {
        if self.top.url.origin() != web(&p.start)?.origin() {
            return Err(Failure("origin_denied"));
        }
        let Some(Top::Entry(id)) = top_path(&self.top.url, p.detail.top_path.as_deref(), q) else {
            tracing::debug!(stage = "entry_route_pending", "place detail verification");
            return Ok(Observation::waiting_for_detail());
        };
        let (frame, doc) = self.panel(
            p.detail.frame_title.as_deref().unwrap_or_default(),
            &p.detail.origins,
        )?;
        if !p
            .detail
            .paths
            .iter()
            .any(|path| parse_path(path, &doc.url).is_some_and(|target| target.id == id))
        {
            tracing::debug!(stage = "frame_route_pending", "place detail verification");
            return Ok(Observation::waiting_for_detail());
        }
        Ok(fields::place_detail(p, &self.visible_fields(frame), row))
    }

    fn product_detail(&self, p: &Package, row: &Row) -> Result<Observation<Value>> {
        let url = &self.top.url;
        if !p
            .detail
            .origins
            .contains(&url.origin().ascii_serialization())
        {
            return Err(Failure("origin_denied"));
        }
        let (key, store) = product_target(p, url).ok_or(Failure("detail_mismatch"))?;
        let route = if row.identity == key {
            None
        } else {
            Some(brand_route(p, row, &key).ok_or(Failure("detail_mismatch"))?)
        };
        // The signed template determines the store segment, even when the
        // site's product path changes. The store root must share this origin.
        let store_url = url
            .join(&format!("/{store}"))
            .map_err(|_| Failure("detail_mismatch"))?;
        fields::product_detail(
            p,
            &self.visible_fields(0),
            row,
            route,
            &store_url,
            self.loaded,
        )
    }
}

enum Top<'a> {
    List,
    Entry(&'a str),
}

// The list route may prefix a selected detail route. Compare whole path
// segments, decoding only the query slot and only once.
fn top_path<'a>(url: &'a Url, pattern: Option<&str>, query: &str) -> Option<Top<'a>> {
    let mut parts = url.path().split('/');
    let mut route = Top::List;
    for expected in pattern?.split('/') {
        let actual = parts.next()?;
        match expected {
            "{query}" if percent_decode_str(actual).decode_utf8().ok()? == query => (),
            "{id}" if !actual.is_empty() && actual.bytes().all(|c| c.is_ascii_digit()) => {
                route = Top::Entry(actual);
            }
            "{id}" | "{query}" => return None,
            value if actual == value => (),
            _ => return None,
        }
    }
    Some(route)
}

fn brand_route<'a>(p: &'a Package, row: &Row, key: &str) -> Option<&'a nb_plugin::BrandRoute> {
    let from = Url::parse(&row.identity).ok()?;
    let to = Url::parse(key).ok()?;
    let (_, before) = product_target(p, &from)?;
    let (_, after) = product_target(p, &to)?;
    let id = |url: &Url| {
        p.detail
            .paths
            .iter()
            .find_map(|t| parse_path(t, url).map(|v| v.id.to_owned()))
    };
    if id(&from)? != id(&to)? {
        return None;
    }
    p.detail.brand_routes.iter().find(|route| {
        route.listing_seller == row.secondary
            && route.from_origin == from.origin().ascii_serialization()
            && route.to_origin == to.origin().ascii_serialization()
            && route.from_store == before
            && route.store == after
    })
}

fn ancestor(nodes: &[Node], index: usize, role: &str) -> bool {
    let mut current = index;
    while let Some(parent) = nodes
        .get(current)
        .map(|n| n.parent as usize)
        .filter(|&p| p < current)
    {
        if nodes[parent].role == role && nodes[parent].frame == nodes[index].frame {
            return true;
        }
        current = parent;
    }
    false
}

#[derive(PartialEq, Eq)]
struct DetailPath<'a> {
    id: &'a str,
    store: Option<&'a str>,
}

pub(super) fn menu_path(v: &nb_plugin::VisitRules, url: &Url, id: &str) -> bool {
    menu_id(v, url) == Some(id)
}

pub(super) fn menu_id<'a>(v: &nb_plugin::VisitRules, url: &'a Url) -> Option<&'a str> {
    v.menu_paths
        .iter()
        .find_map(|pattern| parse_path(pattern, url).map(|part| part.id))
}

fn parse_path<'a>(pattern: &str, url: &'a Url) -> Option<DetailPath<'a>> {
    let mut path = url.path().split('/');
    let mut id = None;
    let mut store = None;
    for part in pattern.split('/') {
        let actual = path.next()?;
        match part {
            "{id}" => {
                if actual.is_empty() || !actual.bytes().all(|c| c.is_ascii_digit()) {
                    return None;
                }
                id = Some(actual);
            }
            "{store}" => {
                if actual.is_empty()
                    || !actual
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
                {
                    return None;
                }
                store = Some(actual);
            }
            _ if actual == part => (),
            _ => return None,
        }
    }
    if path.next().is_some() {
        return None;
    }
    Some(DetailPath { id: id?, store })
}

fn product_target<'a>(p: &Package, u: &'a Url) -> Option<(String, &'a str)> {
    let origin = u.origin().ascii_serialization();
    if !u.username().is_empty() || u.password().is_some() || !p.detail.origins.contains(&origin) {
        return None;
    }
    let mut matches = p.detail.paths.iter().filter_map(|t| parse_path(t, u));
    let target = matches.next()?;
    if matches.any(|other| other != target) {
        return None;
    }
    Some((format!("{origin}{}", u.path()), target.store?))
}

pub(super) fn product_key(p: &Package, u: &Url) -> Option<String> {
    product_target(p, u).map(|(key, _)| key)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn store_and_id_must_be_unambiguous_in_a_signed_template() {
        let mut p = Package::parse(
            include_bytes!("../../../../qa/site-plugins/data/products.json"),
            false,
        )
        .expect("packaged shopping rules");
        let url = Url::parse("https://brand.example/products/demo/345").expect("url");
        assert!(product_target(&p, &url).is_none());
        p.detail.paths = vec!["/products/{store}/{id}".to_owned()];
        assert_eq!(product_target(&p, &url).expect("permitted path").1, "demo");
        p.detail.paths.push("/{store}/demo/{id}".to_owned());
        assert!(product_target(&p, &url).is_none());
        for extra in ["234a", "345/other", "%2f"] {
            let modified = url.join(extra).expect("url");
            assert!(product_key(&p, &modified).is_none());
        }
    }

    #[test]
    fn one_decoded_query_only() {
        for (suffix, want) in [
            ("query=A%2BB", true),
            ("query=A+B", false),
            ("query=A%252BB", false),
            ("query=A%2BB&query=A%2BB", false),
            ("qu%65ry=A%2BB&query=", false),
        ] {
            let u = Url::parse(&format!("https://example.org/?{suffix}")).expect("fixture");
            assert_eq!(query(&u, "query", "A+B"), want);
        }
    }

    #[test]
    fn unregistered_seller_and_different_product_do_not_match() {
        let p = Package::parse(
            include_bytes!("../../../../qa/site-plugins/data/products.json"),
            false,
        )
        .expect("rules");
        let mut row = Row {
            target: 0,
            identity: "https://shop.example/main/products/123".into(),
            label: "sample".into(),
            secondary: p.detail.brand_routes[0].listing_seller.clone(),
            price: None,
            shipping: None,
        };
        let key = format!(
            "https://brand.example/{}/products/123",
            p.detail.brand_routes[0].store
        );
        assert!(brand_route(&p, &row, &key).is_some());
        assert!(brand_route(&p, &row, &key.replace("123", "1234")).is_none());
        assert!(brand_route(&p, &row, &key.replace("brand.", "another.")).is_none());
        row.secondary = "similar name".into();
        assert!(brand_route(&p, &row, &key).is_none());
    }
}
