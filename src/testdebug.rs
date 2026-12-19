//! Debugging a single test: locate the test method, build the debug launch and
//! follow the debugger handshake (parity item RS-226).
//!
//! "Debug this test" hides three problems behind one action:
//!
//! 1. **Where to stop.** A breakpoint belongs to the test method's body, not to
//!    its annotation or signature, so [`locate_method`] finds the declaration in
//!    Java or Kotlin source and reports the first executable line inside it.
//! 2. **How to launch.** A local JVM test is a Gradle test task with
//!    `--debug-jvm`; an instrumented test is
//!    `adb -s <serial> shell am instrument -w -r -e debug true -e class ...` on a
//!    device. [`TestTarget::debug_args`] builds both command lines.
//! 3. **When to attach.** The runtime announces JDWP with a line such as
//!    `Listening for transport dt_socket at address: 5005`; the debugger must
//!    wait for that port before connecting. [`DebugHandshake`] consumes the
//!    startup output one line at a time.
//!
//! Everything here is std-only and malformed input never panics: unknown lines
//! are ignored, unparsable ports are dropped, and a method that cannot be found
//! is `None`.

/// Instrumentation runner used by AndroidX Test when nothing else is set.
pub const DEFAULT_RUNNER: &str = "androidx.test.runner.AndroidJUnitRunner";

/// Where a selected test executes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestKind {
    /// A JVM unit test run by Gradle on the host.
    LocalJvm,
    /// An instrumented test run through `adb shell am instrument`.
    Instrumented,
}

/// Source language of a located test method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    /// A Java method declaration.
    Java,
    /// A Kotlin `fun` declaration.
    Kotlin,
}

/// One test selected for debugging.
///
/// `class` is fully qualified (`com.app.NoteValidatorTest`) and `method` is the
/// base method name (`rejectsBlankTitle`), without the parameterized suffix the
/// runner may display (`rejectsBlankTitle[2]`). A target with a device serial
/// is instrumented; without one it is a local JVM test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestTarget {
    /// Gradle module without the leading colon (`app`, `core`).
    pub module: String,
    /// Build variant used in the task name (`debug`, `freeDebug`).
    pub variant: String,
    /// Fully qualified test class.
    pub class: String,
    /// Base test method; `None` debugs the whole class.
    pub method: Option<String>,
    /// Device serial for an instrumented run; `None` for a JVM test.
    pub device: Option<String>,
    /// Instrumentation runner class inside the test APK.
    pub runner: String,
    /// Application id of the test APK, used by `am instrument`.
    pub test_package: String,
}

impl TestTarget {
    /// A local JVM test for `class` in `module`/`variant`.
    pub fn jvm(module: &str, variant: &str, class: &str) -> Self {
        Self {
            module: module.trim_matches(':').to_string(),
            variant: variant.to_string(),
            class: class.to_string(),
            method: None,
            device: None,
            runner: DEFAULT_RUNNER.to_string(),
            test_package: default_test_package(class),
        }
    }

    /// An instrumented test for `class` on `device`.
    ///
    /// The test APK id defaults to `<package>.test`, the Gradle convention for
    /// the test application id; use [`with_test_package`](Self::with_test_package)
    /// when the project configures another id.
    pub fn instrumented(module: &str, variant: &str, class: &str, device: &str) -> Self {
        let mut target = Self::jvm(module, variant, class);
        target.device = Some(device.to_string());
        target
    }

    /// Select the method to debug.
    ///
    /// A fully qualified identity (`Class.method` or `Class#method`) is reduced
    /// to the method name. An empty value clears the selection and debugs the
    /// whole class.
    pub fn with_method(mut self, method: &str) -> Self {
        let mut name = method.trim();
        if let Some(rest) = name.strip_prefix(&format!("{}#", self.class)) {
            name = rest;
        }
        if let Some(rest) = name.strip_prefix(&format!("{}.", self.class)) {
            name = rest;
        }
        self.method = if name.is_empty() {
            None
        } else {
            Some(name.to_string())
        };
        self
    }

    /// Override the instrumentation runner.
    pub fn with_runner(mut self, runner: &str) -> Self {
        self.runner = runner.to_string();
        self
    }

    /// Override the test APK application id.
    pub fn with_test_package(mut self, package: &str) -> Self {
        self.test_package = package.to_string();
        self
    }

    /// Whether the target runs on a device or on the host JVM.
    pub fn kind(&self) -> TestKind {
        if self.device.is_some() {
            TestKind::Instrumented
        } else {
            TestKind::LocalJvm
        }
    }

    /// Gradle task for the variant, e.g. `:app:testFreeDebugUnitTest`.
    pub fn gradle_task(&self) -> String {
        let task = format!("test{}UnitTest", capitalize(&self.variant));
        let module = self.module.trim_matches(':');
        if module.is_empty() {
            format!(":{task}")
        } else {
            format!(":{module}:{task}")
        }
    }

    /// Filter in Gradle's `--tests` form: `Class.method` or just `Class`.
    pub fn test_filter(&self) -> String {
        match &self.method {
            Some(method) => format!("{}.{method}", self.class),
            None => self.class.clone(),
        }
    }

    /// Filter in `am instrument`'s `-e class` form: `Class#method` or `Class`.
    pub fn instrumentation_filter(&self) -> String {
        match &self.method {
            Some(method) => format!("{}#{method}", self.class),
            None => self.class.clone(),
        }
    }

    /// The complete debug launch arguments.
    ///
    /// For a JVM test the result is a Gradle invocation:
    /// `:app:testDebugUnitTest --tests "Class.method" --debug-jvm`.
    ///
    /// For an instrumented test it is an adb invocation:
    /// `-s <serial> shell am instrument -w -r -e debug true -e class Class#method <test_apk>/<runner>`.
    pub fn debug_args(&self) -> Vec<String> {
        match self.kind() {
            TestKind::LocalJvm => vec![
                self.gradle_task(),
                "--tests".to_string(),
                self.test_filter(),
                "--debug-jvm".to_string(),
            ],
            TestKind::Instrumented => {
                let serial = self.device.clone().unwrap_or_default();
                let component = if self.runner.is_empty() {
                    self.test_package.clone()
                } else {
                    format!("{}/{}", self.test_package, self.runner)
                };
                vec![
                    "-s".to_string(),
                    serial,
                    "shell".to_string(),
                    "am".to_string(),
                    "instrument".to_string(),
                    "-w".to_string(),
                    "-r".to_string(),
                    "-e".to_string(),
                    "debug".to_string(),
                    "true".to_string(),
                    "-e".to_string(),
                    "class".to_string(),
                    self.instrumentation_filter(),
                    component,
                ]
            }
        }
    }
}

/// A test method found in source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MethodLocation {
    /// 1-based line of the declaration.
    pub line: usize,
    /// 1-based line where a breakpoint belongs: the first statement inside the
    /// body, or the expression line of a Kotlin expression body.
    pub body_line: usize,
    /// Language of the declaration.
    pub language: Language,
}

/// Locate `method` in Java or Kotlin source.
///
/// The scan recognizes Kotlin `fun` declarations (including backticked names
/// such as `` fun `rejects blank title`() ``) and Java method declarations with
/// a recognizable return type. Names are compared case- and
/// punctuation-insensitively, so `rejectsBlankTitle`, `rejects blank title` and
/// the parameterized display name `rejectsBlankTitle[2]` all select the same
/// method.
///
/// The parser is line oriented and tuned for test methods: it does not
/// understand string literals or comments deeply, and a declaration that never
/// closes its parameter list returns `None` instead of panicking.
pub fn locate_method(source: &str, method: &str) -> Option<MethodLocation> {
    let wanted = normalize_method(method);
    if wanted.is_empty() {
        return None;
    }

    let lines: Vec<&str> = source.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") || trimmed.starts_with('*') || trimmed.starts_with("/*") {
            continue;
        }

        if let Some(after_name) = kotlin_declaration(line, &wanted) {
            if let Some(location) =
                finish_declaration(&lines, index, after_name, Language::Kotlin)
            {
                return Some(location);
            }
            continue;
        }

        if let Some(after_name) = java_declaration(line, &wanted) {
            if let Some(location) = finish_declaration(&lines, index, after_name, Language::Java) {
                return Some(location);
            }
        }
    }
    None
}

/// Convenience wrapper returning only the breakpoint line for `method`.
pub fn breakpoint_line(source: &str, method: &str) -> Option<usize> {
    locate_method(source, method).map(|location| location.body_line)
}

/// What is known about a test debug session so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebugState {
    /// No recognized line yet.
    Starting,
    /// The runtime announced it is waiting for a debugger.
    WaitingForDebugger,
    /// JDWP is listening; a debugger may connect to this port.
    Listening {
        /// TCP port printed by the runtime.
        port: u16,
    },
    /// A debugger connected to the target VM.
    Attached,
    /// The launch failed; the message is the first error line seen.
    Failed(String),
}

impl Default for DebugState {
    fn default() -> Self {
        Self::Starting
    }
}

/// Line-by-line reader for the startup output of a debugged test run.
///
/// Recognized lines (case-insensitive where noted):
/// - `Listening for transport dt_socket at address: <port>` sets
///   [`DebugState::Listening`].
/// - `Waiting for debugger` sets [`DebugState::WaitingForDebugger`], unless a
///   port is already known.
/// - `Connected to the target VM` or `Debugger attached` sets
///   [`DebugState::Attached`].
/// - Bind and transport errors (`Address already in use`,
///   `Unable to open debugger port`, `Connection refused`, `transport error`)
///   set [`DebugState::Failed`] with the offending line.
///
/// `Attached` and `Failed` are terminal: later lines do not change them.
#[derive(Debug, Clone, Default)]
pub struct DebugHandshake {
    state: DebugState,
}

impl DebugHandshake {
    /// A handshake that has not seen any output yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Current state.
    pub fn state(&self) -> &DebugState {
        &self.state
    }

    /// The JDWP port once the runtime has printed it.
    pub fn port(&self) -> Option<u16> {
        match self.state {
            DebugState::Listening { port } => Some(port),
            _ => None,
        }
    }

    /// Whether a debugger has connected.
    pub fn is_attached(&self) -> bool {
        matches!(self.state, DebugState::Attached)
    }

    /// Whether the launch has failed.
    pub fn is_failed(&self) -> bool {
        matches!(self.state, DebugState::Failed(_))
    }

    /// Consume one line of startup output.
    pub fn feed(&mut self, line: &str) {
        if matches!(self.state, DebugState::Attached | DebugState::Failed(_)) {
            return;
        }

        let lower = line.to_ascii_lowercase();
        if is_failure_line(&lower) {
            self.state = DebugState::Failed(line.trim().to_string());
            return;
        }
        if let Some(port) = parse_jdwp_port(line) {
            self.state = DebugState::Listening { port };
            return;
        }
        if lower.contains("connected to the target vm") || lower.contains("debugger attached") {
            self.state = DebugState::Attached;
            return;
        }
        if lower.contains("waiting for debugger") && !matches!(self.state, DebugState::Listening { .. })
        {
            self.state = DebugState::WaitingForDebugger;
        }
    }
}

/// Extract the JDWP port from a listening line.
///
/// The runtime prints `Listening for transport dt_socket at address: 5005`.
/// The port is the first token after `dt_socket at address:`; trailing
/// punctuation is tolerated. A missing, non-numeric, zero or out-of-range port
/// is `None`.
pub fn parse_jdwp_port(line: &str) -> Option<u16> {
    const MARKER: &str = "dt_socket at address:";
    let index = line.find(MARKER)?;
    let rest = &line[index + MARKER.len()..];
    let token = rest.split_whitespace().next()?;
    let token = token.trim_end_matches(|c: char| c == ',' || c == ';' || c == '.');
    token.parse::<u16>().ok().filter(|port| *port != 0)
}

fn is_failure_line(lower: &str) -> bool {
    const MARKERS: &[&str] = &[
        "address already in use",
        "unable to open debugger port",
        "could not open debugger port",
        "connection refused",
        "transport error",
        "error: transport",
        "failed to attach",
        "handshake failed",
    ];
    MARKERS.iter().any(|marker| lower.contains(marker))
}

fn default_test_package(class: &str) -> String {
    let package = match class.rfind('.') {
        Some(index) => &class[..index],
        None => "",
    };
    if package.is_empty() {
        "test".to_string()
    } else {
        format!("{package}.test")
    }
}

fn capitalize(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn normalize(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn normalize_method(method: &str) -> String {
    let mut name = method.trim();
    if name.ends_with(']') {
        if let Some(open) = name.rfind('[') {
            name = &name[..open];
        }
    }
    if name.ends_with(')') {
        if let Some(open) = name.rfind('(') {
            name = &name[..open];
        }
    }
    normalize(name)
}

fn kotlin_declaration(line: &str, wanted: &str) -> Option<usize> {
    let fun = find_word(line, "fun")?;
    let mut rest = fun + "fun".len();
    while rest < line.len() {
        let c = line[rest..].chars().next()?;
        if c.is_whitespace() {
            rest += c.len_utf8();
        } else {
            break;
        }
    }
    if rest >= line.len() {
        return None;
    }

    let (name, end) = if line[rest..].starts_with('`') {
        let close = rest + 1 + line[rest + 1..].find('`')?;
        (&line[rest + 1..close], close + 1)
    } else {
        let end = line[rest..]
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .map(|offset| rest + offset)
            .unwrap_or(line.len());
        (&line[rest..end], end)
    };

    if normalize(name) == wanted {
        Some(end)
    } else {
        None
    }
}

fn java_declaration(line: &str, wanted: &str) -> Option<usize> {
    let mut start = 0;
    while start < line.len() {
        let c = line[start..].chars().next()?;
        if !(c.is_alphanumeric() || c == '_' || c == '$') {
            start += c.len_utf8();
            continue;
        }

        let mut end = start;
        while end < line.len() {
            let c = line[end..].chars().next()?;
            if c.is_alphanumeric() || c == '_' || c == '$' {
                end += c.len_utf8();
            } else {
                break;
            }
        }

        if normalize(&line[start..end]) == wanted {
            let mut after = end;
            while after < line.len() {
                let c = line[after..].chars().next()?;
                if c.is_whitespace() {
                    after += c.len_utf8();
                } else {
                    break;
                }
            }
            if line[after..].starts_with('(') && is_declaration_prefix(line[..start].trim_end()) {
                return Some(end);
            }
        }

        start = end;
    }
    None
}

fn is_declaration_prefix(before: &str) -> bool {
    if before.is_empty()
        || before.ends_with('.')
        || before.ends_with('=')
        || before.ends_with(',')
        || before.ends_with('(')
        || before.ends_with('!')
    {
        return false;
    }

    let last = before.split_whitespace().last().unwrap_or("");
    if last == "void" {
        return true;
    }
    if last == "return" || last == "new" {
        return false;
    }

    const PRIMITIVES: &[&str] = &[
        "byte", "short", "int", "long", "char", "float", "double", "boolean",
    ];
    if PRIMITIVES.contains(&last) {
        return true;
    }

    let first = last.chars().next().unwrap_or(' ');
    first.is_uppercase() || last.ends_with('>') || last.ends_with(']')
}

fn finish_declaration(
    lines: &[&str],
    index: usize,
    after_name: usize,
    language: Language,
) -> Option<MethodLocation> {
    // Move to the opening parenthesis of the parameter list.
    let mut li = index;
    let mut ci = after_name;
    loop {
        while ci < lines[li].len() {
            let c = lines[li][ci..].chars().next()?;
            if c.is_whitespace() {
                ci += c.len_utf8();
            } else {
                break;
            }
        }
        if ci < lines[li].len() {
            break;
        }
        li += 1;
        if li >= lines.len() || li > index + 20 {
            return None;
        }
        ci = 0;
    }
    if !lines[li][ci..].starts_with('(') {
        return None;
    }

    // Walk to the matching parenthesis.
    let mut depth = 0usize;
    let (close_line, close_col) = loop {
        if li >= lines.len() || li > index + 40 {
            return None;
        }
        let line = lines[li];
        while ci < line.len() {
            let c = line[ci..].chars().next()?;
            if c == '(' {
                depth += 1;
            } else if c == ')' {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            ci += c.len_utf8();
        }
        if depth == 0 {
            break (li, ci);
        }
        li += 1;
        ci = 0;
    };

    // Find the body after the parameter list.
    let mut li = close_line;
    let mut ci = close_col + 1;
    let mut steps = 0;
    while li < lines.len() && steps < 80 {
        let line = lines[li];
        while ci < line.len() {
            let c = line[ci..].chars().next()?;
            match c {
                '{' => return body_from_brace(lines, index, li, ci + 1, language),
                '=' if language == Language::Kotlin && !is_comparison(line, ci) => {
                    let rest = &line[ci + 1..];
                    if let Some(brace) = rest.find('{') {
                        return body_from_brace(lines, index, li, ci + 1 + brace + 1, language);
                    }
                    if has_code(rest) {
                        return Some(MethodLocation {
                            line: index + 1,
                            body_line: li + 1,
                            language,
                        });
                    }
                    return next_code_line(lines, index, li + 1, language);
                }
                _ => {}
            }
            ci += c.len_utf8();
        }
        li += 1;
        ci = 0;
        steps += 1;
    }
    None
}

fn body_from_brace(
    lines: &[&str],
    index: usize,
    brace_line: usize,
    after_brace: usize,
    language: Language,
) -> Option<MethodLocation> {
    if has_code(&lines[brace_line][after_brace..]) {
        return Some(MethodLocation {
            line: index + 1,
            body_line: brace_line + 1,
            language,
        });
    }
    next_code_line(lines, index, brace_line + 1, language)
}

fn next_code_line(
    lines: &[&str],
    index: usize,
    from: usize,
    language: Language,
) -> Option<MethodLocation> {
    for line in from..lines.len().min(from + 80) {
        if has_code(lines[line]) {
            return Some(MethodLocation {
                line: index + 1,
                body_line: line + 1,
                language,
            });
        }
    }
    None
}

fn has_code(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.is_empty()
        && !trimmed.starts_with("//")
        && !trimmed.starts_with("/*")
        && !trimmed.starts_with('*')
}

fn is_comparison(line: &str, at: usize) -> bool {
    let before = line[..at].chars().next_back();
    let after = line[at + 1..].chars().next();
    matches!(before, Some('=') | Some('!') | Some('<') | Some('>'))
        || matches!(after, Some('=') | Some('>'))
}

fn find_word(line: &str, word: &str) -> Option<usize> {
    let mut search = 0;
    while let Some(offset) = line[search..].find(word) {
        let start = search + offset;
        let end = start + word.len();
        let before = line[..start].chars().next_back();
        let after = line[end..].chars().next();
        let before_ok = !matches!(before, Some(c) if c.is_alphanumeric() || c == '_' || c == '$');
        let after_ok = !matches!(after, Some(c) if c.is_alphanumeric() || c == '_' || c == '$');
        if before_ok && after_ok {
            return Some(start);
        }
        search = end;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const KOTLIN: &str = r#"class NoteValidatorTest {
    @Test
    fun rejectsBlankTitle() {
        val note = Note("   ")
        assertFalse(validator.isValid(note))
    }

    @Test
    fun acceptsFilledTitle() {
        assertTrue(validator.isValid(Note("Buy milk")))
    }
}
"#;

    const BACKTICKED: &str = r#"class MathTest {
    @Test
    fun `rejects blank title`() {
        assertFalse(validate(""))
    }
}
"#;

    const JAVA: &str = r#"public class NoteValidatorTest {
    @Test
    public void rejectsBlankTitle() {
        Note note = new Note("   ");
        assertFalse(validator.isValid(note));
    }
}
"#;

    const JAVA_MULTILINE: &str = r#"public class ParserTest {
    @Test
    public void parsesInput(
            String text,
            int limit) throws Exception
    {
        assertEquals(3, parse(text, limit));
    }
}
"#;

    const KOTLIN_EXPR: &str = r#"class UuidTest {
    @Test
    fun parsesUuid() = runTest {
        assertEquals(36, parse("x").length)
    }
}
"#;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn jvm_target_has_no_device() {
        let target = TestTarget::jvm(":app", "debug", "com.app.NoteValidatorTest");
        assert_eq!(target.module, "app");
        assert_eq!(target.kind(), TestKind::LocalJvm);
        assert!(target.device.is_none());
    }

    #[test]
    fn instrumented_target_has_device_and_default_test_package() {
        let target =
            TestTarget::instrumented("app", "debug", "com.app.NoteValidatorTest", "emulator-5554");
        assert_eq!(target.kind(), TestKind::Instrumented);
        assert_eq!(target.device.as_deref(), Some("emulator-5554"));
        assert_eq!(target.test_package, "com.app.test");
    }

    #[test]
    fn gradle_task_capitalizes_variant() {
        let target = TestTarget::jvm("app", "freeDebug", "com.app.FooTest");
        assert_eq!(target.gradle_task(), ":app:testFreeDebugUnitTest");
    }

    #[test]
    fn gradle_task_handles_leading_colon_and_empty_module() {
        assert_eq!(
            TestTarget::jvm(":core", "debug", "FooTest").gradle_task(),
            ":core:testDebugUnitTest"
        );
        assert_eq!(
            TestTarget::jvm("", "debug", "FooTest").gradle_task(),
            ":testDebugUnitTest"
        );
    }

    #[test]
    fn filters_use_dot_for_gradle_and_hash_for_instrumentation() {
        let target =
            TestTarget::jvm("app", "debug", "com.app.FooTest").with_method("parsesInput");
        assert_eq!(target.test_filter(), "com.app.FooTest.parsesInput");
        assert_eq!(target.instrumentation_filter(), "com.app.FooTest#parsesInput");
    }

    #[test]
    fn class_only_filters_omit_the_method() {
        let target = TestTarget::jvm("app", "debug", "com.app.FooTest");
        assert_eq!(target.test_filter(), "com.app.FooTest");
        assert_eq!(target.instrumentation_filter(), "com.app.FooTest");
    }

    #[test]
    fn with_method_strips_class_prefix() {
        let target = TestTarget::jvm("app", "debug", "com.app.FooTest")
            .with_method("com.app.FooTest#parsesInput");
        assert_eq!(target.method.as_deref(), Some("parsesInput"));
    }

    #[test]
    fn with_method_clears_on_empty_value() {
        let target = TestTarget::jvm("app", "debug", "com.app.FooTest")
            .with_method("parsesInput")
            .with_method("   ");
        assert_eq!(target.method, None);
    }

    #[test]
    fn jvm_debug_args_end_with_debug_jvm() {
        let target =
            TestTarget::jvm("app", "debug", "com.app.FooTest").with_method("parsesInput");
        assert_eq!(
            target.debug_args(),
            strings(&[
                ":app:testDebugUnitTest",
                "--tests",
                "com.app.FooTest.parsesInput",
                "--debug-jvm",
            ])
        );
    }

    #[test]
    fn instrumented_debug_args_enable_debug_and_class_filter() {
        let target =
            TestTarget::instrumented("app", "debug", "com.app.FooTest", "emulator-5554")
                .with_method("parsesInput");
        assert_eq!(
            target.debug_args(),
            strings(&[
                "-s",
                "emulator-5554",
                "shell",
                "am",
                "instrument",
                "-w",
                "-r",
                "-e",
                "debug",
                "true",
                "-e",
                "class",
                "com.app.FooTest#parsesInput",
                "com.app.test/androidx.test.runner.AndroidJUnitRunner",
            ])
        );
    }

    #[test]
    fn runner_and_test_package_can_be_overridden() {
        let target =
            TestTarget::instrumented("app", "debug", "com.app.FooTest", "device")
                .with_runner("com.example.Runner")
                .with_test_package("com.app.androidTest");
        let args = target.debug_args();
        assert_eq!(args.last().unwrap(), "com.app.androidTest/com.example.Runner");
    }

    #[test]
    fn parses_standard_listening_line() {
        assert_eq!(
            parse_jdwp_port("Listening for transport dt_socket at address: 5005"),
            Some(5005)
        );
        assert_eq!(parse_jdwp_port("dt_socket at address: 65535"), Some(65535));
    }

    #[test]
    fn parses_port_with_trailing_punctuation() {
        assert_eq!(
            parse_jdwp_port("Listening for transport dt_socket at address: 5005."),
            Some(5005)
        );
    }

    #[test]
    fn rejects_zero_out_of_range_and_non_numeric_ports() {
        assert_eq!(parse_jdwp_port("dt_socket at address: 0"), None);
        assert_eq!(parse_jdwp_port("dt_socket at address: 70000"), None);
        assert_eq!(parse_jdwp_port("dt_socket at address: soon"), None);
        assert_eq!(parse_jdwp_port("dt_socket at address:"), None);
    }

    #[test]
    fn ignores_lines_without_the_jdwp_marker() {
        assert_eq!(parse_jdwp_port("> Task :app:testDebugUnitTest"), None);
        assert_eq!(parse_jdwp_port(""), None);
        assert_eq!(parse_jdwp_port("address: 5005"), None);
    }

    #[test]
    fn handshake_starts_in_starting_state() {
        let handshake = DebugHandshake::new();
        assert_eq!(handshake.state(), &DebugState::Starting);
        assert_eq!(handshake.port(), None);
        assert!(!handshake.is_attached());
        assert!(!handshake.is_failed());
    }

    #[test]
    fn handshake_walks_waiting_then_listening_then_attached() {
        let mut handshake = DebugHandshake::new();
        handshake.feed("Waiting for debugger to attach");
        assert_eq!(handshake.state(), &DebugState::WaitingForDebugger);

        handshake.feed("Listening for transport dt_socket at address: 5005");
        assert_eq!(handshake.state(), &DebugState::Listening { port: 5005 });
        assert_eq!(handshake.port(), Some(5005));

        handshake.feed("Connected to the target VM, address: '127.0.0.1:5005'");
        assert!(handshake.is_attached());
    }

    #[test]
    fn listening_is_not_downgraded_by_a_waiting_line() {
        let mut handshake = DebugHandshake::new();
        handshake.feed("Listening for transport dt_socket at address: 5005");
        handshake.feed("Waiting for debugger");
        assert_eq!(handshake.port(), Some(5005));
    }

    #[test]
    fn failure_is_terminal_and_keeps_the_line() {
        let mut handshake = DebugHandshake::new();
        handshake.feed("ERROR: transport error 202: bind failed: Address already in use");
        assert!(handshake.is_failed());
        assert!(matches!(
            handshake.state(),
            DebugState::Failed(message) if message.contains("Address already in use")
        ));

        handshake.feed("Listening for transport dt_socket at address: 5005");
        assert!(handshake.is_failed());
        assert_eq!(handshake.port(), None);
    }

    #[test]
    fn attached_is_terminal() {
        let mut handshake = DebugHandshake::new();
        handshake.feed("Debugger attached");
        assert!(handshake.is_attached());
        handshake.feed("Address already in use");
        assert!(handshake.is_attached());
    }

    #[test]
    fn unknown_lines_are_ignored() {
        let mut handshake = DebugHandshake::new();
        handshake.feed("> Task :app:testDebugUnitTest");
        handshake.feed("BUILD SUCCESSFUL in 3s");
        assert_eq!(handshake.state(), &DebugState::Starting);
    }

    #[test]
    fn locates_kotlin_method_body() {
        let location = locate_method(KOTLIN, "rejectsBlankTitle").unwrap();
        assert_eq!(location.line, 3);
        assert_eq!(location.body_line, 4);
        assert_eq!(location.language, Language::Kotlin);
    }

    #[test]
    fn locates_second_kotlin_method() {
        let location = locate_method(KOTLIN, "acceptsFilledTitle").unwrap();
        assert_eq!(location.line, 9);
        assert_eq!(location.body_line, 10);
    }

    #[test]
    fn backticked_kotlin_name_matches_camel_case_request() {
        let location = locate_method(BACKTICKED, "rejectsBlankTitle").unwrap();
        assert_eq!(location.line, 3);
        assert_eq!(location.body_line, 4);
    }

    #[test]
    fn locates_java_method_body() {
        let location = locate_method(JAVA, "rejectsBlankTitle").unwrap();
        assert_eq!(location.line, 3);
        assert_eq!(location.body_line, 4);
        assert_eq!(location.language, Language::Java);
    }

    #[test]
    fn locates_java_method_with_multiline_signature() {
        let location = locate_method(JAVA_MULTILINE, "parsesInput").unwrap();
        assert_eq!(location.line, 3);
        assert_eq!(location.body_line, 7);
    }

    #[test]
    fn expression_body_breakpoint_enters_the_lambda() {
        let location = locate_method(KOTLIN_EXPR, "parsesUuid").unwrap();
        assert_eq!(location.line, 3);
        assert_eq!(location.body_line, 4);
    }

    #[test]
    fn method_calls_are_not_declarations() {
        let source = r#"class Caller {
    void run() {
        validator.rejectsBlankTitle();
        rejectsBlankTitle();
    }
}
"#;
        assert_eq!(locate_method(source, "rejectsBlankTitle"), None);
    }

    #[test]
    fn parameterized_display_name_matches_base_method() {
        let expected = locate_method(JAVA, "rejectsBlankTitle");
        assert_eq!(locate_method(JAVA, "rejectsBlankTitle[2]"), expected);
        assert_eq!(locate_method(JAVA, "rejectsBlankTitle(limit=2)"), expected);
    }

    #[test]
    fn missing_method_is_none() {
        assert_eq!(locate_method(JAVA, "doesNotExist"), None);
        assert_eq!(locate_method("", "anything"), None);
        assert_eq!(locate_method(JAVA, ""), None);
    }

    #[test]
    fn malformed_source_never_panics() {
        assert_eq!(locate_method("fun oops( {", "oops"), None);
        assert_eq!(locate_method("public void broken(", "broken"), None);
        assert_eq!(locate_method("fun `unterminated() {", "unterminated"), None);
        assert_eq!(locate_method("fun 日本語() {\n println(1)\n}", "日本語").unwrap().body_line, 2);
        assert_eq!(locate_method("```", "x"), None);
    }
}
