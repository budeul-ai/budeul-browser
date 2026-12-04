# Decisions after M0 (coordinator, 2026-12-04)

These bind the implementation until docs/design.md is updated to say the same. Where this
file and docs/design.md disagree, this file wins (it is newer).

## Contract additions

- Error codes beyond design §4.9: `invalid_argument` (HTTP 400), `unauthorized` (401),
  `forbidden` (403) already exist in nb-api. Add `call_conflict`: the same `call_id` arrived
  with different arguments; HTTP 200, `ok: false`; next step "use a new call_id".
- The tool response is `{ok, text, data, error}`. `text` is the model-facing result and is
  produced by the daemon only. CLI, MCP and any adapter print `text` unchanged; none of them
  renders its own text.
- Dev-only `POST /v1/dev/cdp` (control scope, `NODEUL_BROWSER_DEV_CDP=1`) stays; it is off
  by default and must be off in any shipped manifest.
- Loopback and private addresses in `goto`/`tab new`: refused with `blocked_url` unless
  `NODEUL_BROWSER_ALLOW_PRIVATE=1`. The e2e harness sets it.

## Answers to the questions fixtures/README.md leaves open

1. Hit test before a click: the point is accepted when `DOM.getNodeForLocation` returns the
   target, a descendant of the target, a `<label>` bound to the target, or a descendant of
   that label. Elements with `pointer-events: none` do not count as covers. Try the centre of
   the first quad, then up to four more inner points before reporting `obscured`.
2. Naming the cover in an `obscured` error: role and accessible name when it has one;
   otherwise role or tag plus the nearest named ancestor; otherwise tag with id or first
   class. Include a ref for the cover when it has one in the current snapshot.
3. Compatible roles for rebinding a ref inside a batch: {textbox, searchbox, combobox,
   spinbutton}, {button, link, menuitem}, {checkbox, switch, radio}; any other role must
   match exactly. Rebinding still needs exactly one candidate with the same accessible name.
4. `aria-disabled="true"` and natively disabled controls: `disabled`. Read-only inputs:
   `not_editable`. `select` on something that is not a native `<select>` (a div listbox):
   `not_editable` with a message telling the model to click the option instead.
5. Viewport mode and inner scroll containers: an item clipped away by an inner scroll
   container is outside the viewport and is not listed; the container's line says how many
   items are hidden above and below inside it.
6. A dialog during an implicit wait: the wait ends as soon as `Page.javascriptDialogOpening`
   arrives. The batch then stops with `dialog_open` unless the next step is `dialog`; the
   observation shows the dialog. This also covers a dialog that blocks `load`.
7. `beforeunload`: reported as a dialog like the others (kind `beforeunload`). `tab close`
   does not run `beforeunload` handlers (close the target without them).
8. The approval guard (M2) also applies to `press Enter` when focus is in a form control:
   the step is classified by the form's submit control, or by the nearest send/submit button
   when there is no form. M1 leaves a seam for it; M1 has no guard categories.
9. Secret fields are: `input[type=password]`, autocomplete `current-password`,
   `new-password`, `one-time-code`, `cc-number`, `cc-csc`. `cc-exp` and `cc-name` are not
   secret. The agent may not `fill` or `type` into a secret field, nor `press` a printable
   key while one has focus: `secret_field` (in M1 already; it is a hard rule, not a guard
   category). Snapshot, find and extract never print a secret field's value; they print
   whether it is empty or filled.
10. Composition events: measure what `Input.insertText` fires on fixtures/text-input.html
    with Hangul text and record it. If a field that listens for composition events ends
    with the wrong value, fall back to `Input.imeSetComposition` followed by insertText for
    that call, and record which sites needed it.
11. `aria-modal` pruning: the tests accept either outcome; record which one Chromium 156
    gives.

## Known limits recorded at M0 (no code change planned)

- `navigator.webdriver` is `true` when Chromium is driven over the debugging pipe (n=1).
  Default: accept it. Hiding automation signals is the owner's open policy decision; do not
  add flags or scripts that hide it.
- Safe Browsing gives no protection in this image (the daemon launches the real binary, so
  Debian's wrapper and its API keys are not used; the store stays empty either way).
- A SIGKILL of Chromium within a few seconds of setting a cookie can lose it (n=1).

## M1 working rules (two implementers work in this checkout at the same time)

- File ownership. Driver implementer: `crates/nb-driver/`, `crates/nb-daemon/`,
  `crates/nb-api/`, `crates/nb-cdp/`. Harness implementer: `crates/nb-fixture/`,
  `crates/nb-e2e/`, `crates/nb-cli/`, `dev/`, `image/`, `fixtures/`, `AGENTS.md`.
  Nobody but the document writer edits `docs/`. Do not edit files you do not own; write what
  you need from the other side into your notes file and work around it meanwhile.
- Root `Cargo.toml`: add dependencies with single-line targeted edits only; never rewrite
  the file. `Cargo.lock` is shared; if `--locked` fails, run the same command once without
  it and carry on.
- While developing, build and test your own packages (`-p <crate>`). The other side's crate
  may be mid-edit and fail to compile; wait a minute and retry, do not fix it.
- Notes files: `docs/process/notes/m1/m1-driver.md` (driver implementer), `docs/process/notes/m1/m1-harness.md`
  (harness implementer). Each keeps there: progress by stage, decisions made, anything the
  other side must know (API changes, how to run the fixture server), measurements with
  method and n. Read the other side's file when something of theirs surprises you.
- Containers: driver implementer uses `nodeul-browser-dev` (host port 17310, volume
  `nodeul-browser-dev-data`); harness implementer uses `nodeul-browser-e2e` (17312,
  `nodeul-browser-e2e-data`); `dev/smoke.sh` keeps `nodeul-browser-smoke` (17311).
- Fixture origins inside the container: ORIGIN_A `http://127.0.0.1:18080`, ORIGIN_B
  `http://localhost:18081` (also bound on `[::1]`). They are never published to the host.
- The product image and what `dev/image.sh` builds by default must not gain the fixture
  binary or the fixture pages. The e2e harness mounts them into its own container or builds
  its own image tag on top.

## Added 2026-12-04, after the document update

- Health endpoints: `GET /healthz` is liveness (always 200 while the daemon is alive, browser
  state in the body). `GET /readyz` is readiness (200 only when Chromium is attached and
  running, 503 otherwise). Neither needs a token. This replaces the design's "healthz
  succeeds only when Chromium is attached": a liveness probe that fails during the restart
  backoff would get the pod killed while the daemon is already recovering.
- `POST /v1/cancel` belongs to M1 (driver side).
- The M0 checkpoint archive must not hold the dev token file; it was stripped. Later
  checkpoints exclude `.dev-tokens.env`.

## Added 2026-12-04, after the review of the harness code (R1, harness part)

- URL rule: `NODEUL_BROWSER_ALLOW_PRIVATE` is replaced by `NODEUL_BROWSER_ALLOW_LOOPBACK=1`,
  which opens only the container's own loopback (127.0.0.0/8, ::1, `localhost`,
  `*.localhost`). Private, link-local, CGNAT, unique-local and unspecified addresses, and
  their IPv4-mapped forms, are always refused in `goto` and `tab new`; no setting opens
  them. The check runs on the parsed host, so numeric forms cannot pass. Host names are not
  resolved: a name that resolves to a private address is a known limit, and the pod's
  network policy is the control for it. Reason: under podman machine a container reaches
  the Mac's loopback through `host.containers.internal`.
- Open, to settle after M1: whether the driver also refuses page-initiated document
  navigations to those addresses (Fetch interception on Document requests only).
- Whatever stands in for the agent inside the container (`nodeul-browser mcp`, tool
  subcommands through `podman exec`) runs as an unprivileged user (65534), so it cannot
  open `control.sock`. The daemon gets its tokens as files only its own user can read.
- The MCP server aborts running calls and exits promptly when stdin closes.
- The browser's new-tab page is `about:blank` (managed policy), not Google's page.
- QA: fixture tasks run with `--network none`; model responses and tool calls are separate
  columns; harness failures are never counted as model failures; tool-result size is
  measured in characters, with the session's total tokens beside it.
