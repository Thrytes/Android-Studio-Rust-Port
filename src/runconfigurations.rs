//! Run configurations for running, testing and debugging an Android app.
//!
//! A configuration is a small, self-contained launch recipe: which Gradle
//! task builds the APK, which device receives it, which activity starts, and
//! the arguments and environment the launch carries. [`ConfigurationStore`]
//! keeps the named list the Run Configuration dropdown shows and persists it
//! as flat JSON.
//!
//! Everything here is pure model code (std only): it builds argument vectors
//! and validates fields, but never spawns Gradle or adb itself.

/// What a run configuration launches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchKind {
    /// A normal app launch: build, install, start the activity.
    AndroidApp,
    /// An instrumented or unit test task.
    Test,
    /// Attach to an already running process instead of deploying.
    RemoteDebug,
}

impl LaunchKind {
    /// Stable key used by the JSON codec.
    pub fn key(self) -> &'static str {
        match self {
            LaunchKind::AndroidApp => "android_app",
            LaunchKind::Test => "test",
            LaunchKind::RemoteDebug => "remote_debug",
        }
    }

    /// Parse a key written by [`LaunchKind::key`].
    pub fn from_key(key: &str) -> Result<Self, String> {
        match key {
            "android_app" => Ok(LaunchKind::AndroidApp),
            "test" => Ok(LaunchKind::Test),
            "remote_debug" => Ok(LaunchKind::RemoteDebug),
            other => Err(format!("unknown launch kind \"{other}\"")),
        }
    }
}

/// One named launch recipe, shown as a row in the Run Configuration dropdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunConfiguration {
    /// Display name; unique inside a [`ConfigurationStore`].
    pub name: String,
    /// What is launched.
    pub kind: LaunchKind,
    /// Gradle module the task belongs to.
    pub module: String,
    /// Gradle task that builds the APK, e.g. `app:assembleDebug`.
    pub task: String,
    /// ADB serial to deploy to; `None` lets the device selector decide.
    pub device_serial: Option<String>,
    /// APK produced by the task, installed before launch when set.
    pub deploy_target: Option<String>,
    /// Activity component to start (`package/activity`); `None` starts the
    /// package's launcher activity.
    pub activity: Option<String>,
    /// Extra arguments passed through to the launch, in order.
    pub arguments: Vec<String>,
    /// Environment entries exported for the shell that starts the app.
    pub env: Vec<(String, String)>,
    /// Wait for a debugger (`am start -D`).
    pub debug: bool,
    /// Boot the emulator without its saved snapshot before deploying.
    pub cold_boot: bool,
}

impl RunConfiguration {
    /// A debug-build app configuration for `module`.
    pub fn android_app(name: &str, module: &str) -> Self {
        let task = if module.is_empty() {
            "assembleDebug".to_string()
        } else {
            format!("{module}:assembleDebug")
        };
        Self {
            name: name.to_string(),
            kind: LaunchKind::AndroidApp,
            module: module.to_string(),
            task,
            device_serial: None,
            deploy_target: None,
            activity: None,
            arguments: Vec::new(),
            env: Vec::new(),
            debug: false,
            cold_boot: false,
        }
    }

    /// Human-readable problems with the configuration; empty when usable.
    pub fn validate(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.name.trim().is_empty() {
            problems.push("name is required".to_string());
        }
        if self.module.trim().is_empty() {
            problems.push("module is required".to_string());
        }
        if self.task.trim().is_empty() {
            problems.push("task is required".to_string());
        }
        // Env entries are stored as `KEY=VALUE` in JSON, so a key that is
        // empty or contains '=' could not round-trip.
        for (index, (key, _)) in self.env.iter().enumerate() {
            if key.trim().is_empty() {
                problems.push(format!("env entry {index} has an empty name"));
            } else if key.contains('=') {
                problems.push(format!("env entry {index} name must not contain '='"));
            }
        }
        problems
    }

    /// Gradle arguments for the build step.
    ///
    /// The task is passed exactly as configured; `--console=plain` matches
    /// the build runner so the run log stays free of progress escapes.
    pub fn gradle_args(&self) -> Vec<String> {
        let mut args = vec!["--console=plain".to_string()];
        if !self.task.is_empty() {
            args.push(self.task.clone());
        }
        args
    }

    /// Flattened adb hint line for deploying and starting the app.
    ///
    /// The list is in execution order and reads as a shell line: an
    /// `adb install -r` segment when [`deploy_target`](Self::deploy_target)
    /// is set, `&&`, then `adb shell ... am start`. `-s <serial>` pins the
    /// device, `-D` maps [`debug`](Self::debug) to Android's
    /// wait-for-debugger flag, environment entries are exported through
    /// `env`, and [`arguments`](Self::arguments) are appended verbatim.
    pub fn launch_args(&self) -> Vec<String> {
        let serial = self
            .device_serial
            .as_deref()
            .filter(|serial| !serial.is_empty());
        let mut args = Vec::new();

        if let Some(apk) = self
            .deploy_target
            .as_deref()
            .filter(|target| !target.is_empty())
        {
            args.push("adb".to_string());
            if let Some(serial) = serial {
                args.push("-s".to_string());
                args.push(serial.to_string());
            }
            args.push("install".to_string());
            args.push("-r".to_string());
            args.push(apk.to_string());
            args.push("&&".to_string());
        }

        args.push("adb".to_string());
        if let Some(serial) = serial {
            args.push("-s".to_string());
            args.push(serial.to_string());
        }
        args.push("shell".to_string());
        if !self.env.is_empty() {
            args.push("env".to_string());
            for (key, value) in &self.env {
                args.push(format!("{key}={value}"));
            }
        }
        args.push("am".to_string());
        args.push("start".to_string());
        if self.debug {
            args.push("-D".to_string());
        }
        if let Some(activity) = self.activity.as_deref().filter(|name| !name.is_empty()) {
            args.push("-n".to_string());
            args.push(activity.to_string());
        }
        for argument in &self.arguments {
            args.push(argument.clone());
        }
        args
    }

    /// The rstudio-style summary: task, then one flag per configured option,
    /// then the pass-through arguments.
    ///
    /// `--device` mirrors [`device_serial`](Self::device_serial), `--deploy`
    /// [`deploy_target`](Self::deploy_target), `--activity`
    /// [`activity`](Self::activity), `--env K=V` each environment entry, and
    /// `--debug`/`--cold-boot` the two flags. See [`gradle_args`](Self::gradle_args)
    /// and [`launch_args`](Self::launch_args) for the raw Gradle and adb pieces.
    pub fn command_line(&self) -> Vec<String> {
        let mut line = vec![self.task.clone()];
        if let Some(serial) = self
            .device_serial
            .as_deref()
            .filter(|serial| !serial.is_empty())
        {
            line.push("--device".to_string());
            line.push(serial.to_string());
        }
        if let Some(target) = self
            .deploy_target
            .as_deref()
            .filter(|target| !target.is_empty())
        {
            line.push("--deploy".to_string());
            line.push(target.to_string());
        }
        if let Some(activity) = self.activity.as_deref().filter(|name| !name.is_empty()) {
            line.push("--activity".to_string());
            line.push(activity.to_string());
        }
        for (key, value) in &self.env {
            line.push("--env".to_string());
            line.push(format!("{key}={value}"));
        }
        if self.debug {
            line.push("--debug".to_string());
        }
        if self.cold_boot {
            line.push("--cold-boot".to_string());
        }
        for argument in &self.arguments {
            line.push(argument.clone());
        }
        line
    }
}

/// The named run configurations and the one the dropdown has selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigurationStore {
    pub configurations: Vec<RunConfiguration>,
    /// Index into `configurations`; valid whenever the list is non-empty.
    pub selected: usize,
}

impl ConfigurationStore {
    /// A store with one default app configuration selected.
    pub fn new() -> Self {
        Self {
            configurations: vec![RunConfiguration::android_app("app", "app")],
            selected: 0,
        }
    }

    /// Append `config`, returning its index; names must be unique.
    pub fn add(&mut self, config: RunConfiguration) -> Result<usize, String> {
        if self
            .configurations
            .iter()
            .any(|existing| existing.name == config.name)
        {
            return Err(format!(
                "a run configuration named \"{}\" already exists",
                config.name
            ));
        }
        self.configurations.push(config);
        Ok(self.configurations.len() - 1)
    }

    /// Remove the configuration at `index`, keeping `selected` valid.
    pub fn remove(&mut self, index: usize) -> Option<RunConfiguration> {
        if index >= self.configurations.len() {
            return None;
        }
        let removed = self.configurations.remove(index);
        if index < self.selected {
            // Everything after the hole shifted left; keep pointing at the
            // same configuration.
            self.selected -= 1;
        } else if self.selected >= self.configurations.len() {
            // The selected entry (or the tail) was removed; clamp to the new
            // last entry, or 0 for an empty list.
            self.selected = self.configurations.len().saturating_sub(1);
        }
        Some(removed)
    }

    /// Rename the configuration at `index`; the new name must be non-empty
    /// and unique (renaming to the current name is a no-op success).
    pub fn rename(&mut self, index: usize, name: &str) -> Result<(), String> {
        if index >= self.configurations.len() {
            return Err(format!("no run configuration at index {index}"));
        }
        let name = name.trim();
        if name.is_empty() {
            return Err("name is required".to_string());
        }
        if self
            .configurations
            .iter()
            .enumerate()
            .any(|(position, config)| position != index && config.name == name)
        {
            return Err(format!(
                "a run configuration named \"{name}\" already exists"
            ));
        }
        self.configurations[index].name = name.to_string();
        Ok(())
    }

    /// Serialize the store as a flat JSON array.
    ///
    /// Each object carries the configuration fields plus a `selected`
    /// boolean, so the selection survives a round-trip without leaving the
    /// array-of-objects shape. Unset options are written as empty strings.
    pub fn to_json(&self) -> String {
        if self.configurations.is_empty() {
            return "[]".to_string();
        }
        let mut out = String::from("[\n");
        for (index, config) in self.configurations.iter().enumerate() {
            if index > 0 {
                out.push_str(",\n");
            }
            out.push_str("  ");
            out.push_str(&encode_entry(config, index == self.selected));
        }
        out.push_str("\n]");
        out
    }

    /// Parse a document written by [`ConfigurationStore::to_json`].
    pub fn from_json(text: &str) -> Result<ConfigurationStore, String> {
        let entries = JsonParser::new(text).parse_document()?;
        let mut store = ConfigurationStore {
            configurations: Vec::new(),
            selected: 0,
        };
        let mut selected = None;

        for (index, object) in entries.iter().enumerate() {
            let (config, is_selected) =
                decode_entry(object).map_err(|error| format!("configuration {index}: {error}"))?;
            if store
                .configurations
                .iter()
                .any(|existing| existing.name == config.name)
            {
                return Err(format!(
                    "configuration {index}: a run configuration named \"{}\" already exists",
                    config.name
                ));
            }
            if is_selected && selected.is_none() {
                selected = Some(index);
            }
            store.configurations.push(config);
        }

        store.selected = selected
            .unwrap_or(0)
            .min(store.configurations.len().saturating_sub(1));
        Ok(store)
    }
}

impl Default for ConfigurationStore {
    fn default() -> Self {
        Self::new()
    }
}

// ------------------------------------------------------------- JSON codec
//
// The document is deliberately narrow: an array of objects whose values are
// strings, booleans or flat arrays of strings. That is everything a run
// configuration needs, so the parser stays small and rejects anything else
// (numbers, null, nested objects) instead of pretending to be a general JSON
// implementation.

/// One field value the codec understands.
enum Field {
    Str(String),
    Bool(bool),
    List(Vec<String>),
}

/// One parsed object: field order is kept, duplicates resolve to the first.
struct JsonObject {
    fields: Vec<(String, Field)>,
}

impl JsonObject {
    fn get(&self, key: &str) -> Option<&Field> {
        self.fields
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    fn string(&self, key: &str) -> Result<Option<&str>, String> {
        match self.get(key) {
            None => Ok(None),
            Some(Field::Str(value)) => Ok(Some(value)),
            Some(_) => Err(format!("field \"{key}\" must be a string")),
        }
    }

    fn required_string(&self, key: &str) -> Result<&str, String> {
        self.string(key)?
            .ok_or_else(|| format!("missing field \"{key}\""))
    }

    fn boolean(&self, key: &str) -> Result<Option<bool>, String> {
        match self.get(key) {
            None => Ok(None),
            Some(Field::Bool(value)) => Ok(Some(*value)),
            Some(_) => Err(format!("field \"{key}\" must be true or false")),
        }
    }

    fn strings(&self, key: &str) -> Result<Vec<String>, String> {
        match self.get(key) {
            None => Ok(Vec::new()),
            Some(Field::List(values)) => Ok(values.clone()),
            Some(_) => Err(format!("field \"{key}\" must be an array of strings")),
        }
    }
}

/// Read one configuration object; the second value is the `selected` flag.
fn decode_entry(object: &JsonObject) -> Result<(RunConfiguration, bool), String> {
    let name = object.required_string("name")?.to_string();
    let kind = LaunchKind::from_key(object.required_string("kind")?)?;
    let env = object
        .strings("env")?
        .into_iter()
        .map(|entry| match entry.split_once('=') {
            Some((key, value)) if !key.is_empty() => Ok((key.to_string(), value.to_string())),
            _ => Err(format!("env entry \"{entry}\" must be KEY=VALUE")),
        })
        .collect::<Result<Vec<_>, String>>()?;

    let config = RunConfiguration {
        name,
        kind,
        module: object.string("module")?.unwrap_or("").to_string(),
        task: object.string("task")?.unwrap_or("").to_string(),
        device_serial: non_empty(object.string("device_serial")?),
        deploy_target: non_empty(object.string("deploy_target")?),
        activity: non_empty(object.string("activity")?),
        arguments: object.strings("arguments")?,
        env,
        debug: object.boolean("debug")?.unwrap_or(false),
        cold_boot: object.boolean("cold_boot")?.unwrap_or(false),
    };
    let selected = object.boolean("selected")?.unwrap_or(false);
    Ok((config, selected))
}

/// Empty strings mean "unset" for the optional fields.
fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// Serialize one configuration as a single-line JSON object.
fn encode_entry(config: &RunConfiguration, selected: bool) -> String {
    let mut out = String::from("{");
    let mut first = true;
    push_member(&mut out, &mut first, "name", &quote(&config.name));
    push_member(&mut out, &mut first, "kind", &quote(config.kind.key()));
    push_member(&mut out, &mut first, "module", &quote(&config.module));
    push_member(&mut out, &mut first, "task", &quote(&config.task));
    push_member(
        &mut out,
        &mut first,
        "device_serial",
        &quote(config.device_serial.as_deref().unwrap_or("")),
    );
    push_member(
        &mut out,
        &mut first,
        "deploy_target",
        &quote(config.deploy_target.as_deref().unwrap_or("")),
    );
    push_member(
        &mut out,
        &mut first,
        "activity",
        &quote(config.activity.as_deref().unwrap_or("")),
    );
    push_member(
        &mut out,
        &mut first,
        "arguments",
        &quote_list(&config.arguments),
    );
    let env: Vec<String> = config
        .env
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    push_member(&mut out, &mut first, "env", &quote_list(&env));
    push_member(&mut out, &mut first, "debug", boolean(config.debug));
    push_member(
        &mut out,
        &mut first,
        "cold_boot",
        boolean(config.cold_boot),
    );
    push_member(&mut out, &mut first, "selected", boolean(selected));
    out.push('}');
    out
}

fn boolean(value: bool) -> &'static str {
    if value {
        "true"
    } else {
        "false"
    }
}

/// Append one `"key": value` member (value already encoded) to an object.
fn push_member(out: &mut String, first: &mut bool, key: &str, value: &str) {
    if !*first {
        out.push_str(", ");
    }
    *first = false;
    out.push_str(&quote(key));
    out.push_str(": ");
    out.push_str(value);
}

/// Quote a string as JSON, escaping quotes, backslashes and control chars.
fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn quote_list(values: &[String]) -> String {
    let mut out = String::from("[");
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        out.push_str(&quote(value));
    }
    out.push(']');
    out
}

/// Recursive-descent reader for the narrow document shape described above.
struct JsonParser<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, pos: 0 }
    }

    /// A message with the 1-based line/column of the current position.
    fn error(&self, message: &str) -> String {
        let consumed = &self.text[..self.pos];
        let line = consumed.matches('\n').count() + 1;
        let column = consumed.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        format!("{message} at line {line}, column {column}")
    }

    fn peek(&self) -> Option<char> {
        self.text[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.bump();
        }
    }

    fn expect(&mut self, expected: char) -> Result<(), String> {
        match self.peek() {
            Some(c) if c == expected => {
                self.bump();
                Ok(())
            }
            Some(c) => Err(self.error(&format!("expected '{expected}' but found '{c}'"))),
            None => Err(self.error(&format!("expected '{expected}' but the document ended"))),
        }
    }

    fn expect_word(&mut self, word: &str) -> Result<(), String> {
        for expected in word.chars() {
            self.expect(expected)?;
        }
        Ok(())
    }

    /// Parse the whole document: `[ { ... }, { ... } ]`.
    fn parse_document(&mut self) -> Result<Vec<JsonObject>, String> {
        self.skip_whitespace();
        self.expect('[')?;
        let mut objects = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some(']') {
            self.bump();
        } else {
            loop {
                self.skip_whitespace();
                objects.push(self.parse_object()?);
                self.skip_whitespace();
                match self.peek() {
                    Some(',') => {
                        self.bump();
                    }
                    Some(']') => {
                        self.bump();
                        break;
                    }
                    Some(c) => {
                        return Err(self.error(&format!("expected ',' or ']' but found '{c}'")))
                    }
                    None => return Err(self.error("unterminated array")),
                }
            }
        }
        self.skip_whitespace();
        if self.peek().is_some() {
            return Err(self.error("unexpected content after the document"));
        }
        Ok(objects)
    }

    fn parse_object(&mut self) -> Result<JsonObject, String> {
        self.expect('{')?;
        let mut fields = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some('}') {
            self.bump();
            return Ok(JsonObject { fields });
        }
        loop {
            self.skip_whitespace();
            let key = self.parse_string()?;
            self.skip_whitespace();
            self.expect(':')?;
            self.skip_whitespace();
            let value = self.parse_field()?;
            fields.push((key, value));
            self.skip_whitespace();
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some('}') => {
                    self.bump();
                    break;
                }
                Some(c) => {
                    return Err(self.error(&format!("expected ',' or '}}' but found '{c}'")))
                }
                None => return Err(self.error("unterminated object")),
            }
        }
        Ok(JsonObject { fields })
    }

    fn parse_field(&mut self) -> Result<Field, String> {
        match self.peek() {
            Some('"') => Ok(Field::Str(self.parse_string()?)),
            Some('t') => {
                self.expect_word("true")?;
                Ok(Field::Bool(true))
            }
            Some('f') => {
                self.expect_word("false")?;
                Ok(Field::Bool(false))
            }
            Some('[') => Ok(Field::List(self.parse_string_array()?)),
            Some(c) => Err(self.error(&format!(
                "expected a string, true/false or an array of strings, found '{c}'"
            ))),
            None => Err(self.error("expected a value but the document ended")),
        }
    }

    fn parse_string_array(&mut self) -> Result<Vec<String>, String> {
        self.expect('[')?;
        let mut values = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some(']') {
            self.bump();
            return Ok(values);
        }
        loop {
            self.skip_whitespace();
            values.push(self.parse_string()?);
            self.skip_whitespace();
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some(']') => {
                    self.bump();
                    break;
                }
                Some(c) => {
                    return Err(self.error(&format!("expected ',' or ']' but found '{c}'")))
                }
                None => return Err(self.error("unterminated array")),
            }
        }
        Ok(values)
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect('"')?;
        let mut out = String::new();
        loop {
            match self.bump() {
                Some('"') => return Ok(out),
                Some('\\') => self.parse_escape(&mut out)?,
                Some(c) if c < ' ' => {
                    return Err(self.error(&format!("control character {:?} in string", c)))
                }
                Some(c) => out.push(c),
                None => return Err(self.error("unterminated string")),
            }
        }
    }

    fn parse_escape(&mut self, out: &mut String) -> Result<(), String> {
        match self.bump() {
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some('/') => out.push('/'),
            Some('b') => out.push('\u{08}'),
            Some('f') => out.push('\u{0c}'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('u') => {
                let code = self.parse_hex4()?;
                let scalar = if (0xd800..=0xdbff).contains(&code) {
                    // A high surrogate only forms a character together with
                    // the low surrogate that must follow it.
                    self.expect('\\')?;
                    self.expect('u')?;
                    let low = self.parse_hex4()?;
                    if !(0xdc00..=0xdfff).contains(&low) {
                        return Err(self.error("high surrogate without a low surrogate"));
                    }
                    0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00)
                } else if (0xdc00..=0xdfff).contains(&code) {
                    return Err(self.error("unexpected low surrogate"));
                } else {
                    code
                };
                match char::from_u32(scalar) {
                    Some(c) => out.push(c),
                    None => return Err(self.error("invalid unicode escape")),
                }
            }
            Some(c) => return Err(self.error(&format!("invalid escape '\\{c}'"))),
            None => return Err(self.error("unterminated escape")),
        }
        Ok(())
    }

    fn parse_hex4(&mut self) -> Result<u32, String> {
        let mut code = 0;
        for _ in 0..4 {
            match self.bump().and_then(|c| c.to_digit(16)) {
                Some(digit) => code = code * 16 + digit,
                None => return Err(self.error("expected four hex digits after '\\u'")),
            }
        }
        Ok(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One configuration with every optional field set.
    fn sample() -> RunConfiguration {
        let mut config = RunConfiguration::android_app("app", "app");
        config.device_serial = Some("emulator-5554".to_string());
        config.deploy_target = Some("app/build/outputs/apk/debug/app-debug.apk".to_string());
        config.activity = Some("com.example/.MainActivity".to_string());
        config.arguments = vec![
            "--es".to_string(),
            "greeting".to_string(),
            "hi".to_string(),
        ];
        config.env = vec![("GREETING".to_string(), "hi".to_string())];
        config.debug = true;
        config.cold_boot = true;
        config
    }

    #[test]
    fn android_app_defaults() {
        let config = RunConfiguration::android_app("app", "app");

        assert_eq!(config.name, "app");
        assert_eq!(config.kind, LaunchKind::AndroidApp);
        assert_eq!(config.module, "app");
        assert_eq!(config.task, "app:assembleDebug");
        assert_eq!(config.device_serial, None);
        assert_eq!(config.deploy_target, None);
        assert_eq!(config.activity, None);
        assert!(config.arguments.is_empty());
        assert!(config.env.is_empty());
        assert!(!config.debug);
        assert!(!config.cold_boot);
        assert!(config.validate().is_empty());
    }

    #[test]
    fn android_app_without_module_has_a_bare_task() {
        let config = RunConfiguration::android_app("app", "");

        assert_eq!(config.task, "assembleDebug");
    }

    #[test]
    fn validation_reports_empty_required_fields() {
        let mut config = RunConfiguration::android_app("", "");
        config.task = "   ".to_string();

        assert_eq!(
            config.validate(),
            vec!["name is required", "module is required", "task is required"]
        );
    }

    #[test]
    fn validation_reports_env_names_that_cannot_round_trip() {
        let mut config = RunConfiguration::android_app("app", "app");
        config.env = vec![
            ("".to_string(), "x".to_string()),
            ("A=B".to_string(), "y".to_string()),
        ];

        assert_eq!(
            config.validate(),
            vec![
                "env entry 0 has an empty name",
                "env entry 1 name must not contain '='"
            ]
        );
    }

    #[test]
    fn gradle_args_are_the_task_with_plain_console() {
        let config = RunConfiguration::android_app("app", "app");

        assert_eq!(
            config.gradle_args(),
            vec!["--console=plain", "app:assembleDebug"]
        );
    }

    #[test]
    fn launch_args_build_install_and_launch_hints() {
        let config = sample();

        assert_eq!(
            config.launch_args(),
            vec![
                "adb",
                "-s",
                "emulator-5554",
                "install",
                "-r",
                "app/build/outputs/apk/debug/app-debug.apk",
                "&&",
                "adb",
                "-s",
                "emulator-5554",
                "shell",
                "env",
                "GREETING=hi",
                "am",
                "start",
                "-D",
                "-n",
                "com.example/.MainActivity",
                "--es",
                "greeting",
                "hi",
            ]
        );
    }

    #[test]
    fn launch_args_omit_unset_parts() {
        let config = RunConfiguration::android_app("app", "app");

        assert_eq!(config.launch_args(), vec!["adb", "shell", "am", "start"]);
    }

    #[test]
    fn command_line_lists_task_then_flags() {
        let config = sample();

        assert_eq!(
            config.command_line(),
            vec![
                "app:assembleDebug",
                "--device",
                "emulator-5554",
                "--deploy",
                "app/build/outputs/apk/debug/app-debug.apk",
                "--activity",
                "com.example/.MainActivity",
                "--env",
                "GREETING=hi",
                "--debug",
                "--cold-boot",
                "--es",
                "greeting",
                "hi",
            ]
        );
    }

    #[test]
    fn store_starts_with_one_default_configuration() {
        let store = ConfigurationStore::new();

        assert_eq!(store.configurations.len(), 1);
        assert_eq!(store.selected, 0);
        assert_eq!(store.configurations[0].name, "app");
    }

    #[test]
    fn add_keeps_names_unique() {
        let mut store = ConfigurationStore::new();
        let mut config = RunConfiguration::android_app("test", "app");
        config.kind = LaunchKind::Test;
        config.task = "app:connectedAndroidTest".to_string();

        assert_eq!(store.add(config.clone()), Ok(1));
        assert_eq!(store.configurations.len(), 2);

        let error = store.add(config).unwrap_err();
        assert!(error.contains("already exists"));
        assert_eq!(store.configurations.len(), 2);
    }

    #[test]
    fn remove_returns_the_configuration_and_fixes_selection() {
        let mut store = ConfigurationStore::new();
        store
            .add(RunConfiguration::android_app("second", "app"))
            .unwrap();
        store
            .add(RunConfiguration::android_app("third", "lib"))
            .unwrap();
        store.selected = 2;

        let removed = store.remove(0).unwrap();
        assert_eq!(removed.name, "app");
        assert_eq!(store.configurations.len(), 2);
        // Was 2; the hole shifted it left so it still points at "third".
        assert_eq!(store.selected, 1);

        assert_eq!(store.remove(9), None);

        store.remove(0).unwrap();
        store.remove(0).unwrap();
        assert!(store.configurations.is_empty());
        assert_eq!(store.selected, 0);
    }

    #[test]
    fn removing_the_selected_tail_clamps_selection() {
        let mut store = ConfigurationStore::new();
        store
            .add(RunConfiguration::android_app("second", "app"))
            .unwrap();
        store.selected = 1;

        store.remove(1).unwrap();

        assert_eq!(store.selected, 0);
    }

    #[test]
    fn rename_checks_bounds_empty_and_duplicates() {
        let mut store = ConfigurationStore::new();
        store
            .add(RunConfiguration::android_app("test", "app"))
            .unwrap();

        store.rename(0, "  main app  ").unwrap();
        assert_eq!(store.configurations[0].name, "main app");

        assert!(store.rename(0, "test").is_err());
        assert!(store.rename(0, "   ").is_err());
        assert!(store.rename(5, "anything").is_err());

        store.rename(0, "main app").unwrap();
        assert_eq!(store.configurations[0].name, "main app");
    }

    #[test]
    fn json_round_trip_preserves_configurations_and_selection() {
        let mut other = RunConfiguration::android_app("unit tests", "core");
        other.kind = LaunchKind::Test;
        other.task = "core:testDebugUnitTest".to_string();
        let store = ConfigurationStore {
            configurations: vec![sample(), other],
            selected: 1,
        };

        let loaded = ConfigurationStore::from_json(&store.to_json()).unwrap();

        assert_eq!(loaded, store);
    }

    #[test]
    fn json_round_trips_an_empty_store() {
        let store = ConfigurationStore {
            configurations: Vec::new(),
            selected: 0,
        };

        let loaded = ConfigurationStore::from_json(&store.to_json()).unwrap();

        assert_eq!(loaded, store);
    }

    #[test]
    fn json_escapes_strings() {
        let mut config =
            RunConfiguration::android_app("quote \" backslash \\ newline \n tab \t", "app");
        config.arguments = vec!["a\nb".to_string(), "ünïcode".to_string()];
        let store = ConfigurationStore {
            configurations: vec![config],
            selected: 0,
        };

        let loaded = ConfigurationStore::from_json(&store.to_json()).unwrap();

        assert_eq!(loaded, store);
    }

    #[test]
    fn json_requires_name_and_kind() {
        assert!(ConfigurationStore::from_json("[{}]").is_err());
        assert!(ConfigurationStore::from_json("[{\"name\": \"app\"}]").is_err());
        assert!(ConfigurationStore::from_json("[{\"kind\": \"test\"}]").is_err());
    }

    #[test]
    fn malformed_json_is_rejected() {
        for text in [
            "",
            "not json",
            "[",
            "[{]",
            "[{\"name\": }]",
            "[{\"name\": \"app\",}]",
            "[{\"name\": \"app\", \"kind\": \"android_app\"}] trailing",
            "[{\"name\": \"app\", \"kind\": \"android_app\", \"debug\": \"yes\"}]",
            "[{\"name\": \"app\", \"kind\": \"unknown\"}]",
            "[{\"name\": \"app\", \"kind\": \"android_app\", \"arguments\": [1]}]",
            "[{\"name\": \"app\", \"kind\": \"android_app\", \"env\": [\"NOEQUALS\"]}]",
            "[{\"name\": \"app\", \"kind\": \"android_app\"}, {\"name\": \"app\", \"kind\": \"android_app\"}]",
        ] {
            assert!(
                ConfigurationStore::from_json(text).is_err(),
                "accepted malformed JSON: {text}"
            );
        }
    }
}
