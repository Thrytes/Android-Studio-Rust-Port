//! Repository author identity for the VCS settings pane.
//!
//! Git keeps the author in `user.name` / `user.email`, either once in the
//! global config or per repository (`[user "path"]`). This module parses that
//! config text, resolves the identity that applies to one repository, edits a
//! single scope, and renders the `git config` commands that apply the change.
//! Only the `[user...]` sections matter here; everything else is skipped.

/// Scope name used for the identity that applies everywhere.
const GLOBAL: &str = "global";

/// One author identity: the pair git stores as `user.name` and `user.email`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    pub name: String,
    pub email: String,
}

/// Parse `git config` text into `(scope, identity)` pairs sorted by scope.
///
/// `[user]` maps to the `global` scope and `[user "path"]` to that repository
/// path. Later values win, as they do in git itself. A scope that sets only
/// one field keeps the other empty. The compact `[user] name = A` notation is
/// accepted too, although real config files put one pair per line.
pub fn parse(text: &str) -> Vec<(String, Identity)> {
    let mut configs: Vec<(String, Identity)> = Vec::new();
    // Section currently being read; `None` inside sections that are not
    // `[user...]` (for example `[core]`), whose keys carry no identity.
    let mut scope: Option<String> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            // The last `]` closes the header, so a quoted path may contain one.
            scope = match line.rfind(']') {
                Some(end) => {
                    let scope = section_scope(&line[1..end]);
                    if let Some(scope) = scope.as_deref() {
                        apply_inline(&line[end + 1..], scope, &mut configs);
                    }
                    scope
                }
                // An unterminated header cannot be trusted; drop the scope.
                None => None,
            };
            continue;
        }
        if let Some(scope) = scope.as_deref() {
            apply_line(line, scope, &mut configs);
        }
    }
    // Callers list and compare scopes, so a stable order is part of the API.
    configs.sort_by(|a, b| a.0.cmp(&b.0));
    configs
}

/// Identity that applies to `repo`: the repository scope wins over `global`.
pub fn effective<'a>(configs: &'a [(String, Identity)], repo: &str) -> Option<&'a Identity> {
    // The repository scope overrides the global one, so look for it first and
    // only fall back when the repository has no identity of its own.
    configs
        .iter()
        .find(|(scope, _)| scope == repo)
        .or_else(|| configs.iter().find(|(scope, _)| scope == GLOBAL))
        .map(|(_, identity)| identity)
}

/// Replace the identity of `scope`, or append it when the scope is new.
///
/// The input is left untouched and the existing order is preserved: a
/// replaced entry stays in place and a new scope goes to the end.
pub fn set(
    configs: &[(String, Identity)],
    scope: &str,
    identity: Identity,
) -> Vec<(String, Identity)> {
    let mut updated = configs.to_vec();
    let index = match updated.iter().position(|(existing, _)| existing == scope) {
        Some(index) => index,
        None => {
            updated.push((scope.to_string(), Identity::default()));
            updated.len() - 1
        }
    };
    updated[index].1 = identity;
    updated
}

/// The two `git config` commands that write `identity` into `scope`.
///
/// The global scope writes the user config (`--global`); a repository scope
/// writes the config of the repository git finds from the working directory.
pub fn command(scope: &str, identity: &Identity) -> String {
    let flag = if scope == GLOBAL { "--global " } else { "" };
    format!(
        "git config {flag}user.name {} && git config {flag}user.email {}",
        quote(&identity.name),
        quote(&identity.email)
    )
}

/// One-line description, e.g. `2 identity scope(s): global, repo-path`.
pub fn summary(configs: &[(String, Identity)]) -> String {
    if configs.is_empty() {
        return "0 identity scope(s)".to_string();
    }
    let scopes: Vec<&str> = configs.iter().map(|(scope, _)| scope.as_str()).collect();
    format!("{} identity scope(s): {}", scopes.len(), scopes.join(", "))
}

/// Scope named by one section header: `[user]` or `[user "path"]`.
fn section_scope(header: &str) -> Option<String> {
    let header = header.trim();
    if header.eq_ignore_ascii_case("user") {
        return Some(GLOBAL.to_string());
    }
    let (name, arg) = header.split_once(char::is_whitespace)?;
    if !name.eq_ignore_ascii_case("user") {
        return None;
    }
    let arg = arg.trim();
    // `[user "path"]`: the quoted argument is the repository scope.
    if arg.len() >= 2 && arg.starts_with('"') && arg.ends_with('"') {
        Some(unescape(&arg[1..arg.len() - 1]))
    } else if arg.is_empty() {
        Some(GLOBAL.to_string())
    } else {
        Some(arg.to_string())
    }
}

/// Read one `key = value` line into the current scope.
fn apply_line(line: &str, scope: &str, configs: &mut Vec<(String, Identity)>) {
    if let Some((key, value)) = line.split_once('=') {
        set_key(configs, scope, key, value);
    }
}

/// Read `key = value` pairs that follow a section header on the same line.
///
/// The compact notation only carries single-token values; line-oriented
/// configs (the real format) keep full values through [`apply_line`].
fn apply_inline(text: &str, scope: &str, configs: &mut Vec<(String, Identity)>) {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut i = 0;
    while i + 2 < tokens.len() {
        if tokens[i + 1] == "=" {
            set_key(configs, scope, tokens[i], tokens[i + 2]);
            i += 3;
        } else {
            i += 1;
        }
    }
}

/// Store `name` or `email` under `scope`, creating the entry on first use.
fn set_key(configs: &mut Vec<(String, Identity)>, scope: &str, key: &str, raw: &str) {
    let key = key.trim();
    let is_name = key.eq_ignore_ascii_case("name");
    if !is_name && !key.eq_ignore_ascii_case("email") {
        // Other user settings (signing key, ...) are not author identity.
        return;
    }
    let value = unquote(raw);
    let index = match configs.iter().position(|(existing, _)| existing == scope) {
        Some(index) => index,
        None => {
            configs.push((scope.to_string(), Identity::default()));
            configs.len() - 1
        }
    };
    if is_name {
        configs[index].1.name = value;
    } else {
        configs[index].1.email = value;
    }
}

/// Drop git's quoting: surrounding quotes plus backslash escapes.
fn unquote(raw: &str) -> String {
    let value = raw.trim();
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        return unescape(&value[1..value.len() - 1]);
    }
    // Outside quotes, `#` and `;` start a comment that is not part of the value.
    let end = value.find(['#', ';']).unwrap_or(value.len());
    value[..end].trim_end().to_string()
}

/// Remove the backslash from escaped characters.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Double-quote one command argument, escaping what a double quote treats
/// specially. The same form works in PowerShell and POSIX shells.
fn quote(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        if c == '"' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(name: &str, email: &str) -> Identity {
        Identity {
            name: name.to_string(),
            email: email.to_string(),
        }
    }

    #[test]
    fn parse_global_and_repo_sorted() {
        // The repository section comes first in the text; the result is sorted.
        let text =
            "[user \"repo-path\"]\n\tname = B\n\temail = b@x\n[user]\n\tname = A\n\temail = a@x\n";
        assert_eq!(
            parse(text),
            vec![
                ("global".to_string(), identity("A", "a@x")),
                ("repo-path".to_string(), identity("B", "b@x")),
            ]
        );
    }

    #[test]
    fn parse_compact_header_pairs() {
        assert_eq!(
            parse("[user] name = A email = a@x"),
            vec![("global".to_string(), identity("A", "a@x"))]
        );
    }

    #[test]
    fn parse_ignores_other_sections_and_partial_scopes() {
        let configs = parse("[core]\n\teditor = vim\n[user]\n\tname = A\n\tsigningkey = K\n");
        assert_eq!(
            configs,
            vec![("global".to_string(), identity("A", ""))],
            "only [user] keys with a name or email create a scope"
        );
    }

    #[test]
    fn effective_repo_wins() {
        let configs = vec![
            ("global".to_string(), identity("A", "a@x")),
            ("repo".to_string(), identity("B", "b@x")),
        ];
        assert_eq!(effective(&configs, "repo"), Some(&identity("B", "b@x")));
    }

    #[test]
    fn effective_global_only() {
        let configs = vec![("global".to_string(), identity("A", "a@x"))];
        assert_eq!(effective(&configs, "other"), Some(&identity("A", "a@x")));
    }

    #[test]
    fn effective_none() {
        assert_eq!(effective(&[], "repo"), None);
        let repo_only = vec![("repo".to_string(), identity("B", "b@x"))];
        assert_eq!(
            effective(&repo_only, "other"),
            None,
            "a different repository scope is not a fallback"
        );
    }

    #[test]
    fn set_replaces() {
        let configs = vec![("global".to_string(), identity("A", "a@x"))];
        let updated = set(&configs, "global", identity("C", "c@x"));
        assert_eq!(updated, vec![("global".to_string(), identity("C", "c@x"))]);
        assert_eq!(configs[0].1.name, "A", "the input is not mutated");
    }

    #[test]
    fn set_appends() {
        let configs = vec![("global".to_string(), identity("A", "a@x"))];
        let updated = set(&configs, "repo", identity("B", "b@x"));
        assert_eq!(updated.len(), 2);
        assert_eq!(updated[1], ("repo".to_string(), identity("B", "b@x")));
    }

    #[test]
    fn command_global() {
        assert_eq!(
            command("global", &identity("A", "a@x")),
            "git config --global user.name \"A\" && git config --global user.email \"a@x\""
        );
    }

    #[test]
    fn command_local() {
        assert_eq!(
            command("repo-path", &identity("B", "b@x")),
            "git config user.name \"B\" && git config user.email \"b@x\""
        );
    }

    #[test]
    fn summary_lists_scopes() {
        let configs = parse("[user]\nname = A\n[user \"repo-path\"]\nname = B\n");
        assert_eq!(summary(&configs), "2 identity scope(s): global, repo-path");
        assert_eq!(summary(&[]), "0 identity scope(s)");
    }

    #[test]
    fn empty_text() {
        assert!(parse("").is_empty());
        assert!(parse("  \n# just a comment\n\n").is_empty());
    }
}
