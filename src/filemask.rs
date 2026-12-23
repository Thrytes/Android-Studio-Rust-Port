//! Include/exclude file masks for Find in Files (`*.kt,*.java` / `!build/*`).
//!
//! A mask is the single line the user types in the dialog, not a regex: only
//! `*`, `?` and `**` are special. Matching is always case-insensitive because
//! the IDE targets Windows, where the file system usually is, and a `*.KT`
//! filter must still find `Main.kt`. A pattern without a separator is matched
//! against the file name, so `*.kt` applies at any depth without `**`.

/// The parsed include and exclude patterns, in the order the user wrote them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Masks {
    pub include: Vec<String>,
    pub exclude: Vec<String>,
}

/// Split a mask line into include and exclude globs.
///
/// A leading `!` turns an entry into an exclude. Whitespace is trimmed and
/// empty entries (`a,,b` or a trailing comma) are dropped, so a half-typed
/// mask can never match the empty file name.
pub fn parse(mask: &str) -> Masks {
    let mut masks = Masks::default();
    for entry in mask.split(',') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        match entry.strip_prefix('!') {
            Some(rest) => {
                let rest = rest.trim();
                // A bare `!` is not a pattern. Skipping it means "exclude
                // nothing", which is safer than excluding everything.
                if !rest.is_empty() {
                    masks.exclude.push(rest.to_string());
                }
            }
            None => masks.include.push(entry.to_string()),
        }
    }
    masks
}

/// Whether `path` (project-relative) passes the masks.
///
/// Excludes always win: `*.kt,!build/*` must not search generated Kotlin.
/// With no include patterns the include side is open, so a mask of only
/// excludes reads as "everything except ...".
pub fn accepts(masks: &Masks, path: &str) -> bool {
    let path = normalize(path);
    let name = file_name(&path);
    if masks
        .exclude
        .iter()
        .any(|pattern| matches_pattern(pattern, &path, name))
    {
        return false;
    }
    if masks.include.is_empty() {
        return true;
    }
    masks
        .include
        .iter()
        .any(|pattern| matches_pattern(pattern, &path, name))
}

/// Forward slashes and no leading `./`, so `src\a.kt` and `./src/a.kt` match
/// the same patterns as `src/a.kt`.
fn normalize(path: &str) -> String {
    let path = path.replace('\\', "/");
    let mut trimmed = path.as_str();
    while let Some(rest) = trimmed.strip_prefix("./") {
        trimmed = rest;
    }
    trimmed.to_string()
}

/// The last path component. Patterns without `/` only ever see this.
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Match one user pattern against either the file name or the full path.
fn matches_pattern(pattern: &str, path: &str, name: &str) -> bool {
    let pattern = normalize(pattern);
    // A separator in the pattern makes it a path pattern; otherwise it can
    // only describe a file name, like `*.kt` or `Main?.java`.
    let target = if pattern.contains('/') { path } else { name };
    glob_match(&pattern.to_lowercase(), &target.to_lowercase())
}

/// Match one glob against one string. `*` and `?` stop at `/`, `**` does not.
fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    // dp[j] is "the pattern consumed so far matches the first j text chars".
    // A row per pattern char keeps the many-star cases linear instead of
    // exponential backtracking.
    let mut dp = vec![false; text.len() + 1];
    dp[0] = true;
    let mut i = 0;
    while i < pattern.len() {
        let mut next = vec![false; text.len() + 1];
        match pattern[i] {
            '*' => {
                // A run of stars is one star that also crosses separators:
                // `***` means the same as `**`.
                let mut deep = false;
                while i + 1 < pattern.len() && pattern[i + 1] == '*' {
                    deep = true;
                    i += 1;
                }
                let mut reachable = false;
                for j in 0..=text.len() {
                    if dp[j] {
                        reachable = true;
                    }
                    next[j] = reachable;
                    // A single star may not swallow a separator; `**` may.
                    if !deep && j < text.len() && text[j] == '/' {
                        reachable = false;
                    }
                }
            }
            '?' => {
                for j in 0..text.len() {
                    if dp[j] && text[j] != '/' {
                        next[j + 1] = true;
                    }
                }
            }
            literal => {
                for j in 0..text.len() {
                    if dp[j] && text[j] == literal {
                        next[j + 1] = true;
                    }
                }
            }
        }
        dp = next;
        i += 1;
    }
    dp[text.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_mask_includes_everything() {
        let masks = parse("");
        assert!(masks.include.is_empty() && masks.exclude.is_empty());
        assert!(accepts(&masks, "src/Main.kt"));
        assert!(accepts(&masks, "build/tmp/Main.class"));
    }

    #[test]
    fn whitespace_commas_and_a_bare_bang_are_ignored() {
        let masks = parse(" , !, ,, ");
        assert!(masks.include.is_empty() && masks.exclude.is_empty());
        assert!(accepts(&masks, "anything/at/all.txt"));
    }

    #[test]
    fn a_single_include_is_a_file_name_glob() {
        let masks = parse("*.kt");
        assert!(accepts(&masks, "Main.kt"));
        assert!(
            accepts(&masks, "src/ui/deep/Main.kt"),
            "no slash: any depth"
        );
        assert!(!accepts(&masks, "Main.java"));
        assert!(!accepts(&masks, "src/Main.java"));
    }

    #[test]
    fn multiple_includes_are_ored() {
        let masks = parse("*.kt, *.java");
        assert_eq!(masks.include, vec!["*.kt", "*.java"]);
        assert!(accepts(&masks, "a/A.kt"));
        assert!(accepts(&masks, "a/A.java"));
        assert!(!accepts(&masks, "a/A.xml"));
    }

    #[test]
    fn exclusion_overrides_an_include() {
        let masks = parse("*.kt,!build/*");
        assert_eq!(masks.exclude, vec!["build/*"]);
        assert!(accepts(&masks, "src/Main.kt"));
        assert!(!accepts(&masks, "build/Generated.kt"));
    }

    #[test]
    fn excludes_apply_even_without_includes() {
        let masks = parse("!*.class");
        assert!(accepts(&masks, "src/Main.kt"));
        assert!(!accepts(&masks, "out/Main.class"));
    }

    #[test]
    fn directory_patterns_cross_separators_with_double_star() {
        let masks = parse("!build/**");
        assert!(
            !accepts(&masks, "build/a/b/Main.kt"),
            "** spans directories"
        );
        assert!(
            !accepts(&masks, "build\\a\\Main.kt"),
            "backslashes normalize"
        );
        assert!(
            accepts(&masks, "src/build/Main.kt"),
            "anchored at the start"
        );
        assert!(accepts(&masks, "src/Main.kt"));
    }

    #[test]
    fn single_star_stops_at_separators() {
        let masks = parse("build/*");
        assert!(accepts(&masks, "build/Main.kt"));
        assert!(!accepts(&masks, "build/a/Main.kt"), "one level only");
    }

    #[test]
    fn question_mark_matches_exactly_one_character() {
        let masks = parse("?.kt");
        assert!(accepts(&masks, "a.kt"));
        assert!(accepts(&masks, "src/A.kt"));
        assert!(!accepts(&masks, "ab.kt"));
        assert!(!accepts(&masks, ".kt"));
    }

    #[test]
    fn matching_is_case_insensitive() {
        let masks = parse("*.KT,!BUILD/**");
        assert!(accepts(&masks, "src/main.kt"));
        assert!(accepts(&masks, "Src/Main.Kt"));
        assert!(!accepts(&masks, "Build/Gen.kt"));
        assert!(!accepts(&masks, "build/gen.KT"));
    }

    #[test]
    fn a_pattern_without_a_slash_never_sees_directories() {
        let masks = parse("build");
        assert!(accepts(&masks, "src/build"), "matches the file name");
        assert!(!accepts(&masks, "build/Main.kt"), "directory part ignored");
    }
}
