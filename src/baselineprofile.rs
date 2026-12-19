//! ART Baseline Profile rules and the generation request for one variant
//! (catalog RS-546).
//!
//! Android Gradle Plugin writes Baseline Profiles as human-readable text files
//! (`baseline-prof.txt`, `startup-prof.txt`). One rule per line:
//!
//! ```text
//! [flags]Lcom/example/Foo;
//! [flags]Lcom/example/Foo;->bar(ILjava/lang/String;)V
//! ```
//!
//! - `flags` is any combination of `H` (hot), `S` (startup) and `P`
//!   (post-startup), in any order. No flag is also valid.
//! - `Lcom/example/Foo;` is a class rule: it covers the class and every
//!   method in it.
//! - `Lcom/example/Foo;->bar(ILjava/lang/String;)V` is a method rule: class
//!   descriptor, `->`, method name and JVM signature.
//! - `*` is a wildcard matching any run of characters in a class name, method
//!   name or signature.
//!
//! Duplicate rules are legal; their flags union. [`BaselineProfile::merge`]
//! applies that rule across two files (for example a handwritten profile
//! merged with the one a device run generated).
//!
//! The parser is line oriented and never panics on malformed input: a bad line
//! becomes a [`ProfileParseError`], and [`BaselineProfile::parse_lenient`]
//! keeps the good rules while reporting the bad ones.
//!
//! Everything is std only and free of crate references, so the file compiles
//! and tests on its own as a crate root.

use std::fmt;
use std::str::FromStr;

/// Flags attached to one rule.
///
/// The textual form is the letters `H`, `S` and `P` before the target, in any
/// order; [`RuleFlags::render`] always emits them in that canonical order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RuleFlags {
    /// `H` - the target is hot.
    pub hot: bool,
    /// `S` - the target is needed during startup.
    pub startup: bool,
    /// `P` - the target is used after startup.
    pub post_startup: bool,
}

impl RuleFlags {
    /// No flags at all.
    pub const NONE: RuleFlags = RuleFlags {
        hot: false,
        startup: false,
        post_startup: false,
    };
    /// `H`.
    pub const HOT: RuleFlags = RuleFlags {
        hot: true,
        startup: false,
        post_startup: false,
    };
    /// `S`.
    pub const STARTUP: RuleFlags = RuleFlags {
        hot: false,
        startup: true,
        post_startup: false,
    };
    /// `P`.
    pub const POST_STARTUP: RuleFlags = RuleFlags {
        hot: false,
        startup: false,
        post_startup: true,
    };

    /// Parse a flag prefix such as `HS`.
    ///
    /// An empty prefix is valid and means [`RuleFlags::NONE`]. A character
    /// outside `H`, `S`, `P` is rejected: silently dropping it would hide a
    /// mistyped rule.
    pub fn parse(prefix: &str) -> Result<Self, ParseErrorReason> {
        let mut flags = RuleFlags::NONE;
        for ch in prefix.chars() {
            match ch {
                'H' => flags.hot = true,
                'S' => flags.startup = true,
                'P' => flags.post_startup = true,
                _ => return Err(ParseErrorReason::UnknownFlag),
            }
        }
        Ok(flags)
    }

    /// Canonical textual form: `H`, `S`, `P` in that order, omitted when unset.
    pub fn render(self) -> String {
        let mut out = String::new();
        if self.hot {
            out.push('H');
        }
        if self.startup {
            out.push('S');
        }
        if self.post_startup {
            out.push('P');
        }
        out
    }

    /// True when no flag is set.
    pub fn is_empty(self) -> bool {
        self == RuleFlags::NONE
    }

    /// Every flag set in either value.
    pub fn union(self, other: RuleFlags) -> RuleFlags {
        RuleFlags {
            hot: self.hot || other.hot,
            startup: self.startup || other.startup,
            post_startup: self.post_startup || other.post_startup,
        }
    }

    /// True when every flag of `other` is also set in `self`.
    pub fn contains(self, other: RuleFlags) -> bool {
        (self.hot || !other.hot)
            && (self.startup || !other.startup)
            && (self.post_startup || !other.post_startup)
    }
}

impl fmt::Display for RuleFlags {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render())
    }
}

/// What a rule points at.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ProfileTarget {
    /// A whole class, written `Lcom/example/Foo;`.
    Class {
        /// JVM class descriptor including the `L` prefix and `;` suffix.
        class: String,
    },
    /// One method, written `Lcom/example/Foo;->bar(I)V`.
    Method {
        /// JVM class descriptor of the declaring class.
        class: String,
        /// Method name (`bar`, `<init>`, `<clinit>`, possibly with `*`).
        name: String,
        /// JVM signature including parentheses and return type, e.g. `(I)V`.
        signature: String,
    },
}

impl ProfileTarget {
    /// Parse a target without its flag prefix.
    pub fn parse(text: &str) -> Result<Self, ParseErrorReason> {
        let text = text.trim();
        match text.split_once("->") {
            Some((class, rest)) => {
                if !valid_class(class) {
                    return Err(ParseErrorReason::MalformedClass);
                }
                let Some(open) = rest.find('(') else {
                    return Err(ParseErrorReason::MalformedMethod);
                };
                let name = &rest[..open];
                let signature = &rest[open..];
                if !valid_method_name(name) || !valid_signature(signature) {
                    return Err(ParseErrorReason::MalformedMethod);
                }
                Ok(ProfileTarget::Method {
                    class: class.to_string(),
                    name: name.to_string(),
                    signature: signature.to_string(),
                })
            }
            None => {
                if valid_class(text) {
                    Ok(ProfileTarget::Class {
                        class: text.to_string(),
                    })
                } else {
                    Err(ParseErrorReason::MalformedClass)
                }
            }
        }
    }

    /// Canonical textual form, without flags.
    pub fn render(&self) -> String {
        match self {
            ProfileTarget::Class { class } => class.clone(),
            ProfileTarget::Method {
                class,
                name,
                signature,
            } => format!("{class}->{name}{signature}"),
        }
    }

    /// The class descriptor this target belongs to.
    pub fn class(&self) -> &str {
        match self {
            ProfileTarget::Class { class } | ProfileTarget::Method { class, .. } => class,
        }
    }

    /// The method name for a method target.
    pub fn method_name(&self) -> Option<&str> {
        match self {
            ProfileTarget::Method { name, .. } => Some(name),
            ProfileTarget::Class { .. } => None,
        }
    }

    /// True when this target contains a `*` wildcard.
    pub fn has_wildcard(&self) -> bool {
        self.render().contains('*')
    }

    /// True when `other` is matched by this (possibly wildcarded) target.
    ///
    /// A class pattern matches a class target and every method target of that
    /// class; a method pattern matches a method target with matching class,
    /// name and signature.
    pub fn matches(&self, other: &ProfileTarget) -> bool {
        match (self, other) {
            (ProfileTarget::Class { class }, _) => glob_match(class, other.class()),
            (
                ProfileTarget::Method {
                    class,
                    name,
                    signature,
                },
                ProfileTarget::Method {
                    class: other_class,
                    name: other_name,
                    signature: other_signature,
                },
            ) => {
                glob_match(class, other_class)
                    && glob_match(name, other_name)
                    && glob_match(signature, other_signature)
            }
            (ProfileTarget::Method { .. }, ProfileTarget::Class { .. }) => false,
        }
    }
}

impl fmt::Display for ProfileTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render())
    }
}

/// One Baseline Profile rule: flags plus a target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileRule {
    /// Flags carried by the rule.
    pub flags: RuleFlags,
    /// Class or method the rule applies to.
    pub target: ProfileTarget,
}

impl ProfileRule {
    /// Parse one rule line such as `HSPLcom/example/Foo;->bar()V`.
    ///
    /// Surrounding whitespace is ignored. Blank lines and `#` comments are not
    /// rules: callers that iterate a whole file should use
    /// [`BaselineProfile::parse`] instead.
    pub fn parse(text: &str) -> Result<Self, ParseErrorReason> {
        let line = text.trim();
        if line.is_empty() {
            return Err(ParseErrorReason::EmptyRule);
        }
        let Some(start) = line.find('L') else {
            return Err(ParseErrorReason::MissingTarget);
        };
        let flags = RuleFlags::parse(&line[..start])?;
        let target = ProfileTarget::parse(&line[start..])?;
        Ok(ProfileRule { flags, target })
    }

    /// Canonical textual form: flags followed by the target.
    pub fn render(&self) -> String {
        format!("{}{}", self.flags.render(), self.target.render())
    }

    /// True when this is a class rule.
    pub fn is_class_rule(&self) -> bool {
        matches!(self.target, ProfileTarget::Class { .. })
    }

    /// True when this is a method rule.
    pub fn is_method_rule(&self) -> bool {
        matches!(self.target, ProfileTarget::Method { .. })
    }

    /// True when this rule (class rule or wildcard method rule) covers
    /// `target`.
    pub fn covers(&self, target: &ProfileTarget) -> bool {
        self.target.matches(target)
    }
}

impl fmt::Display for ProfileRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render())
    }
}

/// Why a line was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseErrorReason {
    /// The line has no target (no `L` class descriptor).
    MissingTarget,
    /// A character before the target is not `H`, `S` or `P`.
    UnknownFlag,
    /// The class descriptor is not `L...;`.
    MalformedClass,
    /// The method part is not `name(signature)return`.
    MalformedMethod,
    /// The rule is empty after trimming.
    EmptyRule,
}

impl ParseErrorReason {
    /// Short human-readable message.
    pub fn message(self) -> &'static str {
        match self {
            ParseErrorReason::MissingTarget => "missing class descriptor",
            ParseErrorReason::UnknownFlag => "unknown flag (expected H, S or P)",
            ParseErrorReason::MalformedClass => "malformed class descriptor",
            ParseErrorReason::MalformedMethod => "malformed method reference",
            ParseErrorReason::EmptyRule => "empty rule",
        }
    }
}

impl fmt::Display for ParseErrorReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

/// A rejected line, with its 1-based source line and the trimmed text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileParseError {
    /// 1-based line number in the parsed text.
    pub line: usize,
    /// Trimmed line content.
    pub text: String,
    /// What was wrong with it.
    pub reason: ParseErrorReason,
}

impl fmt::Display for ProfileParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {} ({})", self.line, self.reason, self.text)
    }
}

/// A parsed Baseline Profile: an ordered list of rules.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BaselineProfile {
    rules: Vec<ProfileRule>,
}

impl BaselineProfile {
    /// Build a profile from already parsed rules.
    pub fn from_rules(rules: Vec<ProfileRule>) -> Self {
        BaselineProfile { rules }
    }

    /// Parse a whole profile file.
    ///
    /// Blank lines and lines whose first non-space character is `#` are
    /// skipped. The first malformed rule stops the parse and is reported with
    /// its line number; use [`BaselineProfile::parse_lenient`] to keep going.
    pub fn parse(text: &str) -> Result<Self, ProfileParseError> {
        let mut rules = Vec::new();
        for (index, line) in text.lines().enumerate() {
            match rule_from_line(line) {
                Ok(Some(rule)) => rules.push(rule),
                Ok(None) => {}
                Err(reason) => {
                    return Err(ProfileParseError {
                        line: index + 1,
                        text: line.trim().to_string(),
                        reason,
                    })
                }
            }
        }
        Ok(BaselineProfile { rules })
    }

    /// Parse a whole profile, skipping bad lines.
    ///
    /// Returns the rules that parsed plus one error per rejected line. A bad
    /// line never discards its neighbours.
    pub fn parse_lenient(text: &str) -> (Self, Vec<ProfileParseError>) {
        let mut rules = Vec::new();
        let mut errors = Vec::new();
        for (index, line) in text.lines().enumerate() {
            match rule_from_line(line) {
                Ok(Some(rule)) => rules.push(rule),
                Ok(None) => {}
                Err(reason) => errors.push(ProfileParseError {
                    line: index + 1,
                    text: line.trim().to_string(),
                    reason,
                }),
            }
        }
        (BaselineProfile { rules }, errors)
    }

    /// The rules in file order.
    pub fn rules(&self) -> &[ProfileRule] {
        &self.rules
    }

    /// Number of rules (duplicates included).
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    /// True when there is no rule.
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Render the profile in canonical form, one rule per line, each line
    /// terminated by `\n`.
    pub fn render(&self) -> String {
        let mut out = String::new();
        for rule in &self.rules {
            out.push_str(&rule.render());
            out.push('\n');
        }
        out
    }

    /// Merge `other` into this profile.
    ///
    /// Rules with an equal target have their flags unioned; new targets are
    /// appended in `other`'s order. This is the operation AGP performs when it
    /// combines a handwritten profile with a generated one.
    pub fn merge(&mut self, other: &BaselineProfile) {
        for rule in &other.rules {
            match self
                .rules
                .iter_mut()
                .find(|known| known.target == rule.target)
            {
                Some(known) => known.flags = known.flags.union(rule.flags),
                None => self.rules.push(rule.clone()),
            }
        }
    }

    /// Merge two profiles into a new one.
    pub fn merged(&self, other: &BaselineProfile) -> BaselineProfile {
        let mut out = self.clone();
        out.merge(other);
        out
    }

    /// Merge duplicate targets in place and return how many rules were folded
    /// away.
    pub fn dedupe(&mut self) -> usize {
        let mut unique: Vec<ProfileRule> = Vec::with_capacity(self.rules.len());
        let mut removed = 0;
        for rule in self.rules.drain(..) {
            match unique.iter_mut().find(|known| known.target == rule.target) {
                Some(known) => {
                    known.flags = known.flags.union(rule.flags);
                    removed += 1;
                }
                None => unique.push(rule),
            }
        }
        self.rules = unique;
        removed
    }

    /// Rules carrying the startup flag, in file order.
    ///
    /// This is the list the Baseline Profile generation workflow reports for a
    /// variant: the methods the platform will precompile at install time.
    pub fn startup_rules(&self) -> Vec<&ProfileRule> {
        self.rules
            .iter()
            .filter(|rule| rule.flags.startup)
            .collect()
    }

    /// Rules carrying the hot flag, in file order.
    pub fn hot_rules(&self) -> Vec<&ProfileRule> {
        self.rules.iter().filter(|rule| rule.flags.hot).collect()
    }

    /// A new profile containing only the startup rules.
    pub fn startup_only(&self) -> BaselineProfile {
        BaselineProfile {
            rules: self
                .rules
                .iter()
                .filter(|rule| rule.flags.startup)
                .cloned()
                .collect(),
        }
    }

    /// A new profile containing only rules accepted by `predicate`.
    pub fn filter<F>(&self, predicate: F) -> BaselineProfile
    where
        F: Fn(&ProfileRule) -> bool,
    {
        BaselineProfile {
            rules: self.rules.iter().filter(|rule| predicate(rule)).cloned().collect(),
        }
    }

    /// True when any rule covers `target`.
    pub fn covers(&self, target: &ProfileTarget) -> bool {
        self.rules.iter().any(|rule| rule.covers(target))
    }

    /// Counts used by the generation report.
    pub fn stats(&self) -> ProfileStats {
        let mut stats = ProfileStats::default();
        let mut unique_classes: Vec<&str> = Vec::new();
        for rule in &self.rules {
            stats.rules += 1;
            if rule.is_class_rule() {
                stats.classes += 1;
            } else {
                stats.methods += 1;
            }
            if rule.flags.startup {
                stats.startup += 1;
            }
            if rule.flags.hot {
                stats.hot += 1;
            }
            if rule.flags.post_startup {
                stats.post_startup += 1;
            }
            if rule.target.has_wildcard() {
                stats.wildcard += 1;
            }
            let class = rule.target.class();
            if !unique_classes.contains(&class) {
                unique_classes.push(class);
            }
        }
        stats.unique_classes = unique_classes.len();
        stats
    }

    /// Compare against `other` (for example a freshly generated profile).
    pub fn diff(&self, other: &BaselineProfile) -> ProfileDiff {
        let mut added = Vec::new();
        let mut changed = Vec::new();
        for rule in &other.rules {
            match self.rules.iter().find(|known| known.target == rule.target) {
                Some(known) if known.flags != rule.flags => changed.push(FlagChange {
                    target: rule.target.clone(),
                    before: known.flags,
                    after: rule.flags,
                }),
                Some(_) => {}
                None => added.push(rule.clone()),
            }
        }
        let removed = self
            .rules
            .iter()
            .filter(|rule| !other.rules.iter().any(|known| known.target == rule.target))
            .cloned()
            .collect();
        ProfileDiff {
            added,
            removed,
            changed,
        }
    }
}

impl fmt::Display for BaselineProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render())
    }
}

impl FromStr for BaselineProfile {
    type Err = ProfileParseError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        BaselineProfile::parse(text)
    }
}

/// Counts produced by [`BaselineProfile::stats`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProfileStats {
    /// Total rules.
    pub rules: usize,
    /// Class rules.
    pub classes: usize,
    /// Method rules.
    pub methods: usize,
    /// Distinct classes named by any rule.
    pub unique_classes: usize,
    /// Rules with the startup flag.
    pub startup: usize,
    /// Rules with the hot flag.
    pub hot: usize,
    /// Rules with the post-startup flag.
    pub post_startup: usize,
    /// Rules whose target contains a wildcard.
    pub wildcard: usize,
}

/// One target whose flags differ between two profiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlagChange {
    /// The shared target.
    pub target: ProfileTarget,
    /// Flags in the older profile.
    pub before: RuleFlags,
    /// Flags in the newer profile.
    pub after: RuleFlags,
}

/// Result of [`BaselineProfile::diff`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProfileDiff {
    /// Rules only in the newer profile.
    pub added: Vec<ProfileRule>,
    /// Rules only in the older profile.
    pub removed: Vec<ProfileRule>,
    /// Rules present in both with different flags.
    pub changed: Vec<FlagChange>,
}

impl ProfileDiff {
    /// True when the two profiles describe the same targets and flags.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }
}

/// A Baseline Profile generation request for one module and variant.
///
/// The request is the model behind the catalog acceptance check "run the
/// profile generator and locate the generated startup rules for the selected
/// variant": it knows the Gradle task to invoke, where AGP writes the generated
/// profile, and can filter a generated file down to its startup rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationRequest {
    /// Gradle module name without a leading colon, e.g. `app`.
    pub module: String,
    /// Full variant name, e.g. `freeDebug`.
    pub variant: String,
    /// API level of the device that runs the profile generator.
    pub device_api: u32,
    /// Directory AGP writes the generated profiles to.
    pub output_dir: String,
}

impl GenerationRequest {
    /// Request for `module`/`variant` on a device running `device_api`.
    ///
    /// Uses the standard AGP output directory
    /// `build/outputs/baselineProfiles`.
    pub fn new(module: impl Into<String>, variant: impl Into<String>, device_api: u32) -> Self {
        GenerationRequest {
            module: module.into(),
            variant: variant.into(),
            device_api,
            output_dir: "build/outputs/baselineProfiles".to_string(),
        }
    }

    /// Replace the output directory (builder style).
    pub fn with_output_dir(mut self, dir: impl Into<String>) -> Self {
        self.output_dir = dir.into();
        self
    }

    /// Variant name with its first character upper-cased, as Gradle task names
    /// spell it (`freeDebug` -> `FreeDebug`).
    pub fn variant_slug(&self) -> String {
        let mut chars = self.variant.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            None => String::new(),
        }
    }

    /// Variant-scoped generator task, e.g. `:app:generateFreeDebugBaselineProfile`.
    pub fn task_path(&self) -> String {
        format!(
            ":{}:generate{}BaselineProfile",
            self.module,
            self.variant_slug()
        )
    }

    /// Command line that runs the generator on Windows.
    pub fn command(&self) -> String {
        format!("gradlew.bat {}", self.task_path())
    }

    /// Where the generated Baseline Profile lands for this variant.
    pub fn baseline_profile_path(&self) -> String {
        format!(
            "{}/{}/baseline-prof.txt",
            self.output_dir.trim_end_matches('/'),
            self.variant
        )
    }

    /// Where the generated startup profile lands for this variant.
    pub fn startup_profile_path(&self) -> String {
        format!(
            "{}/{}/startup-prof.txt",
            self.output_dir.trim_end_matches('/'),
            self.variant
        )
    }

    /// Check the fields that would make a command or path meaningless.
    pub fn validate(&self) -> Result<(), String> {
        if self.module.trim().is_empty() {
            return Err("module name is required".to_string());
        }
        if self.module.contains(':') || self.module.chars().any(char::is_whitespace) {
            return Err(format!(
                "module `{}` must be a bare name without colons or spaces",
                self.module
            ));
        }
        if self.variant.trim().is_empty()
            || self
                .variant
                .chars()
                .any(|ch| ch.is_whitespace() || ch == ':')
        {
            return Err(format!("variant `{}` is not a usable Gradle name", self.variant));
        }
        if self.device_api == 0 {
            return Err("device API level is required".to_string());
        }
        if self.output_dir.trim().is_empty() {
            return Err("output directory is required".to_string());
        }
        Ok(())
    }

    /// Parse a generated profile and return only its startup rules.
    ///
    /// This is the "locate the generated startup rules" step of the workflow;
    /// the parse error keeps the line number of the first malformed rule.
    pub fn startup_rules_of(&self, profile_text: &str) -> Result<BaselineProfile, ProfileParseError> {
        Ok(BaselineProfile::parse(profile_text)?.startup_only())
    }
}

/// Parse one line into `None` for blank/comment lines or a rule.
fn rule_from_line(line: &str) -> Result<Option<ProfileRule>, ParseErrorReason> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return Ok(None);
    }
    ProfileRule::parse(trimmed).map(Some)
}

/// Validate a JVM class descriptor as written in a profile: `L...;`.
fn valid_class(class: &str) -> bool {
    let Some(inner) = class.strip_prefix('L').and_then(|rest| rest.strip_suffix(';')) else {
        return false;
    };
    !inner.is_empty()
        && !inner.contains(';')
        && !inner.contains("->")
        && !inner.chars().any(char::is_whitespace)
}

/// Validate a method name. `<init>` and `<clinit>` are ordinary names here.
fn valid_method_name(name: &str) -> bool {
    !name.is_empty()
        && !name
            .chars()
            .any(|ch| ch.is_whitespace() || matches!(ch, ';' | '(' | ')'))
        && !name.contains("->")
}

/// Validate a JVM method signature: `(params)return`.
///
/// The check is structural, not a full descriptor grammar: parameters and the
/// return type are opaque text without parentheses. Wildcard signatures are
/// accepted more loosely because `*` may stand for a whole argument list.
fn valid_signature(signature: &str) -> bool {
    if !signature.starts_with('(') {
        return false;
    }
    if signature.chars().any(char::is_whitespace) {
        return false;
    }
    let Some(close) = signature.find(')') else {
        return false;
    };
    let params = &signature[1..close];
    let ret = &signature[close + 1..];
    if ret.contains('(') || ret.contains(')') || params.contains('(') || params.contains(')') {
        return false;
    }
    if signature.contains('*') {
        // `(*)` and similar wildcard forms are legal profile shorthand.
        return true;
    }
    !ret.is_empty()
}

/// Match `text` against a pattern where `*` matches any run of characters.
///
/// Iterative greedy matcher; indexes are always bounds-checked so arbitrary
/// input cannot panic.
fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut mark = 0usize;
    while ti < text.len() {
        if pi < pattern.len() && pattern[pi] == text[ti] {
            pi += 1;
            ti += 1;
        } else if pi < pattern.len() && pattern[pi] == '*' {
            star = Some(pi);
            pi += 1;
            mark = ti;
        } else if let Some(at) = star {
            pi = at + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == '*' {
        pi += 1;
    }
    pi == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
# generated by the baseline profile generator
HSPLcom/example/MainActivity;->onCreate(Landroid/os/Bundle;)V
HLcom/example/MainActivity;-><init>()V
SLcom/example/Startup;->warm()V
Lcom/example/data/Repository;
HPLcom/example/data/Network;->fetch(Ljava/lang/String;)Ljava/lang/String;
HSPLcom/example/*;
";

    fn rule(text: &str) -> ProfileRule {
        ProfileRule::parse(text).expect("rule parses")
    }

    #[test]
    fn parses_flags_in_any_order() {
        let parsed = rule("SHLcom/example/Foo;->bar()V");
        assert_eq!(
            parsed.flags,
            RuleFlags {
                hot: true,
                startup: true,
                post_startup: false,
            }
        );
        assert!(parsed.is_method_rule());
        assert_eq!(parsed.target.class(), "Lcom/example/Foo;");
        assert_eq!(parsed.target.method_name(), Some("bar"));
    }

    #[test]
    fn parses_a_class_rule_without_flags() {
        let parsed = rule("Lcom/example/Foo;");
        assert_eq!(parsed.flags, RuleFlags::NONE);
        assert!(parsed.is_class_rule());
        assert_eq!(parsed.target, ProfileTarget::Class { class: "Lcom/example/Foo;".to_string() });
    }

    #[test]
    fn parses_constructor_and_static_initializer() {
        assert_eq!(rule("HLcom/example/Foo;-><init>(I)V").target.method_name(), Some("<init>"));
        assert_eq!(rule("Lcom/example/Foo;-><clinit>()V").target.method_name(), Some("<clinit>"));
    }

    #[test]
    fn parses_wildcards() {
        let parsed = rule("HSPLcom/example/*;->get*(*)*");
        assert!(parsed.target.has_wildcard());
        assert!(parsed.covers(&ProfileTarget::parse("Lcom/example/Foo;->getName()Ljava/lang/String;").unwrap()));
    }

    #[test]
    fn renders_flags_in_canonical_order() {
        let parsed = rule("PSHLcom/example/Foo;");
        assert_eq!(parsed.render(), "HSPLcom/example/Foo;");
    }

    #[test]
    fn round_trips_a_realistic_profile() {
        let profile = BaselineProfile::parse(SAMPLE).expect("sample parses");
        let rendered = profile.render();
        let reparsed = BaselineProfile::parse(&rendered).expect("rendered profile parses");
        assert_eq!(profile, reparsed);
        assert_eq!(profile.len(), 6);
    }

    #[test]
    fn crlf_lines_parse_the_same_as_lf() {
        let crlf = SAMPLE.replace('\n', "\r\n");
        assert_eq!(
            BaselineProfile::parse(SAMPLE).unwrap(),
            BaselineProfile::parse(&crlf).unwrap()
        );
    }

    #[test]
    fn strict_parse_reports_the_line_number() {
        let text = "HLcom/example/A;\n\nLcom/example/B;->bad\nHSPLcom/example/C;";
        let error = BaselineProfile::parse(text).unwrap_err();
        assert_eq!(error.line, 3);
        assert_eq!(error.reason, ParseErrorReason::MalformedMethod);
        assert_eq!(error.text, "Lcom/example/B;->bad");
        assert!(error.to_string().contains("line 3"));
    }

    #[test]
    fn lenient_parse_keeps_good_rules() {
        let text = "HLcom/example/A;\nnot a rule\nLcom/example/B;";
        let (profile, errors) = BaselineProfile::parse_lenient(text);
        assert_eq!(profile.len(), 2);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].line, 2);
        assert_eq!(errors[0].reason, ParseErrorReason::MissingTarget);
    }

    #[test]
    fn rejects_a_rule_without_a_target() {
        assert_eq!(ProfileRule::parse("HS"), Err(ParseErrorReason::MissingTarget));
    }

    #[test]
    fn rejects_unknown_flags() {
        assert_eq!(
            ProfileRule::parse("X Lcom/example/Foo;"),
            Err(ParseErrorReason::UnknownFlag)
        );
        assert_eq!(
            ProfileRule::parse("hLcom/example/Foo;"),
            Err(ParseErrorReason::UnknownFlag)
        );
    }

    #[test]
    fn rejects_malformed_class_descriptors() {
        for text in ["Lcom/example/Foo", "L;", "Lcom/example/Foo;;"] {
            assert_eq!(
                ProfileRule::parse(text),
                Err(ParseErrorReason::MalformedClass),
                "{text}"
            );
        }
        // A line without any `L` is reported as a missing target, while the
        // target parser itself calls it a malformed class descriptor.
        assert_eq!(
            ProfileRule::parse("com/example/Foo;"),
            Err(ParseErrorReason::MissingTarget)
        );
        assert_eq!(
            ProfileTarget::parse("com/example/Foo;"),
            Err(ParseErrorReason::MalformedClass)
        );
    }

    #[test]
    fn rejects_malformed_method_references() {
        for text in [
            "Lcom/example/Foo;->",
            "Lcom/example/Foo;->bar",
            "Lcom/example/Foo;->bar(I",
            "Lcom/example/Foo;->bar I)V",
            "Lcom/example/Foo;->bar()V extra",
        ] {
            assert_eq!(
                ProfileRule::parse(text),
                Err(ParseErrorReason::MalformedMethod),
                "{text}"
            );
        }
    }

    #[test]
    fn rejects_an_empty_rule() {
        assert_eq!(ProfileRule::parse("   "), Err(ParseErrorReason::EmptyRule));
    }

    #[test]
    fn comment_and_blank_lines_are_skipped() {
        let profile = BaselineProfile::parse("# header\n\n  \n# footer").unwrap();
        assert!(profile.is_empty());
    }

    #[test]
    fn merge_unions_flags_for_equal_targets() {
        let mut base = BaselineProfile::parse("HLcom/example/Foo;\nSLcom/example/Bar;").unwrap();
        let generated = BaselineProfile::parse("SPLcom/example/Foo;\nHLcom/example/Baz;").unwrap();
        base.merge(&generated);
        assert_eq!(base.len(), 3);
        let foo = &base.rules()[0];
        assert_eq!(
            foo.flags,
            RuleFlags {
                hot: true,
                startup: true,
                post_startup: true,
            }
        );
        assert_eq!(base.rules()[2].render(), "HLcom/example/Baz;");
    }

    #[test]
    fn dedupe_folds_duplicate_targets() {
        let mut profile =
            BaselineProfile::parse("HLcom/example/Foo;\nSLcom/example/Foo;\nHLcom/example/Foo;").unwrap();
        assert_eq!(profile.dedupe(), 2);
        assert_eq!(profile.len(), 1);
        assert_eq!(profile.rules()[0].render(), "HSLcom/example/Foo;");
    }

    #[test]
    fn class_rule_covers_every_method_of_the_class() {
        let profile = BaselineProfile::parse("Lcom/example/Foo;").unwrap();
        let method = ProfileTarget::parse("Lcom/example/Foo;->bar(I)V").unwrap();
        assert!(profile.covers(&method));
        assert!(!profile.covers(&ProfileTarget::parse("Lcom/example/Bar;->bar(I)V").unwrap()));
    }

    #[test]
    fn wildcard_matching_handles_edges() {
        assert!(glob_match("*", ""));
        assert!(glob_match("Lcom/*;", "Lcom/example/Foo;"));
        assert!(glob_match("**", "anything"));
        assert!(glob_match("a*b*c", "aXbYc"));
        assert!(!glob_match("a*b*c", "aXbY"));
        assert!(!glob_match("Lcom/A;", "Lcom/B;"));
    }

    #[test]
    fn startup_rules_filter_by_flag() {
        let profile = BaselineProfile::parse(SAMPLE).unwrap();
        let startup = profile.startup_rules();
        assert_eq!(startup.len(), 3);
        assert!(startup.iter().all(|rule| rule.flags.startup));
        let only = profile.startup_only();
        assert_eq!(only.len(), 3);
        assert_eq!(only, profile.filter(|rule| rule.flags.startup));
    }

    #[test]
    fn stats_summarize_the_profile() {
        let stats = BaselineProfile::parse(SAMPLE).unwrap().stats();
        assert_eq!(stats.rules, 6);
        assert_eq!(stats.classes, 2);
        assert_eq!(stats.methods, 4);
        assert_eq!(stats.unique_classes, 5);
        assert_eq!(stats.startup, 3);
        assert_eq!(stats.hot, 4);
        assert_eq!(stats.post_startup, 3);
        assert_eq!(stats.wildcard, 1);
    }

    #[test]
    fn diff_classifies_added_removed_and_changed() {
        let before = BaselineProfile::parse("HLcom/example/A;\nSLcom/example/B;").unwrap();
        let after = BaselineProfile::parse("HSLcom/example/A;\nHLcom/example/C;").unwrap();
        let diff = before.diff(&after);
        assert!(!diff.is_empty());
        assert_eq!(diff.changed.len(), 1);
        assert_eq!(diff.changed[0].target, ProfileTarget::Class { class: "Lcom/example/A;".to_string() });
        assert_eq!(diff.changed[0].before, RuleFlags::HOT);
        assert_eq!(diff.changed[0].after, RuleFlags::HOT.union(RuleFlags::STARTUP));
        assert_eq!(diff.added.len(), 1);
        assert_eq!(diff.removed.len(), 1);
        assert_eq!(diff.removed[0].render(), "SLcom/example/B;");
    }

    #[test]
    fn identical_profiles_have_an_empty_diff() {
        let profile = BaselineProfile::parse(SAMPLE).unwrap();
        assert!(profile.diff(&profile).is_empty());
    }

    #[test]
    fn generation_request_builds_task_and_paths() {
        let request = GenerationRequest::new("app", "freeDebug", 34);
        assert_eq!(request.variant_slug(), "FreeDebug");
        assert_eq!(request.task_path(), ":app:generateFreeDebugBaselineProfile");
        assert_eq!(request.command(), "gradlew.bat :app:generateFreeDebugBaselineProfile");
        assert_eq!(
            request.baseline_profile_path(),
            "build/outputs/baselineProfiles/freeDebug/baseline-prof.txt"
        );
        assert_eq!(
            request.startup_profile_path(),
            "build/outputs/baselineProfiles/freeDebug/startup-prof.txt"
        );
        assert_eq!(
            request.clone().with_output_dir("out/").baseline_profile_path(),
            "out/freeDebug/baseline-prof.txt"
        );
        assert!(request.validate().is_ok());
    }

    #[test]
    fn generation_request_rejects_bad_fields() {
        assert!(GenerationRequest::new("", "debug", 34).validate().is_err());
        assert!(GenerationRequest::new(":app", "debug", 34).validate().is_err());
        assert!(GenerationRequest::new("app", " ", 34).validate().is_err());
        assert!(GenerationRequest::new("app", "debug", 0).validate().is_err());
        assert!(GenerationRequest::new("app", "debug", 34)
            .with_output_dir("")
            .validate()
            .is_err());
    }

    #[test]
    fn generation_request_locates_startup_rules() {
        let request = GenerationRequest::new("app", "release", 34);
        let startup = request.startup_rules_of(SAMPLE).expect("generated profile parses");
        assert_eq!(startup.len(), 3);
        assert!(startup.rules().iter().all(|rule| rule.flags.startup));
        let error = request.startup_rules_of("HLcom/example/A;\nbroken").unwrap_err();
        assert_eq!(error.line, 2);
    }

    #[test]
    fn malformed_input_never_panics() {
        let inputs = [
            "",
            " ",
            "L",
            "L;",
            "L;;",
            "->",
            "L->",
            "L;->",
            "L;->(",
            "L;->()",
            "H",
            "HS",
            "*",
            "*L*;",
            "HLcom/example/Фоо;->メソッド(Ü)V",
            "Lcom/example/Foo;->bar([BII)V",
            "HSPLcom/example/Foo;->bar(Ljava/util/Map<Ljava/lang/String;Ljava/lang/Integer;>;)V",
            "HHHHSSSSPPPP",
            "Lcom/example/Foo; trailing",
            "\0",
            "L\0;",
            &"H".repeat(10_000),
            &format!("HL{};", "a".repeat(10_000)),
            &format!("L{};->m({})V", "a".repeat(1000), "I".repeat(1000)),
        ];
        for input in inputs {
            let _ = ProfileRule::parse(input);
            let _ = BaselineProfile::parse(input);
            let _ = BaselineProfile::parse_lenient(input);
            let _ = ProfileTarget::parse(input);
            let _ = RuleFlags::parse(input);
        }
    }

    #[test]
    fn from_str_uses_the_strict_parser() {
        let profile: BaselineProfile = "HLcom/example/A;".parse().unwrap();
        assert_eq!(profile.len(), 1);
        assert!("broken".parse::<BaselineProfile>().is_err());
    }

    #[test]
    fn flags_union_and_containment() {
        let startup = RuleFlags::STARTUP;
        let hot = RuleFlags::HOT;
        let both = startup.union(hot);
        assert!(both.contains(startup));
        assert!(both.contains(hot));
        assert!(!startup.contains(hot));
        assert!(both.contains(RuleFlags::NONE));
        assert!(RuleFlags::NONE.is_empty());
        assert_eq!(both.render(), "HS");
    }
}
