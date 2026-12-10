# Day 24 - The two big features (first real slices)

Five subagent modules plus integration, supervised around one rule: the parts
that are not verified live must say so.

## Java source debugging

Stack, bottom to top:

| Layer | File | Tests |
|---|---|---|
| JDWP packet codec, reader/writer with negotiated ID sizes | `jdwp.rs` | 7 |
| JDWP conversation over any transport (handshake, request/reply, event queue) | `debugger_client.rs` | 9 |
| TCP transport, one packet per recv (adb forward target) | `jdwp_transport.rs` | 2 |
| Breakpoint/session model, JDWP command builders | `debugger.rs` | 18 |
| Tagged value formatting, StackFrame.GetValues parsing | `debug_values.rs` | 19 |

Wired in the GUI:
- Gutter breakpoints: click the line number to toggle a red dot, stored per
  file in the session model.
- **Debug** button beside Run: resolves adb, the selected device serial and the
  run configuration's application id, finds the app PID, sets up
  `adb forward tcp:27183 jdwp:<pid>`, performs the JDWP handshake and reads
  `VirtualMachine.Version`, then removes the forward. Errors are explicit
  (device missing, app not running, SDK missing).

Verified: everything above with unit tests. **Not verified live**: an actual
attach against Pixel_10a was not performed in this session (no emulator was
running), and breakpoint delivery, stack frames, locals, step and resume still
need the event loop. That is the remaining slice.

## Visual layout editor

| Layer | File | Tests |
|---|---|---|
| Layout XML parse + box layout | `layout_preview.rs` | 12 |
| XML start-tag scan + attribute source ranges | `xmlattr.rs` | 8 |
| Selection model shared by tree, preview and code | `layout_editor.rs` | 7 |
| Property rules, @string resolution display | `layout_props.rs` | 13 |

Wired in the GUI: for XML files the editor now has **Code / Split / Design**
modes. Design shows the component tree, a clickable phone-frame preview and an
attributes panel for `android:text`, `android:padding` and
`android:orientation` (only where they apply). Editing writes exactly one
attribute's source range through `xmlattr`, as one undo step; `@string/...`
values show their resolved text while the reference is kept.

Verified: model and source-range tests, plus a Studio-level test that edits the
second of two identical buttons and checks the first is untouched and undo
restores the value.

Boundaries: the preview is an approximation (simple box model, not layoutlib),
no drag-and-drop, no theme/style resolution.

## Everything else

The twenty small features are complete (day-20 through day-23).

## Verification

- `cargo build --all-targets`: clean, zero warnings.
- `cargo test`: 723 library tests plus all integration suites (34 GUI, 8 CLI,
  8 LSP, 2 session, 1 terminal).
- `cargo build --release`: fresh release binary.

## Supervision notes

- The debugger subagent reported that three opcodes in the original brief did
  not match the JDWP spec; the code was corrected to the verified values
  (ClassesBySignature 1/2, ThreadReference.Resume 11/3, Suspend 11/2).
- The layout test initially selected an element before the selection model had
  any elements; the refresh step now lives in one model function used by both
  the GUI and the test.
