//! Declarative plugins share the driver's turn, ref binding and normal guard.
//! Lookups inspect only the committed top document, never a cross-origin frame.
use super::{Failure, Flow, Observation, Page, Result, Session, fields};
use crate::{
    Action, StepSite,
    policy::TargetSite,
    tree::{Node, ROW_BAR, flag},
};
use nb_api::{PageText, tools::Step};
use nb_plugin::{
    Manifest,
    workflow::{Capability, Permissions, Step as Op},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use url::Url;

type Strings = BTreeMap<String, String>;

/// Re-check the actual element and form that the browser is about to operate.
pub(super) fn permitted(
    step: &StepSite,
    target: &TargetSite,
    href: Option<&str>,
    p: &Permissions,
) -> bool {
    let capability = match step.action {
        Action::Fill => Capability::Fill,
        Action::Click => Capability::Click,
        Action::Select => Capability::Select,
        Action::PressEnter => Capability::Press,
        _ => return false,
    };
    let allowed = |raw: &str| Url::parse(raw).is_ok_and(|u| p.allows(&u));
    p.actions.contains(&capability)
        && target.document == step.document
        && target.frames.is_empty()
        && allowed(&step.facts.url)
        && target.href.as_deref() == href
        && href.is_none_or(allowed)
        && step.form.as_ref().is_none_or(|form| {
            (form.action.is_empty() || allowed(&form.action))
                && !form.values.iter().any(|v| v.secret)
        })
}

fn locate(page: &Page, role: &str, name: &str, interactive: bool) -> Result<usize> {
    let mut found = page.nodes().iter().enumerate().filter(|(_, n)| {
        n.frame == 0
            && !n.has(flag::UNDRAWN | flag::SECRET)
            && n.role.as_ref() == role
            && n.name.as_ref() == name
    });
    let (idx, node) = found.next().ok_or(Failure("layout_changed"))?;
    if found.next().is_some() {
        return Err(Failure("ambiguous"));
    }
    if interactive && (!node.has(flag::REFABLE) || node.has(flag::DISABLED)) {
        return Err(Failure("disabled"));
    }
    Ok(idx)
}

fn clean(s: &str) -> Result<String> {
    if s.trim().is_empty() || s.chars().count() > 1024 {
        return Err(Failure("layout_changed"));
    }
    Ok(PageText(s.trim()).to_string())
}

fn cells(nodes: &[Node], at: usize) -> Result<Vec<&str>> {
    let row = &nodes[at];
    if row.has(flag::FOLDED_CELLS) {
        return Ok(row.name.split(ROW_BAR).collect());
    }
    let mut cells = Vec::new();
    for n in &nodes[at + 1..row.end as usize] {
        if n.frame != 0
            || n.has(flag::UNDRAWN | flag::SECRET)
            || matches!(n.role.as_ref(), "row" | "table" | "grid")
        {
            return Err(Failure("layout_changed"));
        }
        if matches!(
            n.role.as_ref(),
            "cell" | "gridcell" | "columnheader" | "rowheader"
        ) {
            if n.parent as usize != at {
                return Err(Failure("ambiguous"));
            }
            cells.push(n.said());
        }
    }
    if cells.is_empty() {
        return Err(Failure("layout_changed"));
    }
    Ok(cells)
}

fn table(nodes: &[Node], root: usize, fields: &Strings, limit: usize) -> Result<Value> {
    let mut rows = (root + 1..nodes[root].end as usize).filter(|&i| {
        let n = &nodes[i];
        n.frame == 0 && n.role == "row" && !n.has(flag::UNDRAWN | flag::SECRET)
    });
    let header = cells(nodes, rows.next().ok_or(Failure("layout_changed"))?)?;
    let mut index = BTreeMap::new();
    for (position, &name) in header.iter().enumerate() {
        if index.insert(name, position).is_some() {
            return Err(Failure("ambiguous"));
        }
    }
    let columns = fields
        .iter()
        .map(|(key, label)| {
            let column = *index.get(label.as_str()).ok_or(Failure("layout_changed"))?;
            Ok((key, column))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut items = Vec::new();
    let mut truncated = false;
    for at in rows {
        if items.len() == limit {
            truncated = true;
            break;
        }
        let cells = cells(nodes, at)?;
        if cells.len() != header.len() || cells == header {
            return Err(Failure("layout_changed"));
        }
        let mut item = serde_json::Map::new();
        for &(key, i) in &columns {
            item.insert(key.clone(), Value::String(clean(cells[i])?));
        }
        items.push(Value::Object(item));
    }
    if items.is_empty() {
        return Err(Failure("layout_changed"));
    }
    Ok(json!({"status":"ok","items":items,"truncated":truncated}))
}

/// A labelled container may supply a record instead of a table.
fn record(nodes: &[Node], root: usize, fields: &Strings) -> Result<Value> {
    let visible = nodes[root + 1..nodes[root].end as usize]
        .iter()
        .filter(|n| n.frame == 0 && !n.has(flag::UNDRAWN | flag::SECRET | flag::EDITABLE))
        .collect::<Vec<_>>();
    let mut result = serde_json::Map::new();
    for (key, label) in fields {
        let text = fields::field(std::slice::from_ref(label), &visible)
            .ok_or(Failure("layout_changed"))?;
        if fields.values().any(|s| s == text) {
            return Err(Failure("layout_changed"));
        }
        result.insert(key.clone(), Value::String(clean(text)?));
    }
    Ok(json!({"status":"ok","fields":result}))
}

fn extract(page: &Page, op: &Op) -> Result<Observation<Value>> {
    let Op::Extract {
        role,
        name,
        fields,
        limit,
        query,
        path,
    } = op
    else {
        return Err(Failure("forbidden"));
    };
    if path.as_ref().is_some_and(|p| p != page.top.url.path())
        || query
            .iter()
            .any(|(k, v)| !super::evidence::query(&page.top.url, k, v))
    {
        return Err(Failure("unverified_query"));
    }
    let root = locate(page, role, name, false)?;
    let nodes = page.nodes();
    let range = &nodes[root + 1..nodes[root].end as usize];
    if range.iter().any(|n| {
        n.frame != 0 || n.has(flag::SECRET) || matches!(&*n.role, "iframe" | "table" | "grid")
    }) {
        return Err(Failure("forbidden"));
    }
    let result = if matches!(role.as_str(), "table" | "grid") {
        table(nodes, root, fields, *limit)?
    } else {
        record(nodes, root, fields)?
    };
    if result.to_string().len() > 64 * 1024 {
        return Err(Failure("result_too_large"));
    }
    Ok(Observation::Ready(result))
}

impl Flow<'_> {
    pub(super) async fn workflow(&self, session: &mut Session, steps: Vec<Op>) -> Result<Value> {
        let Manifest::Workflow(w) = &self.request.pin.manifest else {
            return Err(Failure("forbidden"));
        };
        let tab = self.tab(session).await?;
        for op in steps {
            self.authorized()?;
            let popups = match op {
                Op::Goto { url, .. } => {
                    if !Url::parse(&url).is_ok_and(|u| w.permissions.allows(&u)) {
                        return Err(Failure("origin_denied"));
                    }
                    self.act(tab, None, |_| vec![Step::Goto { url }]).await?
                }
                Op::Wait { role, name } => {
                    self.observe(tab, |page| {
                        locate(page, &role, &name, false).map(Observation::Ready)
                    })
                    .await?;
                    continue;
                }
                Op::Extract { .. } => {
                    let (_, value) = self.observe(tab, |page| extract(page, &op)).await?;
                    return Ok(value);
                }
                Op::Fill {
                    ref role, ref name, ..
                }
                | Op::Click { ref role, ref name }
                | Op::Select {
                    ref role, ref name, ..
                }
                | Op::Press {
                    ref role, ref name, ..
                } => {
                    let (page, index) = self
                        .observe(tab, |page| {
                            locate(page, role, name, true).map(Observation::Ready)
                        })
                        .await?;
                    let node = &page.nodes()[index];
                    if matches!(op, Op::Press { .. }) && !node.has(flag::FOCUSED) {
                        return Err(Failure("stale_result"));
                    }
                    if matches!(op, Op::Fill { .. }) && node.has(flag::READONLY) {
                        return Err(Failure("disabled"));
                    }
                    self.act(tab, Some((&page, index)), |target| {
                        let Some(target) = target else {
                            return Vec::new();
                        };
                        vec![match op {
                            Op::Fill { value, .. } => Step::Fill {
                                target,
                                text: value,
                            },
                            Op::Select { value, .. } => Step::Select {
                                target,
                                option: value,
                            },
                            Op::Click { .. } => Step::Click { target },
                            Op::Press { key, .. } => Step::Press { key },
                            _ => return Vec::new(),
                        }]
                    })
                    .await?
                }
            };
            if !popups.is_empty() {
                return Err(Failure("origin_denied"));
            }
        }
        Err(Failure("layout_changed"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cancel, snapshot::Captured, testkit::Recorded};
    use nb_cdp::fake::{Answer, Request};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    use tokio::time::Instant;

    #[tokio::test(start_paused = true)]
    async fn a_table_changed_during_capture_cannot_supply_the_old_amount() {
        let recorded = Recorded::open("hostile-text").await;
        let inner = &recorded.driver.inner;
        let tab = inner.lock().pick_tab(None).unwrap();
        let live = Arc::downgrade(inner);
        let recording = Arc::clone(&recorded.page);
        let first = AtomicBool::new(true);
        recorded
            .browser
            .respond("Accessibility.getFullAXTree", move |request: &Request| {
                let frame = request.params["frameId"].as_str().unwrap();
                let mut ax = recording["sessions"]["page"]["ax"][frame].clone();
                if first.swap(false, Ordering::Relaxed) {
                    // The response is for the earlier revision of this same document.
                    let model = live.upgrade().unwrap();
                    model.lock().tabs.get_mut(&tab).unwrap().stamp.dom += 1;
                } else {
                    for n in ax["nodes"].as_array_mut().unwrap() {
                        if n["name"]["value"] == "12,000원" {
                            n["name"]["value"] = json!("13,000원");
                        }
                    }
                }
                (Vec::new(), Answer::Result(ax))
            });
        let op = Op::Extract {
            role: "table".into(),
            name: "주문".into(),
            fields: Strings::from([("amount".into(), "금액".into())]),
            limit: 1,
            path: None,
            query: Strings::new(),
        };
        let read = || async {
            let cap = inner
                .capture_with_trust(
                    tab,
                    &Cancel::new(),
                    Instant::now() + Duration::from_secs(2),
                    Duration::ZERO,
                )
                .await
                .unwrap();
            let Captured::Page(cap) = cap else {
                panic!("expected a table")
            };
            let page = Page::new(inner, tab, cap, false, &[])?;
            let Observation::Ready(answer) = extract(&page, &op)? else {
                panic!("expected a row")
            };
            Ok(answer["items"][0]["amount"].clone())
        };
        assert_eq!(read().await, Err(Failure("unverified_query")));
        assert_eq!(read().await, Ok(json!("13,000원")));
    }
}
