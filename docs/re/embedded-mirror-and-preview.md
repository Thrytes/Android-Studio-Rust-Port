# Embedded mirroring and layout preview

Date: 2026-12-08
Status: implemented and unit/simulated-verified; live in-app streaming not yet
exercised against the phone.

## Embedded mirror pipeline (option 2)

Goal: the phone's screen inside Rust Studio, in Rust, without the Android
Studio IDE.

```
scrcpy-server (raw_stream=true)          <- started through adb shell
        |
adb forward tcp:<port> localabstract:scrcpy
        |
TcpStream (video socket)  ->  Annex-B NAL splitter  ->  openh264 decode
        ->  RGBA VideoFrame mailbox (newest wins, stale dropped)
        ->  egui texture cache (uploaded only when the generation changes)
```

Modules:

| Module | Role | Tests |
|---|---|---|
| `src/scrcpy_protocol.rs` | session/video headers, packet flags, codec ids, Annex-B detection (constants verified against scrcpy source) | 15 |
| `src/video_decode.rs` | openh264 wrapper: Annex-B access unit -> RGBA `VideoFrame` | 2 |
| `src/frame_queue.rs` | bounded drop-oldest queue for decoder -> renderer | 6 |
| `src/device_stream.rs` | scrcpy raw-stream session, NAL splitting, decode thread, frame mailbox | 3 |

Verified:
- openh264 encode -> decode round trip produces a 64x48 RGBA frame.
- NAL splitting across 3- and 4-byte start codes, leading garbage, split reads.
- scrcpy 5.0.1 itself captured 8 s of the Redmi 6A screen into a 262 KB MP4
  (hardware path works).

Not yet verified: the full in-app stream. It needs a GUI session; the code is
compiled and the protocol/decoder pieces are tested individually. First live
run is the acceptance step.

## Layout preview (option 3)

`src/layout_preview.rs` parses Android layout XML (a tolerant subset) and runs
a simple box layout (LinearLayout stacking, FrameLayout/ConstraintLayout
stacking, match/wrap/fixed sizes, padding, margin, text leaves). The Build
window's Preview tab renders the active XML file as a scaled phone frame with
labelled boxes.

This is an approximation, not `layoutlib`: text metrics are estimated and
styles/themes/measured views are not resolved. It is useful for structure, not
pixel parity. 12 module tests.

## Dependencies added (with approval)

- `qrcode 0.15.0` - QR pairing matrix.
- `openh264 0.9.10` - H.264 decode (builds clean on this machine).

## Test totals

- Library: 480 tests.
- GUI 34, CLI 8, LSP 8, session 2, terminal 1.

## Remaining gaps

- Live embedded stream acceptance run (needs the GUI against the phone).
- Pointer injection into the embedded view (mapping is tested; no live click).
- Recording start/stop UI.
- Run and Mirror, Auto Deploy, multi-device deploy.

## Queued self-chosen features (next batches of 5)

1. Live templates  2. Split editor panes  3. Git blame gutter
4. Scratch files  5. File encoding conversion  6. Project-wide replace
7. Coverage report viewer  8. Numbered bookmarks  9. HTTP client
10. Emoji picker
