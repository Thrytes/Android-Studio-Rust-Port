//! Target SDK Upgrade Assistant (parity item RS-362).
//!
//! Identifies Android behavior changes between API levels and records which
//! migration steps a project has completed. The catalog stays data-only so the
//! same logic can drive a checklist, a progress view, or a pasted migration
//! note without any Android tooling present.
//!
//! Checklist lines look like `[x] 33 POST_NOTIFICATIONS`. Malformed lines are
//! ignored rather than rejected, so a partially edited note remains parseable.

/// One platform behavior change and whether the migration step is done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BehaviorChange {
    /// Android API level that introduced the change.
    pub api: u32,
    /// Short stable name used to identify the step.
    pub name: String,
    /// What changed and what a project needs to do about it.
    pub description: String,
    /// True once the migration step has been completed.
    pub done: bool,
}

/// Behavior changes this assistant knows about.
///
/// The result is sorted by API level and then name so callers can display it
/// directly and compare runs without extra sorting.
pub fn known_changes() -> Vec<BehaviorChange> {
    let mut changes = vec![
        BehaviorChange {
            api: 30,
            name: "Scoped storage".to_string(),
            description: "Direct access to shared external storage is restricted; use MediaStore or app-specific directories.".to_string(),
            done: false,
        },
        BehaviorChange {
            api: 31,
            name: "Exported attribute".to_string(),
            description: "Components with intent filters must declare android:exported explicitly.".to_string(),
            done: false,
        },
        BehaviorChange {
            api: 33,
            name: "POST_NOTIFICATIONS permission".to_string(),
            description: "Posting notifications requires the runtime POST_NOTIFICATIONS permission.".to_string(),
            done: false,
        },
        BehaviorChange {
            api: 34,
            name: "Foreground service types".to_string(),
            description: "Foreground services must declare a type and hold the matching permission.".to_string(),
            done: false,
        },
        BehaviorChange {
            api: 35,
            name: "Media query restrictions".to_string(),
            description: "Media queries are restricted; use MediaStore and the photo picker for shared media.".to_string(),
            done: false,
        },
    ];

    sort_changes(&mut changes);
    changes
}

/// Changes that apply when moving up from `from` to `to`.
///
/// The range is `(from, to]`: the current level is already handled, while the
/// target level itself can still introduce a change.
pub fn changes_between(from: u32, to: u32, known: &[BehaviorChange]) -> Vec<&BehaviorChange> {
    known
        .iter()
        .filter(|change| change.api > from && change.api <= to)
        .collect()
}

/// Return a copy of `changes` with the named step marked done.
///
/// Matching is exact so two similarly named steps cannot be completed by
/// accident. The input slice is left untouched.
pub fn mark_done(changes: &[BehaviorChange], name: &str) -> Vec<BehaviorChange> {
    changes
        .iter()
        .cloned()
        .map(|mut change| {
            if change.name == name {
                change.done = true;
            }
            change
        })
        .collect()
}

/// Fraction of steps done, rounded to two decimals.
///
/// An empty list reports `0.0` instead of dividing by zero.
pub fn progress(changes: &[BehaviorChange]) -> f32 {
    if changes.is_empty() {
        return 0.0;
    }

    let done = changes.iter().filter(|change| change.done).count();
    let ratio = done as f64 / changes.len() as f64;

    // Round in the wider type, then narrow once: the returned f32 is the
    // nearest value to the two-decimal result.
    ((ratio * 100.0).round() / 100.0) as f32
}

/// One-line progress summary, e.g. `5 change(s), 2 done (40%)`.
pub fn summary(changes: &[BehaviorChange]) -> String {
    let total = changes.len();
    let done = changes.iter().filter(|change| change.done).count();
    let percent = if total == 0 {
        0
    } else {
        ((done as f64 / total as f64) * 100.0).round() as u32
    };

    format!("{} change(s), {} done ({}%)", total, done, percent)
}

/// Parse a checklist of `[x] 33 POST_NOTIFICATIONS` lines.
///
/// Both `[x]` and `[X]` mean done, `[ ]` means pending, and any other marker,
/// missing name, or non-numeric API level is skipped. The description is left
/// empty because a checklist line carries only the API level and name.
pub fn parse_checklist(text: &str) -> Vec<BehaviorChange> {
    let mut changes = Vec::new();

    for raw in text.lines() {
        let line = raw.trim();
        let Some(rest) = line.strip_prefix('[') else {
            continue;
        };
        let Some((marker, rest)) = rest.split_once(']') else {
            continue;
        };
        let done = match marker {
            "x" | "X" => true,
            " " => false,
            _ => continue,
        };

        let mut fields = rest.split_whitespace();
        let Some(api_text) = fields.next() else {
            continue;
        };
        let Ok(api) = api_text.parse::<u32>() else {
            continue;
        };
        let name = fields.collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            continue;
        }

        changes.push(BehaviorChange {
            api,
            name,
            description: String::new(),
            done,
        });
    }

    sort_changes(&mut changes);
    changes
}

/// Keep the catalog and parsed checklists in the same stable order.
fn sort_changes(changes: &mut [BehaviorChange]) {
    changes.sort_by(|a, b| {
        a.api
            .cmp(&b.api)
            .then_with(|| a.name.cmp(&b.name))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(api: u32, name: &str, done: bool) -> BehaviorChange {
        BehaviorChange {
            api,
            name: name.to_string(),
            description: String::new(),
            done,
        }
    }

    #[test]
    fn known_changes_are_sorted_and_non_empty() {
        let changes = known_changes();

        assert!(!changes.is_empty());
        assert!(changes.windows(2).all(|pair| {
            (pair[0].api, &pair[0].name) <= (pair[1].api, &pair[1].name)
        }));
        for api in [30, 31, 33, 34, 35] {
            assert!(
                changes.iter().any(|change| change.api == api),
                "missing API {api}"
            );
        }
    }

    #[test]
    fn changes_between_excludes_from_and_includes_to() {
        let known = vec![
            sample(30, "old", false),
            sample(31, "middle", false),
            sample(33, "target", false),
            sample(35, "newer", false),
        ];

        let between = changes_between(30, 33, &known);
        let apis: Vec<u32> = between.iter().map(|change| change.api).collect();

        assert_eq!(apis, vec![31, 33]);
        assert!(changes_between(33, 30, &known).is_empty());
    }

    #[test]
    fn mark_done_marks_only_the_named_step() {
        let changes = vec![sample(33, "A", false), sample(34, "B", false)];

        let marked = mark_done(&changes, "B");

        assert!(!marked[0].done);
        assert!(marked[1].done);
        // The original slice is not mutated.
        assert!(!changes[1].done);
    }

    #[test]
    fn progress_rounds_to_two_decimals() {
        let mut changes = vec![
            sample(30, "a", false),
            sample(31, "b", false),
            sample(33, "c", false),
        ];

        changes[0].done = true;
        assert!((progress(&changes) - 0.33).abs() < 1e-6);

        changes[1].done = true;
        assert!((progress(&changes) - 0.67).abs() < 1e-6);
    }

    #[test]
    fn progress_empty_is_zero() {
        assert_eq!(progress(&[]), 0.0);
    }

    #[test]
    fn summary_reports_counts_and_percentage() {
        let mut changes = Vec::new();
        for api in 0..5 {
            changes.push(sample(api, "step", false));
        }
        changes[0].done = true;
        changes[3].done = true;

        assert_eq!(summary(&changes), "5 change(s), 2 done (40%)");
        assert_eq!(summary(&[]), "0 change(s), 0 done (0%)");
    }

    #[test]
    fn parse_checklist_reads_done_and_undone_lines() {
        let parsed = parse_checklist("[ ] 34 FGS types\n[x] 33 POST_NOTIFICATIONS\n");

        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].api, 33);
        assert_eq!(parsed[0].name, "POST_NOTIFICATIONS");
        assert!(parsed[0].done);
        assert_eq!(parsed[0].description, "");
        assert_eq!(parsed[1].api, 34);
        assert_eq!(parsed[1].name, "FGS types");
        assert!(!parsed[1].done);
    }

    #[test]
    fn parse_checklist_skips_invalid_lines() {
        let parsed = parse_checklist(
            "not a checklist line\n[?] 33 unknown marker\n[x] nope missing api\n[x] 34\n",
        );

        assert!(parsed.is_empty());
    }
}
