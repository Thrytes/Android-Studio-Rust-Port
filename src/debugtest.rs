//! Debugging a single instrumentation test.
//!
//! The IDE can start one test method under the debugger instead of the whole
//! suite. A target is named `com.app.FooTest#testBar`; the launch command runs
//! `am instrument` with `-e debug true` so the process waits for the debugger,
//! and the editor needs the line of the method body to place the initial
//! breakpoint. Source scanning is heuristic: it prefers a real declaration
//! over a call site and gives up when it cannot tell them apart.
//!
//! Only the standard library is used, so the module compiles standalone.

/// One test method to debug.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestTarget {
    /// Fully qualified test class, such as `com.app.FooTest`.
    pub class: String,
    /// Test method, such as `testBar`.
    pub method: String,
}

/// Parse `com.app.FooTest#testBar`.
///
/// The first whitespace-separated token that contains `#` is used, so a line
/// copied from a report with trailing text still parses. An empty class or
/// method is rejected rather than producing a half target.
pub fn parse(text: &str) -> Option<TestTarget> {
    let token = text.split_whitespace().find(|token| token.contains('#'))?;
    let (class, method) = token.split_once('#')?;
    let class = class.trim();
    let method = method.trim();

    if class.is_empty() || method.is_empty() {
        return None;
    }

    Some(TestTarget {
        class: class.to_string(),
        method: method.to_string(),
    })
}

/// `am instrument` command that waits for a debugger on one test method.
///
/// `package` is the trailing `package/runner` component that `am instrument`
/// expects, for example `com.app.test/androidx.test.runner.AndroidJUnitRunner`.
/// `-e debug true` makes the test process wait for the debugger, and `-w`
/// keeps adb attached until the run finishes.
pub fn debug_command(serial: &str, package: &str, target: &TestTarget) -> String {
    format!("adb -s {serial} shell {}", instrument_args(package, target))
}

/// The device-side `am instrument` arguments for one test under the debugger.
pub fn instrument_args(package: &str, target: &TestTarget) -> String {
    format!(
        "am instrument -e class {}#{} -e debug true -w {package}",
        target.class, target.method
    )
}

/// 1-based line of the declaration of `method` in Kotlin or Java source.
///
/// Comments are ignored and qualified calls such as `foo.testBar()` are not
/// declarations. For Java the token before the name must look like a return
/// type or modifier, which rejects expression prefixes such as
/// `assertEquals(1,`. The returned line is the declaration itself, where a
/// breakpoint stops on entry to the body.
pub fn breakpoint_line(source: &str, method: &str) -> Option<usize> {
    let needle = format!("{method}(");

    for (index, raw) in source.lines().enumerate() {
        let line = raw.trim();
        if line.starts_with("//") || line.starts_with('*') {
            continue;
        }
        let Some(position) = line.find(&needle) else {
            continue;
        };
        let before = line[..position].trim_end();
        // A dot before the name means a qualified call, not a declaration.
        if before.ends_with('.') {
            continue;
        }
        let Some(last) = before.split_whitespace().last() else {
            continue;
        };
        if before.ends_with("fun") || is_type_token(last) {
            return Some(index + 1);
        }
    }

    None
}

/// Whether a token can precede a method name in a declaration.
///
/// Types and modifiers are identifiers, possibly generic or array shaped.
/// Tokens carrying expression punctuation, such as `assertEquals(1,`, cannot
/// be a return type.
fn is_type_token(token: &str) -> bool {
    !token.is_empty()
        && token
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '<' | '>' | '[' | ']' | '?' | '.'))
}

/// 1-based line of the first statement inside `method`'s body.
///
/// Stopping there is "inside the body", unlike the declaration line where the
/// breakpoint fires on entry. Falls back to the declaration line when the body
/// is empty or expression-bodied (`fun x() = ...`), which is still a valid
/// place to stop.
pub fn body_line(source: &str, method: &str) -> Option<usize> {
    let declaration = breakpoint_line(source, method)?;
    let mut opened = false;

    for (index, line) in source.lines().enumerate().skip(declaration - 1) {
        if !opened {
            let Some(brace) = line.find('{') else {
                // An expression body has no brace: stop on the declaration.
                if index > declaration - 1 && line.trim_start().starts_with('=') {
                    return Some(declaration);
                }
                continue;
            };
            opened = true;
            if is_statement(&line[brace + 1..]) {
                return Some(index + 1);
            }
        } else if is_statement(line) {
            return Some(index + 1);
        }
    }

    Some(declaration)
}

/// Whether a line holds something the debugger could stop on.
fn is_statement(line: &str) -> bool {
    let line = line.trim();
    !line.is_empty()
        && !line.starts_with("//")
        && !line.starts_with('*')
        && !line.starts_with("/*")
        && !line.starts_with('{')
        && !line.starts_with('}')
}

/// One prepared single-test debug run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugTestPlan {
    pub target: TestTarget,
    /// 1-based line to arm before launching.
    pub breakpoint_line: usize,
    /// Full `adb -s ... shell am instrument ...` command.
    pub command: String,
}

/// Prepare a single-test debug run: validate inputs and locate the stop line.
pub fn plan(
    serial: &str,
    package: &str,
    target: &TestTarget,
    source: &str,
) -> Result<DebugTestPlan, String> {
    if serial.trim().is_empty() {
        return Err("Select a device first.".to_string());
    }
    if package.trim().is_empty() {
        return Err("Set the test package/runner first.".to_string());
    }
    let breakpoint_line = body_line(source, &target.method)
        .ok_or_else(|| format!("{} not found in the open source.", target.method))?;
    Ok(DebugTestPlan {
        target: target.clone(),
        breakpoint_line,
        command: debug_command(serial, package, target),
    })
}

/// One-line label for the target.
pub fn summary(target: &TestTarget) -> String {
    format!("{}#{}", target.class, target.method)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KOTLIN: &str = "\
class FooTest {
    // fun testBar() is documented here
    @Test
    fun testBar() {
        val value = helper.testBar()
    }
}
";

    const JAVA: &str = "\
public class FooTest {
    @Test
    public void testBar() {
        assertEquals(1, testBar());
    }
}
";

    #[test]
    fn parses_class_and_method() {
        let target = parse("com.app.FooTest#testBar").unwrap();

        assert_eq!(target.class, "com.app.FooTest");
        assert_eq!(target.method, "testBar");
    }

    #[test]
    fn parse_ignores_surrounding_text() {
        let target = parse("  run: com.app.FooTest#testBar (1 test)  ").unwrap();

        assert_eq!(summary(&target), "com.app.FooTest#testBar");
    }

    #[test]
    fn parse_rejects_incomplete_targets() {
        assert_eq!(parse("com.app.FooTest"), None);
        assert_eq!(parse("#testBar"), None);
        assert_eq!(parse("com.app.FooTest#"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn debug_command_waits_for_debugger() {
        let target = TestTarget {
            class: "com.app.FooTest".to_string(),
            method: "testBar".to_string(),
        };

        assert_eq!(
            debug_command(
                "emulator-5554",
                "com.app.test/androidx.test.runner.AndroidJUnitRunner",
                &target
            ),
            "adb -s emulator-5554 shell am instrument -e class com.app.FooTest#testBar \
             -e debug true -w com.app.test/androidx.test.runner.AndroidJUnitRunner"
        );
    }

    #[test]
    fn finds_kotlin_declaration_not_call() {
        assert_eq!(breakpoint_line(KOTLIN, "testBar"), Some(4));
    }

    #[test]
    fn finds_java_declaration_not_assertion_argument() {
        assert_eq!(breakpoint_line(JAVA, "testBar"), Some(3));
    }

    #[test]
    fn missing_method_has_no_line() {
        assert_eq!(breakpoint_line(KOTLIN, "testMissing"), None);
        assert_eq!(breakpoint_line("", "testBar"), None);
    }

    #[test]
    fn summary_joins_class_and_method() {
        let target = TestTarget {
            class: "com.app.FooTest".to_string(),
            method: "testBar".to_string(),
        };

        assert_eq!(summary(&target), "com.app.FooTest#testBar");
    }

    #[test]
    fn body_line_is_inside_the_method() {
        assert_eq!(body_line(KOTLIN, "testBar"), Some(5));
        assert_eq!(body_line(JAVA, "testBar"), Some(4));
        assert_eq!(body_line(KOTLIN, "testMissing"), None);
    }

    #[test]
    fn body_line_falls_back_to_the_declaration() {
        let expression = "class Foo {\n    fun testBar() = helper()\n}\n";
        assert_eq!(body_line(expression, "testBar"), Some(2));
        let empty = "class Foo {\n    fun testBar() {\n    }\n}\n";
        assert_eq!(body_line(empty, "testBar"), Some(2));
    }

    #[test]
    fn instrument_args_name_the_test_and_wait_for_the_debugger() {
        let target = TestTarget {
            class: "com.app.FooTest".to_string(),
            method: "testBar".to_string(),
        };
        assert_eq!(
            instrument_args(
                "com.app.test/androidx.test.runner.AndroidJUnitRunner",
                &target
            ),
            "am instrument -e class com.app.FooTest#testBar -e debug true -w \
             com.app.test/androidx.test.runner.AndroidJUnitRunner"
        );
    }

    #[test]
    fn plan_validates_then_locates_the_stop() {
        let target = TestTarget {
            class: "com.app.FooTest".to_string(),
            method: "testBar".to_string(),
        };
        assert_eq!(
            plan("", "pkg/runner", &target, KOTLIN),
            Err("Select a device first.".to_string())
        );
        assert_eq!(
            plan("emulator-5554", "", &target, KOTLIN),
            Err("Set the test package/runner first.".to_string())
        );
        let missing = TestTarget {
            class: target.class.clone(),
            method: "testMissing".to_string(),
        };
        assert!(plan("emulator-5554", "pkg/runner", &missing, KOTLIN).is_err());

        let ready = plan("emulator-5554", "pkg/runner", &target, KOTLIN).unwrap();
        assert_eq!(ready.breakpoint_line, 5);
        assert_eq!(ready.target, target);
        assert!(ready
            .command
            .starts_with("adb -s emulator-5554 shell am instrument"));
    }
}
