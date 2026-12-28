//! Read only an already opened menu. Item URLs are evidence, never actions.
use super::{Failure, Result, Value, flag, prices::verified_prices};
use crate::{
    site::fields,
    tree::{Node, PART},
};
use nb_plugin::OrderMenu;
use url::Url;

fn dish(text: &str, spec: &OrderMenu) -> Option<(String, u64)> {
    let mut parts = text
        .split(PART)
        .skip_while(|v| spec.badges.iter().any(|b| b == v));
    let name = fields::clean(parts.next()?)?;
    if name.chars().count() > 80 || text.contains(['~', '～', '+', '–']) {
        return None;
    }
    let mut rest = parts.collect::<Vec<_>>();
    let tail = rest.pop()?;
    let last = tail
        .strip_suffix(&spec.thumbnail)
        .unwrap_or(tail)
        .trim_end();
    let price = if let Some(count) = last
        .strip_prefix(&spec.order_count)
        .and_then(|v| v.strip_prefix(' '))
    {
        if count.is_empty() || !count.bytes().all(|c| c.is_ascii_digit() || c == b',') {
            return None;
        }
        rest.pop()?
    } else {
        last
    };
    let value = price.split_whitespace().last()?;
    let amount = fields::money(value)?;
    let before = text.rsplit_once(value)?.0;
    if before.trim_end().ends_with('-')
        || before
            .split('원')
            .take(before.matches('원').count())
            .any(|s| s.trim_end().ends_with(|c: char| c.is_ascii_digit()))
    {
        return None;
    }
    Some((name, amount))
}

fn channel(nodes: &[Node], start: usize, spec: &OrderMenu) -> Option<&'static str> {
    let mut controls = nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.role == "tablist" && n.said() == spec.channel_selector);
    if let Some((i, group)) = controls.next() {
        if controls.next().is_some() {
            return None;
        }
        let mut selected = nodes
            .get(i + 1..(group.end as usize).checked_sub(start)?)?
            .iter()
            .filter(|n| {
                n.role == "tab" && n.has(flag::SELECTED) && !n.has(flag::UNDRAWN | flag::AD)
            });
        let name = selected.next()?.said();
        if selected.next().is_some() {
            return None;
        }
        if name == spec.pickup {
            return Some("pickup");
        }
        if name == spec.dine_in {
            return Some("dine_in");
        }
        return None;
    }
    nodes
        .iter()
        .take(32)
        .any(|n| {
            n.role == "text"
                && !n.has(flag::UNDRAWN | flag::AD)
                && n.said().starts_with(&spec.pickup_notice)
        })
        .then_some("pickup")
}

// Some providers print a chain name in front of the complete branch
// heading. Accept one repeated first word only, on the exact menu path.
fn same_branch(title: &str, label: &str, area: Option<&str>) -> bool {
    if title == label {
        return true;
    }
    if let Some((brand, rest)) = label.split_once(' ')
        && brand.chars().count() >= 2
        && !rest.is_empty()
        && title.strip_prefix(brand).and_then(|v| v.strip_prefix(' ')) == Some(label)
    {
        return true;
    }
    title
        .strip_prefix(label)
        .and_then(|v| v.strip_prefix(' '))
        .is_some_and(|suffix| suffix.chars().count() >= 2 && Some(suffix) == area)
}

pub(super) fn read(
    nodes: &[Node],
    frame: u16,
    spec: &OrderMenu,
    doc: &Url,
    label: &str,
    area: Option<&str>,
    reason: &mut &'static str,
) -> Result<Option<(&'static str, Vec<Value>)>> {
    let Some((start, _)) = nodes.iter().enumerate().find(|(_, n)| n.frame == frame) else {
        return Ok(None);
    };
    let end = nodes
        .iter()
        .skip(start)
        .position(|n| n.frame != frame)
        .map_or(nodes.len(), |len| start + len);
    let visible = |n: &Node| n.frame == frame && !n.has(flag::AD | flag::UNDRAWN | flag::SECRET);
    let mut heads = nodes[start..end]
        .iter()
        .filter(|n| visible(n) && n.role == "heading" && n.level == 1);
    let Some(head) = heads.next() else {
        return Ok(None);
    };
    if heads.next().is_some() || !same_branch(head.said(), label, area) {
        return Err(Failure("detail_mismatch"));
    }
    let Some(source) = channel(&nodes[start..end], start, spec) else {
        *reason = "channel_unconfirmed";
        return Ok(None);
    };
    *reason = "price_unconfirmed";
    let mut rows = Vec::new();
    for n in &nodes[start..end] {
        if visible(n)
            && (matches!(n.role.as_ref(), "article" | "contentinfo")
                || (n.role == "heading" && n.level != 1))
        {
            break;
        }
        if !visible(n) || n.role != "link" {
            continue;
        }
        let Some(parent) = nodes.get(n.parent as usize) else {
            continue;
        };
        if !visible(parent) || parent.role != "list" {
            continue;
        }
        let Some(link) = n
            .href
            .as_deref()
            .or(n.anchor.as_deref())
            .and_then(|s| Url::parse(s).ok())
        else {
            continue;
        };
        if link.origin() != doc.origin()
            || link.path() != doc.path()
            || !link.username().is_empty()
            || link.password().is_some()
        {
            continue;
        }
        if let Some(item) = dish(n.said(), spec) {
            rows.push(item);
        }
    }
    let list = verified_prices(rows);
    Ok((!list.is_empty()).then_some((source, list)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::tests::node;
    #[test]
    fn only_one_repeated_brand_preserves_a_complete_branch_name() {
        let check = |text| same_branch(text, "테스트 동문점", Some("동문"));
        assert!(check("테스트 동문점"));
        assert!(check("테스트 테스트 동문점"));
        assert!(check("테스트 동문점 동문"));
        for other in [
            "테스트 서문점",
            "테스트 테스트 서문점",
            "테스트 테스트 테스트 동문점",
            "다른 테스트 동문점",
            "테스트 동문점 서문",
            "테스트 동문점 2호점",
        ] {
            assert!(!check(other), "{other}");
        }
    }
    fn rules() -> OrderMenu {
        serde_json::from_slice(include_bytes!(
            "../../../../../qa/site-plugins/data/order.json"
        ))
        .unwrap()
    }
    #[test]
    fn a_price_must_not_come_from_the_badge_count_or_a_range() {
        let spec = rules();
        for valid in [
            "New · bread · 2,500원 · Orders 7 Image",
            "bread · fresh 2,500원 Image",
            "bread · 2,500원",
        ] {
            assert_eq!(dish(valid, &spec), Some(("bread".into(), 2500)));
        }
        for invalid in [
            "bread · Orders 7",
            "bread · 2,500원 ~ 4,000원",
            "bread · 500원 · 2,500원",
            "bread · + 2,500원",
            "bread · 5,000원 · coupon 2,500원",
            "bread · 2,500원 · Orders 2,500원",
            "bread · 0원",
        ] {
            assert_eq!(dish(invalid, &spec), None, "{invalid}");
        }
    }
    #[test]
    fn order_origin_and_numeric_path_are_bound() {
        use crate::site::evidence::provider_target;
        let allowed = |s: &str| provider_target(&rules(), &Url::parse(s).unwrap());
        assert!(allowed(
            "https://menu.example/catalog/23/menu/45?language=en"
        ));
        for s in [
            "https://menu.example/catalog/24/menu/45?target=pay",
            "https://shop.example/catalog/23/menu/45",
            "https://menu.example/catalog/shop/menu/45",
            "https://menu.example/catalog/23/menu/45/submit",
            "https://menu.example/catalog/23/menu/45?theme=1&theme=2",
        ] {
            assert!(!allowed(s));
        }
    }
    #[test]
    fn channel_selection_wins_over_a_pickup_notice() {
        let mut nodes = vec![
            node("text", "Takeaway orders only"),
            node("tablist", "Order mode"),
            node("tab", "Takeaway"),
            node("tab", "Dine in"),
        ];
        nodes[1].end = 4;
        let spec = rules();
        assert_eq!(channel(&nodes, 0, &spec), None);
        nodes[3].flags = flag::SELECTED;
        assert_eq!(channel(&nodes, 0, &spec), Some("dine_in"));
        nodes[2].flags = flag::SELECTED;
        assert_eq!(channel(&nodes, 0, &spec), None);
    }
}
