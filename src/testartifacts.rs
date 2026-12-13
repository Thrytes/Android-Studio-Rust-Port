//! Instrumented test artifact collection: read the attachment listing written
//! to a test run's output directory and group the files by the run that
//! produced them.
//!
//! The listing is one attachment per line, for example:
//! `screenshot.png run=com.app.A.testA size=1234`. It is plain text written by
//! the test task, so a malformed line is skipped instead of failing the whole
//! collection - one unknown entry must not hide the other artifacts.

use std::collections::BTreeSet;

/// One file attached to an instrumented test run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub name: String,
    pub run: String,
    pub size: u64,
}

/// Parse the artifact listing, sorted by run and then by file name.
pub fn parse_listing(text: &str) -> Vec<Artifact> {
    let mut artifacts: Vec<Artifact> = text.lines().filter_map(parse_line).collect();
    // Sort here so every consumer is deterministic: the listing on disk is
    // written in completion order, which changes from run to run.
    artifacts.sort_by(|left, right| {
        left.run
            .cmp(&right.run)
            .then_with(|| left.name.cmp(&right.name))
    });
    artifacts
}

/// Parse one listing line, or `None` when it lacks a run or a valid size.
fn parse_line(line: &str) -> Option<Artifact> {
    let mut fields = line.split_whitespace();
    let name = fields.next()?;
    let mut run = None;
    let mut size = None;
    for field in fields {
        if let Some(value) = field.strip_prefix("run=") {
            run = Some(value.to_string());
        } else if let Some(value) = field.strip_prefix("size=") {
            // A non-numeric size makes the whole line unusable: the artifact
            // would otherwise show up with a wrong byte count.
            size = Some(value.parse::<u64>().ok()?);
        }
    }
    // Both keys are required; an attachment without its run cannot be grouped.
    let run = run?;
    let size = size?;
    Some(Artifact {
        name: name.to_string(),
        run,
        size,
    })
}

/// All artifacts attached to `run`, in listing order.
pub fn collect<'a>(artifacts: &'a [Artifact], run: &str) -> Vec<&'a Artifact> {
    artifacts
        .iter()
        .filter(|artifact| artifact.run == run)
        .collect()
}

/// All artifacts whose file name ends in `extension`.
///
/// The leading dot is optional and the match ignores case, because the listing
/// mixes names produced by different tools (`shot.PNG` and `shot.png`).
pub fn by_extension<'a>(artifacts: &'a [Artifact], extension: &str) -> Vec<&'a Artifact> {
    let extension = extension.trim_start_matches('.');
    artifacts
        .iter()
        .filter(|artifact| extension_of(&artifact.name).eq_ignore_ascii_case(extension))
        .collect()
}

/// Extension of a file name without the dot, or `""` when it has none.
fn extension_of(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((_, extension)) => extension,
        None => "",
    }
}

/// Sum of every artifact size in bytes.
pub fn total(artifacts: &[Artifact]) -> u64 {
    artifacts.iter().map(|artifact| artifact.size).sum()
}

/// The `adb pull` command that retrieves one artifact into `directory`.
pub fn pull_command(artifact: &Artifact, directory: &str) -> String {
    format!("adb pull {} {}", artifact.name, directory)
}

/// One-line report: artifact count, distinct runs and total size.
pub fn summary(artifacts: &[Artifact]) -> String {
    // BTreeSet keeps the run count deterministic and needs no hashing setup.
    let runs: BTreeSet<&str> = artifacts
        .iter()
        .map(|artifact| artifact.run.as_str())
        .collect();
    format!(
        "{} artifact(s) from {} run(s), {}",
        artifacts.len(),
        runs.len(),
        human_size(total(artifacts))
    )
}

/// Binary size label with one decimal, matching the test report wording:
/// `512 B`, `12.0 KB`, `1.5 MB`.
fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes as f64;
    if value < KB {
        format!("{} B", bytes)
    } else if value < MB {
        format!("{:.1} KB", value / KB)
    } else if value < GB {
        format!("{:.1} MB", value / MB)
    } else {
        format!("{:.1} GB", value / GB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artifact(name: &str, run: &str, size: u64) -> Artifact {
        Artifact {
            name: name.to_string(),
            run: run.to_string(),
            size,
        }
    }

    #[test]
    fn parses_two_runs_sorted_by_run_then_name() {
        let artifacts = parse_listing(
            "shot.png run=com.app.B.testB size=10\n\
             b.txt run=com.app.A.testA size=30\n\
             a.txt run=com.app.A.testA size=20",
        );
        assert_eq!(
            artifacts,
            vec![
                artifact("a.txt", "com.app.A.testA", 20),
                artifact("b.txt", "com.app.A.testA", 30),
                artifact("shot.png", "com.app.B.testB", 10),
            ]
        );
    }

    #[test]
    fn parses_size_in_bytes() {
        let artifacts = parse_listing("screenshot.png run=com.app.A.testA size=1234");
        assert_eq!(artifacts.len(), 1);
        assert_eq!(artifacts[0].size, 1234);
        // A broken size drops only that line.
        assert!(parse_listing("bad.png run=com.app.A.testA size=abc").is_empty());
    }

    #[test]
    fn collect_keeps_only_one_run() {
        let artifacts = parse_listing(
            "a.png run=com.app.A.testA size=1\n\
             b.png run=com.app.B.testB size=2\n\
             c.png run=com.app.A.testA size=3",
        );
        let run_a = collect(&artifacts, "com.app.A.testA");
        assert_eq!(run_a.len(), 2);
        assert_eq!(run_a[0].name, "a.png");
        assert_eq!(run_a[1].name, "c.png");
        assert!(collect(&artifacts, "com.app.C.testC").is_empty());
    }

    #[test]
    fn filters_by_extension() {
        let artifacts = parse_listing(
            "shot.png run=r1 size=1\n\
             log.txt run=r1 size=2\n\
             SHOT.PNG run=r2 size=3\n\
             noext run=r2 size=4",
        );
        assert_eq!(by_extension(&artifacts, "png").len(), 2);
        assert_eq!(by_extension(&artifacts, ".txt")[0].name, "log.txt");
        assert!(by_extension(&artifacts, "hprof").is_empty());
    }

    #[test]
    fn totals_sizes() {
        let artifacts = vec![
            artifact("a", "r1", 100),
            artifact("b", "r1", 23),
            artifact("c", "r2", 1),
        ];
        assert_eq!(total(&artifacts), 124);
        assert_eq!(total(&[]), 0);
    }

    #[test]
    fn builds_pull_command() {
        let shot = artifact("screenshot.png", "com.app.A.testA", 1234);
        assert_eq!(
            pull_command(&shot, "/sdcard/out"),
            "adb pull screenshot.png /sdcard/out"
        );
    }

    #[test]
    fn summary_counts_runs_and_size() {
        // 5 artifacts over 2 runs, 12288 bytes in total.
        let artifacts = vec![
            artifact("a.png", "r1", 4096),
            artifact("b.png", "r1", 4096),
            artifact("c.txt", "r2", 2048),
            artifact("d.txt", "r2", 1024),
            artifact("e.txt", "r2", 1024),
        ];
        assert_eq!(summary(&artifacts), "5 artifact(s) from 2 run(s), 12.0 KB");
    }

    #[test]
    fn empty_listing_is_empty_collection() {
        let artifacts = parse_listing("");
        assert!(artifacts.is_empty());
        assert!(collect(&artifacts, "any").is_empty());
        assert_eq!(total(&artifacts), 0);
        assert_eq!(summary(&artifacts), "0 artifact(s) from 0 run(s), 0 B");
    }
}
