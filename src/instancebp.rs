//! Instance-filtered breakpoints.
//!
//! A breakpoint can be bound to one live app instance (one running process) so
//! the debugger only stops in that instance and ignores the others. This module
//! parses the instance and breakpoint listings and answers which instances a
//! request would stop on, without doing any I/O itself.

/// One live app instance as reported by the debugger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    pub id: u64,
    pub class: String,
}

/// Parse instance lines `123 com.app.Main`.
///
/// Malformed lines are skipped rather than failing the whole listing: the
/// debugger output may contain headers or blank lines between entries.
pub fn parse_instances(text: &str) -> Vec<Instance> {
    let mut instances: Vec<Instance> = text
        .lines()
        .filter_map(|line| {
            // Why: split at the first whitespace only, so a class name that
            // contains spaces stays intact.
            let (id, class) = line.trim().split_once(char::is_whitespace)?;
            let id = id.parse().ok()?;
            let class = class.trim();
            if class.is_empty() {
                return None;
            }
            Some(Instance {
                id,
                class: class.to_string(),
            })
        })
        .collect();
    // Why: the debugger prints instances in attach order, but callers look
    // them up by id, so a stable order by id is the useful one.
    instances.sort_by_key(|instance| instance.id);
    instances
}

/// Parse breakpoint lines `1 instance=123` or `2` (no filter).
///
/// Only the `instance=` attribute is understood; an unknown or unparsable
/// attribute leaves the breakpoint unbound instead of dropping it.
pub fn parse_breakpoints(text: &str) -> Vec<(u32, Option<u64>)> {
    let mut breakpoints: Vec<(u32, Option<u64>)> = text
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let id = parts.next()?.parse().ok()?;
            let bound = parts.find_map(|part| {
                let value = part.strip_prefix("instance=")?;
                value.parse().ok()
            });
            Some((id, bound))
        })
        .collect();
    breakpoints.sort_by_key(|(id, _)| *id);
    breakpoints
}

/// Debugger command that binds the next breakpoint to `instance`.
pub fn filter_request(instance: &Instance) -> String {
    format!("breakpoint instance {}", instance.id)
}

/// Decide whether a stop on `instance_id` is reported for a breakpoint.
///
/// An unbound breakpoint (`None`) stops on every instance; a bound one stops
/// only on the instance it was bound to.
pub fn stops(instance_id: u64, bound: Option<u64>) -> bool {
    bound.is_none_or(|bound| bound == instance_id)
}

/// One-line binding state for the breakpoints list, e.g.
/// `2 instance(s), bound to 123`.
pub fn summary(instances: &[Instance], bound: Option<u64>) -> String {
    let count = instances.len();
    match bound {
        Some(id) => format!("{count} instance(s), bound to {id}"),
        None => format!("{count} instance(s), not bound"),
    }
}

/// Instances that would actually stop for this breakpoint binding.
pub fn matches(instances: &[Instance], bound: Option<u64>) -> Vec<&Instance> {
    instances
        .iter()
        .filter(|instance| stops(instance.id, bound))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instance(id: u64, class: &str) -> Instance {
        Instance {
            id,
            class: class.to_string(),
        }
    }

    #[test]
    fn parses_instances_sorted_by_id() {
        let text = "200 com.app.Second\n\n100 com.app.Main\n";
        let instances = parse_instances(text);
        assert_eq!(
            instances,
            vec![
                instance(100, "com.app.Main"),
                instance(200, "com.app.Second")
            ]
        );
    }

    #[test]
    fn skips_malformed_instance_lines() {
        let text = "123 com.app.Main\nheader\n456\n789 com.app.Other";
        let instances = parse_instances(text);
        assert_eq!(instances.len(), 2);
        assert_eq!(instances[0].id, 123);
        assert_eq!(instances[1].id, 789);
    }

    #[test]
    fn parses_breakpoints() {
        let text = "2\n1 instance=123\n";
        assert_eq!(parse_breakpoints(text), vec![(1, Some(123)), (2, None)]);
    }

    #[test]
    fn parses_breakpoints_with_unknown_attribute() {
        // Why: an attribute we do not understand must not hide the breakpoint.
        assert_eq!(parse_breakpoints("5 instance=abc"), vec![(5, None)]);
    }

    #[test]
    fn formats_filter_request() {
        assert_eq!(
            filter_request(&instance(123, "com.app.Main")),
            "breakpoint instance 123"
        );
    }

    #[test]
    fn stops_on_bound_instance() {
        assert!(stops(123, Some(123)));
        assert!(!stops(124, Some(123)));
    }

    #[test]
    fn stops_on_every_instance_when_unbound() {
        assert!(stops(1, None));
        assert!(stops(999, None));
    }

    #[test]
    fn matches_only_bound_instance() {
        let instances = vec![instance(1, "a.Main"), instance(2, "b.Main")];
        let ids: Vec<u64> = matches(&instances, Some(2))
            .into_iter()
            .map(|instance| instance.id)
            .collect();
        assert_eq!(ids, vec![2]);
    }

    #[test]
    fn matches_all_when_unbound() {
        let instances = vec![instance(1, "a.Main"), instance(2, "b.Main")];
        let ids: Vec<u64> = matches(&instances, None)
            .into_iter()
            .map(|instance| instance.id)
            .collect();
        assert_eq!(ids, vec![1, 2]);
    }

    #[test]
    fn summarises_binding_state() {
        let instances = vec![instance(1, "a.Main"), instance(2, "b.Main")];
        assert_eq!(
            summary(&instances, Some(123)),
            "2 instance(s), bound to 123"
        );
        assert_eq!(summary(&instances, None), "2 instance(s), not bound");
    }

    #[test]
    fn handles_empty_input() {
        assert!(parse_instances("").is_empty());
        assert!(parse_breakpoints("").is_empty());
        assert!(matches(&[], None).is_empty());
        assert_eq!(summary(&[], None), "0 instance(s), not bound");
    }
}
