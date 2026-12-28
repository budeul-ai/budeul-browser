//! Extract only explicit, bounded public facts from a single row or the selected detail.
use super::{Failure, Observation, Result, Row, evidence::product_key};
use crate::tree::{Node, PART, flag};
use nb_api::PageText;
use nb_plugin::Package;
use serde_json::{Value, json};
use std::ops::Range;
use url::Url;

pub(super) fn clean(s: &str) -> Option<String> {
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
pub(super) fn field<'a>(tags: &[String], nodes: &[&'a Node]) -> Option<&'a str> {
    unique(nodes.iter().enumerate().filter_map(|(i, n)| {
        // Control names (for example, multiple radios named "색상") are
        // not field captions for the next node.
        if matches!(n.role.as_ref(), "radio" | "checkbox" | "combobox") {
            return None;
        }
        let name = n.said().trim_start_matches('\u{200b}');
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

fn rating(label: &str) -> bool {
    let Some((whole, fraction)) = label.strip_prefix("별점 ").and_then(|s| s.split_once('.'))
    else {
        return false;
    };
    matches!(whole, "0" | "1" | "2" | "3" | "4" | "5")
        && (1..=2).contains(&fraction.len())
        && fraction
            .bytes()
            .all(|c| c.is_ascii_digit() && (whole != "5" || c == b'0'))
}

/// A header can carry a badge before the name and a trailing rating. Accept that
/// shape only for text segmented by layout, never a literal separator in
/// an unrelated label. Both name and category must be complete parts.
fn place_identity(node: &Node, row: &Row) -> bool {
    let mut parts = node.said().split(PART);
    let first = parts.next();
    let second = parts.next();
    if first == Some(&row.label) {
        return second == Some(&row.secondary);
    }
    node.role == "text"
        && node.shown.is_some()
        && !node.name.contains(PART)
        && first.is_some_and(|s| !s.is_empty() && s != row.secondary)
        && second == Some(&row.label)
        && parts.next() == Some(&row.secondary)
        && parts.next().is_none_or(rating)
        && parts.next().is_none()
}

pub(super) fn place_detail(p: &Package, nodes: &[&Node], row: &Row) -> Observation<Value> {
    let mut headings = nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.role == "heading" && n.level == 1);
    let Some((title, heading)) = headings.next() else {
        tracing::debug!(stage = "heading_pending", "place detail verification");
        return Observation::waiting_for_detail();
    };
    if headings.next().is_some() || heading.said() != row.label {
        tracing::debug!(stage = "heading_mismatch", "place detail verification");
        return Observation::waiting_for_detail();
    }
    // A following section may describe a different place. It must not
    // supply the selected branch's identity or fill missing contact fields.
    let body = &nodes[title + 1..];
    let end = body
        .iter()
        .position(|n| matches!(n.role.as_ref(), "heading" | "article"))
        .unwrap_or(body.len());
    let nodes = &body[..end];
    let matched = nodes
        .iter()
        .take(12)
        .take_while(|n| n.role != "listitem")
        .any(|n| place_identity(n, row));
    if !matched {
        tracing::debug!(stage = "category_pending", "place detail verification");
        return Observation::waiting_for_detail();
    }
    let get = |k: &str| field(&p.detail.fields[k], nodes).and_then(clean);
    let group = unique(nodes.iter().filter_map(|n| {
        p.detail.fields["group_seating"]
            .iter()
            .find(|tag| n.said().split(PART).any(|s| s == *tag))
            .cloned()
    }));
    Observation::Ready(
        json!({"status":"ok","verified_by":p.detail.binding,"label":row.label,"category":row.secondary,
        "address":get("address"),"hours":get("hours"),"group_seating":group}),
    )
}

pub(super) fn money(s: &str) -> Option<u64> {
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

/// A promotion can be exposed only in the accessible name of a product
/// link. Match labels as whole leading phrases, never inside product words.
pub(super) fn sponsored_link(name: &str, labels: &[String]) -> bool {
    labels.iter().any(|label| {
        name.strip_prefix(label)
            .is_some_and(|tail| tail.starts_with(char::is_whitespace))
    })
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

/// Store links in the selling panel refer to the store root. An arbitrary
/// occurrence of the seller's name in a banner or a review cannot identify it.
fn storefront(href: &str, store: &Url) -> bool {
    Url::parse(href).is_ok_and(|link| {
        link.username().is_empty()
            && link.password().is_none()
            && link.origin() == store.origin()
            && link.path().trim_end_matches('/') == store.path()
    })
}

fn delivery_fee(text: &str) -> Option<u64> {
    let text = text.trim_start_matches('\u{200b}');
    if text == "무료배송" {
        return Some(0);
    }
    if let Some(tail) = text.strip_prefix("배송비 ") {
        if tail.split_whitespace().next() == Some("무료배송") {
            return shipping(text);
        }
        return money(tail);
    }
    None
}

pub(super) fn product_detail(
    p: &Package,
    nodes: &[&Node],
    row: &Row,
    route: Option<&nb_plugin::BrandRoute>,
    store_url: &Url,
    loaded: bool,
) -> Result<Observation<Value>> {
    let Some(store) = nodes.iter().position(|n| {
        n.role == "link"
            && n.href
                .as_deref()
                .is_some_and(|href| storefront(href, store_url))
    }) else {
        return Ok(Observation::waiting_for_detail());
    };
    let Some(label) = nodes
        .iter()
        .enumerate()
        .skip(store + 1)
        .find_map(|(i, n)| (n.role == "heading").then_some(i))
    else {
        return Ok(Observation::waiting_for_detail());
    };
    let region = nodes[label + 1..]
        .iter()
        .take_while(|n| n.role != "heading")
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
    let offer_ready = amount.is_some() || availability == "sold_out";
    let seller = route.map_or(row.secondary.as_str(), |r| r.detail_seller.as_str());
    let seller_conflict = nodes[store..label].iter().any(|n| {
        n.role == "link"
            && n.href
                .as_deref()
                .is_some_and(|href| storefront(href, store_url))
            && n.said().split(PART).next() != Some(seller)
    });
    if seller_conflict || !title_matches(nodes[label].said(), &row.label, route) {
        // A placeholder without a selling panel is not a conflicting offer.
        if !loaded || !offer_ready {
            return Ok(Observation::waiting_for_detail());
        }
        return Err(Failure("detail_mismatch"));
    }
    if nodes[label + 1..]
        .iter()
        .any(|n| n.role == "heading" && title_matches(n.said(), &row.label, route))
    {
        return Err(Failure("detail_mismatch"));
    }
    let shown = clean(nodes[label].said()).ok_or(Failure("detail_mismatch"))?;
    let fee = unique(region.iter().filter_map(|n| delivery_fee(n.said())))
        .or_else(|| get("shipping").and_then(money));
    let value = json!({"status":"ok","verified_by":p.detail.binding,"label":shown,"seller":seller,
        "price_krw":amount,"shipping_krw":fee,"option":get("option").and_then(clean),"availability":availability});
    if offer_ready {
        Ok(Observation::Ready(value))
    } else {
        // The store shell can already have the correct title and review count.
        // Never substitute the list price for a missing detail price.
        Ok(Observation::Pending {
            on_timeout: Ok(value),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::tests::node;

    #[test]
    fn place_metadata_can_start_with_a_separate_badge_but_not_another_branch() {
        let p = Package::parse(
            include_bytes!("../../../../qa/site-plugins/data/places.json"),
            false,
        )
        .unwrap();
        let row = Row {
            target: 0,
            identity: "샘플 분점\0일식".into(),
            label: "샘플 분점".into(),
            secondary: "일식".into(),
            price: None,
            shipping: None,
        };
        let verify = |heading: &str, parts: &str, drawn: bool| {
            let mut title = node("heading", heading);
            title.level = 1;
            let mut info = node("text", parts);
            if drawn {
                info.name = parts.replace(PART, " ").into();
                info.shown = Some(parts.into());
            }
            let caption = node("text", "주소");
            let address = node("button", "예시로 10");
            match place_detail(&p, &[&title, &info, &caption, &address], &row) {
                Observation::Ready(data) => Some(data),
                Observation::Pending { .. } => None,
            }
        };
        for (info, drawn) in [
            ("샘플 분점 · 일식", false),
            ("안내 · 샘플 분점 · 일식", true),
            ("안내 · 샘플 분점 · 일식 · 별점 4.65", true),
            ("안내 · 샘플 분점 · 일식 · 별점 5.0", true),
        ] {
            let data = verify("샘플 분점", info, drawn).expect("matching detail");
            assert_eq!(data["address"], "예시로 10");
            assert_eq!(data["label"], "샘플 분점");
            assert_eq!(data["category"], "일식");
        }
        for (title, info, drawn) in [
            ("샘플 본점", "안내 · 샘플 분점 · 일식", true),
            ("샘플 분점", "안내 · 샘플 본점 · 일식", true),
            ("샘플 분점", "안내 · 샘플 분점 · 일식당", true),
            ("샘플 분점", "안내 · 샘플 분점 · 일식", false),
            ("샘플 분점", "안내 · 샘플 분점 · 카페 · 일식", true),
            ("샘플 분점", "샘플 분점 · 카페 · 일식", true),
            ("샘플 분점", "추천 · 다른 곳 · 샘플 분점 · 일식", true),
            ("샘플 분점", "안내 · 샘플 분점 · 일식 · 별점 4.65", false),
            ("샘플 분점", "안내 · 샘플 분점 · 일식 · 별점 5.01", true),
            ("샘플 분점", "안내 · 샘플 분점 · 일식 · 별점 NaN", true),
            (
                "샘플 분점",
                "안내 · 샘플 분점 · 일식 · 별점 4.6 · 카페",
                true,
            ),
            ("샘플 분점", "안내 · 샘플 분점 · 카페 · 별점 4.6", true),
            ("샘플 분점", "안내 · 샘플 분점 · 일식 · 다른 곳", true),
        ] {
            assert!(verify(title, info, drawn).is_none(), "{info}");
        }
    }

    #[test]
    fn related_places_never_supply_fields_for_the_selected_entry() {
        let p = Package::parse(
            include_bytes!("../../../../qa/site-plugins/data/places.json"),
            false,
        )
        .unwrap();
        let row = Row {
            target: 0,
            identity: "가게\0한식".into(),
            label: "가게".into(),
            secondary: "한식".into(),
            price: None,
            shipping: None,
        };
        let mut title = node("heading", "가게");
        title.level = 1;
        let info = node("text", "가게 · 한식");
        let mut related = node("heading", "관련 매장");
        related.level = 2;
        let caption = node("text", "주소");
        let other = node("button", "다른 곳의 주소");
        let group = node("text", "단체석");
        let rows = [&title, &info, &related, &caption, &other, &group];
        let Observation::Ready(data) = place_detail(&p, &rows, &row) else {
            panic!("known title")
        };
        assert_eq!(data["address"], Value::Null);
        assert_eq!(data["group_seating"], Value::Null);
        for bad in [
            vec![&title, &related, &info],
            vec![&title, &info, &title],
            vec![&title, &node("listitem", ""), &info],
        ] {
            assert!(matches!(
                place_detail(&p, &bad, &row),
                Observation::Pending { .. }
            ));
        }
    }

    #[test]
    fn a_verified_store_shell_waits_for_price_but_a_conflicting_offer_stops() {
        let p = Package::parse(
            include_bytes!("../../../../qa/site-plugins/data/products.json"),
            false,
        )
        .expect("shopping rules");
        let url = Url::parse("https://shop.example/demo").expect("store");
        let row = Row {
            target: 0,
            identity: "https://shop.example/demo/products/123".into(),
            label: "마우스 M".into(),
            secondary: "모의 상점".into(),
            price: Some(12300),
            shipping: None,
        };
        let mut store = node("link", "모의 상점");
        store.href = Some(url.as_str().into());
        let title = node("heading", "마우스 M");
        let rating = node("text", "평점 4.95");
        let price = node("text", "상품 가격 12,800원");
        let option = node("text", "색상 블랙");
        let radio = node("radio", "색상");
        let more = node("button", "모든 옵션 보기");
        let check = |nodes: &[&Node]| product_detail(&p, nodes, &row, None, &url, true);
        let Ok(Observation::Pending {
            on_timeout: Ok(shell),
        }) = check(&[&store, &title, &rating])
        else {
            panic!("a shell should wait");
        };
        assert!(shell["price_krw"].is_null());
        let Ok(Observation::Ready(data)) =
            check(&[&store, &title, &rating, &price, &option, &radio, &more])
        else {
            panic!("an explicit offer should resolve");
        };
        assert_eq!(data["price_krw"], 12800);
        assert_eq!(data["option"], "블랙");
        store.name = "다른 판매자".into();
        assert!(matches!(
            check(&[&store, &title, &price]),
            Err(Failure("detail_mismatch"))
        ));
    }

    #[test]
    fn storefront_requires_the_exact_store_on_the_product_origin() {
        let store = Url::parse("https://brand.example/demo").expect("store");
        assert!(storefront(
            "https://brand.example/demo/?source=header",
            &store
        ));
        for other in [
            "https://brand.example/other",
            "https://brand.example/demo/products/123",
            "https://shop.example/demo",
            "https://brand.example.evil.example/demo",
            "https://not-a-store@brand.example/demo",
            "https://brand.example/demo-2",
        ] {
            assert!(!storefront(other, &store), "{other}");
        }
    }

    #[test]
    fn promotion_labels_only_match_at_a_word_boundary() {
        let p = Package::parse(
            include_bytes!("../../../../qa/site-plugins/data/products.json"),
            false,
        )
        .expect("shopping rules");
        for name in [
            "플러스세일 광고 판매자",
            "슈퍼적립 광고 상점",
            "광고 판매점",
        ] {
            assert!(sponsored_link(name, &p.search.ad_labels), "{name}");
        }
        for name in [
            "광고판 판매자",
            "일반 판매자 새 창에서 열림 디지털 광고판",
            "플러스세일 일반 판매자",
        ] {
            assert!(!sponsored_link(name, &p.search.ad_labels), "{name}");
        }
    }

    #[test]
    fn detail_fee_does_not_read_points_as_the_delivery_cost() {
        assert_eq!(
            delivery_fee("\u{200b}배송비 무료배송 적립 최대 적립 포인트 3,000원"),
            Some(0)
        );
        assert_eq!(delivery_fee("배송비 3,000원"), Some(3000));
        for text in [
            "혜택 1,000원",
            "배송비 5만원 이상 무료배송",
            "배송비 착불",
            "배송비 무료배송 조건부",
        ] {
            assert_eq!(delivery_fee(text), None, "{text}");
        }
    }

    #[test]
    fn brand_matching_keeps_model_and_option() {
        let rule = nb_plugin::BrandRoute {
            from_origin: "https://a.example".into(),
            to_origin: "https://b.example".into(),
            from_store: "main".into(),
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
            include_bytes!("../../../../qa/site-plugins/data/products.json"),
            false,
        )
        .expect("bundled shopping rules");
        let route = p
            .detail
            .brand_routes
            .iter()
            .find(|r| {
                r.store == "maker"
                    && r.listing_seller == "Maker Store"
                    && r.detail_seller == "Official"
            })
            .expect("verified public seller");
        let list = "메이커 메이커G 게이밍 마우스 PRO X3 SUPERSTRIKE 정품, 블랙";
        let detail = "메이커코리아 공식 G PRO X3 SUPERSTRIKE 게이밍 마우스 블랙";
        assert!(title_matches(detail, list, Some(route)));
        assert!(!title_matches(
            &detail.replace("블랙", "화이트"),
            list,
            Some(route)
        ));
        let vague = "메이커 무선 마우스";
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
