//! Refs: the names `e1`, `e2`, ... a snapshot gives to elements, and what each is bound to.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use nb_api::{ApiError, ErrorCode, Ref, TabId};
use nb_cdp::protocol::dom::BackendNodeId;

/// The most refs kept at once, over all tabs; an entry takes about 150 bytes. Past it the refs
/// that were last written into an answer the longest ago are forgotten and answer
/// `stale_ref`. A ref the call that runs now has written is never one of them, so a page that
/// shows more than this in one answer is kept whole until the next call.
pub(crate) const MAX_REFS: usize = 50_000;

/// What a ref points at, and what it looked like when it was issued.
#[derive(Debug, Clone)]
pub(crate) struct Binding {
    pub tab: TabId,
    pub frame: Arc<str>,
    /// The model's number of the document the node is in.
    pub doc: u64,
    pub node: BackendNodeId,
    pub role: Box<str>,
    pub name: Box<str>,
}

#[derive(Debug)]
struct Kept {
    binding: Binding,
    /// When the ref was last written into an answer: a key of [`RefTable::shown`].
    shown: u64,
}

#[derive(Debug)]
pub(crate) struct RefTable {
    /// The number the next new ref gets. Numbers only grow, also over restarts of the browser
    /// and of the daemon, so an old ref in a model's context never names a new element.
    next: u64,
    bindings: HashMap<u64, Kept>,
    by_node: HashMap<(u64, BackendNodeId), u64>,
    /// The refs by when each was last written into an answer, the longest ago first. On a
    /// page that lives for hours the lowest numbers are its header and its search box, which
    /// every answer shows: age by number would forget exactly those.
    shown: BTreeMap<u64, u64>,
    /// What the next ref written into an answer is stamped with.
    clock: u64,
    /// The first stamp of the call that runs now.
    call: u64,
}

impl RefTable {
    pub fn starting_at(next: u64) -> Self {
        Self {
            next: next.max(1),
            bindings: HashMap::new(),
            by_node: HashMap::new(),
            shown: BTreeMap::new(),
            clock: 0,
            call: 0,
        }
    }

    /// The number the next new ref gets.
    pub fn next(&self) -> u64 {
        self.next
    }

    /// A tool call begins: the refs it writes from here on are kept at least until the next.
    pub fn begin_call(&mut self) {
        self.call = self.clock;
        self.forget_the_oldest();
    }

    /// The ref of a node: the one it has, or a new one. Either way it has been shown now.
    pub fn issue(&mut self, binding: Binding) -> Ref {
        let key = (binding.doc, binding.node);
        let stamp = self.clock;
        self.clock += 1;
        if let Some(&number) = self.by_node.get(&key) {
            if let Some(known) = self.bindings.get_mut(&number) {
                known.binding.role = binding.role;
                known.binding.name = binding.name;
                self.shown.remove(&known.shown);
                known.shown = stamp;
                self.shown.insert(stamp, number);
            }
            return Ref(number);
        }
        let number = self.next;
        self.next += 1;
        self.by_node.insert(key, number);
        self.shown.insert(stamp, number);
        self.bindings.insert(
            number,
            Kept {
                binding,
                shown: stamp,
            },
        );
        self.forget_the_oldest();
        Ref(number)
    }

    /// Brings the table back under [`MAX_REFS`] as far as the refs of earlier calls allow.
    fn forget_the_oldest(&mut self) {
        let call = self.call;
        while self.bindings.len() > MAX_REFS {
            let Some(oldest) = self
                .shown
                .first_entry()
                .filter(|oldest| *oldest.key() < call)
            else {
                break;
            };
            if let Some(kept) = self.bindings.remove(&oldest.remove()) {
                self.by_node.remove(&(kept.binding.doc, kept.binding.node));
            }
        }
    }

    /// The ref a node already has, if any.
    pub fn of(&self, doc: u64, node: BackendNodeId) -> Option<Ref> {
        self.by_node.get(&(doc, node)).map(|&number| Ref(number))
    }

    /// What `target` is bound to, for a step on `tab`.
    pub fn resolve(&self, target: Ref, tab: TabId) -> Result<&Binding, ApiError> {
        match self.bindings.get(&target.0).map(|kept| &kept.binding) {
            Some(binding) if binding.tab == tab => Ok(binding),
            Some(binding) => Err(ApiError::new(
                ErrorCode::UnknownRef,
                format!("{target} belongs to tab {}, not to tab {tab}", binding.tab),
            )),
            // Forgotten with its document, or pushed out by newer refs: the table does not
            // keep which.
            None if target.0 < self.next => Err(ApiError::new(
                ErrorCode::StaleRef,
                format!(
                    "{target} is no longer kept: its document is gone, or it was last shown \
                     too long ago"
                ),
            )),
            None => Err(ApiError::new(
                ErrorCode::UnknownRef,
                format!("{target} was never issued"),
            )),
        }
    }

    /// Forgets the refs into the documents for which `gone` is true.
    pub fn forget_docs(&mut self, gone: impl Fn(u64) -> bool) {
        let (by_node, shown) = (&mut self.by_node, &mut self.shown);
        self.bindings.retain(|_, kept| {
            let dead = gone(kept.binding.doc);
            if dead {
                by_node.remove(&(kept.binding.doc, kept.binding.node));
                shown.remove(&kept.shown);
            }
            !dead
        });
    }

    /// Forgets every ref: the browser is gone, or a person drove it.
    pub fn forget_all(&mut self) {
        self.bindings.clear();
        self.by_node.clear();
        self.shown.clear();
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.bindings.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(tab: u64, doc: u64, node: BackendNodeId) -> Binding {
        Binding {
            tab: TabId(tab),
            frame: "F".into(),
            doc,
            node,
            role: "button".into(),
            name: "담기".into(),
        }
    }

    #[test]
    fn a_node_keeps_its_ref_and_numbers_only_grow() {
        let mut refs = RefTable::starting_at(40);
        let first = refs.issue(binding(1, 7, 100));
        let second = refs.issue(binding(1, 7, 101));
        assert_eq!((first, second), (Ref(40), Ref(41)));
        assert_eq!(refs.issue(binding(1, 7, 100)), Ref(40));
        // The same DOM id in another document is another element.
        assert_eq!(refs.issue(binding(1, 8, 100)), Ref(42));
        assert_eq!(refs.of(7, 101), Some(Ref(41)));
        assert_eq!(refs.next(), 43);
    }

    #[test]
    fn tells_a_ref_of_a_dead_document_from_one_never_issued() {
        let mut refs = RefTable::starting_at(1);
        let old = refs.issue(binding(1, 7, 100));
        let kept = refs.issue(binding(1, 9, 100));
        refs.forget_docs(|doc| doc == 7);
        assert_eq!(
            refs.resolve(old, TabId(1)).unwrap_err().code,
            ErrorCode::StaleRef
        );
        assert_eq!(refs.resolve(kept, TabId(1)).unwrap().doc, 9);
        assert_eq!(
            refs.resolve(Ref(3), TabId(1)).unwrap_err().code,
            ErrorCode::UnknownRef
        );
        // A ref of another tab is not known to this one.
        let other = refs.resolve(kept, TabId(2)).unwrap_err();
        assert_eq!(other.code, ErrorCode::UnknownRef);
        assert!(
            other.message.contains("belongs to tab t1"),
            "{}",
            other.message
        );
        // After a restart of the daemon, numbers below the seed are stale, not unknown.
        let seeded = RefTable::starting_at(500);
        assert_eq!(
            seeded.resolve(Ref(31), TabId(1)).unwrap_err().code,
            ErrorCode::StaleRef
        );
        assert_eq!(
            seeded.resolve(Ref(500), TabId(1)).unwrap_err().code,
            ErrorCode::UnknownRef
        );
    }

    /// On a page that lives for hours the header has the lowest refs and every answer shows
    /// it; the refs that go are the ones no answer has shown for the longest time.
    #[test]
    fn forgets_the_refs_shown_longest_ago_not_the_lowest_numbers() {
        let mut refs = RefTable::starting_at(1);
        let cap = i64::try_from(MAX_REFS).unwrap();
        // The header, then a feed that fills the table.
        let header = refs.issue(binding(1, 1, 0));
        for node in 1..cap {
            refs.issue(binding(1, 1, node));
        }
        assert_eq!((header, refs.len()), (Ref(1), MAX_REFS));

        // Every later answer shows the header first, then ten new items.
        for call in 0..3 {
            refs.begin_call();
            assert_eq!(refs.issue(binding(1, 1, 0)), header);
            for item in 0..10 {
                refs.issue(binding(1, 1, cap + call * 10 + item));
            }
            assert_eq!(refs.len(), MAX_REFS);
            assert!(refs.resolve(header, TabId(1)).is_ok());
        }
        // Thirty of the feed's oldest are gone, and they are stale, not unknown.
        assert_eq!(
            refs.resolve(Ref(2), TabId(1)).unwrap_err().code,
            ErrorCode::StaleRef
        );
        assert_eq!(
            refs.resolve(Ref(31), TabId(1)).unwrap_err().code,
            ErrorCode::StaleRef
        );
        assert!(refs.resolve(Ref(32), TabId(1)).is_ok());
        assert_eq!(refs.of(1, 1), None);
        refs.forget_all();
        assert_eq!(refs.len(), 0);
    }

    /// One answer that shows more than the table holds keeps every ref it shows: the model
    /// is about to read them. The next call brings the table back under the cap.
    #[test]
    fn a_call_never_forgets_a_ref_it_has_shown_itself() {
        let mut refs = RefTable::starting_at(1);
        let cap = i64::try_from(MAX_REFS).unwrap();
        refs.begin_call();
        for node in 0..10 {
            refs.issue(binding(1, 1, node));
        }
        refs.begin_call();
        for node in 10..cap + 100 {
            refs.issue(binding(1, 1, node));
        }
        // The ten of the call before went; the call's own did not.
        assert_eq!(refs.len(), MAX_REFS + 90);
        assert_eq!(
            refs.resolve(Ref(10), TabId(1)).unwrap_err().code,
            ErrorCode::StaleRef
        );
        assert!(refs.resolve(Ref(11), TabId(1)).is_ok());
        assert!(
            refs.resolve(Ref(u64::try_from(cap).unwrap() + 100), TabId(1))
                .is_ok()
        );

        refs.begin_call();
        assert_eq!(refs.len(), MAX_REFS);
        assert_eq!(
            refs.resolve(Ref(11), TabId(1)).unwrap_err().code,
            ErrorCode::StaleRef
        );
        // A forgotten document takes its refs out of the order as well.
        refs.forget_docs(|doc| doc == 1);
        assert_eq!(refs.len(), 0);
        refs.issue(binding(1, 2, 5));
        refs.begin_call();
        assert_eq!(refs.len(), 1);
    }
}
