//! Java-Kotlin name interop: the naming half of cross-language navigation.
//!
//! A Java call site says `getFoo()` but the Kotlin declaration is the property
//! `foo`; a Kotlin call site says `isFoo` while Java declares `isFoo()` and
//! `setFoo(...)`. Navigation between the languages therefore has to translate
//! names before it can search for a declaration. This module does only that:
//! no parser and no language server, just the JavaBeans/Kotlin naming rules the
//! two ecosystems agree on.

/// Map a Java member name to the Kotlin name it is exposed as.
///
/// Accepts a bare name or a call shape (`getFoo()`, `setFoo(x)`): everything
/// from the first `(` on is call syntax, not part of the member name. `get` and
/// `set` are stripped because Kotlin sees a property, while `is` and `has` are
/// kept because Kotlin keeps them too. Returns `None` when no accessor prefix
/// is present or nothing follows it.
pub fn kotlin_name(java_member: &str) -> Option<String> {
    let member = java_member.trim();
    let member = member.split('(').next().unwrap_or(member).trim();

    if let Some(suffix) = member
        .strip_prefix("get")
        .or_else(|| member.strip_prefix("set"))
    {
        // Bare `get`/`set` is a word, not an accessor.
        if suffix.is_empty() {
            return None;
        }
        return Some(decapitalize(suffix));
    }

    // Kotlin keeps the `is` prefix on boolean properties, and `has` is not a
    // Kotlin property prefix at all, so both pass through unchanged.
    for prefix in ["is", "has"] {
        if let Some(suffix) = member.strip_prefix(prefix) {
            if suffix.is_empty() {
                return None;
            }
            return Some(member.to_string());
        }
    }

    None
}

/// JavaBeans `decapitalize`: lowercase the first letter unless the name begins
/// with an acronym. That is why `getURL` stays `URL` while `getFoo` becomes
/// `foo` and `getX` becomes `x`.
fn decapitalize(name: &str) -> String {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let rest = chars.as_str();
    // Two leading capitals mark an acronym (`URL`, `ID`); JavaBeans leaves it.
    if first.is_uppercase() && rest.chars().next().map_or(false, char::is_uppercase) {
        return name.to_string();
    }
    let mut out = String::with_capacity(name.len());
    out.extend(first.to_lowercase());
    out.push_str(rest);
    out
}

/// Uppercase the first character, leaving the rest untouched.
fn capitalize(name: &str) -> String {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = String::with_capacity(name.len());
    out.extend(first.to_uppercase());
    out.push_str(chars.as_str());
    out
}

/// Java accessor names a Kotlin member is exposed as.
///
/// A Kotlin property `foo` becomes `getFoo()`/`setFoo()`; an is-prefixed
/// boolean `isFoo` becomes `isFoo()`/`setFoo()`. Names that are already
/// Java-style (capitalized) have no property mapping.
pub fn java_names(kotlin: &str) -> Vec<String> {
    let Some(first) = kotlin.chars().next() else {
        return Vec::new();
    };

    if let Some(rest) = kotlin.strip_prefix("is") {
        // Kotlin's boolean convention needs a capitalized word after `is`;
        // `issue` is an ordinary property and takes the generic path below.
        if rest.chars().next().map_or(false, char::is_uppercase) {
            return vec![kotlin.to_string(), format!("set{rest}")];
        }
    }

    if first.is_lowercase() {
        let base = capitalize(kotlin);
        return vec![format!("get{base}"), format!("set{base}")];
    }

    Vec::new()
}

/// A declaration found by the caller's lookup: what it is called, where it
/// lives and on which 1-based line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decl {
    pub name: String,
    pub path: String,
    pub line: usize,
}

/// Find the declaration behind `member`, preferring the name as written.
///
/// The exact lookup runs first: a Java `getFoo` that really is declared as
/// `getFoo` must not be redirected to a Kotlin `foo`. Only on a miss is the
/// Java accessor translated to its Kotlin property name and looked up again,
/// which is what lets a Java call site land on a Kotlin declaration.
pub fn resolve<F>(member: &str, mut lookup: F) -> Option<(String, Decl)>
where
    F: FnMut(&str) -> Option<Decl>,
{
    if let Some(decl) = lookup(member) {
        return Some((member.to_string(), decl));
    }

    let kotlin = kotlin_name(member)?;
    // `isFoo` maps to itself; the exact lookup above already tried it.
    if kotlin == member {
        return None;
    }

    lookup(&kotlin).map(|decl| (kotlin, decl))
}

/// Language of a source file, judged by its extension alone.
///
/// Only the final path component is inspected so a dotted directory cannot
/// masquerade as a source file. `.kts` is a Kotlin script, still Kotlin.
pub fn source_language(path: &str) -> Option<&'static str> {
    let file = path
        .rsplit(|ch: char| ch == '/' || ch == '\\')
        .next()
        .unwrap_or(path);
    if file.ends_with(".kts") || file.ends_with(".kt") {
        Some("kotlin")
    } else if file.ends_with(".java") {
        Some("java")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decl(name: &str) -> Decl {
        Decl {
            name: name.to_string(),
            path: "src/main/kotlin/Foo.kt".to_string(),
            line: 12,
        }
    }

    #[test]
    fn getters_and_setters_become_properties() {
        assert_eq!(kotlin_name("getFoo"), Some("foo".to_string()));
        assert_eq!(kotlin_name("getFoo()"), Some("foo".to_string()));
        assert_eq!(kotlin_name("setFoo"), Some("foo".to_string()));
        assert_eq!(kotlin_name("setFoo(value)"), Some("foo".to_string()));
    }

    #[test]
    fn is_prefix_survives_but_has_is_untouched() {
        assert_eq!(kotlin_name("isFoo"), Some("isFoo".to_string()));
        assert_eq!(kotlin_name("isFoo()"), Some("isFoo".to_string()));
        assert_eq!(kotlin_name("hasFoo"), Some("hasFoo".to_string()));
    }

    #[test]
    fn javabeans_acronyms_keep_their_case() {
        assert_eq!(kotlin_name("getURL"), Some("URL".to_string()));
        assert_eq!(kotlin_name("getID"), Some("ID".to_string()));
        assert_eq!(kotlin_name("getX"), Some("x".to_string()));
        assert_eq!(kotlin_name("getFooBar"), Some("fooBar".to_string()));
    }

    #[test]
    fn non_accessors_have_no_kotlin_name() {
        assert_eq!(kotlin_name("foo"), None);
        assert_eq!(kotlin_name("toString"), None);
        assert_eq!(kotlin_name(""), None);
        assert_eq!(kotlin_name("get"), None);
        assert_eq!(kotlin_name("get()"), None);
        assert_eq!(kotlin_name("set"), None);
    }

    #[test]
    fn java_names_maps_properties_both_ways() {
        assert_eq!(java_names("foo"), vec!["getFoo", "setFoo"]);
        assert_eq!(java_names("isFoo"), vec!["isFoo", "setFoo"]);
        assert_eq!(java_names("fooBar"), vec!["getFooBar", "setFooBar"]);
        // Ordinary `is...` words are properties, not boolean prefixes.
        assert_eq!(java_names("issue"), vec!["getIssue", "setIssue"]);
        assert_eq!(java_names("hasFoo"), vec!["getHasFoo", "setHasFoo"]);
        assert_eq!(java_names("URL"), Vec::<String>::new());
        assert_eq!(java_names(""), Vec::<String>::new());
    }

    #[test]
    fn resolve_prefers_an_exact_hit() {
        let found = resolve("getFoo", |name| match name {
            "getFoo" => Some(decl("getFoo")),
            "foo" => Some(decl("foo")),
            _ => None,
        });
        assert_eq!(found, Some(("getFoo".to_string(), decl("getFoo"))));
    }

    #[test]
    fn resolve_falls_back_to_the_mapped_name() {
        let found = resolve("getFoo()", |name| {
            if name == "foo" {
                Some(decl("foo"))
            } else {
                None
            }
        });
        assert_eq!(found, Some(("foo".to_string(), decl("foo"))));
    }

    #[test]
    fn resolve_misses_when_neither_name_is_known() {
        assert_eq!(resolve("getFoo()", |_| None), None);
        assert_eq!(resolve("bar", |_| None), None);
    }

    #[test]
    fn source_language_reads_the_extension() {
        assert_eq!(source_language("Foo.kt"), Some("kotlin"));
        assert_eq!(source_language("build.gradle.kts"), Some("kotlin"));
        assert_eq!(source_language("Foo.java"), Some("java"));
        assert_eq!(
            source_language(r"src\main\java\com\example\Foo.java"),
            Some("java")
        );
        assert_eq!(source_language("src/main/kotlin/Foo.kt"), Some("kotlin"));
        assert_eq!(source_language("Foo.xml"), None);
        assert_eq!(source_language("Foo"), None);
        assert_eq!(source_language(""), None);
    }
}
