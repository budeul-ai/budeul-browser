//! A route is identified by both endpoint slots, the selected travel mode,
//! the recommended card and its expanded itinerary, all on the same map.
use super::{Failure, Page, Result, Value, VisitRules, flag, json, unique, usable};
use crate::{
    site::fields,
    tree::{Node, PART},
};
use nb_api::site::MAX_STEPS;
use nb_plugin::Package;
use percent_encoding::percent_decode_str;
use std::fmt::Write;
use url::Url;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Endpoint {
    pub name: String,
    pub id: String,
    pub kind: String,
}

fn endpoint(slot: &str) -> Option<Endpoint> {
    let [x, y, name, id, kind]: [&str; 5] = slot.split(',').collect::<Vec<_>>().try_into().ok()?;
    if ![x, y].iter().all(|s| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    }) || id.is_empty()
        || !id.bytes().all(|b| b.is_ascii_digit())
        || !matches!(kind, "PLACE_POI" | "SUBWAY_STATION")
    {
        return None;
    }
    let name = percent_decode_str(name).decode_utf8().ok()?;
    if name.trim().is_empty() || name.chars().any(char::is_control) {
        return None;
    }
    Some(Endpoint {
        name: name.into_owned(),
        id: id.into(),
        kind: kind.into(),
    })
}

pub(super) struct Route {
    pub from: Option<Endpoint>,
    pub to: Option<Endpoint>,
    pub walk: bool,
    pub expanded: bool,
}

impl Route {
    pub fn parse(p: &Package, url: &Url) -> Option<Self> {
        if url.origin() != Url::parse(&p.start).ok()?.origin()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return None;
        }
        let path = url
            .path()
            .strip_prefix(&p.visit.as_ref()?.directions_path)?
            .strip_prefix('/')?;
        let mut parts = path.split('/');
        let from = match parts.next()? {
            "-" => None,
            slot => Some(endpoint(slot)?),
        };
        let to = match parts.next()? {
            "-" => None,
            slot => Some(endpoint(slot)?),
        };
        if parts.next()? != "-" {
            return None;
        }
        let mode = parts.next()?;
        if !matches!(mode, "walk" | "transit" | "car" | "bicycle") {
            return None;
        }
        let expanded = match parts.next() {
            None => false,
            Some("0") if parts.next().is_none() => true,
            _ => return None,
        };
        Some(Self {
            from,
            to,
            walk: mode == "walk",
            expanded,
        })
    }

    pub fn read(p: &Package, page: &Page) -> Result<Self> {
        Self::parse(p, &page.top.url).ok_or(Failure("origin_denied"))
    }
}

pub(super) fn visible(n: &Node) -> bool {
    n.frame == 0 && !n.has(flag::UNDRAWN | flag::AD | flag::SECRET)
}

pub(super) fn control(nodes: &[Node], role: &str, label: &str) -> Option<usize> {
    unique(nodes.iter().enumerate().filter_map(|(i, n)| {
        (visible(n)
            && usable(n)
            && n.role == role
            && n.said() == label
            && n.href.is_none()
            && n.anchor.is_none())
        .then_some(i)
    }))
}

pub(super) fn mode(nodes: &[Node], v: &VisitRules) -> Option<usize> {
    let i = control(nodes, "tab", &v.walking_tab)?;
    let parent = nodes.get(nodes[i].parent as usize)?;
    (visible(parent) && parent.role == "tablist" && parent.said() == v.modes).then_some(i)
}

pub(super) fn walking(nodes: &[Node], v: &VisitRules) -> bool {
    mode(nodes, v).is_some_and(|i| nodes[i].has(flag::SELECTED))
}

fn number(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn metres(s: &str) -> Option<u32> {
    let m = if let Some(km) = s.strip_suffix("km").map(str::trim_end) {
        let (whole, frac) = km.split_once('.').unwrap_or((km, "0"));
        if frac.is_empty() || frac.len() > 3 {
            return None;
        }
        number(whole)?
            .checked_mul(1000)?
            .checked_add(number(frac)? * 10u32.pow(u32::try_from(3 - frac.len()).ok()?))?
    } else {
        number(s.strip_suffix('m')?.trim_end())?
    };
    (m > 0).then_some(m)
}

fn minutes(s: &str) -> Option<u32> {
    let total = if let Some((h, m)) = s.split_once("시간") {
        let m = m.trim();
        let remainder = if m.is_empty() {
            0
        } else {
            number(m.strip_suffix('분')?.trim_end())?
        };
        if remainder >= 60 {
            return None;
        }
        number(h.trim_end())?
            .checked_mul(60)?
            .checked_add(remainder)?
    } else {
        number(s.strip_suffix('분')?.trim_end())?
    };
    (total > 0).then_some(total)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Summary {
    pub distance: u32,
    pub duration: u32,
}

fn children(nodes: &[Node], i: usize) -> impl Iterator<Item = (usize, &Node)> {
    (i + 1..nodes[i].end as usize).filter_map(move |j| {
        let n = nodes.get(j)?;
        (visible(n) && n.parent as usize == i).then_some((j, n))
    })
}

pub(super) fn card(nodes: &[Node], v: &VisitRules) -> Option<(usize, Summary)> {
    unique(nodes.iter().enumerate().filter_map(|(i, n)| {
        if !visible(n) || n.role != "button" || !usable(n) {
            return None;
        }
        let parent = nodes.get(n.parent as usize)?;
        if parent.role != "list" || !visible(parent) {
            return None;
        }
        let mut parts = n.said().split(PART);
        if parts.next()? != v.recommended {
            return None;
        }
        let duration = minutes(parts.next()?)?;
        let distance = metres(parts.next()?)?;
        let child = unique(children(nodes, i).filter_map(|(idx, ch)| {
            (ch.role == "button"
                && ch.said() == v.route_detail
                && usable(ch)
                && ch.href.is_none()
                && ch.anchor.is_none())
            .then_some(idx)
        }))?;
        Some((child, Summary { distance, duration }))
    }))
}

/// The button alone does not identify the route offered above it.
pub(super) fn matching_card(nodes: &[Node], v: &VisitRules, expected: Summary) -> Option<usize> {
    let (button, current) = card(nodes, v)?;
    (current == expected).then_some(button)
}

/// Wait for the old pair to leave the result panel after changing a destination.
pub(super) fn pair(nodes: &[Node], from: &str, to: &str) -> bool {
    nodes.iter().enumerate().any(|(i, n)| {
        visible(n)
            && n.role == "list"
            && children(nodes, i)
                .filter(|(_, c)| c.role == "listitem")
                .map(|(_, c)| c.said())
                .eq([from, to])
    })
}

fn waypoint(nodes: &[Node], index: usize) -> Option<String> {
    let row = &nodes[index];
    if row.has(flag::ONLY_IN_ROW) && row.role == "button" {
        return fields::clean(row.said());
    }
    let label = children(nodes, index).find(|(_, n)| n.role == "button")?.1;
    let mut name = fields::clean(label.said())?;
    if let Some(distance) = children(nodes, index).find_map(|(_, n)| {
        (n.role == "text")
            .then(|| n.said().strip_suffix(" 이동"))
            .flatten()
            .and_then(metres)
    }) {
        write!(name, " · {distance}m").ok()?;
    }
    fields::clean(&name)
}

fn heading(text: &str, v: &VisitRules) -> Option<Summary> {
    let text = text.replace(PART, " ");
    let rest = text.strip_prefix(&v.recommended)?.strip_prefix(' ')?;
    let (time, distance) = rest.split_once('분')?;
    let end = distance.find('m')?;
    if !distance[end + 1..].is_empty() && !distance[end + 1..].starts_with(' ') {
        return None;
    }
    Some(Summary {
        distance: metres(distance[..=end].trim())?,
        duration: minutes(&format!("{time}분"))?,
    })
}

pub(super) fn itinerary(
    nodes: &[Node],
    v: &VisitRules,
    from: &str,
    to: &str,
    summary: Summary,
) -> Option<Value> {
    // An expanded route can lag behind the cards. Its own heading must
    // independently confirm both numbers before returning any directions.
    let header = unique(nodes.iter().enumerate().filter_map(|(i, n)| {
        (visible(n) && n.role == "text" && heading(n.said(), v) == Some(summary)).then_some(i)
    }))?;
    let steps = unique(nodes.iter().enumerate().filter_map(|(i, n)| {
        if i <= header || !visible(n) || n.role != "list" {
            return None;
        }
        let points = children(nodes, i)
            .filter(|(_, c)| c.role == "listitem" || c.has(flag::ONLY_IN_ROW))
            .map(|(j, _)| j)
            .collect::<Vec<_>>();
        if points.len() < 2
            || waypoint(nodes, points[0])? != from
            || waypoint(nodes, *points.last()?)? != to
        {
            return None;
        }
        let mut steps = points[1..points.len() - 1]
            .iter()
            .map(|&j| waypoint(nodes, j))
            .collect::<Option<Vec<_>>>()?;
        if steps.is_empty() {
            steps.push(to.to_owned());
        }
        Some(steps)
    }))?;
    Some(
        json!({"from":from,"to":to,"verified_by":"walking_route","duration_min":summary.duration,"distance_m":summary.distance,
        "steps":&steps[..steps.len().min(MAX_STEPS)],"truncated":steps.len()>MAX_STEPS}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package() -> Package {
        let mut data: Value = serde_json::from_slice(include_bytes!(
            "../../../../../qa/site-plugins/data/places.json"
        ))
        .unwrap();
        data["engine_api"] = json!(2);
        data["visit"] = serde_json::from_slice(include_bytes!(
            "../../../../../qa/site-plugins/data/visit.json"
        ))
        .unwrap();
        Package::parse(&serde_json::to_vec(&data).unwrap(), false).unwrap()
    }

    #[test]
    fn mode_endpoints_and_recommended_route_have_separate_evidence() {
        let p = package();
        let plain = "https://start.example/directions/x,y,A%20Station,7,SUBWAY_STATION/x,y,B,23,PLACE_POI/-/walk";
        let parse = |url: &str| Route::parse(&p, &Url::parse(url).unwrap());
        let r = parse(plain).unwrap();
        assert!(r.walk && !r.expanded);
        assert_eq!(r.from.unwrap().name, "A Station");
        assert_eq!(r.to.unwrap().id, "23");
        assert!(parse(&format!("{plain}/0")).unwrap().expanded);
        assert!(!parse(&plain.replace("/walk", "/transit")).unwrap().walk);
        for bad in [
            format!("{plain}/1"),
            format!("{plain}/0/next"),
            plain.replace("start.example", "example.org"),
            plain.replace("/directions", "/directions-more"),
            plain.replace(",23,", ",23a,"),
            plain.replace("/-/", "/via/"),
            plain.replace("PLACE_POI", "OTHER"),
        ] {
            assert!(parse(&bad).is_none(), "{bad}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_map_graphic_can_change_but_the_route_under_a_details_button_cannot() {
        let (recording, mut before, mut after) = crate::site::tests::read_pair().await;
        let p = package();
        let v = p.visit.as_ref().unwrap();
        let base = before
            .nodes()
            .iter()
            .find(|n| n.frame == 0 && n.has(flag::REFABLE))
            .unwrap()
            .clone();
        let mut nodes = vec![base; 4];
        for (i, n) in nodes.iter_mut().enumerate() {
            n.parent = crate::layout::NO_NODE;
            n.end = 4;
            n.flags = flag::REFABLE;
            n.shown = None;
            n.backend += i64::try_from(i).unwrap();
            n.anchor = None;
            n.href = None;
        }
        nodes[0].role = "generic".into();
        nodes[0].end = 1;
        nodes[1].role = "list".into();
        nodes[2].parent = 1;
        nodes[2].role = "button".into();
        nodes[2].name = "추천 · 6분 · 349m".into();
        nodes[3].parent = 2;
        nodes[3].role = "button".into();
        nodes[3].name = v.route_detail.clone().into();
        before.capture.tree.nodes = nodes.clone();
        after.capture.tree.nodes = nodes;
        after
            .top
            .url
            .query_pairs_mut()
            .append_pair("view", "moving");
        after.capture.tree.nodes[0].role = "graphic".into();
        let (i, summary) = card(before.nodes(), v).unwrap();
        let check = |page: &Page| Ok(matching_card(page.nodes(), v, summary));
        assert_eq!(before.rebind(i, &after, &["view"], check), Ok(i));
        for changed in [
            "추천 · 6분 · 350m",
            "추천 · 7분 · 349m",
            "다른 제안 · 6분 · 349m",
        ] {
            after.capture.tree.nodes[2].name = changed.into();
            assert_eq!(
                before.rebind(i, &after, &["view"], check),
                Err(Failure("stale_result"))
            );
        }
        assert_eq!(recording.sent("Input.dispatchMouseEvent"), 0);
    }

    #[test]
    fn units_and_independent_route_summary_must_be_unambiguous() {
        let p = package();
        let v = p.visit.as_ref().unwrap();
        assert_eq!(
            heading("추천 6분 349m 546 걸음", v),
            Some(Summary {
                distance: 349,
                duration: 6
            })
        );
        assert_eq!(
            heading("추천 · 1시간 5분 · 3.2km · 걷기", v),
            Some(Summary {
                distance: 3200,
                duration: 65
            })
        );
        for bad in [
            "큰길우선 4분 100m",
            "추천 5분 1mile",
            "추천 5분 10 0m",
            "추천 5분 4.0001km",
            "추천 0분 200m",
            "추천 5분 약 200m",
            "추천 1시간 63분 1km",
            "추천 5분 4294967295km",
        ] {
            assert!(heading(bad, v).is_none(), "{bad}");
        }
    }
}
