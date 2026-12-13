//! Named breakpoint groups for the debugger.
//!
//! A group is a named set of breakpoint ids that can be enabled or disabled as
//! a unit. Disabling a group suppresses only its members: a breakpoint that is
//! not in any group still stops, so muting a noisy subsystem never silently
//! disables the rest of the session.

/// One named breakpoint group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub enabled: bool,
    pub members: Vec<u32>,
}

/// Parse group declarations, one per line.
///
/// Accepted forms are `group <name> <ids>` and `group <name> disabled <ids>`,
/// where ids are comma separated. A group is enabled unless it says
/// `disabled`. Ids are sorted per declaration and the result is sorted by
/// name, so the debugger list is stable regardless of file order.
pub fn parse(text: &str) -> Vec<Group> {
    let mut groups = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut words = line.split_whitespace();
        if words.next() != Some("group") {
            // Why: tolerate unrelated directives in the same file instead of
            // failing the whole parse.
            continue;
        }
        let Some(name) = words.next() else {
            // A group without a name cannot be addressed later.
            continue;
        };
        let mut enabled = true;
        let mut members = Vec::new();
        for word in words {
            if word == "disabled" {
                enabled = false;
            } else {
                // Ids may be written as `1, 2` or `1,2`; empty pieces from a
                // trailing comma simply fail to parse and are skipped.
                for piece in word.split(',') {
                    if let Ok(id) = piece.parse::<u32>() {
                        members.push(id);
                    }
                }
            }
        }
        // Why: a group is a set of breakpoints, so a repeated id must not make
        // the same breakpoint appear twice.
        members.sort_unstable();
        members.dedup();
        groups.push(Group {
            name: name.to_string(),
            enabled,
            members,
        });
    }
    // Why: duplicate declarations are kept; the stable sort preserves file
    // order among them, and `members` unions them.
    groups.sort_by(|a, b| a.name.cmp(&b.name));
    groups
}

/// Whether execution should stop at `breakpoint`.
///
/// A breakpoint outside every group always fires; only membership in a
/// disabled group suppresses it. Why: groups are an opt-in filter, so an id
/// nobody grouped must never be swallowed.
pub fn should_stop(groups: &[Group], breakpoint: u32) -> bool {
    !groups
        .iter()
        .any(|group| !group.enabled && group.members.contains(&breakpoint))
}

/// Flip `enabled` for every group named `name`, leaving the others untouched.
///
/// Duplicate declarations are all flipped, following the same rule as
/// breakpoint toggles: no arbitrary one is chosen.
pub fn toggle(groups: &[Group], name: &str) -> Vec<Group> {
    groups
        .iter()
        .map(|group| {
            let mut toggled = group.clone();
            if toggled.name == name {
                toggled.enabled = !toggled.enabled;
            }
            toggled
        })
        .collect()
}

/// Sorted, de-duplicated member ids of every group named `name`.
///
/// A group may be declared more than once, so this is the union rather than
/// the members of the first match.
pub fn members(groups: &[Group], name: &str) -> Vec<u32> {
    let mut ids: Vec<u32> = groups
        .iter()
        .filter(|group| group.name == name)
        .flat_map(|group| group.members.iter().copied())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// One-line count for the groups panel, e.g.
/// `2 group(s): 1 enabled, 3 member(s)`.
///
/// Members are counted once even when a breakpoint appears in several groups;
/// otherwise overlapping groups would inflate the number.
pub fn summary(groups: &[Group]) -> String {
    let enabled = groups.iter().filter(|group| group.enabled).count();
    let mut unique: Vec<u32> = groups
        .iter()
        .flat_map(|group| group.members.iter().copied())
        .collect();
    unique.sort_unstable();
    unique.dedup();
    format!(
        "{} group(s): {} enabled, {} member(s)",
        groups.len(),
        enabled,
        unique.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(name: &str, enabled: bool, members: &[u32]) -> Group {
        Group {
            name: name.to_string(),
            enabled,
            members: members.to_vec(),
        }
    }

    #[test]
    fn parse_two_sorted() {
        let groups = parse("group ui 3, 1\ngroup network 2");
        assert_eq!(
            groups,
            vec![group("network", true, &[2]), group("ui", true, &[1, 3])]
        );
    }

    #[test]
    fn parse_disabled() {
        let groups = parse("group network disabled 1, 2");
        assert_eq!(groups, vec![group("network", false, &[1, 2])]);
    }

    #[test]
    fn parse_duplicate_group_union() {
        let groups = parse("group network disabled 2\ngroup network 1\ngroup network 2");
        // Each line stays its own declaration; the name addresses the union.
        assert_eq!(groups.len(), 3);
        assert_eq!(members(&groups, "network"), vec![1, 2]);
    }

    #[test]
    fn should_stop_in_enabled() {
        let groups = vec![group("ui", true, &[3])];
        assert!(should_stop(&groups, 3));
    }

    #[test]
    fn should_stop_outside_groups() {
        let groups = vec![group("ui", false, &[3])];
        assert!(should_stop(&groups, 9));
    }

    #[test]
    fn should_stop_in_disabled_is_false() {
        let groups = vec![group("ui", false, &[3])];
        assert!(!should_stop(&groups, 3));
    }

    #[test]
    fn toggle_flips_only_named() {
        let groups = vec![group("network", false, &[1]), group("ui", true, &[2])];
        let toggled = toggle(&groups, "network");
        assert!(toggled[0].enabled);
        assert_eq!(toggled[1], groups[1]);
        // Toggling back restores the original state.
        assert_eq!(toggle(&toggled, "network"), groups);
        // Unknown names leave the list unchanged.
        assert_eq!(toggle(&groups, "other"), groups);
    }

    #[test]
    fn members_unions_repeats() {
        let groups = vec![
            group("network", false, &[2, 1]),
            group("network", true, &[2, 3]),
            group("ui", true, &[9]),
        ];
        assert_eq!(members(&groups, "network"), vec![1, 2, 3]);
        assert_eq!(members(&groups, "ui"), vec![9]);
        assert!(members(&groups, "missing").is_empty());
    }

    #[test]
    fn summary_counts() {
        let groups = vec![group("network", false, &[1, 2]), group("ui", true, &[2, 3])];
        assert_eq!(summary(&groups), "2 group(s): 1 enabled, 3 member(s)");
    }

    #[test]
    fn empty() {
        assert!(parse("").is_empty());
        assert!(should_stop(&[], 1));
        assert!(toggle(&[], "ui").is_empty());
        assert!(members(&[], "ui").is_empty());
        assert_eq!(summary(&[]), "0 group(s): 0 enabled, 0 member(s)");
    }
}
