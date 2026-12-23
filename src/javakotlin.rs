//! Java-Kotlin name interop: the naming half of cross-language navigation.
//!
//! A Java call site says `getFoo()` but the Kotlin declaration is the property
//! `foo`; a Kotlin call site says `isFoo` while Java declares `isFoo()` and
//! `setFoo(...)`. Navigation between the languages therefore has to translate
//! names before it can search for a declaration. This module does only that:
//! no parser and no language server, just the JavaBeans/Kotlin naming rules the
//! two ecosystems agree on, plus the overload and module checks needed to pick
//! between declarations that share a name.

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
    if first.is_uppercase() && rest.chars().next().is_some_and(char::is_uppercase) {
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
        if rest.chars().next().is_some_and(char::is_uppercase) {
            return vec![kotlin.to_string(), format!("set{rest}")];
        }
    }

    if first.is_lowercase() {
        let base = capitalize(kotlin);
        return vec![format!("get{base}"), format!("set{base}")];
    }

    Vec::new()
}

/// The member name of a call shape: everything before the first `(`.
fn member_name(member: &str) -> &str {
    member.trim().split('(').next().unwrap_or("").trim()
}

/// The text between the first `(` and the final `)`, trimmed.
fn argument_list(call: &str) -> Option<&str> {
    let open = call.find('(')?;
    let rest = &call[open + 1..];
    let inner = match rest.rfind(')') {
        Some(close) => &rest[..close],
        None => rest,
    };
    Some(inner.trim())
}

/// The stem of a numeric overload suffix (`foo2` -> `foo`), if there is one.
fn numeric_stem(name: &str) -> Option<&str> {
    let stem = name.trim_end_matches(|ch: char| ch.is_ascii_digit());
    if !stem.is_empty() && stem.len() < name.len() {
        Some(stem)
    } else {
        None
    }
}

fn push_unique(values: &mut Vec<String>, value: String) {
    if !values.contains(&value) {
        values.push(value);
    }
}

/// Number of top-level arguments in a call shape.
///
/// Commas nested inside another call, a collection literal, a generic type
/// (`Map<String, Integer>`) or a string literal do not separate arguments.
/// A call without parentheses or with an empty argument list has zero
/// parameters, and a trailing comma does not add one.
pub fn param_count(call: &str) -> usize {
    let Some(open) = call.find('(') else {
        return 0;
    };

    let mut depth = 0usize;
    let mut angle = 0usize;
    let mut count = 0usize;
    let mut segment = false;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut prev = '\0';

    for ch in call[open + 1..].chars() {
        if let Some(open_quote) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open_quote {
                quote = None;
            }
            segment = true;
            prev = ch;
            continue;
        }

        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                segment = true;
            }
            ')' if depth == 0 => break,
            '(' | '[' | '{' => {
                depth += 1;
                segment = true;
            }
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                segment = true;
            }
            // A `<` directly after a name opens a generic argument list; a
            // bare comparison (`a < b`) is left alone and its commas count.
            '<' if prev.is_alphanumeric() || prev == '_' => {
                angle += 1;
                segment = true;
            }
            '>' if angle > 0 => {
                angle -= 1;
                segment = true;
            }
            ',' if depth == 0 && angle == 0 => {
                if segment {
                    count += 1;
                }
                segment = false;
            }
            c if !c.is_whitespace() => segment = true,
            _ => {}
        }
        prev = ch;
    }

    if segment {
        count += 1;
    }
    count
}

/// Whether two call shapes name the same member with the same arity.
///
/// This is the cheap overload test: `getFoo(int)` and `getFoo(String)` have
/// the same shape, while `getFoo(int)` and `getFoo(int, int)` do not.
pub fn same_shape(a: &str, b: &str) -> bool {
    member_name(a) == member_name(b) && param_count(a) == param_count(b)
}

/// Kotlin names an overloaded Java call may be exposed as, best first.
///
/// The property name from [`kotlin_name`] comes first (`getFoo(int)` ->
/// `foo`). A call with arguments also offers the typed call shape
/// (`foo(int)`) so an overload can be matched by its signature text. Names
/// that follow the numeric overload convention (`getFoo2`) finally offer the
/// shared stem (`foo`), because all overloads may live under one property.
/// A non-accessor keeps its Java name, so ordinary overloaded methods still
/// navigate.
pub fn kotlin_candidates(java_member: &str) -> Vec<String> {
    let name = member_name(java_member);
    if name.is_empty() {
        return Vec::new();
    }

    let base = kotlin_name(name).unwrap_or_else(|| name.to_string());
    let mut out = vec![base.clone()];

    if let Some(args) = argument_list(java_member) {
        if !args.is_empty() {
            push_unique(&mut out, format!("{base}({args})"));
        }
    }

    if let Some(stem) = numeric_stem(&base) {
        push_unique(&mut out, stem.to_string());
    }

    out
}

/// Java member names a Kotlin call may be targeting, best first.
///
/// The mirror image of [`kotlin_candidates`]. The exact name always comes
/// first, so a real Kotlin declaration is never redirected to a Java accessor.
/// A bare property access `foo` offers `getFoo`, while `foo(x)` offers
/// `setFoo(x)` before `getFoo` because a call with arguments can only be an
/// assignment. `isFoo` keeps its own accessor and also offers `setFoo`.
pub fn java_candidates(kotlin_member: &str) -> Vec<String> {
    let name = member_name(kotlin_member);
    if name.is_empty() {
        return Vec::new();
    }

    let args = argument_list(kotlin_member).unwrap_or("");
    let has_args = !args.is_empty();
    let mut out = vec![name.to_string()];

    let accessors = java_names(name);
    // A call with arguments is a setter, a bare name a getter.
    let mut ordered: Vec<&String> = Vec::with_capacity(accessors.len());
    if has_args {
        ordered.extend(accessors.iter().filter(|java| java.starts_with("set")));
        ordered.extend(accessors.iter().filter(|java| !java.starts_with("set")));
    } else {
        ordered.extend(accessors.iter());
    }

    for java in ordered {
        if has_args && java.starts_with("set") {
            push_unique(&mut out, format!("{java}({args})"));
        }
        push_unique(&mut out, java.clone());
    }

    out
}

/// Names a cross-language jump from `member` may search, best first.
///
/// The name as written is always first. The origin's language then decides the
/// direction of the translation: a Java caller gets the Kotlin property names,
/// a Kotlin caller gets the Java accessor names, and an unknown origin offers
/// both. Duplicates are removed.
pub fn interop_candidates(member: &str, origin: &str) -> Vec<String> {
    let mut out = Vec::new();
    if !member_name(member).is_empty() {
        push_unique(&mut out, member_name(member).to_string());
    }

    match source_language(origin) {
        Some("kotlin") => {
            for candidate in java_candidates(member) {
                push_unique(&mut out, candidate);
            }
        }
        Some("java") => {
            for candidate in kotlin_candidates(member) {
                push_unique(&mut out, candidate);
            }
        }
        _ => {
            for candidate in kotlin_candidates(member) {
                push_unique(&mut out, candidate);
            }
            for candidate in java_candidates(member) {
                push_unique(&mut out, candidate);
            }
        }
    }

    out
}

/// Pick the Kotlin declaration behind a Java call from an overload set.
///
/// `kotlin_decls` holds `(name, parameter count, line)` entries. Candidates
/// come from [`kotlin_candidates`], and the first candidate with a matching
/// parameter count wins, so `getFoo(int)` lands on the one-argument `foo`
/// rather than the zero-argument property. Two declarations with the same
/// candidate name and arity cannot be told apart by this API, so they are
/// reported as `None` instead of silently taking the first. Only when nothing
/// matches by arity is a unique candidate-named declaration accepted (a
/// Kotlin property has no parameter of its own even when a Java setter passes
/// one). Ambiguous leftovers resolve to `None` instead of guessing.
pub fn match_overload<'a>(
    kotlin_decls: &'a [(String, usize, usize)],
    java_call: &str,
) -> Option<&'a (String, usize, usize)> {
    let candidates = kotlin_candidates(java_call);
    if candidates.is_empty() {
        return None;
    }
    let wanted = param_count(java_call);

    for candidate in &candidates {
        let mut matches = kotlin_decls
            .iter()
            .filter(|(name, params, _)| name == candidate && *params == wanted);
        let Some(first) = matches.next() else {
            continue;
        };
        // Duplicate index entries at the same line are one declaration; two
        // different lines are two overloads this API cannot separate.
        if matches.all(|other| other.2 == first.2) {
            return Some(first);
        }
        return None;
    }

    let mut named = kotlin_decls
        .iter()
        .filter(|(name, _, _)| candidates.iter().any(|candidate| candidate == name));
    let only = named.next()?;
    if named.next().is_none() {
        Some(only)
    } else {
        None
    }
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

/// Outcome of a cross-language resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolution {
    /// Exactly one declaration was chosen.
    Found { resolved: String, decl: Decl },
    /// Several declarations match and the paths cannot decide between them.
    Ambiguous {
        resolved: String,
        candidates: Vec<Decl>,
    },
    /// No candidate name is declared.
    NotFound,
}

/// Cross-language resolution that is aware of modules and of overloads.
///
/// Searches [`interop_candidates`] in order and collects every declaration
/// the lookup returns for each candidate name. When the origin path carries a
/// module (`<module>/src/...`), declarations from that module win over ones
/// from other modules. The best remaining candidate rank decides the name; if
/// several declarations share that rank they are returned as
/// [`Resolution::Ambiguous`] instead of silently picking the first. Unlike
/// [`resolve`], the lookup may return more than one declaration per name.
pub fn resolve_interop<F>(member: &str, origin: &str, mut lookup: F) -> Resolution
where
    F: FnMut(&str) -> Vec<Decl>,
{
    let candidates = interop_candidates(member, origin);
    let mut matches: Vec<(usize, Decl)> = Vec::new();

    for (rank, name) in candidates.iter().enumerate() {
        for decl in lookup(name) {
            // Keep unrelated same-named declarations out of the result set.
            if decl.name != *name {
                continue;
            }
            if !matches.iter().any(|(_, known)| same_location(known, &decl)) {
                matches.push((rank, decl));
            }
        }
    }

    if matches.is_empty() {
        return Resolution::NotFound;
    }

    if let Some(root) = module_root(origin) {
        let local: Vec<(usize, Decl)> = matches
            .iter()
            .filter(|(_, decl)| module_root(&decl.path).as_deref() == Some(root.as_str()))
            .cloned()
            .collect();
        if !local.is_empty() {
            matches = local;
        }
    }

    let best = matches
        .iter()
        .map(|(rank, _)| *rank)
        .min()
        .expect("matches is not empty");
    let mut best_decls: Vec<Decl> = matches
        .into_iter()
        .filter(|(rank, _)| *rank == best)
        .map(|(_, decl)| decl)
        .collect();
    let resolved = candidates[best].clone();

    if best_decls.len() == 1 {
        Resolution::Found {
            resolved,
            decl: best_decls.remove(0),
        }
    } else {
        Resolution::Ambiguous {
            resolved,
            candidates: best_decls,
        }
    }
}

/// Whether two declarations point at the same source location.
fn same_location(a: &Decl, b: &Decl) -> bool {
    a.line == b.line
        && a.path
            .replace('\\', "/")
            .eq_ignore_ascii_case(&b.path.replace('\\', "/"))
}

/// Language of a source file, judged by its extension alone.
///
/// Only the final path component is inspected so a dotted directory cannot
/// masquerade as a source file. `.kts` is a Kotlin script, still Kotlin.
pub fn source_language(path: &str) -> Option<&'static str> {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    if file.ends_with(".kts") || file.ends_with(".kt") {
        Some("kotlin")
    } else if file.ends_with(".java") {
        Some("java")
    } else {
        None
    }
}

/// The module a source path belongs to: everything before its `src` directory.
///
/// Gradle lays a module out as `<module>/src/<sourceSet>/<language>/...`, so
/// `app/src/main/java/Foo.java` and `app/src/main/kotlin/Foo.kt` share the
/// module `app`, while `feature/src/main/kotlin/Foo.kt` is a different one.
/// The prefix is normalized to forward slashes and lowercase so Windows and
/// POSIX spellings of the same path compare equal. `None` means the path
/// carries no module marker and cannot be placed.
pub fn module_root(path: &str) -> Option<String> {
    let normalized = path.replace('\\', "/");
    let mut prefix: Vec<&str> = Vec::new();
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part.eq_ignore_ascii_case("src") {
            return Some(prefix.join("/").to_ascii_lowercase());
        }
        prefix.push(part);
    }
    None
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

    fn overloads() -> Vec<(String, usize, usize)> {
        vec![
            ("foo".to_string(), 0, 10),
            ("foo".to_string(), 1, 20),
            ("bar".to_string(), 2, 30),
        ]
    }

    #[test]
    fn param_count_counts_top_level_arguments() {
        assert_eq!(param_count("foo"), 0);
        assert_eq!(param_count(""), 0);
        assert_eq!(param_count("foo()"), 0);
        assert_eq!(param_count("foo(a)"), 1);
        assert_eq!(param_count("foo(a, b)"), 2);
        assert_eq!(param_count("foo(a, inner(b, c))"), 2);
        assert_eq!(param_count("foo(Map<String, Integer> m, int x)"), 2);
        assert_eq!(param_count("foo(\"a,b\")"), 1);
        assert_eq!(param_count("foo(a,)"), 1);
        assert_eq!(param_count("foo(a, b,)"), 2);
    }

    #[test]
    fn same_shape_compares_name_and_arity() {
        assert!(same_shape("getFoo(int)", "getFoo(String)"));
        assert!(same_shape("getFoo", "getFoo()"));
        assert!(!same_shape("getFoo(int)", "getFoo()"));
        assert!(!same_shape("getFoo(int)", "getBar(int)"));
        assert!(!same_shape("getFoo(int)", "getFoo(int, int)"));
    }

    #[test]
    fn kotlin_candidates_start_with_the_property_name() {
        let candidates = kotlin_candidates("getFoo(int)");
        assert_eq!(candidates.first(), Some(&"foo".to_string()));
        assert!(candidates.contains(&"foo(int)".to_string()));
        assert!(kotlin_candidates("setFoo(x)").contains(&"foo".to_string()));
        assert!(kotlin_candidates("").is_empty());
    }

    #[test]
    fn numeric_overload_suffix_offers_the_shared_stem() {
        let candidates = kotlin_candidates("getFoo2(int)");
        assert_eq!(
            candidates,
            vec![
                "foo2".to_string(),
                "foo2(int)".to_string(),
                "foo".to_string()
            ]
        );
    }

    #[test]
    fn match_overload_prefers_the_arity_match() {
        let decls = overloads();
        assert_eq!(
            match_overload(&decls, "getFoo()"),
            Some(&("foo".to_string(), 0, 10))
        );
        assert_eq!(
            match_overload(&decls, "getFoo(int)"),
            Some(&("foo".to_string(), 1, 20))
        );
        assert_eq!(
            match_overload(&decls, "getBar(a, b)"),
            Some(&("bar".to_string(), 2, 30))
        );
    }

    #[test]
    fn match_overload_refuses_ambiguous_arity_misses() {
        let decls = vec![("foo".to_string(), 0, 1), ("foo".to_string(), 2, 2)];
        assert_eq!(match_overload(&decls, "getFoo(int)"), None);
    }

    #[test]
    fn match_overload_accepts_a_unique_name_when_arity_differs() {
        // A Kotlin property has no parameter even though the Java setter has one.
        let decls = vec![("foo".to_string(), 0, 7)];
        assert_eq!(
            match_overload(&decls, "setFoo(value)"),
            Some(&("foo".to_string(), 0, 7))
        );
    }

    #[test]
    fn match_overload_follows_numeric_suffix_to_the_stem() {
        let decls = vec![("foo".to_string(), 1, 42)];
        assert_eq!(
            match_overload(&decls, "getFoo2(int)"),
            Some(&("foo".to_string(), 1, 42))
        );
    }

    fn decl_at(name: &str, path: &str, line: usize) -> Decl {
        Decl {
            name: name.to_string(),
            path: path.to_string(),
            line,
        }
    }

    fn lookup(decls: &[Decl]) -> impl FnMut(&str) -> Vec<Decl> + '_ {
        move |name| {
            decls
                .iter()
                .filter(|decl| decl.name == name)
                .cloned()
                .collect()
        }
    }

    #[test]
    fn java_candidates_map_back_to_accessors() {
        assert_eq!(
            java_candidates("foo"),
            vec![
                "foo".to_string(),
                "getFoo".to_string(),
                "setFoo".to_string()
            ]
        );
        assert_eq!(
            java_candidates("foo(x)"),
            vec![
                "foo".to_string(),
                "setFoo(x)".to_string(),
                "setFoo".to_string(),
                "getFoo".to_string()
            ]
        );
        assert_eq!(
            java_candidates("isFoo"),
            vec!["isFoo".to_string(), "setFoo".to_string()]
        );
        assert!(java_candidates("").is_empty());
    }

    #[test]
    fn interop_candidates_follow_the_origin_language() {
        assert_eq!(
            interop_candidates("getFoo()", "Bar.java"),
            vec!["getFoo".to_string(), "foo".to_string()]
        );
        assert_eq!(
            interop_candidates("foo", "Bar.kt"),
            vec![
                "foo".to_string(),
                "getFoo".to_string(),
                "setFoo".to_string()
            ]
        );
    }

    #[test]
    fn java_caller_follows_into_a_kotlin_callee() {
        let decls = vec![decl_at("foo", "app/src/main/kotlin/Foo.kt", 10)];
        let resolution = resolve_interop("getFoo()", "app/src/main/java/Bar.java", lookup(&decls));
        assert_eq!(
            resolution,
            Resolution::Found {
                resolved: "foo".to_string(),
                decl: decls[0].clone()
            }
        );
    }

    #[test]
    fn kotlin_caller_follows_back_into_a_java_callee() {
        // Kotlin reads the Java property `foo`; Java declares `getFoo()`.
        let decls = vec![decl_at("getFoo", "app/src/main/java/Foo.java", 21)];
        let resolution = resolve_interop("foo", "app/src/main/kotlin/Bar.kt", lookup(&decls));
        assert_eq!(
            resolution,
            Resolution::Found {
                resolved: "getFoo".to_string(),
                decl: decls[0].clone()
            }
        );
    }

    #[test]
    fn kotlin_setter_call_prefers_the_setter() {
        let decls = vec![
            decl_at("getFoo", "app/src/main/java/Foo.java", 20),
            decl_at("setFoo", "app/src/main/java/Foo.java", 30),
        ];
        let resolution =
            resolve_interop("foo(value)", "app/src/main/kotlin/Bar.kt", lookup(&decls));
        assert_eq!(
            resolution,
            Resolution::Found {
                resolved: "setFoo".to_string(),
                decl: decls[1].clone()
            }
        );
    }

    #[test]
    fn overloads_of_one_name_resolve_by_arity() {
        let decls = vec![
            ("foo".to_string(), 0, 10),
            ("foo".to_string(), 1, 20),
            ("bar".to_string(), 1, 30),
        ];
        assert_eq!(match_overload(&decls, "getFoo()"), Some(&decls[0]));
        assert_eq!(match_overload(&decls, "getFoo(int)"), Some(&decls[1]));
        assert_eq!(match_overload(&decls, "getBar(int)"), Some(&decls[2]));
    }

    #[test]
    fn duplicate_overload_arity_is_ambiguous() {
        let decls = vec![("foo".to_string(), 1, 10), ("foo".to_string(), 1, 20)];
        assert_eq!(match_overload(&decls, "getFoo(int)"), None);
    }

    #[test]
    fn module_root_stops_at_src() {
        assert_eq!(
            module_root(r"app\src\main\java\Foo.java"),
            Some("app".to_string())
        );
        assert_eq!(
            module_root("app/src/main/kotlin/Foo.kt"),
            Some("app".to_string())
        );
        assert_eq!(module_root("src/main/java/Foo.java"), Some(String::new()));
        assert_eq!(module_root("Foo.java"), None);
        assert_eq!(module_root(""), None);
    }

    #[test]
    fn same_class_name_prefers_the_origin_module() {
        let decls = vec![
            decl_at("Foo", "feature/src/main/kotlin/com/example/Foo.kt", 5),
            decl_at("Foo", "app/src/main/kotlin/com/example/Foo.kt", 7),
        ];
        let resolution = resolve_interop(
            "Foo",
            "app/src/main/java/com/example/Bar.java",
            lookup(&decls),
        );
        assert_eq!(
            resolution,
            Resolution::Found {
                resolved: "Foo".to_string(),
                decl: decls[1].clone()
            }
        );
    }

    #[test]
    fn same_class_name_in_two_modules_is_ambiguous() {
        let decls = vec![
            decl_at("Foo", "app/src/main/kotlin/com/example/Foo.kt", 5),
            decl_at("Foo", "feature/src/main/kotlin/com/example/Foo.kt", 7),
        ];
        let resolution = resolve_interop(
            "Foo",
            "other/src/main/java/com/example/Bar.java",
            lookup(&decls),
        );
        assert_eq!(
            resolution,
            Resolution::Ambiguous {
                resolved: "Foo".to_string(),
                candidates: decls
            }
        );
    }
}
