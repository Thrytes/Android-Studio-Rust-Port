//! Object labels for live debugger instances.
//!
//! A label is a human name attached to a live object, keyed by the object id
//! the runtime assigns. References are separate handles to the same instance,
//! so identity is decided by id alone: two references with the same id are the
//! same object, and a label saved through one reference is visible through the
//! other.
//!
//! Labels arrive as `object <id> = <label>` lines. Later lines win, which lets
//! a user relabel an object without removing the earlier entry.

/// One label attached to a live object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub object_id: u64,
    pub label: String,
}

/// Parse `object 123 = userCache` lines.
///
/// Blank and malformed lines are skipped. The result is sorted by object id
/// and holds one entry per id: when an id is labelled twice the last line wins.
pub fn parse(text: &str) -> Vec<Label> {
    let mut labels: Vec<Label> = Vec::new();
    for line in text.lines() {
        let label = match parse_line(line) {
            Some(label) => label,
            None => continue,
        };
        // Relabeling replaces in place so ordering stays stable until the
        // final sort; a second entry for the same id would be ambiguous.
        match labels
            .iter_mut()
            .find(|existing| existing.object_id == label.object_id)
        {
            Some(existing) => *existing = label,
            None => labels.push(label),
        }
    }
    labels.sort_by_key(|label| label.object_id);
    labels
}

fn parse_line(line: &str) -> Option<Label> {
    let line = line.trim();
    let rest = line.strip_prefix("object")?;
    // The keyword must be a whole word: `object123` is not a declaration.
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let (id_text, label_text) = rest.trim_start().split_once('=')?;
    let object_id = id_text.trim().parse::<u64>().ok()?;
    let label = label_text.trim();
    if label.is_empty() {
        // An empty label would render as `123 ()`, which reads worse than
        // treating the object as unlabeled.
        return None;
    }
    Some(Label {
        object_id,
        label: label.to_string(),
    })
}

/// Label of `object_id`, if the object has one.
pub fn label_for<'a>(labels: &'a [Label], object_id: u64) -> Option<&'a str> {
    labels
        .iter()
        .find(|label| label.object_id == object_id)
        .map(|label| label.label.as_str())
}

/// True when both ids refer to the same live instance.
///
/// The runtime keeps one id per instance, so two references to one object
/// share the id and compare equal even when the handles differ.
pub fn same_instance(id_a: u64, id_b: u64) -> bool {
    id_a == id_b
}

/// Display an object as `123 (userCache)`, or `123 (unlabeled)` without a label.
pub fn recognize(labels: &[Label], object_id: u64) -> String {
    match label_for(labels, object_id) {
        Some(label) => format!("{} ({})", object_id, label),
        None => format!("{} (unlabeled)", object_id),
    }
}

/// One-line overview, e.g. `2 label(s): 123 userCache, 456 session`.
pub fn summary(labels: &[Label]) -> String {
    if labels.is_empty() {
        // No trailing colon when there is nothing to list.
        return "0 label(s)".to_string();
    }
    let entries: Vec<String> = labels
        .iter()
        .map(|label| format!("{} {}", label.object_id, label.label))
        .collect();
    format!("{} label(s): {}", labels.len(), entries.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "object 456 = session\nobject 123 = userCache";

    #[test]
    fn parse_two_sorted() {
        assert_eq!(
            parse(TEXT),
            vec![
                Label {
                    object_id: 123,
                    label: "userCache".to_string(),
                },
                Label {
                    object_id: 456,
                    label: "session".to_string(),
                },
            ]
        );
    }

    #[test]
    fn parse_dedupe_last_wins() {
        let labels = parse("object 123 = old\nobject 123 = userCache");
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].label, "userCache");
    }

    #[test]
    fn parse_skips_malformed_lines() {
        let labels = parse("not a label\nobject x = broken\nobject 7 =\nobject 7 = cache");
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].object_id, 7);
        assert_eq!(labels[0].label, "cache");
    }

    #[test]
    fn label_found_and_missing() {
        let labels = parse(TEXT);
        assert_eq!(label_for(&labels, 123), Some("userCache"));
        assert_eq!(label_for(&labels, 999), None);
    }

    #[test]
    fn same_instance_compares_ids() {
        assert!(same_instance(123, 123));
        assert!(!same_instance(123, 456));
    }

    #[test]
    fn recognize_labeled_and_unlabeled() {
        let labels = parse(TEXT);
        assert_eq!(recognize(&labels, 123), "123 (userCache)");
        assert_eq!(recognize(&labels, 999), "999 (unlabeled)");
    }

    #[test]
    fn summary_lists_labels() {
        assert_eq!(
            summary(&parse(TEXT)),
            "2 label(s): 123 userCache, 456 session"
        );
    }

    #[test]
    fn empty_input() {
        let labels = parse("");
        assert!(labels.is_empty());
        assert_eq!(label_for(&labels, 1), None);
        assert_eq!(recognize(&labels, 1), "1 (unlabeled)");
        assert_eq!(summary(&labels), "0 label(s)");
    }
}
