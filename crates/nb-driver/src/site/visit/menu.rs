//! Only the selected menu frame can supply prices. Never pair a name from
//! one row with another row's price or with an amount in a visitor review.
use super::{
    Failure, Flow, Observation, Page, Result, TabId, Value, VisitRules, flag, json, unavailable,
    unique, usable,
};
use crate::{
    layout::Rect,
    site::{Row, evidence, fields},
    tree::{Node, PART},
};
use nb_api::site::MAX_DISHES;
use nb_plugin::Package;
use std::collections::BTreeSet;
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

fn dish(text: &str, badges: &[String]) -> Option<(String, u64)> {
    let mut parts = text
        .split(PART)
        .skip_while(|s| badges.iter().any(|b| b == s));
    let name = fields::clean(parts.next()?)?;
    let tail = parts.last()?;
    let price = tail.split_whitespace().last()?;
    // The terminal amount is the displayed price. A range, surcharge or
    // second amount is ambiguous even when the last number looks valid.
    let prefix = text.strip_suffix(price)?;
    if prefix.contains(['~', '～'])
        || prefix.trim_end().ends_with(['+', '-', '–'])
        || prefix
            .split('원')
            .take(prefix.matches('원').count())
            .any(|t| t.trim_end().ends_with(|c: char| c.is_ascii_digit()))
        || name.chars().count() > 80
    {
        return None;
    }
    Some((name, fields::money(price)?))
}

fn dishes(nodes: &[Node], index: usize, frame: u16, rules: &VisitRules, doc: &Url) -> Vec<Value> {
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    let mut conflicts = BTreeSet::new();
    for (i, n) in nodes.iter().enumerate().skip(index + 1) {
        if n.frame != frame || n.has(flag::UNDRAWN | flag::SECRET | flag::AD) {
            continue;
        }
        if n.role == "heading"
            && rules.menu_headings.iter().any(|label| {
                n.said() == label
                    || n.said()
                        .strip_prefix(label)
                        .and_then(|s| s.strip_prefix(' '))
                        .is_some_and(|digits| {
                            !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit())
                        })
            })
        {
            continue;
        }
        if matches!(n.role.as_ref(), "heading" | "article" | "contentinfo") {
            break;
        }
        if n.role != "button" || !usable(n) {
            continue;
        }
        let Some(list) = nodes.get(n.parent as usize) else {
            continue;
        };
        if list.role != "list"
            || list.frame != frame
            || list.has(flag::UNDRAWN | flag::AD)
            || n.parent as usize <= index
            || list.end as usize <= i
        {
            continue;
        }
        if let Some(target) = n.anchor.as_deref().or(n.href.as_deref())
            && !Url::parse(target)
                .is_ok_and(|u| u.origin() == doc.origin() && u.path() == doc.path())
        {
            continue;
        }
        let Some((name, amount)) = dish(n.said(), &rules.menu_badges) else {
            continue;
        };
        if seen.insert(name.clone()) {
            rows.push((name, amount));
        } else if rows
            .iter()
            .any(|(key, price)| key == &name && *price != amount)
        {
            conflicts.insert(name);
        }
    }
    rows.into_iter()
        .filter(|(n, _)| !conflicts.contains(n))
        .take(MAX_DISHES)
        .map(|(name, price)| json!({"name":name,"price_krw":price}))
        .collect()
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
        if !Url::parse(href).is_ok_and(|url| evidence::menu_path(rules, &url, id)) {
            return Err(Failure("detail_mismatch"));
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
        let mut previous = None;
        let found = self
            .optional(tab_id, |page| {
                let prior = previous.take();
                if page.top.number != home.top.number || page.place_id(p, query) != Some(id) {
                    return Err(Failure("detail_mismatch"));
                }
                let (frame, menu) = page.panel(panel, &p.detail.origins)?;
                if menu.url.origin() != doc.url.origin() {
                    return Err(Failure("origin_denied"));
                }
                if menu.url.path() == doc.url.path() {
                    return Ok(None);
                }
                if evidence::menu_id(rules, &menu.url) != Some(id) {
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
                    fields::place_detail(p, &visible, row),
                    Observation::Ready(_)
                ) {
                    return Err(Failure("detail_mismatch"));
                }
                let list = dishes(page.nodes(), at, frame, rules, &menu.url);
                if list.is_empty() {
                    return Ok(None);
                }
                // The selected tab and branch heading can arrive before
                // both the menu rows and the parent panel's URL settle.
                let current = (
                    page.top.clone(),
                    menu.clone(),
                    page.nodes()[at].backend,
                    list,
                );
                if prior.as_ref() == Some(&current) {
                    return Ok(Some(current.3));
                }
                previous = Some(current);
                Ok(None)
            })
            .await?;
        if let Some((_, list)) = found {
            data["menu"] = Value::Array(list);
        } else {
            unavailable(data, "menu", "unconfirmed");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::dish;

    #[test]
    fn only_a_single_explicit_price_at_the_end_of_a_dish_is_evidence() {
        let badges = &["대표".to_owned()];
        for (row, name, price) in [
            ("대표 · 국수 · 9,500원", "국수", 9500),
            ("79국수 · 매콤한 국물 7,900원", "79국수", 7900),
            ("소바 · 메밀면 · 11000원", "소바", 11000),
        ] {
            assert_eq!(dish(row, badges), Some((name.into(), price)));
        }
        for invalid in [
            "변동 가격",
            "행사 · 8,000원부터",
            "반찬 · 무료",
            "라면 · 100,00원",
            "라면 · 3,000원 할인 10,000원",
            "모둠 · 5,000~10,000원",
            "간식 · 0원",
            "선택 · +1,000원",
            "대표 · 3,000원",
        ] {
            assert!(dish(invalid, badges).is_none(), "{invalid}");
        }
    }
}
