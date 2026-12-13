//! Hilt generated binding navigation (parity item RS-547).
//!
//! A generated Hilt component exposes bindings such as
//! `@Provides fun provideRepo(retrofit: Retrofit): Repo`. From a dependency
//! (`Repo`) the editor wants to jump to the provider declaration and then keep
//! walking the provider's parameters. This module parses those declarations,
//! resolves the first provider for a type and renders a cycle-safe trace.
//!
//! Parsing is line based and string only. It understands Kotlin
//! (`@Provides fun name(...): Type`, `@Binds fun name(...): Type`,
//! `class X @Inject constructor(...)`) and the equivalent Java method shape.
//! It uses only `std`, so it compiles and tests as its own crate root.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// One binding edge: a provider declaration and the type it provides.
///
/// `kind` is `"provides"`, `"binds"` or `"inject"`. `provided` is the provider
/// function or constructor name, and `target` is the provided type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub kind: String,
    pub provided: String,
    pub target: String,
}

/// Parse Hilt binding declarations from generated component text.
///
/// Declarations are sorted by target and then kind so navigation is stable
/// regardless of the order Hilt emitted them. Unrecognized lines are skipped:
/// a wrong jump target is worse than no target. Duplicate declarations are
/// kept, because [`ambiguous`] needs to see that a target has more than one
/// distinct binding.
pub fn parse(text: &str) -> Vec<Binding> {
    let lines: Vec<&str> = text.lines().collect();
    let mut parsed: Vec<(Binding, Vec<String>)> = Vec::new();
    let mut class: Option<String> = None;
    let mut index = 0;

    while index < lines.len() {
        let line = strip_comment(lines[index]);
        index += 1;
        let line = line.trim();
        if line.is_empty() || line.starts_with('*') || line.starts_with("/*") {
            continue;
        }

        // Track the enclosing class so `@Inject constructor` can name its type.
        if let Some(name) = class_name(line) {
            class = Some(name);
        }

        if line.contains("@Provides") {
            let entry =
                parse_fun(line, "provides").or_else(|| parse_java_binding(line, "provides"));
            if let Some(entry) = entry {
                parsed.push(entry);
            }
        } else if line.contains("@Binds") {
            let entry = parse_fun(line, "binds").or_else(|| parse_java_binding(line, "binds"));
            if let Some(entry) = entry {
                parsed.push(entry);
            }
        } else if let Some(annotation) = line.find("@Inject") {
            let mut after = line[annotation + "@Inject".len()..].trim();

            // `@Inject` may sit on its own line above the constructor.
            if after.is_empty() {
                let mut next = index;
                while next < lines.len() {
                    let candidate = strip_comment(lines[next]).trim();
                    next += 1;
                    if candidate.is_empty() {
                        continue;
                    }
                    after = candidate;
                    index = next;
                    break;
                }
            }

            if !after.is_empty() {
                if let Some(entry) = parse_inject(after, class.as_deref()) {
                    parsed.push(entry);
                }
            }
        }
    }

    parsed.sort_by(|(left, _), (right, _)| {
        left.target
            .cmp(&right.target)
            .then_with(|| left.kind.cmp(&right.kind))
    });

    let mut bindings = Vec::with_capacity(parsed.len());
    let mut parameters = Vec::with_capacity(parsed.len());
    for (binding, params) in parsed {
        bindings.push(binding);
        parameters.push(params);
    }

    // The public Binding has no parameter field, so trace parameters live in a
    // side table keyed by the final binding.
    remember_parameters(&bindings, &parameters);
    bindings
}

/// First binding for `target`, or `None` when the type is not provided.
pub fn provider_for<'a>(bindings: &'a [Binding], target: &str) -> Option<&'a Binding> {
    bindings.iter().find(|binding| binding.target == target)
}

/// Cycle-safe trace from `target` to its provider and that provider's inputs.
///
/// The first line reads `Repo <- provideRepo(Retrofit, OkHttp)`, and every
/// parameter type follows as its own line, recursively resolved when it has a
/// provider. `seen` stops a dependency cycle (and repeated parameters) from
/// looping forever. A target without a provider has no trace.
pub fn trace(bindings: &[Binding], target: &str) -> Vec<String> {
    if provider_for(bindings, target).is_none() {
        return Vec::new();
    }

    let mut lines = Vec::new();
    let mut seen = HashSet::new();
    visit(bindings, target, &mut seen, &mut lines);
    lines
}

/// Targets with more than one distinct binding, sorted by target.
///
/// Two identical declarations are not ambiguous: they resolve to the same
/// provider. A target with both `@Provides` and `@Binds` (or two different
/// provider names) is.
pub fn ambiguous(bindings: &[Binding]) -> Vec<String> {
    let mut groups: BTreeMap<&str, BTreeSet<(&str, &str)>> = BTreeMap::new();
    for binding in bindings {
        groups
            .entry(binding.target.as_str())
            .or_default()
            .insert((binding.kind.as_str(), binding.provided.as_str()));
    }

    groups
        .into_iter()
        .filter(|(_, distinct)| distinct.len() > 1)
        .map(|(target, _)| target.to_string())
        .collect()
}

/// One-line overview such as `5 binding(s): 1 ambiguous`.
pub fn summary(bindings: &[Binding]) -> String {
    format!(
        "{} binding(s): {} ambiguous",
        bindings.len(),
        ambiguous(bindings).len()
    )
}

/// Depth-first walk over provider parameters, guarded by `seen`.
fn visit(bindings: &[Binding], target: &str, seen: &mut HashSet<String>, lines: &mut Vec<String>) {
    if !seen.insert(target.to_string()) {
        return;
    }

    let Some(binding) = provider_for(bindings, target) else {
        // A parameter without a provider is still useful: it names the gap.
        lines.push(target.to_string());
        return;
    };

    let parameters = parameters_of(binding);
    if parameters.is_empty() || binding.provided.contains('(') {
        lines.push(format!("{target} <- {}", binding.provided));
    } else {
        lines.push(format!(
            "{target} <- {}({})",
            binding.provided,
            parameters.join(", ")
        ));
    }

    for parameter in parameters {
        visit(bindings, &parameter, seen, lines);
    }
}

/// Parse a Kotlin `fun name(...): Type` declaration.
fn parse_fun(line: &str, kind: &str) -> Option<(Binding, Vec<String>)> {
    let fun = line.find("fun ")?;
    let rest = line[fun + "fun ".len()..].trim_start();
    let open = rest.find('(')?;
    let name = rest[..open].split_whitespace().last()?;
    let close = matching_paren(&rest[open + 1..])? + open + 1;
    let parameters = parse_parameters(&rest[open + 1..close]);
    let after = rest[close + 1..].trim_start();
    let target = return_type(after.strip_prefix(':')?)?;

    Some((
        Binding {
            kind: kind.to_string(),
            provided: name.to_string(),
            target,
        },
        parameters,
    ))
}

/// Parse a Java-shaped binding method: `[modifiers] Type name(params)`.
fn parse_java_binding(line: &str, kind: &str) -> Option<(Binding, Vec<String>)> {
    let open = line.find('(')?;
    let close = matching_paren(&line[open + 1..])? + open + 1;
    let before = line[..open].trim();
    // Kotlin lines are handled by `parse_fun`; never reinterpret a broken one.
    if before.split_whitespace().any(|token| token == "fun") {
        return None;
    }
    let name = before.split_whitespace().last()?;
    let rest = before[..before.len() - name.len()].trim();
    let target = rest.split_whitespace().last()?;

    // An annotation argument list is not a method signature.
    if matches!(
        target,
        "static" | "public" | "private" | "protected" | "final" | "abstract"
    ) {
        return None;
    }

    Some((
        Binding {
            kind: kind.to_string(),
            provided: name.to_string(),
            target: normalize_type(target)?,
        },
        parse_parameters(&line[open + 1..close]),
    ))
}

/// Parse an `@Inject` constructor after the annotation text.
///
/// Kotlin names the constructor `constructor`; the target is the enclosing
/// class, or the first parameter type when the class is not in the snippet.
/// Java constructors carry the class name themselves.
fn parse_inject(after: &str, class: Option<&str>) -> Option<(Binding, Vec<String>)> {
    let open = after.find('(')?;
    let close = matching_paren(&after[open + 1..])? + open + 1;
    let parameters = parse_parameters(&after[open + 1..close]);
    let before = after[..open].trim();

    let target = if before.contains("constructor") {
        class
            .map(str::to_string)
            .or_else(|| parameters.first().cloned())
    } else {
        before
            .split_whitespace()
            .last()
            .map(|name| name.trim_matches(|c: char| !is_ident_char(c)).to_string())
    }?;

    if target.is_empty() {
        return None;
    }

    Some((
        Binding {
            kind: "inject".to_string(),
            provided: "constructor".to_string(),
            target,
        },
        parameters,
    ))
}

/// Class name declared on `line`, if any.
fn class_name(line: &str) -> Option<String> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    for (index, token) in tokens.iter().enumerate() {
        if matches!(*token, "class" | "interface" | "object") {
            let next = tokens.get(index + 1)?;
            let name = next
                .split(|c: char| matches!(c, '(' | '{' | ':' | '<'))
                .next()?;
            if is_ident(name) {
                return Some(name.to_string());
            }
        }
    }
    None
}

/// Parse a parameter list into declared types.
fn parse_parameters(text: &str) -> Vec<String> {
    split_top_level(text, ',')
        .into_iter()
        .filter_map(parameter_type)
        .collect()
}

/// Type of one `name: Type` (Kotlin) or `Type name` (Java) parameter.
fn parameter_type(parameter: &str) -> Option<String> {
    let parameter = strip_parameter_prefix(parameter.trim());
    if parameter.is_empty() {
        return None;
    }

    if let Some(colon) = top_level_index(parameter, ':') {
        // A default value is not part of the declared type.
        return normalize_type(top_level_cut(&parameter[colon + 1..], '='));
    }

    // Java: everything before the final token (the parameter name) is the type.
    let tokens: Vec<&str> = parameter.split_whitespace().collect();
    if tokens.len() < 2 {
        return None;
    }
    normalize_type(&tokens[..tokens.len() - 1].join(" "))
}

/// Drop leading annotations and modifiers from a parameter declaration.
fn strip_parameter_prefix(mut text: &str) -> &str {
    loop {
        text = text.trim_start();

        if let Some(rest) = text.strip_prefix('@') {
            let name_end = rest
                .find(|c: char| c.is_whitespace() || c == '(')
                .unwrap_or(rest.len());
            text = &rest[name_end..];
            let trimmed = text.trim_start();
            if let Some(args) = trimmed.strip_prefix('(') {
                if let Some(close) = matching_paren(args) {
                    text = &args[close + 1..];
                }
            }
            continue;
        }

        let mut stripped = false;
        for modifier in [
            "private",
            "public",
            "protected",
            "internal",
            "final",
            "vararg",
            "override",
            "val",
            "var",
        ] {
            if let Some(rest) = text.strip_prefix(modifier) {
                if rest.starts_with(|c: char| c.is_whitespace()) {
                    text = rest;
                    stripped = true;
                    break;
                }
            }
        }
        if !stripped {
            return text;
        }
    }
}

/// Return type of a declaration, dropping an initializer or `where` clause.
fn return_type(text: &str) -> Option<String> {
    let text = text.split('{').next().unwrap_or(text);
    let text = text.split(" where ").next().unwrap_or(text);
    normalize_type(top_level_cut(text, '='))
}

/// Trim a type and drop Kotlin nullability.
fn normalize_type(text: &str) -> Option<String> {
    let ty = text.trim().trim_end_matches('?').trim();
    if ty.is_empty() || !ty.chars().any(|c| c.is_alphanumeric()) {
        return None;
    }
    Some(ty.to_string())
}

/// Index of `needle` outside `<>`, `()`, `[]` and `{}`.
fn top_level_index(text: &str, needle: char) -> Option<usize> {
    let mut depth = 0usize;
    let mut previous = None;

    for (index, c) in text.char_indices() {
        match c {
            '<' | '(' | '[' | '{' => depth += 1,
            '>' | ')' | ']' | '}' => depth = depth.saturating_sub(1),
            c if c == needle && depth == 0 => {
                // `::` is a reference operator, not a type separator.
                let double_colon =
                    needle == ':' && (previous == Some(':') || text[index + 1..].starts_with(':'));
                if !double_colon {
                    return Some(index);
                }
            }
            _ => {}
        }
        previous = Some(c);
    }
    None
}

/// Slice before the first top-level `needle`.
fn top_level_cut(text: &str, needle: char) -> &str {
    match top_level_index(text, needle) {
        Some(index) => &text[..index],
        None => text,
    }
}

/// Split on `separator`, ignoring separators inside brackets.
fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;

    for (index, c) in text.char_indices() {
        match c {
            '<' | '(' | '[' | '{' => depth += 1,
            '>' | ')' | ']' | '}' => depth = depth.saturating_sub(1),
            c if c == separator && depth == 0 => {
                parts.push(&text[start..index]);
                start = index + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

/// Index of the `)` closing an already-open parameter list.
fn matching_paren(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (index, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return Some(index),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Drop a trailing `//` comment.
fn strip_comment(line: &str) -> &str {
    line.split("//").next().unwrap_or(line)
}

/// Whether `text` is a simple identifier.
fn is_ident(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if first.is_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

/// Character allowed inside an identifier.
fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

// --- trace parameter side table -------------------------------------------

/// Parameter lists kept beside the public three-string [`Binding`].
///
/// `Binding` deliberately has no parameter field, so `parse` records the
/// provider's parameter types here. Address keys keep two parses with the same
/// provider text apart; the binding key is the fallback when a caller clones or
/// reorders the slice.
#[derive(Default)]
struct ParameterTable {
    by_address: HashMap<usize, Vec<String>>,
    by_binding: HashMap<(String, String, String), Vec<String>>,
}

std::thread_local! {
    static PARAMETERS: RefCell<ParameterTable> = RefCell::new(ParameterTable::default());
}

/// Record parameter types for the final bindings produced by `parse`.
fn remember_parameters(bindings: &[Binding], parameters: &[Vec<String>]) {
    PARAMETERS.with(|table| {
        let mut table = table.borrow_mut();
        for (binding, params) in bindings.iter().zip(parameters) {
            table
                .by_address
                .insert(binding as *const Binding as usize, params.clone());
            table.by_binding.insert(binding_key(binding), params.clone());
        }
    });
}

/// Parameter types for `binding`, falling back to a signature in `provided`.
fn parameters_of(binding: &Binding) -> Vec<String> {
    let address = binding as *const Binding as usize;
    let stored = PARAMETERS.with(|table| {
        let table = table.borrow();
        table
            .by_address
            .get(&address)
            .cloned()
            .or_else(|| table.by_binding.get(&binding_key(binding)).cloned())
    });

    stored.unwrap_or_else(|| parameters_from_signature(&binding.provided))
}

/// Stable map key for one binding.
fn binding_key(binding: &Binding) -> (String, String, String) {
    (
        binding.kind.clone(),
        binding.provided.clone(),
        binding.target.clone(),
    )
}

/// Parameter types when `provided` already carries `name(Type, Type)`.
fn parameters_from_signature(provided: &str) -> Vec<String> {
    let Some(open) = provided.find('(') else {
        return Vec::new();
    };
    let Some(close) = matching_paren(&provided[open + 1..]) else {
        return Vec::new();
    };

    split_top_level(&provided[open + 1..open + 1 + close], ',')
        .into_iter()
        .filter_map(|part| normalize_type(part))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_provides() {
        let bindings = parse("@Provides fun provideRepo(): Repo");

        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].kind, "provides");
        assert_eq!(bindings[0].provided, "provideRepo");
        assert_eq!(bindings[0].target, "Repo");
    }

    #[test]
    fn parses_binds() {
        let bindings = parse("@Binds fun bindRepo(impl: RepoImpl): Repo");

        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].kind, "binds");
        assert_eq!(bindings[0].provided, "bindRepo");
        assert_eq!(bindings[0].target, "Repo");
    }

    #[test]
    fn parses_inject() {
        let bindings = parse("class RepoImpl @Inject constructor(private val api: Api)");

        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].kind, "inject");
        assert_eq!(bindings[0].provided, "constructor");
        assert_eq!(bindings[0].target, "RepoImpl");
    }

    #[test]
    fn sorts_by_target_then_kind() {
        let bindings = parse(
            "@Provides fun z(): B\n\
             @Provides fun a(): A\n\
             @Binds fun m(impl: AImpl): A",
        );

        let pairs: Vec<(&str, &str)> = bindings
            .iter()
            .map(|binding| (binding.target.as_str(), binding.kind.as_str()))
            .collect();
        assert_eq!(pairs, [("A", "binds"), ("A", "provides"), ("B", "provides")]);
    }

    #[test]
    fn provider_for_found_and_missing() {
        let bindings = parse("@Provides fun provideRepo(): Repo");

        assert_eq!(
            provider_for(&bindings, "Repo").map(|binding| binding.provided.as_str()),
            Some("provideRepo")
        );
        assert!(provider_for(&bindings, "Missing").is_none());
    }

    #[test]
    fn trace_lists_parameters() {
        let bindings = parse(
            "@Provides fun provideRepo(retrofit: Retrofit, okhttp: OkHttp): Repo\n\
             @Provides fun provideRetrofit(): Retrofit",
        );

        assert_eq!(
            trace(&bindings, "Repo"),
            [
                "Repo <- provideRepo(Retrofit, OkHttp)",
                "Retrofit <- provideRetrofit",
                "OkHttp",
            ]
        );
    }

    #[test]
    fn trace_cycle_terminates() {
        let bindings = parse(
            "@Provides fun provideA(b: B): A\n\
             @Provides fun provideB(a: A): B",
        );

        assert_eq!(
            trace(&bindings, "A"),
            ["A <- provideA(B)", "B <- provideB(A)"]
        );
    }

    #[test]
    fn ambiguous_targets_are_distinct_only() {
        let bindings = parse(
            "@Provides fun one(): Repo\n\
             @Binds fun two(impl: RepoImpl): Repo\n\
             @Provides fun unique(): Api\n\
             @Provides fun unique(): Api",
        );

        assert_eq!(ambiguous(&bindings), ["Repo"]);
    }

    #[test]
    fn summary_counts_bindings_and_ambiguity() {
        let bindings = parse(
            "@Provides fun one(): Repo\n\
             @Binds fun two(impl: RepoImpl): Repo\n\
             @Provides fun unique(): Api",
        );

        assert_eq!(summary(&bindings), "3 binding(s): 1 ambiguous");
    }

    #[test]
    fn empty_input_has_no_bindings() {
        assert!(parse("").is_empty());
        assert!(ambiguous(&[]).is_empty());
        assert!(trace(&[], "Repo").is_empty());
        assert_eq!(summary(&[]), "0 binding(s): 0 ambiguous");
    }

    #[test]
    fn trace_reads_a_signature_already_in_provided() {
        let bindings = vec![Binding {
            kind: "provides".to_string(),
            provided: "provideRepo(Retrofit, OkHttp)".to_string(),
            target: "Repo".to_string(),
        }];

        assert_eq!(
            trace(&bindings, "Repo"),
            [
                "Repo <- provideRepo(Retrofit, OkHttp)",
                "Retrofit",
                "OkHttp",
            ]
        );
    }
}
