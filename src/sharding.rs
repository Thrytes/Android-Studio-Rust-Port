//! Instrumentation test sharding.
//!
//! Large instrumented suites are split across devices with Gradle's
//! `numShards`/`shardIndex` runner arguments. Every shard reports the test
//! identities it ran, and the same identity can show up in more than one shard
//! after a retry or an uneven split. The helpers here build the Gradle command,
//! parse shard reports, and merge identities back into one sorted suite so the
//! report shows every test exactly once.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/sharding.rs`).

use std::collections::{BTreeMap, BTreeSet};

/// Build the Gradle command for one instrumentation shard.
///
/// The module may be written with or without its leading colon; Gradle task
/// paths always start at the root project, so exactly one colon is emitted.
/// `index` is clamped to a valid shard so a bad caller cannot ask Gradle for a
/// shard that does not exist. A zero shard count is treated as one shard:
/// Gradle rejects zero, and one shard is the only useful fallback.
pub fn shard_command(module: &str, count: u32, index: u32) -> String {
    let count = count.max(1);
    let index = index.min(count - 1);
    let module = module.trim().trim_start_matches(':');
    let task = if module.is_empty() {
        ":connectedAndroidTest".to_string()
    } else {
        format!(":{module}:connectedAndroidTest")
    };
    format!(
        "{task} -P android.testInstrumentationRunnerArguments.numShards={count} -P android.testInstrumentationRunnerArguments.shardIndex={index}"
    )
}

/// Parse shard report lines such as `test=com.app.A shard=1`.
///
/// Tokens may appear in any order and extra tokens are ignored. A line is
/// dropped unless it carries both a non-empty test identity and a numeric
/// shard index; a malformed shard report must not invent a test. Results are
/// sorted by test identity so the same report always renders the same way.
pub fn parse_shards(text: &str) -> Vec<(String, u32)> {
    let mut parsed = Vec::new();
    for line in text.lines() {
        let mut test = None;
        let mut shard = None;
        for token in line.split_whitespace() {
            let Some((key, value)) = token.split_once('=') else {
                continue;
            };
            match key {
                "test" if !value.is_empty() => test = Some(value.to_string()),
                "shard" => shard = value.parse().ok(),
                _ => {}
            }
        }
        if let (Some(test), Some(shard)) = (test, shard) {
            parsed.push((test, shard));
        }
    }
    parsed.sort_by(|left, right| left.0.cmp(&right.0));
    parsed
}

/// Merge every shard into one sorted suite.
///
/// A test can appear in several shards (retries, rebalancing, or a test that
/// Android assigns twice); the union keeps one identity so the full suite is
/// shown once rather than once per shard.
pub fn merge(shards: &[Vec<String>]) -> Vec<String> {
    let mut merged = BTreeSet::new();
    for shard in shards {
        merged.extend(shard.iter().cloned());
    }
    merged.into_iter().collect()
}

/// Identities that ran in more than one shard, sorted.
///
/// A test repeated inside a single shard is not a duplicate: the shard still
/// owns one copy of it. Only a second shard reporting the same identity makes
/// the suite ambiguous about where it ran.
pub fn duplicates(shards: &[Vec<String>]) -> Vec<String> {
    let mut owners: BTreeMap<&str, usize> = BTreeMap::new();
    for shard in shards {
        // Count each shard once, even if its report repeats a test.
        let unique: BTreeSet<&str> = shard.iter().map(String::as_str).collect();
        for test in unique {
            *owners.entry(test).or_insert(0) += 1;
        }
    }
    owners
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(test, _)| test.to_string())
        .collect()
}

/// One line describing the merged run, e.g.
/// `3 shard(s), 8 test(s), 1 duplicate(s)`.
pub fn summary(shards: &[Vec<String>]) -> String {
    format!(
        "{} shard(s), {} test(s), {} duplicate(s)",
        shards.len(),
        merge(shards).len(),
        duplicates(shards).len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn builds_shard_command() {
        assert_eq!(
            shard_command("app", 2, 1),
            ":app:connectedAndroidTest -P android.testInstrumentationRunnerArguments.numShards=2 -P android.testInstrumentationRunnerArguments.shardIndex=1"
        );
        assert_eq!(
            shard_command(":app", 2, 0),
            ":app:connectedAndroidTest -P android.testInstrumentationRunnerArguments.numShards=2 -P android.testInstrumentationRunnerArguments.shardIndex=0"
        );
    }

    #[test]
    fn clamps_shard_index() {
        assert_eq!(
            shard_command("app", 2, 9),
            ":app:connectedAndroidTest -P android.testInstrumentationRunnerArguments.numShards=2 -P android.testInstrumentationRunnerArguments.shardIndex=1"
        );
        // Zero shards has no valid index; one shard is the safe fallback.
        assert_eq!(
            shard_command("app", 0, 5),
            ":app:connectedAndroidTest -P android.testInstrumentationRunnerArguments.numShards=1 -P android.testInstrumentationRunnerArguments.shardIndex=0"
        );
    }

    #[test]
    fn parses_shards_sorted_by_test() {
        let text = "test=com.app.C shard=1\n\
            test=com.app.A shard=0\n\
            not a shard line\n\
            shard=1 test=com.app.B\n\
            test= shard=0\n\
            test=com.app.D shard=nope\n";
        assert_eq!(
            parse_shards(text),
            vec![
                ("com.app.A".to_string(), 0),
                ("com.app.B".to_string(), 1),
                ("com.app.C".to_string(), 1),
            ]
        );
    }

    #[test]
    fn merge_keeps_one_identity_per_test() {
        let shards = [
            strings(&["com.app.B", "com.app.A"]),
            strings(&["com.app.A", "com.app.C"]),
        ];
        assert_eq!(
            merge(&shards),
            strings(&["com.app.A", "com.app.B", "com.app.C"])
        );
    }

    #[test]
    fn duplicates_none_when_shards_are_disjoint() {
        let shards = [strings(&["a"]), strings(&["b", "c"])];
        assert!(duplicates(&shards).is_empty());
        // Repeating a test inside one shard is not a cross-shard duplicate.
        let shards = [strings(&["a", "a"]), strings(&["b"])];
        assert!(duplicates(&shards).is_empty());
    }

    #[test]
    fn duplicates_lists_identities_in_more_than_one_shard() {
        let shards = [
            strings(&["b", "a", "a"]),
            strings(&["c", "b"]),
            strings(&["a"]),
        ];
        assert_eq!(duplicates(&shards), strings(&["a", "b"]));
    }

    #[test]
    fn summary_counts_shards_tests_and_duplicates() {
        let shards = [
            strings(&["a", "b", "c"]),
            strings(&["b", "d", "e"]),
            strings(&["f", "g", "h"]),
        ];
        assert_eq!(summary(&shards), "3 shard(s), 8 test(s), 1 duplicate(s)");
    }

    #[test]
    fn empty_inputs() {
        assert!(parse_shards("").is_empty());
        assert!(merge(&[]).is_empty());
        assert!(duplicates(&[]).is_empty());
        assert_eq!(summary(&[]), "0 shard(s), 0 test(s), 0 duplicate(s)");
        let empty_shard: [Vec<String>; 1] = [Vec::new()];
        assert!(merge(&empty_shard).is_empty());
        assert_eq!(
            summary(&empty_shard),
            "1 shard(s), 0 test(s), 0 duplicate(s)"
        );
    }
}
