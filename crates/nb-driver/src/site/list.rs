//! Extend only the list that owns the verified rows. A long page may also
//! contain review carousels, ad panels and untrusted "more" buttons.
use super::{
    ElementTarget, Failure, Flow, Listing, Observation, Page, Previous, Result, Row, Search, Step,
    TabId,
};
use crate::tree::{Node, Place, flag};
use nb_api::tools::ScrollTo;
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};

#[derive(Clone, Copy)]
pub(super) struct Scan {
    pub(super) scrolls: u8,
    stop: &'static str,
}
impl Scan {
    pub fn reused() -> Self {
        Self {
            scrolls: 0,
            stop: "reused",
        }
    }
    pub fn summary(&self, observed: usize) -> Value {
        json!({"scrolls":self.scrolls,"observed":observed,"stop":self.stop})
    }
}
pub(super) fn matches(row: &Row, args: &Search) -> bool {
    args.category.as_ref().is_none_or(|c| row.secondary == *c)
}

// An identical pair of labels is ambiguous, even when one is below the
// requested limit. Do not create an ID that detail cannot resolve.
pub(super) fn remove_ambiguous(list: &mut Listing) {
    let mut counts = BTreeMap::new();
    for k in &list.proof.rows {
        *counts.entry(k).or_insert(0usize) += 1;
    }
    list.rows.retain(|r| counts.get(&r.identity) == Some(&1));
}

fn container(nodes: &[Node], rows: &[Row]) -> Option<usize> {
    let first = rows.first()?.target;
    let node = nodes.get(first)?;
    let mut at = first;
    while let Some(parent) = nodes.get(nodes[at].parent as usize) {
        let index = nodes[at].parent as usize;
        if index >= at
            || parent.frame != node.frame
            || parent.has(flag::UNDRAWN | flag::SECRET | flag::AD)
        {
            return None;
        }
        if parent.has(flag::SCROLLER)
            && parent.has(flag::REFABLE)
            && rows.iter().all(|r| {
                r.target > index
                    && r.target < (parent.end as usize)
                    && nodes.get(r.target).is_some_and(|n| n.frame == node.frame)
            })
        {
            return Some(index);
        }
        at = index;
    }
    None
}

impl Flow<'_> {
    async fn scroll_result(
        &self,
        tab: TabId,
        page: &Page,
        index: usize,
        bottom: bool,
    ) -> Result<()> {
        let popups = self
            .act(tab, Some((page, index)), |target| {
                let Some(ElementTarget::Reference { reference }) = target else {
                    return vec![];
                };
                vec![Step::Scroll {
                    to: Some(if bottom {
                        ScrollTo::Bottom
                    } else {
                        ScrollTo::Element(reference)
                    }),
                    within: bottom.then_some(reference),
                    by: None,
                }]
            })
            .await?;
        if !popups.is_empty() {
            return Err(Failure("origin_denied"));
        }
        Ok(())
    }

    pub(super) async fn expand_list(
        &self,
        tab: TabId,
        mut page: Page,
        mut list: Listing,
        args: &Search,
    ) -> Result<(Listing, Scan)> {
        let p = self.package()?;
        let mut scan = Scan {
            scrolls: 0,
            stop: "limit",
        };
        let Some(max) = p.search.scroll_limit else {
            return Ok((list, scan));
        };
        remove_ambiguous(&mut list);
        loop {
            if list.empty {
                scan.stop = "empty";
                break;
            }
            if list
                .rows
                .iter()
                .filter(|r| matches(r, args))
                .take(args.limit)
                .count()
                == args.limit
            {
                break;
            }
            if scan.scrolls >= max {
                scan.stop = "budget";
                break;
            }
            let Some(index) = container(page.nodes(), &list.rows) else {
                scan.stop = "no_scroller";
                break;
            };
            self.scroll_result(tab, &page, index, true).await?;
            scan.scrolls += 1;
            let mut previous = None;
            let started = tokio::time::Instant::now();
            let (new_page, new_list) = self
                .observe_for(tab, Duration::from_millis(2200), |fresh| {
                    let mut next = fresh.listing(p, &args.query)?;
                    if next.proof.list != list.proof.list
                        || next.proof.top.number != list.proof.top.number
                    {
                        return Err(Failure("stale_result"));
                    }
                    remove_ambiguous(&mut next);
                    // Never pool stale rows from a virtual list with a new view.
                    // Return only the final stable view, including after a replacement.
                    let keys = next
                        .rows
                        .iter()
                        .map(|r| r.identity.clone())
                        .collect::<Vec<_>>();
                    let stable = previous.as_ref() == Some(&keys);
                    previous = Some(keys);
                    if !stable
                        || (next.rows.len() <= list.rows.len()
                            && started.elapsed() < Duration::from_millis(850))
                    {
                        return Ok(Observation::Pending {
                            on_timeout: if stable {
                                Ok(next)
                            } else {
                                Err(Failure("unverified_query"))
                            },
                        });
                    }
                    Ok(Observation::Ready(next))
                })
                .await?;
            let grew = new_list.rows.len() > list.rows.len();
            list = new_list;
            page = new_page;
            if !grew {
                scan.stop = "no_growth";
                break;
            }
        }
        Ok((list, scan))
    }

    pub(super) async fn reveal_candidate(
        &self,
        tab: TabId,
        page: Page,
        last: &Previous,
        row: &Row,
    ) -> Result<(Page, Row)> {
        let p = self.package()?;
        let selected = Self::select_candidate(p, last, &page, row)?;
        let node = &page.nodes()[selected.target];
        if p.search.scroll_limit.is_none() || node.place == Place::InView {
            return Ok((page, selected));
        }
        self.scroll_result(tab, &page, selected.target, false)
            .await?;

        self.observe_for(tab, Duration::from_millis(1400), |fresh| {
            let current = Self::select_candidate(p, last, fresh, row)?;
            let n = &fresh.nodes()[current.target];
            if n.backend != node.backend {
                return Err(Failure("stale_result"));
            }
            if n.place != Place::InView || !n.rect.has_area() {
                return Ok(Observation::Pending {
                    on_timeout: Err(Failure("not_visible")),
                });
            }
            Ok(Observation::Ready(current))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::tests::node;
    fn row(i: usize) -> Row {
        Row {
            target: i,
            identity: i.to_string(),
            label: "test".into(),
            secondary: "food".into(),
            price: None,
            shipping: None,
        }
    }
    #[test]
    fn only_uses_a_common_scroller_in_the_result_frame() {
        let mut nodes = vec![
            node("generic", ""),
            node("list", ""),
            node("button", "a"),
            node("button", "b"),
        ];
        for (i, n) in nodes.iter_mut().enumerate() {
            n.parent = u32::from(i != 1);
            n.end = 4;
            n.frame = 1;
            if i < 2 {
                n.flags = flag::SCROLLER | flag::REFABLE;
            }
        }
        let rows = [row(2), row(3)];
        assert_eq!(container(&nodes, &rows), Some(1));
        nodes[1].end = 3;
        assert_eq!(container(&nodes, &rows), Some(0));
        nodes[0].frame = 0;
        assert_eq!(container(&nodes, &rows), None);
        nodes[1].end = 4;
        nodes[1].flags |= flag::AD;
        assert_eq!(container(&nodes, &rows), None);
    }
}
