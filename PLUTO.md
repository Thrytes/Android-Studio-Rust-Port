# ANDROID STUDIO RUST PORT project state

> This file is Pluto's persistent working memory for this project. It must be updated after every feature or change, so that a brand-new AI coder can continue the work without the chat history.

Last updated: 2026-12-25T06:09:53.876Z

## 1. What this project is

_Unknown._ No project description was detected automatically. Fill this in with: what the project does, who uses it, and what a finished change looks like.

## 2. Stack, entry points, and layout

Project root: `.` (this file lives at the project root)

- Stack: Rust
- Manifests: `Cargo.toml`
- Entry points: _Unknown._ Fill this in after reading the manifests and the source tree.
- Top-level layout:

```
.cloud-attachments/
.coding-progress/
.fmt-backup/
.freebuff/
.github/
.gitignore
.pluto/
AGENTS.md
ARCHITECTURE.md
BENCHMARKS.md
BUGS.md
CHANGELOG.md
CODE_OF_CONDUCT.md
COMPATIBILITY.md
CONTRIBUTING.md
Cargo.lock
Cargo.toml
DEVELOPING.md
DONE-AND-REMAINING.md
FEATURES.md
HANDOFF-NEXT-AGENT.md
HANDOFF.md
LICENSE-APACHE
LICENSE-MIT
README.md
RELEASE-CHECKLIST.md
RELEASE-NOTES-0.1.0.md
REMAINING-WORK.md
ROADMAP.md
Rust-Studio-400-Feature-Port-Catalog.md
Rust-Studio-Feature-Port-Catalog-401-800.md
RustStudio.bat
SECURITY.md
SESSION-SUMMARY.md
STATUS-FINAL.md
THIRD_PARTY_NOTICES.md
assets/
benchmarks/
build.rs
compatibility/
docs/
fixtures/
packaging/
scripts/
src/
tests/
```
(Top-level entries only, capped at 60 and sorted; heavy folders such as node_modules, .git, target, out and dist are skipped.)

## 3. Commands

- build: `cargo build`
- test: `cargo test`
- run: `cargo run`

## 4. Current state

_Unknown._ Nothing has been recorded yet. Fill this in with: what works, what is in progress, what is broken, and what should happen next.

- Git status: not available.

## 5. How a new AI coder starts

1. Read this whole file first, especially section 4 (current state) and section 8 (change log).
2. Run the test command: `cargo test`.
3. Inspect the key files: `Cargo.toml`, `.cloud-attachments/`, `.coding-progress/`, `.fmt-backup/`, `.freebuff/`, `.github/`, `.gitignore`, `.pluto/`.
4. Run `git status` so you know what is already in flight before editing anything.
5. Pick the next step from section 4, make the smallest change that moves it forward, and then update sections 4 and 8 (and section 7 for decisions or gotchas).

## 6. Key files and architecture

| Path | Role |
| --- | --- |
| `Cargo.toml` | Rust manifest: crate metadata, dependencies and build settings. |
| `.cloud-attachments/` | TODO: describe what lives in this directory. |
| `.coding-progress/` | TODO: describe what lives in this directory. |
| `.fmt-backup/` | TODO: describe what lives in this directory. |
| `.freebuff/` | TODO: describe what lives in this directory. |
| `.github/` | TODO: describe what lives in this directory. |
| `.gitignore` | TODO: describe what this file owns. |
| `.pluto/` | TODO: describe what lives in this directory. |
| `AGENTS.md` | TODO: describe what this file owns. |
| `ARCHITECTURE.md` | TODO: describe what this file owns. |
| `BENCHMARKS.md` | TODO: describe what this file owns. |
| `BUGS.md` | TODO: describe what this file owns. |
| `CHANGELOG.md` | TODO: describe what this file owns. |
| `CODE_OF_CONDUCT.md` | TODO: describe what this file owns. |
| `COMPATIBILITY.md` | TODO: describe what this file owns. |
| `CONTRIBUTING.md` | TODO: describe what this file owns. |
| `Cargo.lock` | TODO: describe what this file owns. |
| `DEVELOPING.md` | TODO: describe what this file owns. |
| `DONE-AND-REMAINING.md` | TODO: describe what this file owns. |
| `FEATURES.md` | TODO: describe what this file owns. |
| `HANDOFF-NEXT-AGENT.md` | TODO: describe what this file owns. |
| TODO | 25 more top-level entries were not listed; inspect them. |
| TODO | Add architecture notes: entry point -> main modules -> data flow. |
| TODO | Add a row for every important file and what it owns. |

## 7. Decisions, gotchas, constraints

_None recorded yet._ Add entries as short bullets:
- Decision: ... (why it was made)
- Gotcha: ... (how to avoid it)
- Constraint: ... (what must not change)

## 8. Change log (newest first)

<!-- pluto:change-log -->

<!-- pluto:task-state -->
```json
{
  "cursor": {
    "goal": "Diagnose why the Welcome screen sidebar buttons (Customize, Plugins, Learn Rust Studio, My Courses) do nothing when clicked.",
    "stage": "unknown",
    "next": "Decide whether to wire each nav item (they map to unimplemented features RS-004..RS-007) or leave as documented placeholders.",
    "done": [
      "Inspected attached screenshot: Customize panel sidebar shows Plugins/Learn Rust Studio/My Courses",
      "Located welcome_screen in src/gui.rs (line 7969) and welcome_nav_item (line 8233)",
      "Confirmed non-Projects nav items render as clickable buttons with no click handler; the call site only attaches a hover tooltip and never consumes the click",
      "Confirmed this is intentional per docs/re/day-08-welcome-startup.md: entries are planned items (RS-004..RS-007) not implemented in this slice"
    ],
    "decisions": [],
    "blockers": [
      "Each nav item maps to a sizable unimplemented feature (plugin manager, settings dialog, courses content); wiring them is new feature work, not a small fix"
    ],
    "verification": "not run",
    "updatedAt": "2026-12-25T06:11:29.384Z"
  },
  "fingerprint": {
    "gitAvailable": true,
    "head": "bc755dad27c06670e3d5cea02ae6b647d1053d48",
    "branch": "main",
    "changed": [
      {
        "path": "fixtures/variants-app/products/client/src/main/res/values/strings.xml",
        "status": "M"
      },
      {
        "path": "src/gui.rs",
        "status": "M"
      },
      {
        "path": "src/newproject.rs",
        "status": "M"
      },
      {
        "path": "src/studio.rs",
        "status": "M"
      },
      {
        "path": "tests/gui.rs",
        "status": "M"
      },
      {
        "path": "HANDOFF-NEXT-AGENT.md",
        "status": "??"
      },
      {
        "path": "assets/marketing/instagram/make_slides.py",
        "status": "??"
      },
      {
        "path": "assets/marketing/instagram/slide-1.png",
        "status": "??"
      },
      {
        "path": "assets/marketing/instagram/slide-1.svg",
        "status": "??"
      },
      {
        "path": "assets/marketing/instagram/slide-2.png",
        "status": "??"
      },
      {
        "path": "assets/marketing/instagram/slide-2.svg",
        "status": "??"
      },
      {
        "path": "assets/marketing/instagram/slide-3.png",
        "status": "??"
      },
      {
        "path": "assets/marketing/instagram/slide-3.svg",
        "status": "??"
      },
      {
        "path": "assets/marketing/instagram/slide-4.png",
        "status": "??"
      },
      {
        "path": "assets/marketing/instagram/slide-4.svg",
        "status": "??"
      }
    ],
    "truncated": false,
    "digest": "f2300b0918326bdda20ca54132fa736e4316e3b4b0ebbcea79107ec1c6ecb40f"
  },
  "checkpointAt": "2026-12-25T06:09:53.962Z"
}
```
<!-- /pluto:task-state -->