//! Copy Qualified Reference: build a shareable symbol name.
//!
//! Android Studio's Copy Reference action puts a name on the clipboard that
//! another developer can paste into chat, a bug report or a search box. The
//! exact separator depends on where it is pasted: `#` reads as a stack-trace
//! frame, `.` as source text, and a file path as a location. This module keeps
//! the parsing and formatting separate from the clipboard so it stays testable
//! without a GUI.

/// A symbol split into the parts a qualified reference needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub package: String,
    pub class: String,
    pub member: Option<String>,
}

/// Split `com.app.Main.onClick` into package `com.app`, class `Main` and member
/// `onClick`.
///
/// The class is the last segment that starts with an uppercase letter; anything
/// before it is the package and anything after it is the member. Doing it from
/// the right means nested classes (`com.app.Main.Inner`) resolve to the innermost
/// name instead of the outer one.
pub fn parse(text: &str) -> Option<Symbol> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let segments: Vec<&str> = text.split('.').collect();
    let class_index = segments.iter().rposition(|segment| {
        segment
            .chars()
            .next()
            .map(|c| c.is_uppercase())
            .unwrap_or(false)
    })?;
    let member = segments[class_index + 1..].join(".");
    Some(Symbol {
        package: segments[..class_index].join("."),
        class: segments[class_index].to_string(),
        member: if member.is_empty() {
            None
        } else {
            Some(member)
        },
    })
}

/// Check that a symbol looks like a real Java/Kotlin reference.
///
/// The string errors are shown to the user, so they name the broken part
/// instead of only saying "invalid".
pub fn validate(symbol: &Symbol) -> Result<(), String> {
    if !symbol
        .class
        .chars()
        .next()
        .map(|c| c.is_uppercase())
        .unwrap_or(false)
    {
        return Err("class must start with an uppercase letter".to_string());
    }
    if symbol.package.is_empty() {
        return Err("package must not be empty".to_string());
    }
    for segment in symbol.package.split('.') {
        if segment.is_empty() {
            return Err("package must not contain empty segments".to_string());
        }
        if segment
            .chars()
            .next()
            .map(|c| c.is_uppercase())
            .unwrap_or(false)
        {
            return Err(format!("package segment `{segment}` must be lowercase"));
        }
        if !segment.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return Err(format!(
                "package segment `{segment}` has invalid characters"
            ));
        }
    }
    if let Some(member) = &symbol.member {
        if member.is_empty() {
            return Err("member must not be empty".to_string());
        }
    }
    Ok(())
}

/// Format the symbol for sharing.
///
/// `hash` matches stack traces, `dot` matches source text and `path` matches a
/// file location. Unknown styles fall back to `hash` because that is the form
/// most tools accept when they parse it back.
pub fn qualified(symbol: &Symbol, style: &str) -> String {
    match style {
        "dot" => match &symbol.member {
            Some(member) => format!("{}.{}", type_name(symbol), member),
            None => type_name(symbol),
        },
        "path" => {
            let class = format!("{}.kt", symbol.class);
            if symbol.package.is_empty() {
                class
            } else {
                format!("{}/{}", symbol.package.replace('.', "/"), class)
            }
        }
        _ => match &symbol.member {
            Some(member) => format!("{}#{member}", type_name(symbol)),
            None => type_name(symbol),
        },
    }
}

/// Recover a symbol from a source file path such as
/// `app/src/main/java/com/app/Main.kt`.
///
/// Module layout (`app/src/main/java`) is not part of the package, so only the
/// directories after the last source-root marker are kept. Without a marker the
/// whole directory chain is treated as the package, which is right for the
/// common `com/app/Main.kt` shape.
pub fn from_path(path: &str, member: Option<&str>) -> Option<Symbol> {
    let normalized = path.replace('\\', "/");
    let segments: Vec<&str> = normalized
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect();
    let file = segments.last()?;
    let class = file.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(file);
    if class.is_empty() {
        return None;
    }
    let directories = &segments[..segments.len() - 1];
    let package_start = directories
        .iter()
        .rposition(|segment| matches!(*segment, "java" | "kotlin" | "groovy"))
        .map(|index| index + 1)
        .unwrap_or(0);
    Some(Symbol {
        package: directories[package_start..].join("."),
        class: class.to_string(),
        member: member.map(str::to_string),
    })
}

/// One-line human summary, e.g. `Main.onClick in com.app`.
pub fn summary(symbol: &Symbol) -> String {
    match &symbol.member {
        Some(member) => format!("{}.{} in {}", symbol.class, member, symbol.package),
        None => format!("{} in {}", symbol.class, symbol.package),
    }
}

/// `package.Class`, without a leading dot when the package is empty.
fn type_name(symbol: &Symbol) -> String {
    if symbol.package.is_empty() {
        symbol.class.clone()
    } else {
        format!("{}.{}", symbol.package, symbol.class)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(package: &str, class: &str, member: Option<&str>) -> Symbol {
        Symbol {
            package: package.to_string(),
            class: class.to_string(),
            member: member.map(str::to_string),
        }
    }

    #[test]
    fn parse_keeps_member_after_class() {
        let symbol = parse("com.app.Main.onClick").unwrap();
        assert_eq!(symbol.package, "com.app");
        assert_eq!(symbol.class, "Main");
        assert_eq!(symbol.member.as_deref(), Some("onClick"));
    }

    #[test]
    fn parse_class_only_has_no_member() {
        let symbol = parse("com.app.Main").unwrap();
        assert_eq!(symbol.package, "com.app");
        assert_eq!(symbol.class, "Main");
        assert_eq!(symbol.member, None);
    }

    #[test]
    fn parse_without_class_is_none() {
        assert_eq!(parse("com.app.main.onclick"), None);
    }

    #[test]
    fn empty_text_parses_to_none() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("   "), None);
    }

    #[test]
    fn validate_accepts_good_symbol_and_rejects_bad_class() {
        assert_eq!(
            validate(&sample("com.app", "Main", Some("onClick"))),
            Ok(())
        );
        let error = validate(&sample("com.app", "main", None)).unwrap_err();
        assert!(error.contains("uppercase"), "{error}");
    }

    #[test]
    fn qualified_styles() {
        let symbol = sample("com.app", "Main", Some("onClick"));
        assert_eq!(qualified(&symbol, "hash"), "com.app.Main#onClick");
        assert_eq!(qualified(&symbol, "dot"), "com.app.Main.onClick");
        assert_eq!(qualified(&symbol, "path"), "com/app/Main.kt");
        assert_eq!(qualified(&symbol, "unknown"), "com.app.Main#onClick");
    }

    #[test]
    fn from_path_reads_package_and_class() {
        let symbol = from_path("app/src/main/java/com/app/Main.kt", Some("onClick")).unwrap();
        assert_eq!(symbol.package, "com.app");
        assert_eq!(symbol.class, "Main");
        assert_eq!(symbol.member.as_deref(), Some("onClick"));
    }

    #[test]
    fn summary_names_member_and_package() {
        assert_eq!(
            summary(&sample("com.app", "Main", Some("onClick"))),
            "Main.onClick in com.app"
        );
        assert_eq!(summary(&sample("com.app", "Main", None)), "Main in com.app");
    }
}
