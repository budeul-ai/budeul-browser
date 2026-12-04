# R1 review brief (coordinator; used after M1 passes its own checks)

Two independent reviewers (Opus xhigh), neither of whom wrote the code. Each gets the code
and the contract, not the implementers' notes or conclusions. Reviewers do not edit code;
they write findings to `docs/process/notes/review-1/r1-findings-<part>.md`.

Parts (the harness part, nb-cli / nb-fixture / nb-e2e / dev / image / qa, was reviewed
earlier: `docs/process/notes/review-1/r1-findings-harness.md`):
- read: `crates/nb-cdp/` and the reading half of `crates/nb-driver/src/`: `model.rs`,
  `dispatch.rs`, `capture.rs`, `tree.rs`, `layout.rs`, `render.rs`, `roles.rs`, `refs.rs`,
  `snapshot.rs`, `find.rs`, `extract.rs`, the page scripts (`*.js`), `testkit.rs`.
- act: the acting half of `crates/nb-driver/src/`: `lib.rs`, `act.rs`, `steps.rs`,
  `element.rs`, `settle.rs`, `wait.rs`, `keys.rs`, `address.rs`, `policy.rs` (read
  `model.rs` and `dispatch.rs` as far as needed to follow them).
- daemon: `crates/nb-daemon/` and `crates/nb-api/`.

Contract to check against: `docs/design.md` §4, §5, §8, §9, §12 and
`docs/process/notes/design/decisions-after-m0.md` (newer; wins on conflict), `AGENTS.md` rules.

What to look for, in this order:
1. Bugs: wrong results, races between CDP events and calls (an event arriving between a
   check and an action, a session detaching mid-call, a navigation committing during a
   snapshot), waits that can hang or end early, refs that can point at the wrong element,
   journal states that survive a crash wrongly, cancellation that leaves a call running,
   error codes that do not match the contract.
2. Secrets and scopes: any path where a secret field's value, a token, or a page's typed
   value can reach `text`, `data`, the journal, a log line or an error message; any way the
   agent scope reaches a control function; URL rule bypasses (other schemes, redirects to
   private addresses, IPv6 and numeric host forms).
3. Resource bounds: unbounded queues, maps or buffers fed by the page; per-tab memory;
   tasks that are never joined; what a hostile or huge page can make the daemon hold.
4. Waste on hot paths: repeated CDP round trips for facts the event-fed model already has,
   full AX fetches when the cache is valid, parsing or cloning large payloads more than
   once, allocation in per-node loops, polling where an event exists.
5. Dead code, duplication, needless abstraction, comments that say what the code does not
   do, tests that cannot fail.
6. Tests: behaviour in the contract that no unit or e2e test pins.

Format of a finding: file:line, severity (bug / risk / waste / cleanup), the concrete
scenario that goes wrong (inputs and state, then what happens), and the smallest fix. No
style opinions, no praise, no restating of what the code does. Say "not checked" for areas
not read. Verify a suspected bug by reading the code path end to end (or by a small test
run in a separate `CARGO_TARGET_DIR`) before reporting it; mark the ones not verified.
