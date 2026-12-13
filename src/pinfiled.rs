//! Variables list with pinned fields.
//!
//! A pinned field is one the user wants to keep visible: the next time its
//! type is expanded, it is listed above unrelated members. Everything here is
//! std-only and self-contained so the module can be compiled as its own crate.

/// One variable entry. `pinned` is set only when the source line says so.
pub struct Variable {
    pub name: String,
    pub ty: String,
    pub pinned: bool,
}

/// Parse `name: Type` lines, optionally suffixed with `pinned`.
///
/// The result is sorted by name so callers always see a stable list.
pub fn parse(text: &str) -> Vec<Variable> {
    let mut vars: Vec<Variable> = text
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() {
                return None;
            }
            let (name, rest) = line.split_once(':')?;
            let rest = rest.trim();
            // `pinned` is its own trailing word, so strip it before the type.
            let (ty, pinned) = match rest.strip_suffix(" pinned") {
                Some(ty) => (ty, true),
                None => (rest, false),
            };
            Some(Variable {
                name: name.trim().to_string(),
                ty: ty.trim().to_string(),
                pinned,
            })
        })
        .collect();
    vars.sort_by(|a, b| a.name.cmp(&b.name));
    vars
}

/// Toggle the pin flag of the variable called `name`.
///
/// Returns a fresh list; unknown names are left untouched so callers can pin
/// optimistically without checking membership first.
pub fn pin(vars: &[Variable], name: &str) -> Vec<Variable> {
    vars.iter()
        .map(|v| Variable {
            name: v.name.clone(),
            ty: v.ty.clone(),
            pinned: if v.name == name { !v.pinned } else { v.pinned },
        })
        .collect()
}

/// Pinned variables first, then the rest; each group sorted by name.
pub fn order<'a>(vars: &'a [Variable]) -> Vec<&'a Variable> {
    let mut out: Vec<&Variable> = vars.iter().collect();
    // `b.pinned.cmp(&a.pinned)` puts true before false, i.e. pinned rows first.
    out.sort_by(|a, b| b.pinned.cmp(&a.pinned).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Variables of `ty`, kept in `order()` so a pinned field stays on top.
pub fn for_type<'a>(vars: &'a [Variable], ty: &str) -> Vec<&'a Variable> {
    order(vars).into_iter().filter(|v| v.ty == ty).collect()
}

/// One-line count, e.g. `4 variable(s), 1 pinned`.
pub fn summary(vars: &[Variable]) -> String {
    let pinned = vars.iter().filter(|v| v.pinned).count();
    format!("{} variable(s), {} pinned", vars.len(), pinned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Variable> {
        parse("name: String pinned\ncount: Int")
    }

    #[test]
    fn parse_two_sorted() {
        let vars = sample();
        let names: Vec<&str> = vars.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["count", "name"]);
        assert_eq!(vars[0].ty, "Int");
        assert!(!vars[0].pinned);
        assert_eq!(vars[1].ty, "String");
        assert!(vars[1].pinned);
    }

    #[test]
    fn pin_toggles_on_and_off() {
        let vars = sample();
        let pinned = pin(&vars, "count");
        assert!(pinned.iter().find(|v| v.name == "count").unwrap().pinned);
        let unpinned = pin(&pinned, "count");
        assert!(!unpinned.iter().find(|v| v.name == "count").unwrap().pinned);
        // the input list is never mutated
        assert!(!vars.iter().find(|v| v.name == "count").unwrap().pinned);
    }

    #[test]
    fn order_pinned_first() {
        let vars = sample();
        let ordered: Vec<&str> = order(&vars).iter().map(|v| v.name.as_str()).collect();
        assert_eq!(ordered, ["name", "count"]);
    }

    #[test]
    fn for_type_filters_and_keeps_pinned_top() {
        let vars = parse("a: Int\nb: Int pinned\nc: String");
        let ints: Vec<&str> = for_type(&vars, "Int")
            .iter()
            .map(|v| v.name.as_str())
            .collect();
        assert_eq!(ints, ["b", "a"]);
        assert!(for_type(&vars, "Missing").is_empty());
    }

    #[test]
    fn summary_counts() {
        assert_eq!(summary(&sample()), "2 variable(s), 1 pinned");
    }

    #[test]
    fn empty() {
        assert!(parse("").is_empty());
        assert!(order(&[]).is_empty());
        assert!(for_type(&[], "Int").is_empty());
        assert_eq!(summary(&[]), "0 variable(s), 0 pinned");
    }
}
