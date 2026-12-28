//! Taking a capture of a tab: the accessibility tree of every frame and the layout of every
//! process, fetched in one round of pipelined commands and joined into one outline tree.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use nb_api::TabId;
use nb_cdp::protocol::accessibility::{AxTree, GetFullAxTree};
use nb_cdp::protocol::dom::{BackendNodeId, GetFrameOwner};
use nb_cdp::protocol::dom_snapshot::{CaptureSnapshot, Snapshot};
use nb_cdp::{Cdp, CdpError, Reply, SessionId};
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::layout::{COMPUTED_STYLES, DocLayout, DomDoc, Keys, Placement, Rect};
use crate::model::{Stamp, State};
use crate::render::View;
use crate::tree::{self, Answered, FrameSource, LeftOut, Tree};

/// A number that changes when anything the outline is built from does: the nodes of every
/// document, their attributes, text and form values, and which of them are drawn. Where the
/// boxes are is left out, so scrolling and reflow keep it.
///
/// The observer script reports most changes as they happen, but not all: it cannot see into
/// closed shadow roots, and a script that sets `input.value` fires no event. This sees both.
fn fingerprint(snapshots: &[Option<(Snapshot<'_>, Keys)>]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for snapshot in snapshots {
        let Some((snapshot, _)) = snapshot else {
            hasher.write_u8(0);
            continue;
        };
        hasher.write_usize(snapshot.documents.len());
        for document in &snapshot.documents {
            let nodes = &document.nodes;
            nodes.parent_index.hash(&mut hasher);
            nodes.node_name.hash(&mut hasher);
            nodes.node_value.hash(&mut hasher);
            nodes.backend_node_id.hash(&mut hasher);
            nodes.attributes.flat().hash(&mut hasher);
            nodes.input_value.index.hash(&mut hasher);
            nodes.input_value.value.hash(&mut hasher);
            nodes.text_value.index.hash(&mut hasher);
            nodes.text_value.value.hash(&mut hasher);
            nodes.input_checked.index.hash(&mut hasher);
            nodes.option_selected.index.hash(&mut hasher);
            nodes.content_document_index.index.hash(&mut hasher);
            nodes.content_document_index.value.hash(&mut hasher);
            nodes.is_clickable.index.hash(&mut hasher);
            document.layout.node_index.hash(&mut hasher);
            document.layout.styles.flat().hash(&mut hasher);
        }
        hasher.write_usize(snapshot.strings.len());
        for text in &snapshot.strings {
            text.0.hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// A frame as a capture saw it.
#[derive(Debug, Clone)]
pub(crate) struct CapturedFrame {
    pub id: Arc<str>,
    pub doc: u64,
    pub session: SessionId,
    /// The index of the parent frame in the capture's list.
    pub parent: Option<usize>,
    /// The frame element in the parent's document, when the frame runs in another process.
    pub owner: Option<BackendNodeId>,
}

/// A frame that a capture leaves out, with all that is in it.
#[derive(Debug, Clone)]
pub(crate) struct Skipped {
    id: Arc<str>,
    /// The index of the parent frame in the capture's list.
    parent: usize,
    /// The frame runs in another process than its parent.
    own_process: bool,
    /// The frame element in the parent's document, when the model knows it.
    owner: Option<BackendNodeId>,
    why: LeftOut,
}

/// The outline of a tab at one moment, and what it takes to tell whether it is still current.
#[derive(Debug)]
pub(crate) struct Capture {
    /// The tab's change counters when the capture began.
    pub stamp: Stamp,
    pub frames: Vec<CapturedFrame>,
    pub tree: Tree,
    pub view: View,
    pub title: String,
    /// A frame got a new document while the capture was taken, three times over.
    pub unstable: bool,
    /// What the DOM was when the outline was built, see [`fingerprint`].
    pub fingerprint: u64,
    /// When the DOM was last seen to be that.
    pub verified: Instant,
}

/// What to fetch for a tab, read from the model under its lock.
pub(crate) struct Plan {
    pub tab: TabId,
    pub cdp: Cdp,
    pub stamp: Stamp,
    pub frames: Vec<CapturedFrame>,
    /// Ask the native shell to let this plugin's panel keep painting during layout reads.
    pub native_plugin: bool,
    /// The frames that are left out, whose `iframe` lines say why.
    skipped: Vec<Skipped>,
    /// How the server answered for the top document.
    answered: Answered,
}

impl Plan {
    pub fn of(state: &State, tab: TabId) -> Option<Plan> {
        let cdp = state.cdp.clone()?;
        let tab_state = state.tabs.get(&tab)?;
        let order = tab_state.frames_in_order();
        let mut frames: Vec<CapturedFrame> = Vec::with_capacity(order.len());
        let mut skipped = Vec::new();
        let mut included = HashMap::new();
        for &id in &order {
            let frame = tab_state.frames.get(id)?;
            let parent = frame
                .parent
                .as_ref()
                .and_then(|parent| included.get(parent).copied());
            // A frame whose session answers nothing now is left out with all that is in it,
            // and so is one at an address this browser does not open (design §8.6), and one
            // whose first document has not arrived: its line in the outline stays, empty, and
            // says why.
            let why = if frame.refused {
                Some(LeftOut::Refused)
            } else if tab_state.held(id) || tab_state.arriving(id) {
                Some(LeftOut::Loading)
            } else {
                None
            };
            if let (Some(why), Some(parent)) = (why, parent) {
                skipped.push(Skipped {
                    id: Arc::clone(id),
                    parent,
                    own_process: frames[parent].session != frame.session,
                    owner: frame.owner,
                    why,
                });
            }
            if why.is_some() || (frame.parent.is_some() && parent.is_none()) {
                continue;
            }
            if order.len() > 1 {
                included.insert(id, frames.len());
            }
            frames.push(CapturedFrame {
                id: Arc::clone(id),
                doc: frame.doc,
                session: frame.session.clone(),
                parent,
                owner: frame.owner,
            });
        }
        Some(Plan {
            tab,
            cdp,
            stamp: tab_state.stamp,
            frames,
            native_plugin: false,
            skipped,
            answered: tab_state.answer,
        })
    }

    /// Whether `capture` read exactly the frames this plan reads. A kept capture of other
    /// frames cannot be checked by its layout: one of its frames answers nothing now (156:
    /// a snapshot 0.5 s into a frame's 5 s navigation took 4.5 s), or one it left out is
    /// back.
    pub fn reads_the_frames_of(&self, capture: &Capture) -> bool {
        self.frames.len() == capture.frames.len()
            && self.frames.iter().zip(&capture.frames).all(|(now, then)| {
                now.id == then.id && now.doc == then.doc && now.session == then.session
            })
    }

    /// The distinct sessions of the frames, and for each frame the index of its session.
    fn sessions(&self) -> (Vec<SessionId>, Vec<usize>) {
        if let [frame] = &self.frames[..] {
            return (vec![frame.session.clone()], vec![0]);
        }
        let mut indices = HashMap::new();
        let mut sessions: Vec<SessionId> = Vec::new();
        let mut of_frame = Vec::with_capacity(self.frames.len());
        for frame in &self.frames {
            let index = indices.entry(&frame.session).or_insert_with(|| {
                sessions.push(frame.session.clone());
                sessions.len() - 1
            });
            of_frame.push(*index);
        }
        (sessions, of_frame)
    }

    /// Sessions are parent first. Preparing the top-level native view covers its child frames.
    fn layout_method(&self, session_index: usize) -> &'static str {
        if self.native_plugin && session_index == 0 {
            "Budeul.capturePluginLayout"
        } else {
            CaptureSnapshot::METHOD
        }
    }

    /// Whether the parent of frame `index` runs in another process.
    fn crosses_process(&self, index: usize) -> bool {
        let frame = &self.frames[index];
        frame
            .parent
            .is_some_and(|parent| self.frames[parent].session != frame.session)
    }
}

enum Fetched {
    Ax(usize, Result<Reply, CdpError>),
    Layout(usize, Result<Reply, CdpError>),
    Owner(usize, Result<BackendNodeId, CdpError>),
    /// The frame element of a frame that is left out.
    SkippedOwner(usize, Result<BackendNodeId, CdpError>),
}

/// The answers of one round of commands.
struct Round {
    ax: Vec<Option<Reply>>,
    layouts: Vec<Option<Reply>>,
    session_of: Vec<usize>,
    /// The first error that says the browser is gone.
    lost: Option<CdpError>,
}

/// Sends every command of a capture at once and waits for all answers.
async fn fetch(plan: &mut Plan, with_ax: bool) -> Round {
    let (sessions, session_of) = plan.sessions();
    let mut calls = JoinSet::new();
    if with_ax {
        for (index, frame) in plan.frames.iter().enumerate() {
            let (cdp, session, id) = (
                plan.cdp.clone(),
                frame.session.clone(),
                Arc::clone(&frame.id),
            );
            calls.spawn(async move {
                let params = GetFullAxTree {
                    frame_id: Some(&id),
                };
                Fetched::Ax(
                    index,
                    cdp.call_raw(Some(&session), GetFullAxTree::METHOD, &params)
                        .await,
                )
            });
        }
    }
    for (index, session) in sessions.iter().enumerate() {
        let (cdp, session) = (plan.cdp.clone(), session.clone());
        let method = plan.layout_method(index);
        calls.spawn(async move {
            let params = CaptureSnapshot {
                computed_styles: &COMPUTED_STYLES,
            };
            Fetched::Layout(index, cdp.call_raw(Some(&session), method, &params).await)
        });
    }
    // The frame elements nobody knows yet, of frames in another process than their parent:
    // of those that are read, and of those that are left out.
    let read = (0..plan.frames.len()).filter_map(|index| {
        let frame = &plan.frames[index];
        let unknown = frame.owner.is_none() && plan.crosses_process(index);
        Some((frame.parent.filter(|_| unknown)?, &frame.id, false, index))
    });
    let left_out = plan
        .skipped
        .iter()
        .enumerate()
        .filter_map(|(index, skipped)| {
            let unknown = skipped.own_process && skipped.owner.is_none();
            unknown.then_some((skipped.parent, &skipped.id, true, index))
        });
    for (parent, id, skipped, index) in read.chain(left_out) {
        let (cdp, session) = (plan.cdp.clone(), plan.frames[parent].session.clone());
        let id = Arc::clone(id);
        calls.spawn(async move {
            let owner = cdp
                .call(Some(&session), &GetFrameOwner { frame_id: &id })
                .await
                .map(|owner| owner.backend_node_id);
            if skipped {
                Fetched::SkippedOwner(index, owner)
            } else {
                Fetched::Owner(index, owner)
            }
        });
    }
    let mut round = Round {
        ax: vec![None; plan.frames.len()],
        layouts: vec![None; sessions.len()],
        session_of,
        lost: None,
    };
    while let Some(joined) = calls.join_next().await {
        let Ok(fetched) = joined else { continue };
        let failed = match fetched {
            Fetched::Ax(index, Ok(reply)) => {
                round.ax[index] = Some(reply);
                continue;
            }
            Fetched::Layout(index, Ok(reply)) => {
                round.layouts[index] = Some(reply);
                continue;
            }
            Fetched::Owner(index, Ok(owner)) => {
                plan.frames[index].owner = Some(owner);
                continue;
            }
            Fetched::SkippedOwner(index, Ok(owner)) => {
                plan.skipped[index].owner = Some(owner);
                continue;
            }
            Fetched::Ax(_, Err(error))
            | Fetched::Layout(_, Err(error))
            | Fetched::Owner(_, Err(error))
            | Fetched::SkippedOwner(_, Err(error)) => error,
        };
        // A frame that navigated or went away in the meantime answers with an error; the
        // capture goes on without it.
        tracing::debug!(error = %failed, "a capture command failed");
        if matches!(failed, CdpError::Closed) {
            round.lost = Some(failed);
        }
    }
    round
}

/// Layouts of every frame's document, the viewport, and the page's title.
struct Geometry {
    layouts: Vec<Option<DocLayout>>,
    /// Per frame: the index of its session's snapshot and of its document in it.
    documents: Vec<Option<(usize, usize)>>,
    skipped_owners: Vec<Option<BackendNodeId>>,
    view: View,
    title: Option<String>,
}

fn geometry(
    plan: &Plan,
    snapshots: &[Option<(Snapshot<'_>, Keys)>],
    session_of: &[usize],
) -> Geometry {
    // Multiple frames in one renderer share a layout snapshot. Index that
    // snapshot once, including documents omitted from the AX request.
    let mut by_frame = HashMap::new();
    for (session, reply) in snapshots.iter().enumerate() {
        let Some((snapshot, _)) = reply else { continue };
        if snapshot.documents.len() > 1 {
            for (at, doc) in snapshot.documents.iter().enumerate() {
                by_frame
                    .entry((session, snapshot.string(doc.frame_id)))
                    .or_insert(at);
            }
        }
    }
    let document_index = |session: usize, id: &str| {
        let (snapshot, _) = snapshots[session].as_ref()?;
        if let [doc] = &snapshot.documents[..] {
            return (snapshot.string(doc.frame_id) == id).then_some(0);
        }
        by_frame.get(&(session, id)).copied()
    };
    let count = plan.frames.len();
    let mut layouts: Vec<Option<DocLayout>> = Vec::with_capacity(count);
    let mut documents: Vec<Option<(usize, usize)>> = Vec::with_capacity(count);
    for (index, frame) in plan.frames.iter().enumerate() {
        let session = session_of[index];
        let found = snapshots[session].as_ref().and_then(|(snapshot, keys)| {
            let at = document_index(session, &frame.id)?;
            Some((snapshot, keys, at))
        });
        let Some((snapshot, keys, at)) = found else {
            layouts.push(None);
            documents.push(None);
            continue;
        };
        let document = &snapshot.documents[at];
        let placement = match frame.parent {
            None => Some(Placement::TOP),
            Some(parent) => layouts[parent].as_ref().and_then(|parent_layout| {
                let owner = if session_of[parent] == session {
                    parent_layout.owner_of(u32::try_from(at).ok()?)
                } else {
                    parent_layout.node(frame.owner?)
                };
                parent_layout.placement_inside(owner?, document)
            }),
        };
        // A frame whose element has no box shows nothing: its nodes take the frame's place.
        layouts.push(placement.map(|placement| DocLayout::compute(keys, document, placement)));
        documents.push(Some((session, at)));
    }
    let view = layouts.first().and_then(Option::as_ref).map_or(
        View {
            rect: Rect::EVERYWHERE,
            page_height: 0.0,
        },
        |top| View {
            rect: Rect::new(top.scroll_x, top.scroll_y, top.view_width, top.view_height),
            page_height: top.content_height,
        },
    );
    let title = documents
        .first()
        .copied()
        .flatten()
        .and_then(|(session, at)| {
            let (snapshot, _) = snapshots[session].as_ref()?;
            Some(snapshot.string(snapshot.documents[at].title).to_owned())
        });
    let skipped_owners = plan
        .skipped
        .iter()
        .map(|frame| {
            if frame.own_process {
                return frame.owner;
            }
            let at = document_index(session_of[frame.parent], &frame.id)?;
            let layout = layouts[frame.parent].as_ref()?;
            layout.backend(layout.owner_of(u32::try_from(at).ok()?)?)
        })
        .collect();
    Geometry {
        layouts,
        documents,
        skipped_owners,
        view,
        title,
    }
}

fn decode_snapshots(replies: &[Option<Reply>]) -> Vec<Option<(Snapshot<'_>, Keys)>> {
    replies
        .iter()
        .map(|reply| {
            let snapshot: Snapshot<'_> = match reply.as_ref()?.decode() {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    tracing::warn!(%error, "cannot read DOMSnapshot.captureSnapshot");
                    return None;
                }
            };
            let keys = Keys::find(&snapshot);
            Some((snapshot, keys))
        })
        .collect()
}

/// Takes a new capture: fetches, decodes and builds the outline.
pub(crate) async fn take(mut plan: Plan) -> Result<Capture, CdpError> {
    let round = fetch(&mut plan, true).await;
    if let Some(lost) = round.lost {
        return Err(lost);
    }
    let snapshots = decode_snapshots(&round.layouts);
    let geometry = geometry(&plan, &snapshots, &round.session_of);
    let trees: Vec<Option<AxTree<'_>>> = round
        .ax
        .iter()
        .map(|reply| match reply.as_ref()?.decode() {
            Ok(tree) => Some(tree),
            Err(error) => {
                tracing::warn!(%error, "cannot read Accessibility.getFullAXTree");
                None
            }
        })
        .collect();
    let session_of = &round.session_of;
    let mut sources: Vec<FrameSource<'_, '_>> = Vec::with_capacity(plan.frames.len());
    for (index, frame) in plan.frames.iter().enumerate() {
        let dom = geometry.documents[index].and_then(|(session, at)| {
            let (snapshot, keys) = snapshots[session].as_ref()?;
            Some(DomDoc {
                snapshot,
                document: &snapshot.documents[at],
                keys,
            })
        });
        sources.push(FrameSource {
            id: Arc::clone(&frame.id),
            doc: frame.doc,
            ax: trees[index].as_ref(),
            dom,
            layout: geometry.layouts[index].as_ref(),
            children: Vec::new(),
            left_out: Vec::new(),
        });
    }
    // Tell every parent which of its elements holds which child frame.
    for (index, frame) in plan.frames.iter().enumerate() {
        let Some(parent) = frame.parent else { continue };
        let owner = if session_of[parent] == session_of[index] {
            geometry.documents[index].and_then(|(_, at)| {
                let layout = geometry.layouts[parent].as_ref()?;
                layout.backend(layout.owner_of(u32::try_from(at).ok()?)?)
            })
        } else {
            frame.owner
        };
        if let Some(owner) = owner {
            sources[parent].children.push((owner, index));
        }
    }
    // And which of its elements holds a frame that is left out.
    for (skipped, owner) in plan.skipped.iter().zip(geometry.skipped_owners) {
        if let Some(owner) = owner {
            sources[skipped.parent].left_out.push((owner, skipped.why));
        }
    }
    let tree = tree::build(&sources, geometry.view.rect, plan.answered);
    Ok(Capture {
        stamp: plan.stamp,
        frames: plan.frames,
        tree,
        view: geometry.view,
        title: geometry.title.unwrap_or_default(),
        unstable: false,
        fingerprint: fingerprint(&snapshots),
        verified: Instant::now(),
    })
}

/// Reads only the layout again and checks the capture against it. `true`: the DOM is as the
/// capture has it, and the capture now says where every node is at this moment. `false`: the
/// DOM changed, and the capture is of no more use.
pub(crate) async fn refresh(plan: &Plan, capture: &mut Capture) -> Result<bool, CdpError> {
    let mut plan = Plan {
        tab: plan.tab,
        cdp: plan.cdp.clone(),
        stamp: plan.stamp,
        frames: capture.frames.clone(),
        native_plugin: plan.native_plugin,
        skipped: Vec::new(),
        answered: plan.answered,
    };
    let round = fetch(&mut plan, false).await;
    if let Some(lost) = round.lost {
        return Err(lost);
    }
    let snapshots = decode_snapshots(&round.layouts);
    if fingerprint(&snapshots) != capture.fingerprint {
        return Ok(false);
    }
    let geometry = geometry(&plan, &snapshots, &round.session_of);
    let layouts: Vec<Option<&DocLayout>> = geometry.layouts.iter().map(Option::as_ref).collect();
    capture.tree.place(&layouts, geometry.view.rect);
    capture.view = geometry.view;
    capture.stamp = plan.stamp;
    capture.verified = Instant::now();
    Ok(true)
}
