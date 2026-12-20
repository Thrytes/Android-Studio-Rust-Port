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

The module is wired into the IDE:

- `Studio` keeps `performance_mode`, `performance_settings` and
  `suspended_services`, with `set_performance_mode`, `cycle_performance_mode`,
  `may_start_service`, `suspendable_services`, `suspend_service` and
  `resume_service` (`src/studio.rs`).
- The Monitor panel shows the mode and its summary, cycles the mode and offers
  Pause/Resume for suspendable services (`src/gui.rs`).
- `performance.mode` is exported and applied with the other portable settings.
- The one background consumer today is the Kotlin language server:
  `Studio::lsp_may_start` calls `may_start_service(Service::LanguageServices)`
  before it starts.

Still missing: other background launchers (indexing, proactive analysis) do
not call `perfmode::may_start` yet, so the budgets and policies beyond the
language server are not enforced.

## Example

```rust
let lite = rstudio::perfmode::settings(rstudio::perfmode::Mode::Lite);
assert_eq!(lite.budget.worker_limit, 1);
println!("{}", rstudio::perfmode::summary(&lite));
// lite mode: on-demand indexing, 1 worker(s), 512 MB cap, manual previews, on-demand language services, proactive analysis off
```

The exact summary text is asserted per mode by `summary_is_one_line_per_mode`
in `src/perfmode.rs`.
