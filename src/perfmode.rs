//! Selectable resource modes: Lite, Balanced and Performance.
//!
//! The mode is a single policy knob for the whole IDE: it decides how much
//! background work may run, how many workers may be used, how much memory the
//! caches may hold, and how eagerly previews and language services are built.
//!
//! - [`Mode::Lite`] indexes on demand, keeps a conservative memory cap and
//!   only shows previews the user asked for.
//! - [`Mode::Balanced`] adapts background work to the moment, keeps indexes
//!   incremental and starts language services lazily.
//! - [`Mode::Performance`] runs bounded proactive analysis and warms services
//!   while resources allow.
//!
//! Interactive work always wins: an active build, an active debugger or
//! unsaved edits block every background service in every mode.
//!
//! Everything is std only: this module is also verified standalone as its own
//! crate root (`rustc --test src/perfmode.rs`).

/// The three selectable resource modes.
///
/// The cycle order is Lite -> Balanced -> Performance -> Lite, and Balanced is
/// the default because it is the only mode that needs no user decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Lite,
    Balanced,
    Performance,
}

impl Default for Mode {
    fn default() -> Self {
        Mode::Balanced
    }
}

impl Mode {
    /// Every mode in cycle order, useful for menus and exhaustive tests.
    pub const ALL: [Mode; 3] = [Mode::Lite, Mode::Balanced, Mode::Performance];

    /// Parse a mode name case-insensitively, trimming surrounding whitespace.
    ///
    /// Unknown or empty text returns `None` instead of falling back silently:
    /// a typo in a settings file should keep the previous mode, not switch it.
    pub fn parse(text: &str) -> Option<Mode> {
        match text.trim().to_ascii_lowercase().as_str() {
            "lite" => Some(Mode::Lite),
            "balanced" => Some(Mode::Balanced),
            "performance" => Some(Mode::Performance),
            _ => None,
        }
    }

    /// Stable lowercase name, the inverse of [`Mode::parse`].
    pub fn name(self) -> &'static str {
        match self {
            Mode::Lite => "lite",
            Mode::Balanced => "balanced",
            Mode::Performance => "performance",
        }
    }

    /// The next mode in the cycle, wrapping from Performance back to Lite.
    pub fn next(self) -> Mode {
        match self {
            Mode::Lite => Mode::Balanced,
            Mode::Balanced => Mode::Performance,
            Mode::Performance => Mode::Lite,
        }
    }
}

/// A background service that competes for resources.
///
/// Build and Debugger are interactive: they are started by the user and are
/// never gated here. The remaining variants are background work and yield to
/// interactive work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Build,
    Debugger,
    Indexing,
    LanguageServices,
    ProactiveAnalysis,
}

impl Service {
    /// Whether the service is user-initiated interactive work.
    pub fn is_foreground(self) -> bool {
        matches!(self, Service::Build | Service::Debugger)
    }
}

/// How eagerly project indexes are built and refreshed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexingPolicy {
    /// Index only what the user opens, when they open it.
    OnDemand,
    /// Keep indexes fresh incrementally in the background.
    Incremental,
    /// Speculatively index ahead, within a bounded budget.
    Proactive,
}

impl IndexingPolicy {
    pub fn name(self) -> &'static str {
        match self {
            IndexingPolicy::OnDemand => "on-demand",
            IndexingPolicy::Incremental => "incremental",
            IndexingPolicy::Proactive => "proactive",
        }
    }
}

/// When layout and composable previews are generated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewPolicy {
    /// Only when the user explicitly asks for a preview.
    Manual,
    /// On demand, cached after the first request.
    Lazy,
    /// Refreshed automatically as sources change.
    Automatic,
}

impl PreviewPolicy {
    pub fn name(self) -> &'static str {
        match self {
            PreviewPolicy::Manual => "manual",
            PreviewPolicy::Lazy => "lazy",
            PreviewPolicy::Automatic => "automatic",
        }
    }
}

/// How language services (completion, lint, navigation) are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageServicePolicy {
    /// Start a service for a single request and let it idle out.
    OnDemand,
    /// Start a service the first time a file needs it.
    Lazy,
    /// Keep services warm while resources allow.
    Warmed,
}

impl LanguageServicePolicy {
    pub fn name(self) -> &'static str {
        match self {
            LanguageServicePolicy::OnDemand => "on-demand",
            LanguageServicePolicy::Lazy => "lazy",
            LanguageServicePolicy::Warmed => "warmed",
        }
    }
}

/// Numeric resource envelope for one mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    /// Maximum number of concurrent background workers.
    pub worker_limit: usize,
    /// Maximum memory the caches and background services may hold, in MB.
    pub memory_cap_mb: u32,
}

/// The full policy for one mode: what may run, how much, and how eagerly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub mode: Mode,
    pub indexing: IndexingPolicy,
    pub preview: PreviewPolicy,
    pub language_services: LanguageServicePolicy,
    /// Whether speculative analysis may run when nothing else needs the CPU.
    pub proactive_analysis: bool,
    pub budget: Budget,
}

/// The settings for `mode`.
///
/// The limits are deliberately ordered Lite < Balanced < Performance so a
/// single comparison is enough to check that a mode is more permissive.
pub fn settings(mode: Mode) -> Settings {
    match mode {
        Mode::Lite => Settings {
            mode,
            indexing: IndexingPolicy::OnDemand,
            preview: PreviewPolicy::Manual,
            language_services: LanguageServicePolicy::OnDemand,
            proactive_analysis: false,
            budget: Budget {
                worker_limit: 1,
                memory_cap_mb: 512,
            },
        },
        Mode::Balanced => Settings {
            mode,
            indexing: IndexingPolicy::Incremental,
            preview: PreviewPolicy::Lazy,
            language_services: LanguageServicePolicy::Lazy,
            proactive_analysis: false,
            budget: Budget {
                worker_limit: 4,
                memory_cap_mb: 2048,
            },
        },
        Mode::Performance => Settings {
            mode,
            indexing: IndexingPolicy::Proactive,
            preview: PreviewPolicy::Automatic,
            language_services: LanguageServicePolicy::Warmed,
            proactive_analysis: true,
            budget: Budget {
                worker_limit: 8,
                memory_cap_mb: 4096,
            },
        },
    }
}

/// Whether `service` may start right now.
///
/// Builds and debuggers are interactive and always win, even while another
/// build or debugger is active. Every other service is background work:
///
/// - it never starts while a build, a debugger or unsaved work is pending;
/// - Lite only starts on-demand indexing (no language warmup, no proactive
///   analysis);
/// - Balanced adds lazy language services but no proactive analysis;
/// - Performance may start everything, including bounded proactive analysis,
///   once the machine is idle.
pub fn may_start(
    mode: Mode,
    active_builds: usize,
    active_debuggers: usize,
    unsaved: bool,
    service: Service,
) -> bool {
    if service.is_foreground() {
        return true;
    }

    // Interactive work always wins over background services.
    if active_builds > 0 || active_debuggers > 0 || unsaved {
        return false;
    }

    match mode {
        Mode::Lite => matches!(service, Service::Indexing),
        Mode::Balanced => matches!(service, Service::Indexing | Service::LanguageServices),
        Mode::Performance => true,
    }
}

/// Whether `service` may be paused to give its resources to more important work.
///
/// Interactive services are never suspendable. Proactive analysis is always
/// the first to yield, and language services can always be re-requested on
/// demand. Indexing is suspendable in Lite and Balanced; Performance keeps the
/// index hot because navigation responsiveness is its whole point.
pub fn suspendable(mode: Mode, service: Service) -> bool {
    match service {
        Service::Build | Service::Debugger => false,
        Service::ProactiveAnalysis | Service::LanguageServices => true,
        Service::Indexing => mode != Mode::Performance,
    }
}

/// One-line description of `settings` for the status bar or a settings tooltip.
pub fn summary(settings: &Settings) -> String {
    format!(
        "{} mode: {} indexing, {} worker(s), {} MB cap, {} previews, {} language services, proactive analysis {}",
        settings.mode.name(),
        settings.indexing.name(),
        settings.budget.worker_limit,
        settings.budget.memory_cap_mb,
        settings.preview.name(),
        settings.language_services.name(),
        if settings.proactive_analysis {
            "on"
        } else {
            "off"
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const BACKGROUND: [Service; 3] = [
        Service::Indexing,
        Service::LanguageServices,
        Service::ProactiveAnalysis,
    ];

    #[test]
    fn default_mode_is_balanced() {
        assert_eq!(Mode::default(), Mode::Balanced);
    }

    #[test]
    fn parse_is_case_insensitive_and_trims() {
        assert_eq!(Mode::parse("lite"), Some(Mode::Lite));
        assert_eq!(Mode::parse("LITE"), Some(Mode::Lite));
        assert_eq!(Mode::parse(" Balanced "), Some(Mode::Balanced));
        assert_eq!(Mode::parse("\tBaLaNcEd\n"), Some(Mode::Balanced));
        assert_eq!(Mode::parse("PERFORMANCE"), Some(Mode::Performance));
        assert_eq!(Mode::parse(" performance \r\n"), Some(Mode::Performance));
    }

    #[test]
    fn parse_rejects_unknown_and_empty_names() {
        assert_eq!(Mode::parse(""), None);
        assert_eq!(Mode::parse("   "), None);
        assert_eq!(Mode::parse("turbo"), None);
        assert_eq!(Mode::parse("perf"), None);
        assert_eq!(Mode::parse("lite performance"), None);
        assert_eq!(Mode::parse("balanced2"), None);
    }

    #[test]
    fn names_round_trip_through_parse() {
        for mode in Mode::ALL {
            assert_eq!(Mode::parse(mode.name()), Some(mode));
        }
    }

    #[test]
    fn next_cycles_in_order_and_wraps() {
        assert_eq!(Mode::Lite.next(), Mode::Balanced);
        assert_eq!(Mode::Balanced.next(), Mode::Performance);
        assert_eq!(Mode::Performance.next(), Mode::Lite);

        let mut mode = Mode::default();
        for _ in 0..Mode::ALL.len() {
            mode = mode.next();
        }
        assert_eq!(mode, Mode::default());
    }

    #[test]
    fn settings_carry_their_mode() {
        for mode in Mode::ALL {
            assert_eq!(settings(mode).mode, mode);
        }
    }

    #[test]
    fn lite_is_conservative_and_manual() {
        let lite = settings(Mode::Lite);
        assert_eq!(lite.indexing, IndexingPolicy::OnDemand);
        assert_eq!(lite.preview, PreviewPolicy::Manual);
        assert_eq!(lite.language_services, LanguageServicePolicy::OnDemand);
        assert!(!lite.proactive_analysis);
        assert_eq!(
            lite.budget,
            Budget {
                worker_limit: 1,
                memory_cap_mb: 512,
            }
        );
    }

    #[test]
    fn balanced_is_incremental_and_lazy() {
        let balanced = settings(Mode::Balanced);
        assert_eq!(balanced.indexing, IndexingPolicy::Incremental);
        assert_eq!(balanced.preview, PreviewPolicy::Lazy);
        assert_eq!(balanced.language_services, LanguageServicePolicy::Lazy);
        assert!(!balanced.proactive_analysis);
        assert_eq!(
            balanced.budget,
            Budget {
                worker_limit: 4,
                memory_cap_mb: 2048,
            }
        );
    }

    #[test]
    fn performance_is_proactive_and_warmed() {
        let performance = settings(Mode::Performance);
        assert_eq!(performance.indexing, IndexingPolicy::Proactive);
        assert_eq!(performance.preview, PreviewPolicy::Automatic);
        assert_eq!(performance.language_services, LanguageServicePolicy::Warmed);
        assert!(performance.proactive_analysis);
        assert_eq!(
            performance.budget,
            Budget {
                worker_limit: 8,
                memory_cap_mb: 4096,
            }
        );
    }

    #[test]
    fn budgets_grow_strictly_with_the_mode() {
        let lite = settings(Mode::Lite).budget;
        let balanced = settings(Mode::Balanced).budget;
        let performance = settings(Mode::Performance).budget;

        assert!(lite.worker_limit < balanced.worker_limit);
        assert!(balanced.worker_limit < performance.worker_limit);
        assert!(lite.memory_cap_mb < balanced.memory_cap_mb);
        assert!(balanced.memory_cap_mb < performance.memory_cap_mb);
    }

    #[test]
    fn proactive_analysis_is_a_performance_feature() {
        for mode in Mode::ALL {
            assert_eq!(
                settings(mode).proactive_analysis,
                mode == Mode::Performance,
                "unexpected proactive analysis flag for {}",
                mode.name()
            );
        }
    }

    #[test]
    fn foreground_services_always_start() {
        for mode in Mode::ALL {
            for service in [Service::Build, Service::Debugger] {
                assert!(service.is_foreground());
                assert!(may_start(mode, 0, 0, false, service));
                assert!(may_start(mode, 3, 2, true, service));
            }
        }
    }

    #[test]
    fn background_services_are_not_foreground() {
        for service in BACKGROUND {
            assert!(!service.is_foreground());
        }
    }

    #[test]
    fn active_builds_block_background_work() {
        for mode in Mode::ALL {
            for service in BACKGROUND {
                assert!(!may_start(mode, 1, 0, false, service));
            }
        }
    }

    #[test]
    fn active_debuggers_block_background_work() {
        for mode in Mode::ALL {
            for service in BACKGROUND {
                assert!(!may_start(mode, 0, 1, false, service));
            }
        }
    }

    #[test]
    fn unsaved_work_blocks_background_work() {
        for mode in Mode::ALL {
            for service in BACKGROUND {
                assert!(!may_start(mode, 0, 0, true, service));
            }
        }
    }

    #[test]
    fn huge_active_counts_do_not_overflow() {
        for mode in Mode::ALL {
            for service in BACKGROUND {
                assert!(!may_start(mode, usize::MAX, usize::MAX, false, service));
            }
        }
    }

    #[test]
    fn lite_indexes_on_demand_but_never_warms_or_analyzes() {
        assert!(may_start(Mode::Lite, 0, 0, false, Service::Indexing));
        assert!(!may_start(
            Mode::Lite,
            0,
            0,
            false,
            Service::LanguageServices
        ));
        assert!(!may_start(
            Mode::Lite,
            0,
            0,
            false,
            Service::ProactiveAnalysis
        ));
    }

    #[test]
    fn balanced_adds_lazy_language_services_only() {
        assert!(may_start(Mode::Balanced, 0, 0, false, Service::Indexing));
        assert!(may_start(
            Mode::Balanced,
            0,
            0,
            false,
            Service::LanguageServices
        ));
        assert!(!may_start(
            Mode::Balanced,
            0,
            0,
            false,
            Service::ProactiveAnalysis
        ));
    }

    #[test]
    fn performance_starts_everything_when_idle() {
        for service in BACKGROUND {
            assert!(may_start(Mode::Performance, 0, 0, false, service));
        }
    }

    #[test]
    fn only_performance_may_run_proactive_analysis() {
        for mode in Mode::ALL {
            assert_eq!(
                may_start(mode, 0, 0, false, Service::ProactiveAnalysis),
                mode == Mode::Performance,
                "unexpected proactive analysis policy for {}",
                mode.name()
            );
        }
    }

    #[test]
    fn interactive_services_are_never_suspendable() {
        for mode in Mode::ALL {
            assert!(!suspendable(mode, Service::Build));
            assert!(!suspendable(mode, Service::Debugger));
        }
    }

    #[test]
    fn extra_analysis_is_always_suspendable() {
        for mode in Mode::ALL {
            assert!(suspendable(mode, Service::ProactiveAnalysis));
            assert!(suspendable(mode, Service::LanguageServices));
        }
    }

    #[test]
    fn indexing_stays_hot_only_in_performance() {
        assert!(suspendable(Mode::Lite, Service::Indexing));
        assert!(suspendable(Mode::Balanced, Service::Indexing));
        assert!(!suspendable(Mode::Performance, Service::Indexing));
    }

    #[test]
    fn summary_is_one_line_per_mode() {
        assert_eq!(
            summary(&settings(Mode::Lite)),
            "lite mode: on-demand indexing, 1 worker(s), 512 MB cap, manual previews, on-demand language services, proactive analysis off"
        );
        assert_eq!(
            summary(&settings(Mode::Balanced)),
            "balanced mode: incremental indexing, 4 worker(s), 2048 MB cap, lazy previews, lazy language services, proactive analysis off"
        );
        assert_eq!(
            summary(&settings(Mode::Performance)),
            "performance mode: proactive indexing, 8 worker(s), 4096 MB cap, automatic previews, warmed language services, proactive analysis on"
        );
    }

    #[test]
    fn summary_has_no_line_breaks() {
        for mode in Mode::ALL {
            let line = summary(&settings(mode));
            assert!(!line.contains('\n'));
            assert!(!line.contains('\r'));
        }
    }

    #[test]
    fn policy_names_are_stable() {
        assert_eq!(IndexingPolicy::OnDemand.name(), "on-demand");
        assert_eq!(IndexingPolicy::Incremental.name(), "incremental");
        assert_eq!(IndexingPolicy::Proactive.name(), "proactive");
        assert_eq!(PreviewPolicy::Manual.name(), "manual");
        assert_eq!(PreviewPolicy::Lazy.name(), "lazy");
        assert_eq!(PreviewPolicy::Automatic.name(), "automatic");
        assert_eq!(LanguageServicePolicy::OnDemand.name(), "on-demand");
        assert_eq!(LanguageServicePolicy::Lazy.name(), "lazy");
        assert_eq!(LanguageServicePolicy::Warmed.name(), "warmed");
    }
}
