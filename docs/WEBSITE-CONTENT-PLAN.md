# Website Content Plan — `https://ruststudio.vercel.app/`

Concrete, section-by-section drop-in guide for replacing every placeholder on
`https://ruststudio.vercel.app/` with verified copy, links, numbers, and assets
from this repository (`Thrytes/Android-Studio-Rust-Port`).

Everything below matches the repo's honest-status rules: do not claim unverified
features, signed installers, Compose preview rendering, Linux/macOS support, or
recorded live Android JDWP debugging sessions.

---

## Page Order (Recommended Top-to-Bottom)

| # | Section | ID | Status on live site |
|---|---|---|---|
| 0 | Intro overlay | `role="dialog"` | Brand says `THRYTES` |
| 1 | Top navigation bar | `#site-nav` | Links out of order |
| 2 | Hero | `#top` | Placeholder recording box |
| 3 | Skill ticker | `#skill-ticker` | Generic 4-word loop |
| 4 | Features (pinned scroll) | `#features` | 3 placeholders, non-clickable |
| 5 | **NEW:** Benchmarks vs Android Studio | `#benchmarks` | Missing |
| 6 | Status (light cream band) | `#status` | 3 placeholders, misleading underline |
| 7 | **NEW:** Try It / Build from Source | `#try` | Missing (`/download` is 404) |
| 8 | Contribute | `#contribute` | Dead self-link `[REPOSITORY LINK]` |
| 9 | Footer | `#site-footer` | Missing links, license, wordmark mismatch |

> **404 routes to know about:** `/docs`, `/download`, `/benchmarks`, and
> `/changelog` currently return `404`. Either keep everything on the single
> landing page (with `#anchors` and GitHub links) or add redirects / dedicated
> pages later.

---

## Global Metadata & Branding

| Item | Current | Put This |
|---|---|---|
| `<title>` | `Thrytes — An open-source IDE for Android development, written in Rust` | `Rust Studio — An open-source Android IDE, written in Rust` *(or `Rust Studio by Thrytes — ...` if keeping Thrytes branding)* |
| `<meta name="description">` | `An open-source IDE for Android development, written in Rust. Early, honest and public.` | `A native, Windows-first Android IDE written in Rust (egui/eframe). Fast startup, low memory, Gradle sync, plugins, CLI & MCP. Early, honest, and open source.` |
| License | Not shown | `MIT OR Apache-2.0` |
| Repo URL | Not linked anywhere | `https://github.com/Thrytes/Android-Studio-Rust-Port` |

---

## 0. Intro Overlay (`role="dialog"`)

- **Replace / update:** Align the wordmark with your branding decision
  (`RUST STUDIO`, optionally with a smaller `BY THRYTES` subtitle).
- **Behavior fixes:**
  - Respect `prefers-reduced-motion` (skip automatically when enabled).
  - Save a `sessionStorage` flag so returning visitors in the same tab do not
    replay the intro.

---

## 1. Top Navigation Bar (`#site-nav`)

**Current order:** `Features` (`#features`) · `Contribute` (`#contribute`) · `Status` (`#status`)
*(Does not match the vertical page order.)*

**Put these links in exact scroll order:**

| Label | Target | Notes |
|---|---|---|
| Logo + `Rust Studio` | `#top` | Keep `R` mark + green dot (`./media/thrytes-mark-nav.webp` / `.png`) |
| `Features` | `#features` | Same-page anchor |
| `Benchmarks` | `#benchmarks` | Same-page anchor (new section) |
| `Status` | `#status` | Same-page anchor |
| `Try It` | `#try` | Same-page anchor (new section) |
| `Contribute` | `#contribute` | Same-page anchor |
| `GitHub ↗` | `https://github.com/Thrytes/Android-Studio-Rust-Port` | External (`target="_blank" rel="noopener"`) |

- **Mobile (`390×844`):** Keep the bar on a single row with a menu button
  instead of wrapping onto two lines.

---

## 2. Hero (`#top`)

### Copy
- **Headline (`<h1>`):**
  - Line 1 (white): `BUILT IN RUST.`
  - Line 2 (burnt orange): `BUILT BY YOU.`
- **Subheading:**
  > A native Android IDE written in Rust with `egui` and `eframe`.
  > Fast startup, real Gradle sync, out-of-process plugins, and a headless CLI/MCP server. Early, honest, and public.
- **CTAs:**
  - Primary (`#hero-primary-cta`, solid orange): `Build from source` → `#try` *(or keep `Pick your first issue` → `#contribute`)*
  - Secondary (`#hero-secondary-cta`, outlined): `See it run` → `#features`
  - Optional subtle text link: `View on GitHub ↗` → `https://github.com/Thrytes/Android-Studio-Rust-Port`
- **Fact strip directly under CTAs (compact monospace pills):**
  - `0.70 s warm launch`
  - `89.3 MB idle private RAM`
  - `1 native binary`
  - `Windows 10/11`
  - `MIT OR Apache-2.0`

### Media (`#hero-recording`)
- **Replace:** `[HERO RECORDING — drop MP4/WebM + poster here]`
- **Immediate image stopgap (already in repo):**
  - `docs/re/02-rust-studio-editing.png` *(or `docs/functional-hunt-2026-12-31/editor.png`)*
- **Ideal 15–20 s looping muted WebM/MP4 shot list:**
  1. Launch `rust-studio.exe` (0.70 s to window visible)
  2. Open `fixtures/variants-app`
  3. Switch build variant / inspect synced project tree
  4. Run Find in Files and jump to a declaration
  5. Open the Build panel / Marketplace dialog
- Export both `.webm` + `.mp4` fallback + `.webp` poster image.

---

## 3. Skill Ticker Band (`#skill-ticker`)

- **Current:** `TESTING  RUST  UI  DOCS`
- **Put:** `RUST · EGUI UI · ANDROID & GRADLE · PLUGINS & LSP · FLUTTER · MCP & CLI · TESTING · DOCS`
- **Behavior tweak:** Pause smoothly on hover and respect `prefers-reduced-motion`.

---

## 4. Features — Pinned Scroll Showcase (`#features`)

### Section Header
- **Heading (`<h2>`):** `WHAT WORKS TODAY`
- **Layout fix:** Keep the heading visible or tighten spacing so it does not
  scroll off-screen while `#features-grid` stays pinned. Make each feature row
  **clickable** so users can jump straight to that slide without scrolling
  through the entire pin spacer.

### Slide 1 — Native Rust Editor & Workspace
- **Eyebrow / Title:** `FAST NATIVE EDITOR`
- **Copy:** `Tabs, incremental syntax highlighting, live templates (Ctrl+J), Structure outline, Type Hierarchy (Ctrl+H), and variant-aware Find/Replace in Files — all inside a single egui binary.`
- **Asset (stopgap screenshot):** `docs/re/02-rust-studio-editing.png`
- **Alternate screenshot:** `docs/re/day-11-find-in-files.png` or `docs/re/06-structure-tool-window.png`
- **Ideal clip:** Typing with instant highlighting, `Ctrl+J` live template expansion, and Find in Files previewing matches.

### Slide 2 — Real Gradle Sync, Build & Deploy
- **Eyebrow / Title:** `REAL GRADLE & ADB BRIDGE`
- **Copy:** `Drives your project's own gradlew.bat and adb.exe for module discovery, build variants, composite builds (includeBuild), UTF-8-safe output, and stop-on-failure APK deploy.`
- **Asset (stopgap screenshot):** `docs/re/day-08-synced-toolbar.png`
- **Alternate screenshot:** `docs/re/03-rust-studio-failed-build.png` or `docs/re/05-pro-build-no-device.png`
- **Ideal clip:** Switching build flavors, running build, inspecting Build output + Logcat tab.

### Slide 3 — Out-of-Process Plugins & Flutter
- **Eyebrow / Title:** `32-PLUGIN CATALOG & FLUTTER`
- **Copy:** `Manifest-based (plugin.toml) language servers, debug adapters, and CLI tools run as isolated child processes with capability gates. Includes one-click catalog installs, Dart LSP, flutter run with Hot Reload, and DevTools launch.`
- **Asset (stopgap screenshot):** `docs/functional-hunt-2026-12-31/marketplace_page.png`
- **Alternate screenshot:** `docs/functional-hunt-2026-12-31/plugins_page.png`
- **Ideal clip:** Searching the Marketplace dialog, installing a plugin, running a Flutter app with Hot Reload.

### Slide 4 *(Optional 4th scroll stop)* — Headless CLI & MCP Server
- **Eyebrow / Title:** `CLI & MCP FOR AI AGENTS`
- **Copy:** `Every core service ships headless in rstudio: open, sync, build, test, inspect, dependencies, and profile — plus rstudio mcp over stdio with write_source, run_command, and plugin tools.`
- **Asset:** Styled terminal/code block in `#features-stage`:
  ```powershell
  rstudio sync   --project .\my-app --json
  rstudio build  --project .\my-app --variant FreeDebug --offline
  rstudio run    --project .\my-app --task :app:assembleFreeDebug
  rstudio mcp    # stdio server for agents — no GUI needed
  ```

---

## 5. NEW SECTION: Benchmarks vs Android Studio (`#benchmarks`)

Place directly **after `#features`** and **before `#status`**. Keep the dark
background to alternate cleanly against the cream `#status` band.

### Copy
- **Heading (`<h2>`):** `NUMBERS, NOT PROMISES.`
- **Subheading:** `Same machine, same project (fixtures/variants-app), warm cache, same Gradle/JDK setup. Android Studio 2026.2.2 vs Rust Studio release binary.`

### Animated Comparison Rows (bar width animates on scroll)

| Metric (warm median) | Rust Studio | Android Studio (w/ Gradle daemon) | Difference |
|---|---:|---:|---|
| Main window visible | **0.70 s** | 5.70 s | ~8.1× faster |
| Settle to quiet CPU (incl. 8 s floor) | **11.1 s** | 41.8 s | ~3.8× faster |
| Idle private memory | **89.3 MB** | 2,085.5 MB | ~23.4× lower |
| Idle working set | **96.4 MB** | 2,410.0 MB | ~25.0× lower |
| Peak working set | **103.8 MB** | 2,482.6 MB | ~23.9× lower |
| Active editing RAM (`MainActivity.java`) | **92.4 MB private** | 1,616.9 MB private (`studio64.exe`) | ~17.5× lower |
| Startup CPU consumed | **0.56 s** | 123.8 s | ~220× less |
| Idle CPU (30 s avg, 12 logical CPUs) | **0.000%** | ~0.51% (3–5% spikes) | Near-zero idle |
| Processes | **1** | 4 | Single native binary |
| Warm build (`:mobile:assembleFreeDebug --offline`) | 1.90 s wall (0.65 s daemon) | 0.90–2.94 s IDE-reported | Comparable (same Gradle) |

### Extra Stat Strip (from `BENCHMARKS.md`)
- Portable zip: **5.6 MB** (`rust-studio.exe` 13.6 MB + `rstudio.exe` 1.0 MB = **14.6 MB** binaries; excludes external SDK/JDK/Gradle cache).

### Required Honest Footnote
> Measured on AMD Ryzen 5 5500GT, 16 GB RAM, Windows 11. Android Studio's idle
> tree includes its Gradle daemon (~540 MB private); `studio64.exe` alone uses
> ~1,502 MB idle private (~17× Rust Studio). Rust Studio runs no background
> indexing on startup.

### Link
- `Read full methodology (BENCHMARKS.md) ↗` → `https://github.com/Thrytes/Android-Studio-Rust-Port/blob/main/BENCHMARKS.md`
- `Performance comparison report ↗` → `https://github.com/Thrytes/Android-Studio-Rust-Port/blob/main/docs/performance-comparison-2026-12-28.md`

---

## 6. Status — Light Cream Band (`#status`)

### Copy
- **Heading (`<h2>`):** `NOT FINISHED. ON PURPOSE.`
- **Optional short lead-in:** `Every capability is tracked honestly against a real call path and test evidence — not wishful checkboxes.`

### Replace the 3 Placeholder Rows

| Replace | Label | Detail copy to show under/beside label | State badge |
|---|---|---|---|
| `[Working part]` | **Core IDE, Gradle bridge, plugins & CLI/MCP** | Windows native shell, editor/tabs/Find in Files/Structure, Gradle sync & variant builds (4/4 real-Gradle suites), 32-plugin catalog, Dart LSP & Flutter run + Hot Reload, `rstudio` CLI and MCP stdio server. | **Works** |
| `[Half-built part]` | **Wiring backlog, Flutter polish & packaging** | Shared-file wiring queue, clean Flutter Stop shutdown, Hot Restart on device, Widget Inspector in DevTools, Compatibility Tier 1 (10 pinned real Android projects), and signed Windows installer/packaging. | **In progress** |
| `[Missing part]` | **Compose preview host, cross-platform & live debug** | Compiled Compose preview rendering (needs Kotlin/Compose host), Linux & macOS ports/testing, recorded live Android JDWP debug session, and real-device Tier 1–5 compatibility runs. | **Needs you** *(link to `#contribute` or GitHub Issues — or remove the underline if kept static)* |

### Compact Honest Snapshot Bar (bottom of `#status`)
- **800-row feature ledger (2026-12-21 snapshot):** `9 passed · 387 wired · 231 partial · 173 helper`
- **Compatibility tiers:** `Tier 0 fixtures done` · `Tier 1 (10 pinned projects) harness ready` · `Tiers 2–5 open`
- **Links:**
  - `FEATURES.md ↗` → `https://github.com/Thrytes/Android-Studio-Rust-Port/blob/main/FEATURES.md`
  - `COMPATIBILITY.md ↗` → `https://github.com/Thrytes/Android-Studio-Rust-Port/blob/main/COMPATIBILITY.md`
  - `ROADMAP.md ↗` → `https://github.com/Thrytes/Android-Studio-Rust-Port/blob/main/ROADMAP.md`

---

## 7. NEW SECTION: Try It / Build from Source (`#try`)

Place directly **after `#status`** and **before `#contribute`** (covers the missing `/download` page honestly — no signed installer exists yet).

### Copy
- **Heading (`<h2>`):** `RUN IT TODAY.`
- **Subheading:** `No signed installer yet — clone and build the release binary in minutes on Windows 10/11.`

### Two Simple Tabs (`GUI` / `CLI & MCP`)

**Tab 1 — Build & Launch GUI (PowerShell):**
```powershell
git clone https://github.com/Thrytes/Android-Studio-Rust-Port.git
cd Android-Studio-Rust-Port
cargo build --release
cargo run --bin rust-studio -- --open "D:\path\to\project" --sync
```
*(Or double-click `RustStudio.bat` on Windows.)*

**Tab 2 — Headless CLI & MCP Server:**
```powershell
cargo run --bin rstudio -- sync --project "D:\path\to\project" --json
cargo run --bin rstudio -- build --project "D:\path\to\project" --variant FreeDebug --offline
cargo run --bin rstudio -- mcp
```

### Requirements Strip
- **Required to build/run IDE & fast tests:** Windows 10/11 · Rust stable toolchain (`edition 2021`).
- **Required only for real Android builds/deploy:** JDK · Android SDK (`ANDROID_HOME` or `LOCALAPPDATA`) · warm Gradle cache.
- **Note:** `Packaging output is currently unsigned.`

---

## 8. Contribute (`#contribute`)

### Copy
- **Heading (`<h2>`):** `YOUR FIRST PULL REQUEST`
- **Steps (`#pr-steps`):**
  - `01` — `Fork the repository and run cargo check --locked. No Android SDK, JDK, or device is needed for starter tasks.`
  - `02` — `Pick one standalone helper row below (avoid src/studio.rs and src/gui.rs — they are single-owner shared files).`
  - `03` — `Run cargo test --locked --lib <module>, open a pull request, and get a review.`

### Replace `[REPOSITORY LINK]` (`#repo-link`)
- **Text:** `Open repository on GitHub ↗`
- **Href:** `https://github.com/Thrytes/Android-Studio-Rust-Port` *(currently loops to `#contribute`!)*

### Add 3–5 Starter Task Cards (straight from `docs/FIRST-CONTRIBUTION.md`)

| ID | Area | File | Fast check command |
|---|---|---|---|
| `RS-046` | Call hierarchy — depth-limited expansion + cycle test | `src/callhierarchy.rs` | `cargo test --locked --lib callhierarchy` |
| `RS-123` | ConstraintLayout editing — mutual-constraint test | `src/constraintedit.rs` | `cargo test --locked --lib constraintedit` |
| `RS-128` | Constraint chains — overflow monotonic positions test | `src/constraintchains.rs` | `cargo test --locked --lib constraintchains` |
| `RS-149` | Preview screenshot tests — `compare_preview` entry point | `src/screenshottest.rs` | `cargo test --locked --lib screenshottest` |
| `RS-182` | Apply Changes — `rerun_reason(changes)` priority order | `src/applychanges.rs` | `cargo test --locked --lib applychanges` |

### Supporting Links
- `FIRST-CONTRIBUTION.md ↗` → `https://github.com/Thrytes/Android-Studio-Rust-Port/blob/main/docs/FIRST-CONTRIBUTION.md`
- `CONTRIBUTING.md ↗` → `https://github.com/Thrytes/Android-Studio-Rust-Port/blob/main/CONTRIBUTING.md`
- `ARCHITECTURE.md ↗` → `https://github.com/Thrytes/Android-Studio-Rust-Port/blob/main/ARCHITECTURE.md`
- `WIRING-QUEUE.md ↗` → `https://github.com/Thrytes/Android-Studio-Rust-Port/blob/main/docs/WIRING-QUEUE.md`

---

## 9. Footer (`#site-footer`)

### Add 3 Columns Above the Giant Wordmark

| Product | Docs | Project |
|---|---|---|
| Features (`#features`) | [Architecture](https://github.com/Thrytes/Android-Studio-Rust-Port/blob/main/ARCHITECTURE.md) | [GitHub Repository](https://github.com/Thrytes/Android-Studio-Rust-Port) |
| Benchmarks (`#benchmarks`) | [First Contribution](https://github.com/Thrytes/Android-Studio-Rust-Port/blob/main/docs/FIRST-CONTRIBUTION.md) | [Issues](https://github.com/Thrytes/Android-Studio-Rust-Port/issues) |
| Status (`#status`) | [Plugins](https://github.com/Thrytes/Android-Studio-Rust-Port/blob/main/docs/plugins.md) · [Flutter](https://github.com/Thrytes/Android-Studio-Rust-Port/blob/main/docs/flutter.md) | [Changelog](https://github.com/Thrytes/Android-Studio-Rust-Port/blob/main/CHANGELOG.md) |
| Try It (`#try`) | [MCP Reference](https://github.com/Thrytes/Android-Studio-Rust-Port/blob/main/docs/mcp.md) | [Security Policy](https://github.com/Thrytes/Android-Studio-Rust-Port/blob/main/SECURITY.md) |
| Contribute (`#contribute`) | [Performance Modes](https://github.com/Thrytes/Android-Studio-Rust-Port/blob/main/docs/PERFORMANCE-MODES.md) | License: `MIT OR Apache-2.0` |

### Wordmark (`#footer-wordmark`)
- Match your chosen brand (`RUST STUDIO` or `THRYTES`).

### Legal Note (`#footer-legal`)
- Keep:
  > An independent open-source project. Not affiliated with or endorsed by Google or the Rust Foundation. Android is a trademark of Google LLC.
- **Remove** the sentence *"The Android robot is reproduced or modified from work created and shared by Google..."* unless you actually render the Android robot graphic on the page.

---

## Existing Assets in This Repo You Can Reuse Right Now

| Repo path | Good for |
|---|---|
| `assets/branding/rust-studio-256.png` / `rust-studio-logo.png` | Favicon / nav icon / Open Graph card |
| `docs/re/02-rust-studio-editing.png` | Hero stopgap & Feature 1 |
| `docs/functional-hunt-2026-12-31/editor.png` | Updated editor screenshot |
| `docs/re/day-11-find-in-files.png` | Feature 1 (Find in Files) |
| `docs/re/06-structure-tool-window.png` | Feature 1 (Structure outline) |
| `docs/re/day-08-synced-toolbar.png` | Feature 2 (Gradle sync/toolbar) |
| `docs/re/03-rust-studio-failed-build.png` | Feature 2 (stop-on-failure build) |
| `docs/re/05-pro-build-no-device.png` | Feature 2 (variant APK build) |
| `docs/re/day-08-welcome-first.png` | Optional onboarding/gallery shot |
| `docs/re/day-09-wizard-template.png` | Optional New Project wizard shot |
| `docs/functional-hunt-2026-12-31/marketplace_page.png` | Feature 3 (plugin marketplace) |
| `docs/functional-hunt-2026-12-31/plugins_page.png` | Feature 3 (plugins dialog) |
| `assets/marketing/instagram/slide-{1..4}.png` | Social/Open Graph imagery source |

---

## Bug & UX Fix Checklist

- [ ] Replace `[HERO RECORDING]`, `[FEATURE 1/2/3]`, `Feature 1/2/3 clip`, `[Working/Half-built/Missing part]`, and `[REPOSITORY LINK]`.
- [ ] Point `#repo-link` to `https://github.com/Thrytes/Android-Studio-Rust-Port` instead of `#contribute`.
- [ ] Fix `"Needs you"` in `#status`: make it a real link (to `#contribute` or GitHub Issues) or remove the burnt-orange underline.
- [ ] Make `[FEATURE 1/2/3]` rows clickable to jump directly to their pinned scroll position.
- [ ] Match header nav link order to actual vertical page order.
- [ ] Remove the stray hidden empty `<a href=""></a>` found in the DOM.
- [ ] Keep mobile header (`390×844`) on one row or add a compact menu toggle.
- [ ] Keep `WHAT WORKS TODAY` visible while `#features-grid` is pinned (or tighten spacing).
- [ ] Decide on `Thrytes` vs `Rust Studio` naming consistently across `<title>`, intro overlay, nav, and `#footer-wordmark`.
- [ ] Remove the unused Android robot CC 3.0 attribution line (or only keep it if the robot graphic is displayed).
- [ ] Respect `prefers-reduced-motion` on the intro overlay, ticker, and GSAP scroll animations.
- [ ] Add Open Graph / Twitter Card meta tags (`og:title`, `og:description`, `og:image`, `og:url`) using a real screenshot or branded banner.
