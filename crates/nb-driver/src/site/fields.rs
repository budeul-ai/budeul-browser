//! Extract only explicit, bounded public facts from a single row or the selected detail.
use super::{Failure, Result, Row, evidence::product_key};
use crate::tree::{Node, PART, flag};
use nb_api::PageText;
use nb_plugin::Package;
use serde_json::{Value, json};
use std::ops::Range;
use url::Url;

fn clean(s: &str) -> Option<String> {
    let text = s.trim();
    if text.is_empty() || text.chars().count() > 256 {
        return None;
    }
    Some(PageText(text).to_string())
}
fn unique<T>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let one = values.next()?;
    values.next().is_none().then_some(one)
}
fn field<'a>(tags: &[String], nodes: &[&'a Node]) -> Option<&'a str> {
    unique(nodes.iter().enumerate().filter_map(|(i, n)| {
        let name = n.said();
        for tag in tags {
            if name == tag {
                return nodes
                    .get(i + 1)
                    .filter(|s| matches!(s.role.as_ref(), "text" | "button" | "link"))
                    .map(|s| s.said());
            }
            if let Some(rest) = name.strip_prefix(tag).and_then(|s| {
                s.strip_prefix(PART)
                    .or_else(|| s.strip_prefix(": "))
                    .or_else(|| s.strip_prefix(' '))
            }) {
                return Some(rest);
            }
        }
        None
    }))
}

pub(super) fn place(nodes: &[Node], range: Range<usize>) -> Option<Row> {
    let target = range
        .filter(|&i| {
            let n = &nodes[i];
            n.role == "button" && n.has(flag::REFABLE) && !n.has(flag::DISABLED | flag::UNDRAWN)
        })
        .take(2)
        .find(|&i| nodes[i].said().contains(PART))?;
    let title = nodes[target].said();
    let (label, category) = (
        clean(title.split(PART).next()?)?,
        clean(title.rsplit(PART).next()?)?,
    );
    if matches!(
        label.as_str(),
        "예약" | "결제" | "주문" | "전화" | "리뷰" | "저장" | "길찾기" | "영업 중" | "영업 종료"
    ) || category.starts_with("리뷰")
        || category.starts_with("별점")
        || category.contains("영업")
    {
        return None;
    }
    Some(Row {
        target,
        identity: format!("{label}\0{category}"),
        label,
        secondary: category,
        price: None,
        shipping: None,
    })
}

pub(super) fn place_detail(p: &Package, nodes: &[&Node], row: &Row) -> Result<Value> {
    let title = nodes
        .iter()
        .position(|n| n.role == "heading" && n.level == 1 && n.said() == row.label)
        .ok_or(Failure("detail_mismatch"))?;
    let category = nodes.iter().skip(title + 1).take(12).any(|n| {
        let mut parts = n.said().split(PART);
        parts.next() == Some(row.label.as_str()) && parts.any(|s| s == row.secondary)
    });
    if !category {
        return Err(Failure("detail_mismatch"));
    }
    let get = |k: &str| field(&p.detail.fields[k], nodes).and_then(clean);
    let group = unique(nodes.iter().filter_map(|n| {
        p.detail.fields["group_seating"]
            .iter()
            .find(|tag| n.said().split(PART).any(|s| s == *tag))
            .cloned()
    }));
    Ok(
        json!({"status":"ok","verified_by":p.detail.binding,"label":row.label,"category":row.secondary,
        "address":get("address"),"hours":get("hours"),"group_seating":group}),
    )
}

fn money(s: &str) -> Option<u64> {
    let n = s.trim().strip_suffix('원')?.trim();
    let mut groups = n.split(',');
    let lead = groups.next()?;
    if lead.is_empty()
        || !lead.bytes().all(|c| c.is_ascii_digit())
        || (n.contains(',') && lead.len() > 3)
        || !groups.all(|g| g.len() == 3 && g.bytes().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    n.replace(',', "")
        .parse::<u64>()
        .ok()
        .filter(|v| (1..=9_007_199_254_740_991).contains(v))
}
fn price(label: &str, text: &str) -> Option<u64> {
    let tail = text.strip_prefix(label)?.trim_start_matches([' ', '·']);
    let value = if tail.starts_with("할인 전 판매가") {
        tail.split_once("% 할인 ")?.1
    } else {
        tail
    };
    let end = value.find('원')? + "원".len();
    money(&value[..end])
}
fn shipping(text: &str) -> Option<u64> {
    if text.contains("조건부")
        || text.contains("이상 무료")
        || text.contains("이상 구매")
        || text.contains("착불")
    {
        return None;
    }
    if text.split_whitespace().any(|s| s == "무료배송") {
        return Some(0);
    }
    let tail = text.split_once("배송비 ")?.1;
    money(&tail[..tail.find('원')? + "원".len()])
}

pub(super) fn product(p: &Package, nodes: &[Node], range: Range<usize>) -> Option<Row> {
    let mut options = range.clone().filter_map(|i| {
        let n = &nodes[i];
        if n.role != "link" || n.has(flag::UNDRAWN | flag::DISABLED) || !n.has(flag::REFABLE) {
            return None;
        }
        let url = Url::parse(n.href.as_deref()?).ok()?;
        Some((i, product_key(p, &url)?))
    });
    let (target, identity) = options.next()?;
    if options.any(|(_, other)| other != identity) {
        return None;
    }
    let suffix = p.search.product_label_suffix.as_deref()?;
    let label = unique(range.clone().filter_map(|i| {
        let n = &nodes[i];
        (n.role == "button")
            .then_some(n.said())?
            .strip_suffix(suffix)
            .and_then(clean)
    }))?;
    let seller = unique(range.clone().filter_map(|i| {
        let n = &nodes[i];
        if i == target || n.role != "link" || n.said().contains(&label) {
            return None;
        }
        let mut parts = n.said().split(PART);
        let first = parts.next()?;
        if !parts.all(|v| p.search.seller_badges.iter().any(|b| v == b)) {
            return None;
        }
        clean(first)
    }))?;
    let sale = unique(range.filter_map(|i| {
        let n = &nodes[i];
        (matches!(n.role.as_ref(), "text" | "paragraph") && n.said().starts_with(&label))
            .then_some(n.said())
    }));
    Some(Row {
        target,
        identity,
        price: sale.and_then(|s| price(&label, s)),
        shipping: sale.and_then(shipping),
        secondary: seller,
        label,
    })
}

/// Compare complete product tokens, not substrings. Brand spellings must be
/// supplied by the signed merchant route. Keep variant, count, and model tokens.
fn brand_words(title: &str, names: &[String]) -> Option<Vec<String>> {
    let mut found = false;
    let mut words = Vec::new();
    for word in title
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
    {
        let prefix = names
            .iter()
            .filter(|s| word.starts_with(s.as_str()))
            .max_by_key(|s| s.len());
        let rest = if let Some(label) = prefix {
            found = true;
            &word[label.len()..]
        } else {
            word
        };
        if !matches!(rest, "" | "공식" | "정품") {
            words.push(rest.to_ascii_lowercase());
        }
    }
    let sku = words.iter().any(|word| {
        word.bytes().any(|b| b.is_ascii_digit()) && word.bytes().any(|b| b.is_ascii_alphabetic())
    });
    words.sort_unstable();
    (found && sku && words.len() >= 2).then_some(words)
}

fn title_matches(actual: &str, expected: &str, rule: Option<&nb_plugin::BrandRoute>) -> bool {
    match rule {
        None => actual == expected,
        Some(route) => brand_words(actual, &route.brand_names)
            .is_some_and(|words| Some(words) == brand_words(expected, &route.brand_names)),
    }
}

pub(super) fn product_detail(
    p: &Package,
    nodes: &[&Node],
    row: &Row,
    route: Option<&nb_plugin::BrandRoute>,
) -> Result<Value> {
    let label = unique(nodes.iter().enumerate().filter_map(|(i, n)| {
        (n.role == "heading" && title_matches(n.said(), &row.label, route)).then_some(i)
    }))
    .ok_or(Failure("detail_mismatch"))?;
    let shown = clean(nodes[label].said()).ok_or(Failure("detail_mismatch"))?;
    let seller = route.map_or(row.secondary.as_str(), |r| r.detail_seller.as_str());
    if !nodes.iter().take(label + 1).any(|n| {
        matches!(n.role.as_ref(), "link" | "heading" | "text")
            && n.said().split(PART).next() == Some(seller)
    }) {
        return Err(Failure("detail_mismatch"));
    }
    let region = nodes[label..]
        .iter()
        .take_while(|n| n.role != "heading" || n.said() == shown)
        .take(85)
        .copied()
        .collect::<Vec<_>>();
    let tags = &p.detail.fields;
    let matches = |k: &str| region.iter().any(|n| tags[k].iter().any(|t| n.said() == t));
    let availability = match (matches("in_stock"), matches("sold_out")) {
        (true, false) => "in_stock",
        (false, true) => "sold_out",
        _ => "unknown",
    };
    let get = |k: &str| field(&tags[k], &region);
    let amount = get("price").and_then(money);
    let fee = if region.iter().any(|n| n.said() == "무료배송") {
        Some(0)
    } else {
        get("shipping").and_then(money)
    };
    Ok(
        json!({"status":"ok","verified_by":p.detail.binding,"label":shown,"seller":seller,
        "price_krw":amount,"shipping_krw":fee,"option":get("option").and_then(clean),"availability":availability}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn brand_matching_keeps_model_and_option() {
        let rule = nb_plugin::BrandRoute {
            store: "shop".to_owned(),
            listing_seller: "Store".to_owned(),
            detail_seller: "Official Store".to_owned(),
            brand_names: vec!["브랜드".into(), "브랜드코리아".into()],
        };
        let list = "브랜드 브랜드G 무선 마우스 M70 정품, 블랙";
        let detail = "브랜드코리아 공식 G M70 무선 마우스 블랙";
        assert!(title_matches(detail, list, Some(&rule)));
        assert!(!title_matches(detail, list, None));
        for changed in [
            detail.replace("블랙", "핑크"),
            detail.replace("M70", "M71"),
            detail.replace("브랜드", "기타"),
            format!("{detail} 2개"),
        ] {
            assert!(!title_matches(&changed, list, Some(&rule)));
        }
    }
    #[test]
    fn store_redirect_needs_a_model_even_when_titles_are_identical() {
        let p = Package::parse(
            include_bytes!("../../../../plugins/navershopping.json"),
            false,
        )
        .expect("bundled shopping rules");
        let route = p
            .detail
            .brand_routes
            .iter()
            .find(|r| {
                r.store == "logitech"
                    && r.listing_seller == "로지텍 공식온라인 공식우수셀러"
                    && r.detail_seller == "로지텍코리아 브랜드 스토어"
            })
            .expect("verified public seller");
        let list = "로지텍 로지텍G 게이밍 마우스 PRO X3 SUPERSTRIKE 정품, 블랙";
        let detail = "로지텍코리아 공식 G PRO X3 SUPERSTRIKE 게이밍 마우스 블랙";
        assert!(title_matches(detail, list, Some(route)));
        assert!(!title_matches(
            &detail.replace("블랙", "화이트"),
            list,
            Some(route)
        ));
        let vague = "로지텍 무선 마우스";
        assert!(!title_matches(vague, vague, Some(route)));
        assert!(title_matches(vague, vague, None));
    }

    #[test]
    fn no_guessing_prices() {
        assert_eq!(price("Mouse M", "Mouse M12,500원 내일 도착"), Some(12500));
        assert_eq!(
            price(
                "Mouse M",
                "Mouse M 할인 전 판매가 19,000원 10% 할인 17,100원 무료배송"
            ),
            Some(17100)
        );
        for s in [
            "Mouse M 회원가 5,000원",
            "Other 100원",
            "Mouse M 할인 전 판매가 3,000원",
            "Mouse M10,00원",
            "Mouse M 포인트 1,000원",
            "Mouse M0원",
        ] {
            assert_eq!(price("Mouse M", s), None, "{s}");
        }
        assert_eq!(shipping("무료배송"), Some(0));
        assert_eq!(shipping("5만원 이상 무료배송"), None);
        assert_eq!(shipping("배송비 3,000원 내일"), Some(3000));
    }
}
