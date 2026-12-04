# M2 inputs (coordinator, 2026-12-04; written while M1 runs)

The contract is docs/design.md §6 (people and control), §7 (approvals), §8 (endpoints),
§11 (trace). These notes add what the design leaves to the build.

## Split (decide finally once M1's code structure is known)

- Human side (hard part, Fable): control state machine (take, release, pause, resume, idle
  release after 10 min without input from the controlling connection, HELP_REQUESTED limit
  10 min), `request_help`, ref invalidation on leaving HUMAN/PAUSED and the "a person
  controlled from..to" line on the next agent result, `GET /v1/state`, live tokens, the RFB
  relay with its input filter, the built-in viewer page, the event bus and `GET /v1/events`.
- Approval side (Opus xhigh): guard classification by category, strict-origin list, policy
  per category (`ask`/`allow`/`deny`), `POST /v1/preflight`, `POST /v1/approvals` and token
  binding (`approval_required`, `page_changed`), trace writer and `GET /v1/trace/{call_id}`,
  `GET /v1/screenshot`, publishing "approval needed" on the event bus.
- One shared piece: the event bus. The human side creates it; the approval side publishes.

## RFB relay decisions

- One upstream connection to Xvnc's Unix socket per viewer WebSocket. The daemon forces the
  shared flag in ClientInit to 1 so a new viewer never disconnects the others.
- Xvnc offers only security type None (already so in M0). The relay still checks the client
  picks type 1 and closes otherwise.
- Client to server, parsed strictly after the handshake: SetPixelFormat (0),
  SetEncodings (2), FramebufferUpdateRequest (3), KeyEvent (4), PointerEvent (5),
  ClientCutText (6). Anything else closes the connection.
- SetEncodings is rewritten to the intersection with an allow-list: Raw 0, CopyRect 1,
  Hextile 5, Tight 7, ZRLE 16; pseudo-encodings LastRect -224, Cursor -239, DesktopSize
  -223, and the Tight quality and compression levels (-32..-23, -256..-247). Not allowed:
  ExtendedDesktopSize -308 (so no client resize), Fence -312, ContinuousUpdates -313, QEMU
  extended key events -258, extended clipboard, xvp, GII. With those off, the client has no
  reason to send message types beyond the six above.
- KeyEvent, PointerEvent, ClientCutText are forwarded only from the connection that holds
  control while the state is HUMAN; otherwise dropped (not an error). They count as input
  for the idle timer. ClientCutText length is capped (64 KiB); a negative length (extended
  clipboard) closes the connection.
- Server to client bytes pass through unparsed. To keep the clipboard away from viewers,
  Xvnc runs with `-SendCutText=0` (the server never sends its clipboard to any client) and
  `-AcceptCutText=1` (the controller can paste in). Verify both flags on TigerVNC 1.15.0.
- Per-connection write buffer is bounded; a viewer that cannot keep up is disconnected
  rather than buffered without limit.
- WebSocket: binary frames only, one subprotocol if noVNC asks for `binary`. Use axum's `ws`
  feature if it brings no C code (`cargo deny check` decides); otherwise hand-write RFC 6455
  framing (it is small).
- Live tokens: random 32 bytes, role `viewer` or `controller`, label, expiry in minutes, kept
  in memory only, compared in constant time, checked when the socket opens; passed in the
  query string because a browser WebSocket cannot set headers, so the daemon never logs the
  query string.
- Viewer page: vendored noVNC core (MPL-2.0, pinned release, fetched with npm, license file
  kept, checksum recorded in the notes), one small page with view, take control, hand back.
  Assets are embedded in the daemon binary (`include_bytes!`) so the image needs nothing new.
  Measure what it adds to the binary.

## Control state details

- `take` from AGENT or HELP_REQUESTED or PAUSED goes to HUMAN; a running batch stops after
  its current step and ends with `human_in_control`, listing the steps not run.
- In HUMAN: every agent tool is refused at once, `snapshot` included; no trace screenshots.
- Leaving HUMAN or PAUSED: all refs die; the next agent result starts with the line saying
  when a person had control.
- `request_help` without StoneTread blocks until a person takes and releases control, or the
  10 min limit passes, or the call is cancelled; its result says which. (Under StoneTread the
  adapter will use it non-blocking; that is outside this repo.)

## Trace

- One JSON line per `act` (time, call id, steps, outcome, URL before and after, snapshot id,
  duration) and two JPEG screenshots at reduced size, written off the request path, under
  `/data/trace`, capped at 1 GB or 7 days. No screenshots while HUMAN. After a person hands
  back, the first "before" screenshot is skipped (a typed one-time code may still be on
  screen); this narrows the risk the design lists in §11.
- JPEG comes from `Page.captureScreenshot` (format jpeg, quality and scale set there); no
  image crate.
