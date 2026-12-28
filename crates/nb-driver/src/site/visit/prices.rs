//! Price evidence from one verified, selected menu panel. No navigation.
use super::{Value, VisitRules, flag, json, usable};
use crate::{
    site::fields,
    tree::{Node, PART},
};
use nb_api::site::MAX_DISHES;
use std::collections::BTreeSet;
use url::{Position, Url};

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

fn local_button(n: &Node, frame: u16, doc: &Url) -> bool {
    n.frame == frame
        && n.role == "button"
        && usable(n)
        && n.anchor
            .as_deref()
            .or(n.href.as_deref())
            .is_some_and(|href| {
                Url::parse(href).is_ok_and(|url| {
                    url.fragment().is_some()
                        && url[..Position::AfterQuery] == doc[..Position::AfterQuery]
                })
            })
}

/// Long category strips can scroll independently of the menu. Look through
/// just that one container when every entry is a local fragment button.
fn has_shortcut(nodes: &[Node], tab: usize, at: usize, name: &str, doc: &Url) -> bool {
    let heading = &nodes[at];
    let local = |n: &Node| local_button(n, heading.frame, doc);
    (tab + 1..at).any(|i| {
        let n = &nodes[i];
        if n.parent != heading.parent || n.frame != heading.frame {
            return false;
        }
        if n.role == "button" {
            return n.said() == name && local(n);
        }
        if n.role != "generic"
            || !n.has(flag::SCROLLER)
            || n.has(flag::UNDRAWN | flag::AD | flag::SECRET)
            || n.end as usize > at
        {
            return false;
        }
        nodes.get(i + 1..n.end as usize).is_some_and(|buttons| {
            buttons.len() >= 2
                && buttons.iter().all(|b| b.parent as usize == i && local(b))
                && buttons.iter().filter(|b| b.said() == name).count() == 1
        })
    })
}

/// A merchant may group the selected menu by its own section names.
/// Accept only its first contiguous list. Require a separate layout count
/// and a matching section shortcut or adjacent menu list. A bare heading,
/// review, article or the next section cannot authorize additional amounts.
fn first_group_end(
    nodes: &[Node],
    tab: usize,
    at: usize,
    rules: &VisitRules,
    doc: &Url,
) -> Option<usize> {
    let heading = &nodes[at];
    let frame = heading.frame;
    let parent = nodes.get(heading.parent as usize)?;
    let list = nodes.get(at + 1)?;
    if heading.level != 2
        || parent.role != "main"
        || heading.parent as usize >= tab
        || list.end > parent.end
        || parent.frame != frame
        || parent.has(flag::UNDRAWN | flag::AD | flag::SECRET)
        || list.parent != heading.parent
        || list.role != "list"
        || list.frame != frame
        || list.has(flag::UNDRAWN | flag::AD | flag::SECRET)
    {
        return None;
    }
    let end = list.end as usize;
    let rows = nodes.get(at + 2..end)?;
    let priced = |n: &Node| {
        local_button(n, frame, doc)
            && n.shown.is_some()
            && !n.name.contains(PART)
            && dish(n.said(), &rules.menu_badges).is_some()
    };
    if rows.is_empty()
        || !rows
            .iter()
            .all(|n| n.parent as usize == at + 1 && priced(n))
    {
        return None;
    }
    // A badge + tab label must also be corroborated by the badges on the rows.
    if let Some(badge) = heading
        .said()
        .strip_suffix(&rules.menu_tab)
        .map(str::trim_end)
        && rules.menu_badges.iter().any(|b| b == badge)
        && rows
            .iter()
            .all(|n| n.said().split_once(PART).is_some_and(|(b, _)| b == badge))
    {
        return Some(end);
    }
    let (name, count) = heading.shown.as_deref()?.split_once(PART)?;
    if heading.name.contains(PART) || name.is_empty() || count != rows.len().to_string() {
        return None;
    }
    if nodes[tab..at]
        .iter()
        .any(|n| n.frame == frame && n.role == "tab" && n.said() == name)
    {
        return None;
    }
    let continued = nodes.get(end).is_some_and(|next| {
        next.role == "list"
            && next.parent == list.parent
            && next.frame == frame
            && !next.has(flag::UNDRAWN | flag::AD | flag::SECRET)
            && nodes
                .get(end + 1)
                .is_some_and(|n| n.parent as usize == end && priced(n))
    });
    (continued || has_shortcut(nodes, tab, at, name, doc)).then_some(end)
}

pub(super) fn dishes(
    nodes: &[Node],
    index: usize,
    frame: u16,
    rules: &VisitRules,
    doc: &Url,
) -> Vec<Value> {
    let mut rows = Vec::new();

    let mut first = true;
    let mut stop = nodes.len();
    for (i, n) in nodes.iter().enumerate().skip(index + 1) {
        if i >= stop {
            break;
        }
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
            first = false;
            continue;
        }
        if first
            && n.role == "heading"
            && let Some(end) = first_group_end(nodes, index, i, rules, doc)
        {
            stop = end;
            continue;
        }
        if n.role == "list" {
            first = false;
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
        rows.push((name, amount));
    }
    verified_prices(rows)
}

/// Compare the entire section before truncating. A later conflict must
/// invalidate an earlier amount even if it came after the output limit.
pub(super) fn verified_prices(entries: impl IntoIterator<Item = (String, u64)>) -> Vec<Value> {
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    let mut conflicts = BTreeSet::new();
    for (name, amount) in entries {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::tests::node;

    fn section() -> Vec<Node> {
        let mut nodes = vec![
            node("main", ""),
            node("tab", "Menu"),
            node("button", "Seasonal"),
            node("heading", "Seasonal 2"),
            node("list", ""),
            node("button", "Red 3,000원"),
            node("button", "Blue 4,000원"),
            node("list", ""),
            node("button", "Elsewhere 8,000원"),
        ];
        for (i, n) in nodes.iter_mut().enumerate() {
            n.parent = match i {
                5 | 6 => 4,
                8 => 7,
                _ => 0,
            };
            n.end = match i {
                0 | 7 => 9,
                4 => 7,
                _ => u32::try_from(i + 1).unwrap(),
            };
            if n.role == "button" {
                n.flags |= flag::REFABLE;
                n.anchor = Some("https://entry.example/record/5/menu#".into());
            }
        }
        nodes[3].level = 2;
        for (i, label) in [
            (3, "Seasonal · 2"),
            (5, "Red · 3,000원"),
            (6, "Blue · 4,000원"),
            (8, "Elsewhere · 8,000원"),
        ] {
            nodes[i].shown = Some(label.into());
        }
        nodes
    }

    fn read(nodes: &[Node]) -> Vec<Value> {
        let rules: VisitRules = serde_json::from_slice(include_bytes!(
            "../../../../../qa/site-plugins/data/visit.json"
        ))
        .unwrap();
        dishes(
            nodes,
            1,
            0,
            &rules,
            &Url::parse("https://entry.example/record/5/menu").unwrap(),
        )
    }

    #[test]
    fn a_counted_menu_group_cannot_extend_to_the_next_list() {
        let expected = vec![
            json!({"name":"Red","price_krw":3000}),
            json!({"name":"Blue","price_krw":4000}),
        ];
        let mut nodes = section();
        assert_eq!(read(&nodes), expected);
        nodes[2].name = "No shortcut".into();
        assert_eq!(read(&nodes), expected);
        nodes[7].flags |= flag::AD;
        assert_eq!(read(&nodes), Vec::<Value>::new());
        nodes[2].name = "Seasonal".into();
        assert_eq!(read(&nodes), expected);
    }

    #[test]
    fn a_scrolling_strip_of_menu_links_must_be_local_flat_and_unambiguous() {
        let mut nodes = section();
        nodes[7].role = "article".into();
        let mut strip = node("generic", "");
        strip.flags = flag::SCROLLER;
        strip.parent = 0;
        strip.end = 5;
        let mut other = nodes[2].clone();
        other.name = "A different category".into();
        nodes.splice(2..2, [strip, other]);
        for (i, n) in nodes.iter_mut().enumerate() {
            if i == 0 || i >= 4 {
                n.end += 2;
            }
            if i == 3 || i == 4 {
                n.parent = 2;
            } else if n.parent >= 4 {
                n.parent += 2;
            }
        }
        nodes[3].end = 4;
        assert_eq!(read(&nodes).len(), 2);
        let changes: &[fn(&mut [Node])] = &[
            |v| v[2].flags = 0,
            |v| v[2].flags |= flag::AD,
            |v| v[2].frame = 1,
            |v| v[2].role = "article".into(),
            |v| v[2].end = 6,
            |v| v[3].name = "Seasonal".into(),
            |v| v[3].anchor = Some("https://elsewhere.example/record/5/menu#".into()),
            |v| v[4].parent = 3,
            |v| v[4].flags |= flag::UNDRAWN,
            |v| v[4].name = "No matching category".into(),
        ];
        for (i, change) in changes.iter().enumerate() {
            let mut altered = nodes.clone();
            change(&mut altered);
            assert!(read(&altered).is_empty(), "case {i}");
        }
    }

    #[test]
    fn a_count_does_not_authorize_unrelated_or_unverified_prices() {
        let cases: &[fn(&mut [Node])] = &[
            |v| v[0].role = "article".into(),
            |v| v[1].name = "Seasonal".into(),
            |v| v[3].shown = Some("Seasonal · 3".into()),
            |v| v[3].shown = None,
            |v| v[3].name = "Seasonal · 2".into(),
            |v| v[4].flags |= flag::AD,
            |v| v[5].flags |= flag::UNDRAWN,
            |v| v[6].frame = 1,
            |v| v[6].parent = 7,
            |v| v[6].shown = Some("Blue · 3,500~4,000원".into()),
            |v| v[6].anchor = Some("https://elsewhere.example/record/5/menu#".into()),
            |v| v[6].anchor = Some("https://entry.example/record/5/menu?target=other#".into()),
        ];
        for (i, change) in cases.iter().enumerate() {
            let mut nodes = section();
            change(&mut nodes);
            assert!(read(&nodes).is_empty(), "case {i}");
        }
    }

    #[test]
    fn a_badge_heading_needs_matching_badges_on_the_whole_list() {
        let mut nodes = section();
        nodes[3].name = "FeaturedMenu".into();
        nodes[3].shown = None;
        nodes[5].shown = Some("Featured · Red · 3,000원".into());
        assert_eq!(read(&nodes), Vec::<Value>::new());
        nodes[6].shown = Some("Featured · Blue · 4,000원".into());
        assert_eq!(read(&nodes).len(), 2);
        nodes[3].name = "RelatedMenu".into();
        assert_eq!(read(&nodes), Vec::<Value>::new());
    }
    #[test]
    fn only_a_single_explicit_price_at_the_end_of_a_dish_is_evidence() {
        let badges = &["대표".to_owned(), "신규".to_owned()];
        for (row, name, price) in [
            ("대표 · 국수 · 9,500원", "국수", 9500),
            ("신규 · 만두 · 4,800원", "만두", 4800),
            ("신규 · 대표 · 쌀국수 · 8,000원", "쌀국수", 8000),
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
