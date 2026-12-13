//! Class prepare breakpoints for the debugger.
//!
//! A class prepare event fires when the VM has loaded and prepared a class,
//! before any of its methods can run. Stopping there lets the user inspect
//! static initializers and set method breakpoints on a class that is not yet
//! visible. The debugger event stream is line oriented, so this module parses
//! those lines into one state per class and answers the two questions the UI
//! asks: should we stop, and in what order were prepared classes first called.

/// Preparation state of one class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassState {
    pub name: String,
    pub prepared: bool,
}

/// Parse debugger event lines into per-class states, sorted by name.
///
/// Accepted lines are `prepare <class>` and `class <class> loaded`. A class can
/// appear more than once, so duplicates are merged; `prepared` wins because a
/// later non-prepared line must not undo an observed prepare event.
pub fn parse(text: &str) -> Vec<ClassState> {
    let mut states: Vec<ClassState> = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(kind) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };
        let prepared = match kind {
            "prepare" => true,
            "class" => parts.next() == Some("loaded"),
            // Unknown event kinds are not class preparation; ignoring them
            // keeps the parser tolerant of a mixed debugger log.
            _ => continue,
        };
        match states.iter_mut().find(|state| state.name == name) {
            Some(existing) => existing.prepared |= prepared,
            None => states.push(ClassState {
                name: name.to_string(),
                prepared,
            }),
        }
    }
    states.sort_by(|left, right| left.name.cmp(&right.name));
    states
}

/// Debugger request that subscribes to class prepare events.
pub fn prepare_request(class: &str) -> String {
    format!("ClassPrepareRequest {class}")
}

/// True when execution should stop for `breakpoint_class`.
///
/// Exact name match only: a breakpoint on `com.app.Foo` must not stop for
/// `com.app.FooBar`, and an unprepared class cannot stop yet.
pub fn should_stop(state: &ClassState, breakpoint_class: &str) -> bool {
    state.prepared && state.name == breakpoint_class
}

/// Calls to prepared classes, in the order they were invoked.
///
/// Calls to classes that were never prepared are dropped: without a prepare
/// event there is nothing the debugger could have stopped at.
pub fn first_invocation_order(states: &[ClassState], calls: &[String]) -> Vec<String> {
    let mut order = Vec::new();
    for call in calls {
        if states
            .iter()
            .any(|state| state.prepared && &state.name == call)
        {
            order.push(call.clone());
        }
    }
    order
}

/// One-line count for the class prepare list, e.g. `3 class(es), 2 prepared`.
pub fn summary(states: &[ClassState]) -> String {
    let prepared = states.iter().filter(|state| state.prepared).count();
    format!("{} class(es), {} prepared", states.len(), prepared)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(states: &[ClassState]) -> Vec<(&str, bool)> {
        states
            .iter()
            .map(|state| (state.name.as_str(), state.prepared))
            .collect()
    }

    #[test]
    fn parse_two_sorted() {
        let states = parse("class com.b loaded\nprepare com.a\n");
        assert_eq!(
            names(&states),
            vec![("com.a", true), ("com.b", true)]
        );
    }

    #[test]
    fn parse_dedupe_prepared_wins() {
        // The second line says the class is known but not prepared; the earlier
        // prepare event must survive the merge.
        let states = parse("prepare com.a\nclass com.a\nclass com.a loaded\nprepare com.a");
        assert_eq!(names(&states), vec![("com.a", true)]);
    }

    #[test]
    fn parse_empty_text() {
        assert!(parse("").is_empty());
    }

    #[test]
    fn request_text() {
        assert_eq!(
            prepare_request("com.app.Lazy"),
            "ClassPrepareRequest com.app.Lazy"
        );
    }

    #[test]
    fn should_stop_true_when_prepared_and_matching() {
        let state = ClassState {
            name: "com.app.Lazy".to_string(),
            prepared: true,
        };
        assert!(should_stop(&state, "com.app.Lazy"));
        // Prefixes are different classes.
        assert!(!should_stop(&state, "com.app.Laz"));
    }

    #[test]
    fn should_stop_false_when_not_prepared() {
        let state = ClassState {
            name: "com.app.Lazy".to_string(),
            prepared: false,
        };
        assert!(!should_stop(&state, "com.app.Lazy"));
    }

    #[test]
    fn first_invocation_order_filters_to_prepared() {
        let states = vec![
            ClassState {
                name: "com.a".to_string(),
                prepared: true,
            },
            ClassState {
                name: "com.b".to_string(),
                prepared: false,
            },
        ];
        let calls = vec![
            "com.b".to_string(),
            "com.a".to_string(),
            "com.c".to_string(),
        ];
        assert_eq!(first_invocation_order(&states, &calls), vec!["com.a"]);
    }

    #[test]
    fn summary_counts_prepared() {
        let states = parse("prepare com.a\nclass com.b loaded\nclass com.c\n");
        assert_eq!(summary(&states), "3 class(es), 2 prepared");
        assert_eq!(summary(&[]), "0 class(es), 0 prepared");
    }
}
