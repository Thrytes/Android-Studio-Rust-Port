//! Test recording with Espresso: turn recorded UI actions into editable test code.
//!
//! The recorder emits a tiny line-based script - `click "Login"`,
//! `type "user" into "Name"` - which is parsed into [`UiAction`]s, validated and
//! rendered as a JUnit4 test method. Everything is std only, and no function
//! panics on malformed input: unknown lines are skipped and an unusable
//! recording comes back as `Err`.

/// One kind of interaction the recorder can capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    Click,
    Type,
    Swipe,
    Assert,
}

/// A single recorded interaction: what happened, where, and with what text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiAction {
    pub kind: ActionKind,
    pub target: String,
    pub text: Option<String>,
}

/// Build an action from borrowed pieces so parsing stays allocation-light.
fn action(kind: ActionKind, target: &str, text: Option<&str>) -> UiAction {
    UiAction {
        kind,
        target: target.to_string(),
        text: text.map(str::to_string),
    }
}

/// Split a recording line into words, stripping double quotes.
///
/// Quotes only group words (a target may contain spaces); they never reach the
/// output. Unmatched quotes are tolerated - the rest of the line still parses.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
    for ch in line.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            ch if ch.is_whitespace() && !quoted => {
                if started {
                    out.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            ch => {
                current.push(ch);
                started = true;
            }
        }
    }
    if started {
        out.push(current);
    }
    out
}

/// Parse one line, or `None` when it is not a recognizable action.
fn parse_line(line: &str) -> Option<UiAction> {
    let words = words(line);
    match words.first()?.as_str() {
        "click" => Some(action(ActionKind::Click, words.get(1)?, None)),
        "type" => {
            let text = words.get(1)?;
            // `type "user" into "Name"`: "into" is optional noise, the target
            // is whichever word follows it (or follows the text).
            let target = match words.get(2).map(String::as_str) {
                Some("into") => words.get(3)?,
                _ => words.get(2)?,
            };
            Some(action(ActionKind::Type, target, Some(text)))
        }
        "swipe" => Some(action(ActionKind::Swipe, words.get(1)?, None)),
        "assert" => {
            // `assert visible "Home"` and `assert "Home"` mean the same thing.
            let target = match words.get(1).map(String::as_str) {
                Some("visible") => words.get(2)?,
                _ => words.get(1)?,
            };
            Some(action(ActionKind::Assert, target, None))
        }
        _ => None,
    }
}

/// Parse a whole recording; unrecognized or incomplete lines are skipped.
pub fn parse_recording(text: &str) -> Vec<UiAction> {
    text.lines().filter_map(parse_line).collect()
}

/// Escape a value as a Java string literal so generated code always compiles.
fn quoted(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// Espresso view interaction for a swipe direction; left is the safe default.
fn swipe_call(direction: &str) -> &'static str {
    match direction.to_ascii_lowercase().as_str() {
        "right" => "swipeRight()",
        "up" => "swipeUp()",
        "down" => "swipeDown()",
        _ => "swipeLeft()",
    }
}

/// One Espresso statement for a recorded action.
fn statement(action: &UiAction) -> String {
    match action.kind {
        ActionKind::Click => format!(
            "onView(withText({})).perform(click());",
            quoted(&action.target)
        ),
        ActionKind::Type => format!(
            "onView(withText({})).perform(typeText({}));",
            quoted(&action.target),
            quoted(action.text.as_deref().unwrap_or(""))
        ),
        ActionKind::Swipe => format!("onView(isRoot()).perform({});", swipe_call(&action.target)),
        ActionKind::Assert => format!(
            "onView(withText({})).check(matches(isDisplayed()));",
            quoted(&action.target)
        ),
    }
}

/// Render the recording as a JUnit4 test method named `class`.
pub fn espresso_code(actions: &[UiAction], class: &str) -> String {
    let mut code = format!("@Test\npublic void {}() {{\n", class);
    for action in actions {
        code.push_str("    ");
        code.push_str(&statement(action));
        code.push('\n');
    }
    code.push('}');
    code
}

/// Check that a recording is usable before generating code from it.
pub fn validate(actions: &[UiAction]) -> Result<(), String> {
    if actions.is_empty() {
        return Err("nothing was recorded".to_string());
    }
    for action in actions {
        if action.target.trim().is_empty() {
            return Err(format!("{:?} action has no target", action.kind));
        }
        // A Type without text would emit typeText("") - reject it instead.
        if action.kind == ActionKind::Type && action.text.as_deref().is_none_or(str::is_empty) {
            return Err(format!("type action for \"{}\" has no text", action.target));
        }
    }
    Ok(())
}

/// Full JUnit4/Espresso test class around the recorded method.
///
/// `package` may be empty (no package line). Class and method names fall back
/// to `RecordedTest`/`recordedTest` when blank. An unusable recording returns
/// the [`validate`] error instead of code that cannot compile.
pub fn espresso_class(
    actions: &[UiAction],
    package: &str,
    class: &str,
    method: &str,
) -> Result<String, String> {
    validate(actions)?;
    let package = package.trim();
    let class = if class.trim().is_empty() {
        "RecordedTest"
    } else {
        class.trim()
    };
    let method = if method.trim().is_empty() {
        "recordedTest"
    } else {
        method.trim()
    };

    let mut code = String::new();
    if !package.is_empty() {
        code.push_str(&format!("package {package};\n\n"));
    }
    code.push_str(
        "import static androidx.test.espresso.Espresso.onView;\n\
         import static androidx.test.espresso.action.ViewActions.click;\n\
         import static androidx.test.espresso.action.ViewActions.swipeDown;\n\
         import static androidx.test.espresso.action.ViewActions.swipeLeft;\n\
         import static androidx.test.espresso.action.ViewActions.swipeRight;\n\
         import static androidx.test.espresso.action.ViewActions.swipeUp;\n\
         import static androidx.test.espresso.action.ViewActions.typeText;\n\
         import static androidx.test.espresso.assertion.ViewAssertions.matches;\n\
         import static androidx.test.espresso.matcher.ViewMatchers.isDisplayed;\n\
         import static androidx.test.espresso.matcher.ViewMatchers.isRoot;\n\
         import static androidx.test.espresso.matcher.ViewMatchers.withText;\n\
         import org.junit.Test;\n\n",
    );
    code.push_str(&format!("public class {class} {{\n"));
    for line in espresso_code(actions, method).lines() {
        code.push_str("    ");
        code.push_str(line);
        code.push('\n');
    }
    code.push_str("}\n");
    Ok(code)
}

/// Whether `text` keeps `open`/`close` balanced and never closes early.
fn balanced(text: &str, open: char, close: char) -> bool {
    let mut depth = 0i32;
    for ch in text.chars() {
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            // A closer before its opener can never be repaired by editing later.
            if depth < 0 {
                return false;
            }
        }
    }
    depth == 0
}

/// Whether generated code is worth opening in the editor.
///
/// This is a coarse gate, not a parser: it only checks that there is something
/// to edit and that parentheses and braces are balanced.
pub fn editable(code: &str) -> bool {
    !code.trim().is_empty() && balanced(code, '(', ')') && balanced(code, '{', '}')
}

/// Human-readable one-liner: total actions plus a per-kind breakdown.
pub fn summary(actions: &[UiAction]) -> String {
    let kinds = [
        ("click", ActionKind::Click),
        ("type", ActionKind::Type),
        ("swipe", ActionKind::Swipe),
        ("assert", ActionKind::Assert),
    ];
    let counts: Vec<String> = kinds
        .iter()
        .filter_map(|(name, kind)| {
            let count = actions.iter().filter(|action| action.kind == *kind).count();
            (count > 0).then(|| format!("{} {}", count, name))
        })
        .collect();
    let mut out = format!("{} recorded action(s)", actions.len());
    if !counts.is_empty() {
        out.push_str(": ");
        out.push_str(&counts.join(", "));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_click() {
        let actions = parse_recording("click \"Login\"");
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].kind, ActionKind::Click);
        assert_eq!(actions[0].target, "Login");
        assert_eq!(actions[0].text, None);
    }

    #[test]
    fn parses_type_into() {
        let actions = parse_recording("type \"user\" into \"Name\"");
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].kind, ActionKind::Type);
        assert_eq!(actions[0].target, "Name");
        assert_eq!(actions[0].text.as_deref(), Some("user"));
    }

    #[test]
    fn parses_swipe_and_assert() {
        let actions = parse_recording("swipe left\nassert visible \"Home\"");
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0].kind, ActionKind::Swipe);
        assert_eq!(actions[0].target, "left");
        assert_eq!(actions[1].kind, ActionKind::Assert);
        assert_eq!(actions[1].target, "Home");
    }

    #[test]
    fn skips_unknown_lines() {
        let actions = parse_recording("click \"Login\"\nwait 500\n\nclick\n???");
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].target, "Login");
    }

    #[test]
    fn espresso_code_contains_click_and_type() {
        let actions = parse_recording("click \"Login\"\ntype \"user\" into \"Name\"");
        let code = espresso_code(&actions, "loginTest");
        assert!(code.starts_with("@Test\npublic void loginTest() {\n"));
        assert!(code.contains("onView(withText(\"Login\")).perform(click());"));
        assert!(code.contains("onView(withText(\"Name\")).perform(typeText(\"user\"));"));
        assert!(code.ends_with('}'));
    }

    #[test]
    fn validate_rejects_empty_recording() {
        assert_eq!(validate(&[]), Err("nothing was recorded".to_string()));
    }

    #[test]
    fn validate_rejects_type_without_text() {
        let actions = vec![UiAction {
            kind: ActionKind::Type,
            target: "Name".to_string(),
            text: None,
        }];
        assert!(validate(&actions).is_err());
        // The same action with text is fine.
        let actions = parse_recording("type \"user\" into \"Name\"");
        assert_eq!(validate(&actions), Ok(()));
    }

    #[test]
    fn editable_checks_balance() {
        assert!(editable(
            "@Test\npublic void t() {\n    onView(withText(\"A\")).perform(click());\n}"
        ));
        assert!(!editable(""));
        assert!(!editable("   "));
        assert!(!editable("void t() {"));
        assert!(!editable("void t() }"));
        assert!(!editable("void t()) {"));
    }

    #[test]
    fn summary_counts_by_kind() {
        let actions = parse_recording(
            "click \"A\"\nclick \"B\"\ntype \"x\" into \"C\"\nassert visible \"D\"",
        );
        assert_eq!(
            summary(&actions),
            "4 recorded action(s): 2 click, 1 type, 1 assert"
        );
        assert_eq!(summary(&[]), "0 recorded action(s)");
    }

    #[test]
    fn validate_rejects_an_empty_target() {
        let actions = vec![UiAction {
            kind: ActionKind::Click,
            target: "  ".to_string(),
            text: None,
        }];
        assert!(validate(&actions).is_err());
    }

    #[test]
    fn espresso_class_wraps_the_method_with_imports() {
        let actions = parse_recording("click \"Login\"\nswipe up");
        let code = espresso_class(&actions, "com.example", "LoginTest", "loginWorks").unwrap();

        assert!(code.starts_with("package com.example;\n\n"));
        assert!(code.contains("import static androidx.test.espresso.Espresso.onView;"));
        assert!(code.contains("public class LoginTest {"));
        assert!(code.contains("    @Test"));
        assert!(code.contains("    public void loginWorks() {"));
        assert!(code.contains("onView(isRoot()).perform(swipeUp());"));
        assert!(code.ends_with("}\n"));
        assert!(editable(&code));

        // A blank package omits the package line, blank names get defaults.
        let bare = espresso_class(&actions, " ", "", "").unwrap();
        assert!(!bare.contains("package "));
        assert!(bare.contains("public class RecordedTest {"));
        assert!(bare.contains("public void recordedTest() {"));
        // An unusable recording is refused, not rendered.
        assert!(espresso_class(&[], "", "", "").is_err());
    }
}
