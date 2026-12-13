//! Dependent breakpoints.
//!
//! A dependent breakpoint must not stop the first time it is reached: it only
//! arms once the breakpoint it depends on has fired. This keeps a breakpoint
//! placed in a helper from stopping on the many earlier calls that run before
//! the interesting one, without the user having to toggle it by hand.
//!
//! Text form, one breakpoint per line:
//!
//! ```text
//! 1 depends on 2
//! 3
//! ```
//!
//! A line without `depends on` is a plain breakpoint, armed from the start.

/// One breakpoint in the debugger list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Breakpoint {
    pub id: u32,
    pub armed: bool,
    pub depends_on: Option<u32>,
}

/// Parse the text form into breakpoints sorted by id.
///
/// Why dependent breakpoints start disarmed: their whole point is to wait for
/// the prerequisite hit, so starting armed would defeat it.
pub fn parse(text: &str) -> Vec<Breakpoint> {
    let mut breakpoints: Vec<Breakpoint> = text
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let id: u32 = fields.first()?.parse().ok()?;
            let depends_on = match fields.as_slice() {
                [_, "depends", "on", dependency] => dependency.parse().ok(),
                _ => None,
            };
            Some(Breakpoint {
                id,
                armed: depends_on.is_none(),
                depends_on,
            })
        })
        .collect();
    breakpoints.sort_by_key(|breakpoint| breakpoint.id);
    breakpoints
}

/// Arm plain breakpoints and disarm dependent ones.
///
/// Why: a fresh run must not leave a dependent breakpoint armed from an
/// earlier run, otherwise it would stop before its prerequisite fires.
pub fn arm_all(breakpoints: &[Breakpoint]) -> Vec<Breakpoint> {
    breakpoints
        .iter()
        .map(|breakpoint| {
            let mut armed = breakpoint.clone();
            armed.armed = armed.depends_on.is_none();
            armed
        })
        .collect()
}

/// Arm the breakpoints that depend on `id`, after it fired.
///
/// Only dependents of the hit change; everything else keeps its state so an
/// unrelated hit cannot perturb the rest of the list.
pub fn on_hit(breakpoints: &[Breakpoint], id: u32) -> Vec<Breakpoint> {
    breakpoints
        .iter()
        .map(|breakpoint| {
            let mut after = breakpoint.clone();
            if after.depends_on == Some(id) {
                after.armed = true;
            }
            after
        })
        .collect()
}

/// True when breakpoint `id` is present and armed.
pub fn should_stop(breakpoints: &[Breakpoint], id: u32) -> bool {
    breakpoints
        .iter()
        .find(|breakpoint| breakpoint.id == id)
        .is_some_and(|breakpoint| breakpoint.armed)
}

/// One-line count for the breakpoints list, e.g.
/// `3 breakpoint(s), 1 dependent, 2 armed`.
pub fn summary(breakpoints: &[Breakpoint]) -> String {
    let dependent = breakpoints
        .iter()
        .filter(|breakpoint| breakpoint.depends_on.is_some())
        .count();
    let armed = breakpoints
        .iter()
        .filter(|breakpoint| breakpoint.armed)
        .count();
    format!(
        "{} breakpoint(s), {} dependent, {} armed",
        breakpoints.len(),
        dependent,
        armed
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bp(id: u32, armed: bool, depends_on: Option<u32>) -> Breakpoint {
        Breakpoint {
            id,
            armed,
            depends_on,
        }
    }

    #[test]
    fn parses_two_with_dependency() {
        let parsed = parse("3\n1 depends on 2\n");
        assert_eq!(
            parsed,
            vec![bp(1, false, Some(2)), bp(3, true, None)]
        );
    }

    #[test]
    fn arm_all_arms_only_independent() {
        let all = arm_all(&[bp(1, true, Some(2)), bp(2, false, None)]);
        assert_eq!(all, vec![bp(1, false, Some(2)), bp(2, true, None)]);
    }

    #[test]
    fn on_hit_arms_dependent() {
        let after = on_hit(&[bp(1, false, Some(2)), bp(2, true, None)], 2);
        assert_eq!(after, vec![bp(1, true, Some(2)), bp(2, true, None)]);
    }

    #[test]
    fn on_hit_unrelated_leaves_list_unchanged() {
        let before = vec![bp(1, false, Some(2)), bp(2, true, None)];
        assert_eq!(on_hit(&before, 9), before);
    }

    #[test]
    fn should_stop_only_when_armed() {
        assert!(should_stop(&[bp(1, true, None)], 1));
        assert!(!should_stop(&[bp(1, false, Some(2))], 1));
        assert!(!should_stop(&[], 1));
    }

    #[test]
    fn summary_counts_dependent_and_armed() {
        let all = vec![bp(1, false, Some(2)), bp(2, true, None), bp(3, true, None)];
        assert_eq!(summary(&all), "3 breakpoint(s), 1 dependent, 2 armed");
    }

    #[test]
    fn empty_input_stays_empty() {
        assert_eq!(parse(""), Vec::new());
        assert_eq!(arm_all(&[]), Vec::new());
        assert_eq!(on_hit(&[], 1), Vec::new());
        assert!(!should_stop(&[], 1));
        assert_eq!(summary(&[]), "0 breakpoint(s), 0 dependent, 0 armed");
    }
}
