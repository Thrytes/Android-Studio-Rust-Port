# Performance modes

The policy model behind the IDE's resource modes lives in `src/perfmode.rs`
(registered as `pub mod perfmode;` in `src/lib.rs`). Everything below is what
that code defines - no extra knobs.

## The three modes

`Mode` cycles Lite → Balanced → Performance → Lite (`Mode::next`), and
`Mode::default()` is Balanced. `settings(mode)` returns the full policy:

| Mode | Indexing | Preview | Language services | Proactive analysis | Workers | Memory cap |
|---|---|---|---|---|---|---|
| Lite | `OnDemand` | `Manual` | `OnDemand` | off | 1 | 512 MB |
| Balanced | `Incremental` | `Lazy` | `Lazy` | off | 4 | 2048 MB |
| Performance | `Proactive` | `Automatic` | `Warmed` | on | 8 | 4096 MB |

`Budget` is the numeric envelope (`worker_limit`, `memory_cap_mb`); the caps
grow strictly with the mode (asserted by `budgets_grow_strictly_with_the_mode`).

## When a service may start (`may_start`)

`may_start(mode, active_builds, active_debuggers, unsaved, service)`:

| Service | Foreground? | Lite | Balanced | Performance |
|---|---|---|---|---|
| `Build` | yes | always | always | always |
| `Debugger` | yes | always | always | always |
| `Indexing` | no | allowed when idle | allowed when idle | allowed when idle |
| `LanguageServices` | no | blocked | allowed when idle | allowed when idle |
| `ProactiveAnalysis` | no | blocked | blocked | allowed when idle |

- Foreground services (`Service::is_foreground`: Build, Debugger) return
  `true` unconditionally, even while another build or debugger is active.
- Every other service is background work and is blocked whenever
  `active_builds > 0`, `active_debuggers > 0` or `unsaved` is true, in every
  mode. "Allowed when idle" means all three are clear.

## What `suspendable` means

`suspendable(mode, service)` says whether a running service may be paused to
give its resources to more important work:

| Service | Lite | Balanced | Performance |
|---|---|---|---|
| `Build` | no | no | no |
| `Debugger` | no | no | no |
| `LanguageServices` | yes | yes | yes |
| `ProactiveAnalysis` | yes | yes | yes |
| `Indexing` | yes | yes | no |

Interactive services never yield. Proactive analysis and language services
always yield (language services can be re-requested on demand). Indexing yields
in Lite and Balanced but stays hot in Performance, where navigation
responsiveness is the point.

## Current state

The module exists and is registered, but **no subsystem consumes it yet**:
`perfmode` appears only in `src/lib.rs` and in its own file - neither
`src/studio.rs` nor `src/gui.rs` references it (`Mode`, `Settings` or
`may_start`). So no mode is selected at runtime and no background work is
actually gated by these budgets today.

Wiring would look like this:

- a `Mode` field on `Studio` (`src/studio.rs`), persisted like other editor
  settings, plus a Settings entry that cycles `Mode::next()` or accepts
  `Mode::parse(&text)`;
- a status-bar or resource-view line rendering `perfmode::summary(&settings(mode))`;
- each background task launcher (indexing, language services, proactive
  analysis) calling `perfmode::may_start(mode, active_builds, active_debuggers,
  unsaved, Service::...)` before spawning;
- a pause path using `perfmode::suspendable(mode, service)` before suspending
  a running service.

## Example

```rust
let lite = rstudio::perfmode::settings(rstudio::perfmode::Mode::Lite);
assert_eq!(lite.budget.worker_limit, 1);
println!("{}", rstudio::perfmode::summary(&lite));
// lite mode: on-demand indexing, 1 worker(s), 512 MB cap, manual previews, on-demand language services, proactive analysis off
```

The exact summary text is asserted per mode by `summary_is_one_line_per_mode`
in `src/perfmode.rs`.
