//! Trace capture configuration editing for Perfetto.
//!
//! A capture configuration is a buffer (category) list plus a duration.
//! Perfetto accepts it as text on stdin, one `data_sources:` line per
//! category and a `duration_ms:` line for the duration. The editor keeps the
//! categories deduplicated and sorted so the emitted text is stable, and
//! `verify` checks a finished capture actually reported every requested
//! category.

/// A trace configuration: buffer/category names and a duration in seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub buffers: Vec<String>,
    pub duration_s: u32,
}

/// Default capture duration in seconds when the text does not say otherwise.
const DEFAULT_DURATION_S: u32 = 10;

/// Parse a configuration text such as `buffers=sched,freq duration=10`.
///
/// Buffer names are deduplicated and sorted; a missing or unreadable
/// duration falls back to [`DEFAULT_DURATION_S`].
pub fn parse(text: &str) -> Config {
    let mut buffers: Vec<String> = Vec::new();
    let mut duration_s = DEFAULT_DURATION_S;

    for token in text.split_whitespace() {
        if let Some(value) = token.strip_prefix("buffers=") {
            for name in value.split(',') {
                let name = name.trim();
                // Empty fields come from trailing commas; repeats carry no
                // extra information.
                if !name.is_empty() && !buffers.iter().any(|seen| seen == name) {
                    buffers.push(name.to_string());
                }
            }
        } else if let Some(value) = token.strip_prefix("duration=") {
            // A bad duration should not discard the usable buffer list.
            duration_s = value.parse().unwrap_or(DEFAULT_DURATION_S);
        }
    }

    buffers.sort();
    Config {
        buffers,
        duration_s,
    }
}

/// Return a copy of `config` with `category` enabled.
///
/// Enabling a category that is already present changes nothing. An empty
/// category is ignored because it would produce an empty data source.
pub fn enable(config: &Config, category: &str) -> Config {
    let category = category.trim();
    let mut next = config.clone();
    if !category.is_empty() && !contains(&next, category) {
        next.buffers.push(category.to_string());
        // Preserve the sorted invariant `parse` establishes so the emitted
        // text does not depend on the order categories were enabled.
        next.buffers.sort();
    }
    next
}

/// Whether `category` is enabled in `config`.
pub fn contains(config: &Config, category: &str) -> bool {
    config.buffers.iter().any(|buffer| buffer == category)
}

/// Categories requested by `config` but absent from `captured`, sorted.
///
/// A supported capture reports its data sources by name, so a requested
/// category that never shows up means that data was not collected.
pub fn verify(config: &Config, captured: &[String]) -> Vec<String> {
    let mut missing: Vec<String> = config
        .buffers
        .iter()
        .filter(|buffer| !captured.iter().any(|seen| seen == *buffer))
        .cloned()
        .collect();
    missing.sort();
    missing.dedup();
    missing
}

/// Render `config` as Perfetto text configuration.
///
/// One `data_sources: <category>` line per buffer, then the duration in
/// milliseconds because that is the unit Perfetto expects.
pub fn config_text(config: &Config) -> String {
    let mut lines: Vec<String> = config
        .buffers
        .iter()
        .map(|buffer| format!("data_sources: {buffer}"))
        .collect();
    // Saturate instead of overflowing on absurd durations.
    lines.push(format!(
        "duration_ms: {}",
        config.duration_s.saturating_mul(1000)
    ));
    lines.join("\n")
}

/// The Perfetto CLI form that runs `config` as a capture.
///
/// `perfetto -c - --txt -o trace.perfetto-trace` reads the text
/// configuration from stdin (`-c -`), parses it as text (`--txt`) and writes
/// the trace to `trace.perfetto-trace`. The heredoc documents the piped
/// input; in code, pipe [`config_text`] into the command's stdin.
pub fn command(config: &Config) -> String {
    format!(
        "perfetto -c - --txt -o trace.perfetto-trace <<'EOF'\n{}\nEOF",
        config_text(config)
    )
}

/// One-line description of `config`, e.g. `2 category(ies), 10 s`.
pub fn summary(config: &Config) -> String {
    format!(
        "{} category(ies), {} s",
        config.buffers.len(),
        config.duration_s
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn config(buffers: &[&str], duration_s: u32) -> Config {
        Config {
            buffers: names(buffers),
            duration_s,
        }
    }

    #[test]
    fn parse_two_buffers_sorted() {
        let parsed = parse("buffers=sched,freq duration=10");
        assert_eq!(parsed.buffers, names(&["freq", "sched"]));
        assert_eq!(parsed.duration_s, 10);
    }

    #[test]
    fn parse_default_duration() {
        let parsed = parse("buffers=sched");
        assert_eq!(parsed.duration_s, 10);
        assert_eq!(parse("buffers=sched duration=nope").duration_s, 10);
    }

    #[test]
    fn enable_new_category() {
        let next = enable(&config(&["sched"], 10), "freq");
        assert_eq!(next.buffers, names(&["freq", "sched"]));
        assert_eq!(next.duration_s, 10);
    }

    #[test]
    fn enable_existing_is_noop() {
        let original = config(&["freq", "sched"], 10);
        assert_eq!(enable(&original, "sched"), original);
    }

    #[test]
    fn contains_checks_enabled_categories() {
        let cfg = config(&["sched", "freq"], 10);
        assert!(contains(&cfg, "sched"));
        assert!(contains(&cfg, "freq"));
        assert!(!contains(&cfg, "gfx"));
    }

    #[test]
    fn verify_lists_missing_sorted() {
        let cfg = config(&["sched", "freq", "gfx"], 10);
        let captured = names(&["gfx"]);
        assert_eq!(verify(&cfg, &captured), names(&["freq", "sched"]));
    }

    #[test]
    fn verify_none_missing() {
        let cfg = config(&["sched", "freq"], 10);
        let captured = names(&["freq", "sched"]);
        assert!(verify(&cfg, &captured).is_empty());
    }

    #[test]
    fn config_text_lists_sources_and_duration() {
        let cfg = config(&["freq", "sched"], 10);
        assert_eq!(
            config_text(&cfg),
            "data_sources: freq\ndata_sources: sched\nduration_ms: 10000"
        );
    }

    #[test]
    fn command_pipes_config_text() {
        // Configs built through `parse`/`enable` are sorted, so the command
        // text follows the same stable order.
        let cfg = config(&["freq", "sched"], 10);
        assert_eq!(
            command(&cfg),
            "perfetto -c - --txt -o trace.perfetto-trace <<'EOF'\n\
             data_sources: freq\n\
             data_sources: sched\n\
             duration_ms: 10000\n\
             EOF"
        );
    }

    #[test]
    fn summary_counts_categories_and_seconds() {
        let cfg = config(&["sched", "freq"], 10);
        assert_eq!(summary(&cfg), "2 category(ies), 10 s");
    }

    #[test]
    fn empty_config_keeps_defaults() {
        let cfg = parse("");
        assert!(cfg.buffers.is_empty());
        assert_eq!(cfg.duration_s, 10);
        assert_eq!(config_text(&cfg), "duration_ms: 10000");
        assert_eq!(summary(&cfg), "0 category(ies), 10 s");
        assert!(verify(&cfg, &[]).is_empty());
    }
}
