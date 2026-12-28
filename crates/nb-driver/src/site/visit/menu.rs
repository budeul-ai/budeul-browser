//! Only the selected menu frame can supply prices. Never pair a name from
//! one row with another row's price or with an amount in a visitor review.
use super::prices::dishes;
use super::{
    Failure, Flow, Observation, Page, Result, TabId, Value, VisitRules, flag, unavailable, unique,
    usable,
};
use crate::{
    layout::Rect,
    site::{Row, evidence, fields},
    tree::Node,
};
use nb_plugin::Package;
use tokio::time::{Duration, Instant};
use url::Url;

#[derive(PartialEq)]
struct Target {
    top: evidence::Document,
    frame: evidence::Document,
    backend: i64,
    rect: Rect,
    link: Option<String>,
}

/// The heading can appear before the panel inserts or positions its tabs.
/// Sample only after checking the home frame and the place on every read.
#[derive(Default)]
pub(in crate::site) struct MenuReady {
    first: Option<Instant>,
    previous: Option<Target>,
}

impl MenuReady {
    pub(in crate::site) fn sample(
        &mut self,
        page: &Page,
        p: &Package,
        step_timeout: Duration,
    ) -> Result<bool> {
        let rules = p.visit.as_ref().ok_or(Failure("forbidden"))?;
        let panel = p
            .detail
            .frame_title
            .as_deref()
            .ok_or(Failure("layout_changed"))?;
        let (frame, doc) = page.panel(panel, &p.detail.origins)?;
        let first = self.first.get_or_insert_with(Instant::now);
        let Some(i) = tab(page, frame, rules) else {
            self.previous = None;
            return Ok(first.elapsed() >= Duration::from_secs(1));
        };
        let node = &page.nodes()[i];
        let current = Target {
            top: page.top.clone(),
            frame: doc.clone(),
            backend: node.backend,
            rect: node.rect,
            link: node
                .anchor
                .as_deref()
                .or(node.href.as_deref())
                .map(str::to_owned),
        };
        let same = self.previous.as_ref() == Some(&current);
        self.previous = Some(current);
        // Two identical boxes can belong to a panel still parked behind the
        // results. Geometry alone cannot tell which frame is on top. Allow
        // motion to finish, then leave the actual decision to the hit test.
        let grace = Duration::from_secs(3).min(step_timeout / 4 * 3);
        Ok(same && (first.elapsed() >= grace || !overlaps_listing(page.nodes(), p, node.rect)))
    }
}

fn overlaps_listing(nodes: &[Node], p: &Package, button: Rect) -> bool {
    button.has_area()
        && nodes.iter().any(|n| {
            n.frame == 0
                && n.role == "iframe"
                && Some(n.name.as_ref()) == p.search.frame_title.as_deref()
                && !n.has(flag::UNDRAWN)
                && n.rect.has_area()
                && n.rect.intersect(&button).has_area()
        })
}

fn tab(page: &Page, frame: u16, rules: &VisitRules) -> Option<usize> {
    let nodes = page.nodes();
    unique(nodes.iter().enumerate().filter_map(|(i, n)| {
        if n.frame != frame || n.role != "tab" || !usable(n) || n.said() != rules.menu_tab {
            return None;
        }
        let mut parent = n.parent as usize;
        while parent < i {
            let ancestor = &nodes[parent];
            if ancestor.frame != frame || ancestor.has(flag::AD | flag::UNDRAWN) {
                return None;
            }
            if ancestor.role == "tablist" {
                return Some(i);
            }
            if ancestor.parent as usize >= parent {
                break;
            }
            parent = ancestor.parent as usize;
        }
        None
    }))
}

/// An off-site order link is not a menu. Never follow it. A recognizable
/// menu path still has to pass both the place and the origin checks.
fn local_menu(
    rules: &VisitRules,
    home: &Url,
    href: &str,
    id: &str,
    login: &[String],
) -> Result<bool> {
    let url = Url::parse(href).map_err(|_| Failure("detail_mismatch"))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Failure("origin_denied"));
    }
    if login.contains(&url.origin().ascii_serialization()) {
        return Err(Failure("needs_user"));
    }
    match evidence::menu_id(rules, &url) {
        Some(actual) if actual != id => Err(Failure("detail_mismatch")),
        Some(_) if url.origin() != home.origin() => Err(Failure("origin_denied")),
        Some(_) => Ok(true),
        None if url.scheme() == "https" && url.origin() != home.origin() => Ok(false),
        None => Err(Failure("detail_mismatch")),
    }
}

impl Flow<'_> {
    pub(in crate::site) async fn add_menu(
        &self,
        tab_id: TabId,
        home: &Page,
        query: &str,
        row: &Row,
        id: &str,
        data: &mut Value,
    ) -> Result<()> {
        let p = self.package()?;
        let rules = self.visits()?;
        let panel = p
            .detail
            .frame_title
            .as_deref()
            .ok_or(Failure("layout_changed"))?;
        let (frame, doc) = home.panel(panel, &p.detail.origins)?;
        let Some(index) = tab(home, frame, rules) else {
            unavailable(data, "menu", "not_listed");
            return Ok(());
        };
        let n = &home.nodes()[index];
        let href = n
            .anchor
            .as_deref()
            .or(n.href.as_deref())
            .ok_or(Failure("origin_denied"))?;
        let target = Url::parse(href).map_err(|_| Failure("detail_mismatch"))?;
        let order = rules
            .order_menu
            .as_ref()
            .filter(|spec| evidence::provider_target(spec, &target));
        if order.is_none() && !local_menu(rules, &doc.url, href, id, &p.login_origins)? {
            unavailable(
                data,
                "menu",
                if rules.order_menu.is_some() {
                    "unsupported_provider"
                } else {
                    "unconfirmed"
                },
            );
            return Ok(());
        }
        home.check_link(p, index, href)?;
        let resolve = |page: &Page| {
            let current = page.detail(p, query, row)?;
            if page.place_id(p, query) != Some(id)
                || !matches!(current, Observation::Ready(ref item) if item == data)
            {
                return Err(Failure("detail_mismatch"));
            }
            let (frame, _) = page.panel(panel, &p.detail.origins)?;
            Ok(tab(page, frame, rules))
        };
        self.operate(tab_id, home, index, None, resolve).await?;
        let binding = MenuBinding {
            p,
            panel,
            query,
            row,
            home,
            id,
            doc,
            target,
        };
        let mut previous = None;
        let mut reason = "unconfirmed";
        let found = self
            .optional(tab_id, |page| {
                let prior = previous.take();
                if page.top.number != binding.home.top.number || page.place_id(p, query) != Some(id)
                {
                    return Err(Failure("detail_mismatch"));
                }
                let sample = if let Some(spec) = order {
                    binding.provider(page, spec, &mut reason)?
                } else {
                    binding.local(page, rules)?
                };
                let Some(sample) = sample else {
                    return Ok(None);
                };
                // Both providers can show the new title before the prices change.
                if prior.as_ref() == Some(&sample) {
                    return Ok(Some((sample.channel, sample.prices)));
                }
                previous = Some(sample);
                Ok(None)
            })
            .await?;
        if let Some((_, (channel, list))) = found {
            data["menu"] = Value::Array(list);
            if rules.order_menu.is_some() {
                data["menu_source"] = Value::from(channel);
            }
        } else {
            unavailable(data, "menu", reason);
        }

        Ok(())
    }
}

struct MenuBinding<'a> {
    p: &'a Package,
    panel: &'a str,
    query: &'a str,
    row: &'a Row,
    home: &'a Page,
    id: &'a str,
    doc: &'a evidence::Document,
    target: Url,
}

#[derive(PartialEq)]
struct Sample {
    top: evidence::Document,
    frame: evidence::Document,
    tab: i64,
    channel: &'static str,
    prices: Vec<Value>,
}
impl MenuBinding<'_> {
    fn local(&self, page: &Page, rules: &VisitRules) -> Result<Option<Sample>> {
        let (frame, menu) = page.panel(self.panel, &self.p.detail.origins)?;
        if menu.url.origin() != self.doc.url.origin() {
            return Err(Failure("origin_denied"));
        }
        if menu.url.path() == self.doc.url.path() {
            return Ok(None);
        }
        if evidence::menu_id(rules, &menu.url) != Some(self.id) {
            return Err(Failure("detail_mismatch"));
        }
        let Some(at) = tab(page, frame, rules) else {
            return Ok(None);
        };
        if !page.nodes()[at].has(flag::SELECTED) {
            return Ok(None);
        }
        let visible = page.visible_fields(frame);
        if !matches!(
            fields::place_detail(self.p, &visible, self.row),
            Observation::Ready(_)
        ) {
            return Err(Failure("detail_mismatch"));
        }
        let prices = dishes(page.nodes(), at, frame, rules, &menu.url);
        Ok((!prices.is_empty()).then(|| Sample {
            top: page.top.clone(),
            frame: menu.clone(),
            tab: page.nodes()[at].backend,
            channel: "place",
            prices,
        }))
    }
    fn provider(
        &self,
        page: &Page,
        spec: &nb_plugin::OrderMenu,
        reason: &mut &'static str,
    ) -> Result<Option<Sample>> {
        let (frame, menu) = match page.panel(self.panel, std::slice::from_ref(&spec.origin)) {
            Err(Failure("origin_denied"))
                if page
                    .panel(self.panel, &self.p.detail.origins)
                    .is_ok_and(|(_, f)| f == self.doc) =>
            {
                return Ok(None);
            }
            other => other?,
        };
        if menu == self.doc {
            return Ok(None);
        }
        if !evidence::provider_target(spec, &menu.url) || menu.url.path() != self.target.path() {
            return Err(Failure("detail_mismatch"));
        }
        let Some((channel, prices)) = super::order::read(
            page.nodes(),
            frame,
            spec,
            &menu.url,
            &self.row.label,
            self.p.visit.as_ref().and_then(|r| {
                self.query
                    .split_whitespace()
                    .next()?
                    .strip_suffix(&r.station_suffix)
            }),
            reason,
        )?
        else {
            return Ok(None);
        };
        Ok(Some(Sample {
            top: page.top.clone(),
            frame: menu.clone(),
            tab: 0,
            channel,
            prices,
        }))
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_unopened_external_non_menu_link_is_optional() {
        let rules: VisitRules = serde_json::from_slice(include_bytes!(
            "../../../../../qa/site-plugins/data/visit.json"
        ))
        .unwrap();
        let home = Url::parse("https://place.example/record/52").unwrap();
        let check = |href| {
            local_menu(
                &rules,
                &home,
                href,
                "52",
                &["https://signin.example".into()],
            )
        };
        assert_eq!(check("https://place.example/record/52/menu"), Ok(true));
        assert_eq!(check("https://pay.example/order/items/16"), Ok(false));
        for href in [
            "https://place.example/record/53/menu",
            "https://place.example/order/items/16",
            "https://pay.example/record/53/menu",
            "http://other.example/order",
            "invalid",
        ] {
            assert_eq!(check(href), Err(Failure("detail_mismatch")), "{href}");
        }
        assert_eq!(
            check("https://pay.example/record/52/menu"),
            Err(Failure("origin_denied"))
        );
        assert_eq!(check("https://signin.example/"), Err(Failure("needs_user")));
    }
}
