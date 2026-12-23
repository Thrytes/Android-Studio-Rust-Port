//! Variant matching diagnostics.
//!
//! Gradle variants are selected by attributes: a consumer (the module being
//! built) requests `buildType=debug, abi=arm64-v8a`, and every producer (a
//! library or variant) offers its own attribute set. A producer can serve the
//! consumer only when it offers each requested attribute with the same value;
//! otherwise the build fails with a "no matching variant" error that does not
//! say which attribute is at fault.
//!
//! This module parses attribute strings, checks compatibility, and explains
//! each producer in terms a user can act on: a value mismatch or a missing
//! attribute. It is std-only and self-contained so it can be compiled and
//! tested on its own (`rustc --test src/variantmatch.rs`).

/// An attribute set: ordered `(key, value)` pairs, sorted by key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attributes {
    pub entries: Vec<(String, String)>,
}

impl Attributes {
    /// Value offered for `key`, if any.
    fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(entry_key, _)| entry_key == key)
            .map(|(_, value)| value.as_str())
    }
}

/// Parse `buildType=debug, abi=arm64-v8a`.
///
/// Pieces are trimmed, sorted by key, and duplicates keep the last value:
/// Gradle lets a later declaration override an earlier one, so keeping the
/// first would silently select the wrong variant.
pub fn parse_attributes(text: &str) -> Attributes {
    let mut entries: Vec<(String, String)> = Vec::new();
    for piece in text.split(',') {
        let piece = piece.trim();
        if piece.is_empty() {
            continue;
        }
        // A bare key is kept as a flag attribute with an empty value so it
        // still participates in matching instead of being dropped.
        let (key, value) = match piece.split_once('=') {
            Some((key, value)) => (key.trim(), value.trim()),
            None => (piece, ""),
        };
        if key.is_empty() {
            continue;
        }
        match entries.iter_mut().find(|(entry_key, _)| entry_key == key) {
            Some(entry) => entry.1 = value.to_string(),
            None => entries.push((key.to_string(), value.to_string())),
        }
    }
    // Sorted output keeps explanations and equality checks deterministic.
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Attributes { entries }
}

/// One selectable variant: a name plus the attributes it offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub name: String,
    pub attributes: Attributes,
}

/// Parse one variant per line: `demoDebug buildType=debug, abi=arm64-v8a`.
///
/// Blank lines are skipped so surrounding whitespace in a pasted list does not
/// produce nameless variants.
pub fn parse_variants(text: &str) -> Vec<Variant> {
    let mut variants = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (name, rest) = match line.split_once(char::is_whitespace) {
            Some((name, rest)) => (name, rest),
            None => (line, ""),
        };
        variants.push(Variant {
            name: name.to_string(),
            attributes: parse_attributes(rest),
        });
    }
    variants
}

/// Can `consumer` select `producer`?
///
/// Every requested attribute must be offered with an equal value. Extra
/// producer attributes are fine: a producer may be more specific than the
/// request. An empty request matches anything, as Gradle treats it as a
/// wildcard.
pub fn matches(consumer: &Attributes, producer: &Variant) -> bool {
    consumer
        .entries
        .iter()
        .all(|(key, value)| producer.attributes.get(key) == Some(value.as_str()))
}

/// One line per producer explaining whether the consumer can select it.
///
/// Compatible producers get `compatible: name`. Incompatible ones list value
/// mismatches on the first line and missing attributes on their own lines,
/// because a missing attribute usually means a different flavor or ABI was
/// built, while a mismatch means the producer exists but with another value.
pub fn explain(consumer: &Attributes, producers: &[Variant]) -> Vec<String> {
    producers
        .iter()
        .map(|producer| {
            let mut mismatches = Vec::new();
            let mut missing = Vec::new();
            for (key, requested) in &consumer.entries {
                match producer.attributes.get(key) {
                    Some(offered) if offered == requested => {}
                    Some(offered) => {
                        mismatches.push(format!("{key} requested {requested}, offered {offered}"))
                    }
                    None => missing.push(format!("missing attribute {key}")),
                }
            }
            if mismatches.is_empty() && missing.is_empty() {
                return format!("compatible: {}", producer.name);
            }
            let mut line = if mismatches.is_empty() {
                format!("cannot select {}", producer.name)
            } else {
                // `; ` between clauses because a single clause already uses
                // a comma between the requested and offered values.
                format!("cannot select {}: {}", producer.name, mismatches.join("; "))
            };
            for entry in missing {
                line.push('\n');
                line.push_str(&entry);
            }
            line
        })
        .collect()
}

/// Producers the consumer can select, sorted by name.
pub fn select<'a>(consumer: &Attributes, producers: &'a [Variant]) -> Vec<&'a Variant> {
    let mut selected: Vec<&Variant> = producers
        .iter()
        .filter(|producer| matches(consumer, producer))
        .collect();
    // Sorted so callers picking the first match get a stable choice instead
    // of whatever order the input happened to have.
    selected.sort_by(|a, b| a.name.cmp(&b.name));
    selected
}

/// Short count such as `2 of 4 variant(s) match`.
pub fn summary(consumer: &Attributes, producers: &[Variant]) -> String {
    let matched = producers
        .iter()
        .filter(|producer| matches(consumer, producer))
        .count();
    format!("{} of {} variant(s) match", matched, producers.len())
}

/// Everything one diagnostic view needs: per-producer lines, the count and the
/// names that can actually be selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub lines: Vec<String>,
    pub summary: String,
    /// Selectable producer names, sorted like [`select`].
    pub selected: Vec<String>,
}

impl Report {
    /// True when at least one producer can serve the request.
    pub fn has_match(&self) -> bool {
        !self.selected.is_empty()
    }
}

/// Build a [`Report`] for a parsed request and producer list.
pub fn report(consumer: &Attributes, producers: &[Variant]) -> Report {
    Report {
        lines: explain(consumer, producers),
        summary: summary(consumer, producers),
        selected: select(consumer, producers)
            .iter()
            .map(|variant| variant.name.clone())
            .collect(),
    }
}

/// Build a [`Report`] from raw text: request attributes and one producer per
/// line, in the same format [`parse_variants`] accepts.
pub fn report_text(consumer_text: &str, producers_text: &str) -> Report {
    report(
        &parse_attributes(consumer_text),
        &parse_variants(producers_text),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attrs(text: &str) -> Attributes {
        parse_attributes(text)
    }

    fn variant(name: &str, text: &str) -> Variant {
        Variant {
            name: name.to_string(),
            attributes: parse_attributes(text),
        }
    }

    #[test]
    fn parses_attributes_trimmed_sorted_and_deduped() {
        let parsed = attrs(" buildType=debug, abi=arm64-v8a , buildType=release ");
        assert_eq!(
            parsed.entries,
            vec![
                ("abi".to_string(), "arm64-v8a".to_string()),
                // The later declaration wins, and output is sorted by key.
                ("buildType".to_string(), "release".to_string()),
            ]
        );
    }

    #[test]
    fn parses_empty_attributes() {
        assert_eq!(attrs("").entries, Vec::new());
        assert_eq!(attrs(" , ").entries, Vec::new());
    }

    #[test]
    fn parses_variants_per_line() {
        let parsed = parse_variants(
            "demoDebug buildType=debug, abi=arm64-v8a\n\n demoRelease buildType=release ",
        );
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "demoDebug");
        assert_eq!(parsed[0].attributes.get("abi"), Some("arm64-v8a"));
        assert_eq!(parsed[1].name, "demoRelease");
        assert_eq!(parsed[1].attributes.get("buildType"), Some("release"));
    }

    #[test]
    fn matches_true_when_all_attributes_are_offered() {
        let consumer = attrs("buildType=debug");
        let producer = variant("demoDebug", "buildType=debug, abi=arm64-v8a");
        // Extra producer attributes do not prevent a match.
        assert!(matches(&consumer, &producer));
    }

    #[test]
    fn matches_missing_attr_false() {
        let consumer = attrs("buildType=debug, abi=x86_64");
        let producer = variant("demoDebug", "buildType=debug");
        assert!(!matches(&consumer, &producer));
    }

    #[test]
    fn matches_different_value_false() {
        let consumer = attrs("buildType=debug");
        let producer = variant("demoRelease", "buildType=release");
        assert!(!matches(&consumer, &producer));
    }

    #[test]
    fn explain_compatible() {
        let consumer = attrs("buildType=debug");
        let producers = [variant("demoDebug", "buildType=debug")];
        assert_eq!(
            explain(&consumer, &producers),
            vec!["compatible: demoDebug"]
        );
    }

    #[test]
    fn explain_mismatch_lines() {
        let consumer = attrs("buildType=debug");
        let producers = [variant("demoRelease", "buildType=release")];
        assert_eq!(
            explain(&consumer, &producers),
            vec!["cannot select demoRelease: buildType requested debug, offered release"]
        );
    }

    #[test]
    fn explain_missing_attribute() {
        let consumer = attrs("buildType=debug, abi=arm64-v8a");
        let producers = [variant("demoDebug", "buildType=debug")];
        assert_eq!(
            explain(&consumer, &producers),
            vec!["cannot select demoDebug\nmissing attribute abi"]
        );
    }

    #[test]
    fn select_sorted() {
        let consumer = attrs("buildType=debug");
        let producers = [
            variant("zetaDebug", "buildType=debug"),
            variant("demoRelease", "buildType=release"),
            variant("alphaDebug", "buildType=debug"),
        ];
        let names: Vec<&str> = select(&consumer, &producers)
            .iter()
            .map(|variant| variant.name.as_str())
            .collect();
        assert_eq!(names, vec!["alphaDebug", "zetaDebug"]);
    }

    #[test]
    fn summary_counts_matches() {
        let consumer = attrs("buildType=debug");
        let producers = [
            variant("demoDebug", "buildType=debug"),
            variant("demoRelease", "buildType=release"),
            variant("otherDebug", "buildType=debug"),
            variant("otherRelease", "buildType=release"),
        ];
        assert_eq!(summary(&consumer, &producers), "2 of 4 variant(s) match");
    }

    #[test]
    fn empty_inputs() {
        let consumer = attrs("");
        assert!(explain(&consumer, &[]).is_empty());
        assert!(select(&consumer, &[]).is_empty());
        assert_eq!(summary(&consumer, &[]), "0 of 0 variant(s) match");
        // An empty request is a wildcard, so any producer matches it.
        let producers = [variant("demoDebug", "buildType=debug")];
        assert_eq!(select(&consumer, &producers).len(), 1);
    }

    #[test]
    fn report_text_end_to_end() {
        let report = report_text(
            "buildType=debug, abi=arm64-v8a",
            "demoDebug buildType=debug, abi=arm64-v8a\n\
             demoRelease buildType=release, abi=arm64-v8a\n\
             demoDebugNoAbi buildType=debug",
        );
        assert_eq!(report.summary, "1 of 3 variant(s) match");
        assert_eq!(report.selected, vec!["demoDebug"]);
        assert!(report.has_match());
        assert_eq!(report.lines[0], "compatible: demoDebug");
        assert_eq!(
            report.lines[1],
            "cannot select demoRelease: buildType requested debug, offered release"
        );
        assert_eq!(
            report.lines[2],
            "cannot select demoDebugNoAbi\nmissing attribute abi"
        );
    }

    #[test]
    fn report_without_match() {
        let report = report_text("buildType=debug", "releaseOnly buildType=release");
        assert!(!report.has_match());
        assert_eq!(report.summary, "0 of 1 variant(s) match");
        assert!(report.selected.is_empty());
        assert_eq!(
            report.lines,
            vec!["cannot select releaseOnly: buildType requested debug, offered release"]
        );
    }

    #[test]
    fn explain_reports_mismatch_and_missing_on_the_same_producer() {
        let consumer = attrs("buildType=debug, abi=x86_64, minSdk=24");
        let producers = [variant("demoDebug", "buildType=release, abi=x86_64")];
        assert_eq!(
            explain(&consumer, &producers),
            vec![
                "cannot select demoDebug: buildType requested debug, offered release\n\
                 missing attribute minSdk"
            ]
        );
    }

    #[test]
    fn consumer_attribute_order_does_not_matter() {
        let one = attrs("buildType=debug, abi=arm64-v8a");
        let two = attrs("abi=arm64-v8a, buildType=debug");
        assert_eq!(one, two);
        let producers = [variant("demoDebug", "buildType=debug, abi=arm64-v8a")];
        assert_eq!(explain(&one, &producers), explain(&two, &producers));
    }

    #[test]
    fn flag_attribute_without_value_participates() {
        let consumer = attrs("minified");
        let flag = variant("releaseMin", "minified");
        let plain = variant("debug", "buildType=debug");
        assert!(matches(&consumer, &flag));
        assert!(!matches(&consumer, &plain));
        assert_eq!(
            explain(&consumer, &[plain]),
            vec!["cannot select debug\nmissing attribute minified"]
        );
    }

    #[test]
    fn extra_producer_attributes_stay_compatible() {
        let report = report_text(
            "buildType=debug",
            "demoDebug buildType=debug, abi=arm64-v8a, minSdk=24",
        );
        assert!(report.has_match());
        assert_eq!(report.lines, vec!["compatible: demoDebug"]);
    }
}
