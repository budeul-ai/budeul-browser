//! Operate the map's own directions UI in a workspace-owned tab. Keep
//! the original listing intact and select the start only once per call.
use super::{
    Failure, Flow, Page, Place, Result, Session, TabId, Value, VisitRules, flag,
    route::{self, Endpoint, Route, control, visible, walking},
    unavailable, unique, usable,
};
use crate::{
    StepSite,
    site::{PluginTab, evidence::Document},
    tree::{Node, PART},
};
use nb_api::tools::{Step, TabOp};
use nb_plugin::Package;
use tokio::time::{Duration, Instant};
use url::Url;

pub(in crate::site) fn can_fill(p: &Package, url: &Url, step: &StepSite) -> bool {
    p.visit.as_ref().is_some_and(|v| {
        Route::parse(p, url).is_some_and(|route| route.walk)
            && step.facts.target.as_ref().is_some_and(|t| {
                t.role == "combobox" && (t.name == v.start_field || t.name == v.end_field)
            })
    })
}

struct Choice<'a> {
    index: usize,
    name: &'a str,
    category: &'a str,
    address: &'a str,
}

fn choices<'a>(nodes: &'a [Node], v: &VisitRules, field: &str, text: &str) -> Vec<Choice<'a>> {
    let Some(input) = control(nodes, "combobox", field) else {
        return vec![];
    };
    if nodes[input].value.as_deref() != Some(text) {
        return vec![];
    }
    let Some((i, list)) = unique(
        nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| visible(n) && n.role == "listbox"),
    ) else {
        return vec![];
    };
    if i <= input
        || nodes[input + 1..i]
            .iter()
            .any(|n| visible(n) && n.role == "combobox")
    {
        return vec![];
    }
    (i + 1..list.end as usize)
        .filter_map(|index| {
            let n = nodes.get(index)?;
            if !visible(n)
                || n.role != "option"
                || !usable(n)
                || n.href.is_some()
                || n.anchor.is_some()
            {
                return None;
            }
            let mut parts = n.said().split(PART);
            if parts.next()? != v.place_option {
                return None;
            }
            let category = parts.next()?;
            let name = parts.next()?;
            let address = parts.next()?;
            if name.is_empty() || address.is_empty() || parts.next().is_some() {
                return None;
            }
            Some(Choice {
                index,
                name,
                category,
                address,
            })
        })
        .collect()
}

/// A station may be offered once per line. Only collapse those when the
/// station name and street address agree. Return the selected line verbatim.
fn start(nodes: &[Node], v: &VisitRules, from: &str) -> Option<(usize, String, &'static str)> {
    let options = choices(nodes, v, &v.start_field, from);
    let station = from.ends_with(&v.station_suffix);
    let mut matches = options.iter().filter(|opt| {
        if station {
            opt.category == v.station_category
                && (opt.name == from
                    || opt
                        .name
                        .strip_prefix(from)
                        .is_some_and(|s| s.starts_with(' ')))
        } else {
            opt.name == from
        }
    });
    let first = matches.next()?;
    if matches.any(|other| !station || other.address != first.address || other.name == first.name) {
        return None;
    }
    let kind = if first.category == v.station_category {
        "SUBWAY_STATION"
    } else {
        "PLACE_POI"
    };
    Some((first.index, first.name.into(), kind))
}

fn destination(nodes: &[Node], v: &VisitRules, place: &Place) -> Option<usize> {
    let name = place.detail["label"].as_str()?;
    let category = place.detail["category"].as_str()?;
    let options = choices(nodes, v, &v.end_field, name);
    unique(
        options
            .iter()
            .filter(|c| {
                c.name == name
                    && c.category == category
                    && place.detail["address"]
                        .as_str()
                        .is_none_or(|address| c.address == address)
            })
            .map(|o| o.index),
    )
}

fn field_value<'a>(nodes: &'a [Node], label: &str) -> Option<&'a str> {
    nodes[control(nodes, "combobox", label)?].value.as_deref()
}

enum Walk {
    Verified(Value),
    NoDestination,
    NoRoute,
}

struct Origin {
    point: Endpoint,
    selected_at: Instant,
}

impl Flow<'_> {
    pub(super) async fn walk(
        &self,
        session: &mut Session,
        listing: TabId,
        from: &str,
        places: &mut [Place],
    ) -> Result<()> {
        let p = self.package()?;
        let previous = self.inner.lock().tabs.keys().copied().collect::<Vec<_>>();
        self.act(listing, None, |_| {
            vec![Step::Tab {
                op: TabOp::New,
                id: None,
                url: None,
            }]
        })
        .await?;
        let tab = self.inner.ready_tab(None, self.request.cancel).await?;
        if previous.contains(&tab) {
            return Err(Failure("unavailable"));
        }
        session.details.insert(p.id, PluginTab::new(tab));
        let popups = self
            .act(tab, None, |_| {
                vec![Step::Goto {
                    url: p.start.clone(),
                }]
            })
            .await?;
        if !popups.is_empty() {
            return Err(Failure("origin_denied"));
        }
        if let Some(origin) = self.origin(tab, from).await? {
            let mut previous = None;
            for place in places {
                let result = self.walk_to(tab, &origin, place, &mut previous).await?;
                match result {
                    Walk::Verified(route) => {
                        place.detail["walk"] = route;
                    }
                    Walk::NoDestination => {
                        unavailable(&mut place.detail, "walk", "destination_unconfirmed");
                    }
                    Walk::NoRoute => unavailable(&mut place.detail, "walk", "route_unconfirmed"),
                }
            }
        } else {
            for place in places {
                unavailable(&mut place.detail, "walk", "origin_unconfirmed");
            }
        }
        // This tab was created in this turn. Re-check control before closing;
        // a failed or interrupted turn never closes a person's tab.
        self.authorized()?;
        self.act(tab, None, |_| {
            vec![Step::Tab {
                op: TabOp::Close,
                id: Some(tab),
                url: None,
            }]
        })
        .await?;
        session.details.remove(&p.id);
        Ok(())
    }

    async fn open_walking(&self, tab: TabId) -> Result<bool> {
        let v = self.visits()?;
        let p = self.package()?;
        let directions = |page: &Page| {
            page.field(p)?;
            control(page.nodes(), "button", &v.directions_button).ok_or(Failure("layout_changed"))
        };
        let (home, button) = self.landing(tab, true, directions).await?;
        self.operate(tab, &home, button, None, |page| directions(page).map(Some))
            .await?;
        let find_mode = |page: &Page| {
            if page.top.url.origin() != home.top.url.origin() {
                return Err(Failure("origin_denied"));
            }
            if Route::parse(p, &page.top.url).is_none() {
                return Ok(None);
            }
            Ok(route::mode(page.nodes(), v))
        };
        let Some((page, mode)) = self.optional(tab, find_mode).await? else {
            return Ok(false);
        };
        if !page.nodes()[mode].has(flag::SELECTED) {
            self.operate(tab, &page, mode, None, find_mode).await?;
        }
        Ok(true)
    }

    async fn origin(&self, tab: TabId, from: &str) -> Result<Option<Origin>> {
        let v = self.visits()?;
        let p = self.package()?;
        if !self.open_walking(tab).await? {
            return Ok(None);
        }
        let input = |page: &Page| {
            let route = Route::read(p, page)?;
            if route.to.is_some() || route.from.is_some() {
                return Err(Failure("detail_mismatch"));
            }
            Ok((route.walk && walking(page.nodes(), v))
                .then(|| control(page.nodes(), "combobox", &v.start_field))
                .flatten())
        };
        let Some((page, i)) = self.optional(tab, input).await? else {
            return Ok(None);
        };
        self.operate(tab, &page, i, Some(from), input).await?;
        let pick = |page: &Page| {
            if input(page)?.is_none() {
                return Ok(None);
            }
            Ok(start(page.nodes(), v, from))
        };
        let Some((page, (i, label, kind))) = self.optional(tab, pick).await? else {
            return Ok(None);
        };
        let selected_at = Instant::now();
        self.operate(tab, &page, i, None, |fresh| {
            Ok(pick(fresh)?
                .and_then(|(j, name, category)| (name == label && category == kind).then_some(j)))
        })
        .await?;
        let started = self
            .optional(tab, |page| {
                let route = Route::read(p, page)?;
                let Some(origin) = route.from else {
                    return Ok(None);
                };
                if origin.name != label || route.to.is_some() || origin.kind != kind {
                    return Err(Failure("detail_mismatch"));
                }
                Ok((route.walk
                    && walking(page.nodes(), v)
                    && field_value(page.nodes(), &v.start_field) == Some(&label))
                .then_some(origin))
            })
            .await?;
        Ok(started.map(|(_, point)| Origin { point, selected_at }))
    }

    fn on_walk(&self, page: &Page, from: &Endpoint) -> Result<Route> {
        let route = Route::read(self.package()?, page)?;
        if !route.walk
            || route.from.as_ref() != Some(from)
            || !walking(page.nodes(), self.visits()?)
            || field_value(page.nodes(), &self.visits()?.start_field) != Some(&from.name)
        {
            return Err(Failure("detail_mismatch"));
        }
        Ok(route)
    }

    async fn choose_destination(
        &self,
        tab: TabId,
        origin: &Origin,
        place: &Place,
        label: &str,
        previous: Option<&str>,
    ) -> Result<bool> {
        let v = self.visits()?;
        let input = |page: &Page| {
            let route = self.on_walk(page, &origin.point)?;
            if route
                .to
                .as_ref()
                .is_some_and(|to| Some(to.id.as_str()) != previous)
            {
                return Err(Failure("detail_mismatch"));
            }
            Ok(control(page.nodes(), "combobox", &v.end_field))
        };
        let mut last_view: Option<Document> = None;
        let mut first_field: Option<(Document, i64, Instant)> = None;
        let grace = Duration::from_millis(450).min(self.inner.options.step_timeout / 4);
        let limit = Duration::from_millis(1200).min(self.inner.options.step_timeout / 4 * 3);
        let Some((page, index)) = self
            .optional(tab, |page| {
                let Some(index) = input(page)? else {
                    first_field = None;
                    return Ok(None);
                };
                let field = &page.nodes()[index];
                // The origin can be committed before the site's handler
                // clears and focuses the first destination. Never retype a
                // value lost in that handoff. Sites without autofocus may
                // proceed after the same control has remained available.
                if previous.is_none() && !field.has(flag::FOCUSED) {
                    let (doc, node, since) = first_field
                        .get_or_insert_with(|| (page.top.clone(), field.backend, Instant::now()));
                    if *node != field.backend || !doc.same_location(&page.top, &[&v.viewport_key]) {
                        first_field = Some((page.top.clone(), field.backend, Instant::now()));
                        return Ok(None);
                    }
                    let elapsed = since.elapsed();
                    if elapsed < grace
                        || (elapsed < limit
                            && self
                                .inner
                                .lock()
                                .tabs
                                .get(&tab)
                                .is_some_and(|t| t.waits_for_main_data_since(origin.selected_at)))
                    {
                        return Ok(None);
                    }
                }
                if previous.is_some()
                    && last_view
                        .as_ref()
                        .is_none_or(|view| !view.same_location(&page.top, &[&v.viewport_key]))
                {
                    last_view = Some(page.top.clone());
                    return Ok(None);
                }
                Ok(Some(index))
            })
            .await?
        else {
            return Ok(false);
        };
        self.operate(tab, &page, index, Some(label), input).await?;
        let pick = |page: &Page| {
            if input(page)?.is_none() {
                return Ok(None);
            }
            Ok(destination(page.nodes(), v, place))
        };
        let Some((page, index)) = self.optional(tab, pick).await? else {
            return Ok(false);
        };
        self.operate(tab, &page, index, None, pick).await?;
        Ok(true)
    }

    async fn walk_to(
        &self,
        tab: TabId,
        origin: &Origin,
        place: &Place,
        previous: &mut Option<String>,
    ) -> Result<Walk> {
        let v = self.visits()?;
        let label = place.detail["label"]
            .as_str()
            .ok_or(Failure("detail_mismatch"))?;
        if !self
            .choose_destination(tab, origin, place, label, previous.as_deref())
            .await?
        {
            return Ok(Walk::NoDestination);
        }
        let from = &origin.point;
        let prior = previous.replace(place.key.clone());
        let verify = |page: &Page, expanded: bool| -> Result<bool> {
            let route = self.on_walk(page, from)?;
            let Some(to) = route.to else { return Ok(false) };
            if Some(to.id.as_str()) == prior.as_deref() {
                return Ok(false);
            }
            if to.id != place.key || to.kind != "PLACE_POI" || to.name != label {
                return Err(Failure("detail_mismatch"));
            }
            Ok(route.expanded == expanded
                && field_value(page.nodes(), &v.end_field) == Some(label)
                && route::pair(page.nodes(), &from.name, label))
        };
        let mut prior_card: Option<(Document, i64, route::Summary)> = None;
        let Some((page, (more, summary))) = self
            .optional(tab, |page| {
                let previous = prior_card.take();
                if !verify(page, false)? {
                    return Ok(None);
                }
                let Some((index, summary)) = route::card(page.nodes(), v) else {
                    return Ok(None);
                };
                // A pan can outlast the route calculation. Only the viewport
                // may differ between two matching destination and card reads.
                let button = page.nodes()[index].backend;
                if !previous.is_some_and(|(doc, node, card)| {
                    node == button
                        && card == summary
                        && doc.same_location(&page.top, &[&v.viewport_key])
                }) {
                    prior_card = Some((page.top.clone(), button, summary));
                    return Ok(None);
                }
                Ok(Some((index, summary)))
            })
            .await?
        else {
            return Ok(Walk::NoRoute);
        };
        self.operate(tab, &page, more, None, |fresh| {
            if !verify(fresh, false)? {
                return Ok(None);
            }
            Ok(route::matching_card(fresh.nodes(), v, summary))
        })
        .await?;
        let Some((_, route)) = self
            .optional(tab, |page| {
                if !verify(page, true)?
                    || route::card(page.nodes(), v).map(|(_, s)| s) != Some(summary)
                {
                    return Ok(None);
                }
                if control(page.nodes(), "button", &v.close_detail).is_none() {
                    return Ok(None);
                }
                Ok(route::itinerary(
                    page.nodes(),
                    v,
                    &from.name,
                    label,
                    summary,
                ))
            })
            .await?
        else {
            return Ok(Walk::NoRoute);
        };
        Ok(Walk::Verified(route))
    }
}
