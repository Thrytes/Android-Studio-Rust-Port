//! Jump to the current execution point.
//!
//! While a debugger is suspended the user can browse other files. "Jump to
//! execution point" brings the editor back to the suspended instruction, or
//! says nothing changed when the user is already there. Locations are rendered
//! as `path:line:column` and lines are 1-based.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Point {
    pub path: String,
    pub line: usize,
    pub column: usize,
}

/// Parse `Main.kt:12:5`, `app/Main.kt:12` or `C:\src\Main.kt:12:5`.
///
/// The column is optional. Windows drive colons are part of the path, so the
/// numeric segments are read from the right.
pub fn parse(text: &str) -> Option<Point> {
    let text = text.trim();
    let (head, tail) = text.rsplit_once(':')?;
    let tail: usize = tail.parse().ok()?;

    let (path, line, column) = match head.rsplit_once(':') {
        None => (head, tail, 1),
        Some((path, line)) => match line.parse::<usize>() {
            // `path:line:column` only when the middle segment is numeric and
            // the path is non-empty.
            Ok(line) if !path.is_empty() => (path, line, tail),
            // A drive letter (`C:`) is a path colon, not a line number.
            Ok(_) => return None,
            Err(_) => (head, tail, 1),
        },
    };

    // A zero line or column is not a real 1-based location.
    if path.is_empty() || line == 0 || column == 0 {
        return None;
    }
    Some(Point {
        path: path.to_string(),
        line,
        column,
    })
}

/// Render a point as `Main.kt:12:5`.
pub fn format(point: &Point) -> String {
    format!("{}:{}:{}", point.path, point.line, point.column)
}

/// Whether two points name the same instruction.
pub fn same(a: &Point, b: &Point) -> bool {
    a.path == b.path && a.line == b.line && a.column == b.column
}

/// Return the editor to the suspended instruction.
///
/// `browsed` is where the editor is now, `suspended` is where the debugger
/// stopped. The message tells the caller whether a jump actually happened.
pub fn jump(browsed: &Point, suspended: &Point) -> (&'static str, Point) {
    let message = if same(browsed, suspended) {
        "already at the execution point"
    } else {
        "back to the suspended instruction"
    };
    (message, suspended.clone())
}

/// One-line label for the suspended location, e.g. `Main.kt:12:5 suspended`.
pub fn summary(point: &Point) -> String {
    format!("{} suspended", format(point))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(path: &str, line: usize, column: usize) -> Point {
        Point {
            path: path.to_string(),
            line,
            column,
        }
    }

    #[test]
    fn parse_with_column() {
        assert_eq!(parse("Main.kt:12:5"), Some(point("Main.kt", 12, 5)));
    }

    #[test]
    fn parse_without_column_defaults_to_first_column() {
        assert_eq!(parse("app/Main.kt:12"), Some(point("app/Main.kt", 12, 1)));
    }

    #[test]
    fn parse_handles_windows_drive_colons() {
        assert_eq!(
            parse(r"C:\src\Main.kt:12:5"),
            Some(point(r"C:\src\Main.kt", 12, 5))
        );
        assert_eq!(
            parse(r"C:\src\Main.kt:12"),
            Some(point(r"C:\src\Main.kt", 12, 1))
        );
    }

    #[test]
    fn parse_rejects_missing_or_invalid_location() {
        assert_eq!(parse("Main.kt"), None);
        assert_eq!(parse("Main.kt:notanumber"), None);
        assert_eq!(parse("Main.kt:0:5"), None);
        assert_eq!(parse("Main.kt:12:0"), None);
    }

    #[test]
    fn format_includes_column() {
        assert_eq!(format(&point("Main.kt", 12, 5)), "Main.kt:12:5");
    }

    #[test]
    fn same_compares_every_field() {
        assert!(same(&point("Main.kt", 12, 5), &point("Main.kt", 12, 5)));
        assert!(!same(&point("Main.kt", 12, 5), &point("Main.kt", 12, 6)));
        assert!(!same(&point("Main.kt", 12, 5), &point("Other.kt", 12, 5)));
    }

    #[test]
    fn jump_returns_to_suspended_instruction() {
        let browsed = point("Elsewhere.kt", 3, 1);
        let suspended = point("Main.kt", 12, 5);

        let (message, target) = jump(&browsed, &suspended);

        assert_eq!(message, "back to the suspended instruction");
        assert_eq!(target, suspended);
    }

    #[test]
    fn jump_reports_when_already_there() {
        let suspended = point("Main.kt", 12, 5);

        let (message, target) = jump(&suspended, &suspended);

        assert_eq!(message, "already at the execution point");
        assert_eq!(target, suspended);
    }

    #[test]
    fn summary_names_the_suspended_location() {
        assert_eq!(summary(&point("Main.kt", 12, 5)), "Main.kt:12:5 suspended");
    }

    #[test]
    fn empty_text_has_no_point() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("   "), None);
    }
}
