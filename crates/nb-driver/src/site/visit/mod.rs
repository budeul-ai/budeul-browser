//! Comparisons have a single authorization and journal boundary. Every click
//! still resolves its target on a fresh, verified page.
mod menu;
mod order;
mod prices;
mod route;
mod walk;

use super::{Failure, Flow, Observation, Page, Result, Session};
use crate::tree::{Node, flag};
pub(super) use menu::MenuReady;
use nb_api::{TabId, site::Visit, tools::Step};
use nb_plugin::VisitRules;
use serde_json::{Value, json};
use std::{collections::BTreeSet, time::Duration};
pub(super) use walk::can_fill;

struct Place {
    key: String,
    detail: Value,
}

fn usable(n: &Node) -> bool {
    n.has(flag::REFABLE) && !n.has(flag::SECRET | flag::DISABLED | flag::UNDRAWN | flag::AD)
}

fn unique<T>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.next().is_none().then_some(first)
}

fn unavailable(data: &mut Value, field: &str, why: &str) {
    data["status"] = json!("partial");
    data[field] = Value::Null;
    data[format!("{field}_reason")] = json!(why);
}

impl Flow<'_> {
    /// Filling can centre the map before Enter. Bind the key to the
    /// freshly verified field without ever replaying the fill or the key.
    pub(super) async fn submit_place_search(
        &self,
        tab: TabId,
        landing: &Page,
        field: usize,
        query: &str,
    ) -> Result<Vec<TabId>> {
        let p = self.package()?;
        self.operate(tab, landing, field, Some(query), |page| {
            page.field(p).map(Some)
        })
        .await?;
        let before = &landing.nodes()[field];
        let (page, index) = self
            .observe(tab, |page| {
                if !landing
                    .top
                    .same_location(&page.top, &[&self.visits()?.viewport_key])
                {
                    return Err(Failure("stale_result"));
                }
                let i = page
                    .search_input(p, Some(before.backend))
                    .map_err(|_| Failure("stale_result"))?;
                let node = &page.nodes()[i];
                if !usable(node)
                    || node.backend != before.backend
                    || (!node.name.is_empty() && node.name != before.name)
                    || node.href != before.href
                    || node.anchor != before.anchor
                    || node.value.as_deref() != Some(query)
                    || !node.has(flag::FOCUSED)
                {
                    return Err(Failure("stale_result"));
                }
                Ok(Observation::Ready(i))
            })
            .await?;
        self.bound_action(
            tab,
            &page,
            index,
            |fresh| {
                fresh
                    .search_input(p, Some(before.backend))
                    .map(Some)
                    .map_err(|_| Failure("stale_result"))
            },
            |_| {
                vec![Step::Press {
                    key: "Enter".into(),
                }]
            },
        )
        .await
    }

    fn visits(&self) -> Result<&VisitRules> {
        self.request.places().ok_or(Failure("forbidden"))
    }

    pub(super) async fn visit(&self, session: &mut Session, args: Visit) -> Result<Value> {
        let p = self.package()?;
        self.visits()?;
        let last = session.previous.get(&p.id).ok_or(Failure("stale_result"))?;
        if !self.same(last)
            || last.at.elapsed() >= Duration::from_secs(300)
            || args.ids.iter().any(|id| !last.candidates.contains_key(id))
        {
            return Err(Failure("stale_result"));
        }
        let mut distinct = BTreeSet::new();
        for id in &args.ids {
            let row = &last.candidates[id];
            if !distinct.insert(&row.identity)
                || last
                    .evidence
                    .rows
                    .iter()
                    .filter(|k| **k == row.identity)
                    .count()
                    != 1
            {
                return Err(Failure("ambiguous"));
            }
        }
        let listing = last.tab;
        let mut places = Vec::with_capacity(args.ids.len());
        for id in &args.ids {
            let (detail, key) = self.detail(session, id, args.menu).await?;
            let key = key.ok_or(Failure("detail_mismatch"))?;
            if places.iter().any(|v: &Place| v.key == key) {
                return Err(Failure("detail_mismatch"));
            }
            places.push(Place { key, detail });
        }
        if let Some(from) = args.walk_from {
            self.walk(session, listing, &from, &mut places).await?;
        }
        if let Some(max) = args.menu_limit {
            for place in &mut places {
                if let Some(menu) = place.detail.get_mut("menu").and_then(Value::as_array_mut) {
                    menu.truncate(max);
                }
            }
        }
        if !args.batch {
            return places
                .pop()
                .map(|p| p.detail)
                .ok_or(Failure("stale_result"));
        }
        let status = if places.iter().all(|v| v.detail["status"] == "ok") {
            "ok"
        } else {
            "partial"
        };
        Ok(
            json!({"status":status,"items":places.into_iter().map(|p|p.detail).collect::<Vec<_>>() }),
        )
    }

    /// Optional evidence can be missing. Never turn a revoked grant, login
    /// prompt, blocked origin or mismatching place into an empty observation.
    async fn optional<T>(
        &self,
        tab: TabId,
        mut read: impl FnMut(&Page) -> Result<Option<T>>,
    ) -> Result<Option<(Page, T)>> {
        let (page, found) = self
            .observe_for(tab, Duration::from_secs(4), |page| {
                Ok(match read(page)? {
                    Some(v) => Observation::Ready(Some(v)),
                    None => Observation::Pending {
                        on_timeout: Ok(None),
                    },
                })
            })
            .await?;
        Ok(found.map(|value| (page, value)))
    }

    async fn operate(
        &self,
        tab: TabId,
        page: &Page,
        i: usize,
        fill: Option<&str>,
        resolve: impl Fn(&Page) -> Result<Option<usize>>,
    ) -> Result<()> {
        let popups = self
            .bound_action(tab, page, i, resolve, |target| {
                target
                    .map(|target| {
                        if let Some(text) = fill {
                            Step::Fill {
                                target,
                                text: text.to_owned(),
                            }
                        } else {
                            Step::Click { target }
                        }
                    })
                    .into_iter()
                    .collect()
            })
            .await?;
        if !popups.is_empty() {
            return Err(Failure("origin_denied"));
        }
        Ok(())
    }
}
