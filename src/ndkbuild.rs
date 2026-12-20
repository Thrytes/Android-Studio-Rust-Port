//! ndk-build project import: modules, ABIs, platform and flags.
//!
//! Android.mk and Application.mk are GNU make fragments, so the importer
//! reads them as text instead of running make: assignments are recognized by
//! their operator (`:=`, `=` or `+=`) and values are kept raw. `$(VAR)`
//! references are deliberately not expanded because the variables they point
//! at are only known to the NDK at build time.

/// Modules, ABIs, platform level and compiler flags read from ndk-build files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NdkModel {
    pub modules: Vec<String>,
    pub abis: Vec<String>,
    pub platform: Option<u32>,
    pub flags: Vec<String>,
}

/// Every ABI ndk-build can target, used to expand `APP_ABI := all`.
const ALL_ABIS: [&str; 4] = ["arm64-v8a", "armeabi-v7a", "x86", "x86_64"];

/// Assignments that contribute compiler flags.
const FLAG_VARIABLES: [&str; 3] = ["APP_CFLAGS", "APP_CPPFLAGS", "LOCAL_CFLAGS"];

/// Value of the make variable `name` in `text`, or `None` when it is not set.
///
/// `:=` and `=` replace the value, `+=` appends to it, and the last
/// assignment wins - the same order make applies while reading the file.
pub fn variable(text: &str, name: &str) -> Option<String> {
    let mut value: Option<String> = None;
    for raw in text.lines() {
        let line = strip_comment(raw);
        let Some((variable, assigned, append)) = assignment(&line) else {
            continue;
        };
        if variable != name {
            continue;
        }
        if append {
            let mut combined = value.take().unwrap_or_default();
            // `+=` joins values with a space, like make does.
            if !combined.is_empty() && !assigned.is_empty() {
                combined.push(' ');
            }
            combined.push_str(assigned);
            value = Some(combined);
        } else {
            value = Some(assigned.to_string());
        }
    }
    value
}

/// Read modules, ABIs, platform and flags out of Android.mk / Application.mk.
///
/// Every `LOCAL_MODULE` counts because one makefile can define several
/// modules; flag lists accumulate across modules and are deduplicated at the
/// end so callers can compare models without caring about declaration order.
pub fn parse(text: &str) -> NdkModel {
    let mut model = NdkModel::default();
    for raw in text.lines() {
        let line = strip_comment(raw);
        let Some((name, value, _append)) = assignment(&line) else {
            continue;
        };
        match name {
            "LOCAL_MODULE" => {
                if !value.is_empty() {
                    model.modules.push(value.to_string());
                }
            }
            "APP_ABI" => model.abis.extend(abi_list(value)),
            "APP_PLATFORM" => {
                // A later platform overrides an earlier one, as in make.
                if let Some(level) = platform_level(value) {
                    model.platform = Some(level);
                }
            }
            _ if FLAG_VARIABLES.contains(&name) => {
                model
                    .flags
                    .extend(value.split_whitespace().map(str::to_string));
            }
            _ => {}
        }
    }
    sort_dedupe(&mut model.modules);
    sort_dedupe(&mut model.abis);
    sort_dedupe(&mut model.flags);
    model
}

/// Normalize an `APP_ABI` value into sorted, unique ABI names.
///
/// ndk-build accepts the list space separated or comma separated, and the
/// pseudo-ABI `all` stands for every ABI the NDK ships.
pub fn abi_list(value: &str) -> Vec<String> {
    let mut abis = Vec::new();
    for token in value.split(|ch: char| ch.is_whitespace() || ch == ',') {
        if token.is_empty() {
            continue;
        }
        if token == "all" {
            abis.extend(ALL_ABIS.iter().map(|abi| abi.to_string()));
        } else {
            abis.push(token.to_string());
        }
    }
    abis.sort();
    abis.dedup();
    abis
}

/// Command line that builds `project` for one ABI in parallel.
pub fn ndk_build_command(project: &str, abi: &str) -> String {
    format!("ndk-build NDK_PROJECT_PATH={project} APP_ABI={abi} -j")
}

/// ndk-build commands for every ABI in the model: the concrete build targets
/// an imported project exposes.
///
/// An empty ABI list means ndk-build's own default (every ABI the NDK ships),
/// so one command without `APP_ABI` is returned instead of none.
pub fn build_commands(model: &NdkModel, project: &str) -> Vec<String> {
    if model.abis.is_empty() {
        return vec![format!("ndk-build NDK_PROJECT_PATH={project} -j")];
    }
    model
        .abis
        .iter()
        .map(|abi| ndk_build_command(project, abi))
        .collect()
}

/// One-line count of a model, e.g. `2 module(s), 2 ABI(s), platform 24`.
pub fn summary(model: &NdkModel) -> String {
    let platform = model
        .platform
        .map_or_else(|| "none".to_string(), |level| level.to_string());
    format!(
        "{} module(s), {} ABI(s), platform {}",
        model.modules.len(),
        model.abis.len(),
        platform
    )
}

/// Drop a `#` comment from a make line.
fn strip_comment(line: &str) -> String {
    match line.find('#') {
        Some(index) => line[..index].to_string(),
        None => line.to_string(),
    }
}

/// Split `NAME := value`, `NAME = value` or `NAME += value`.
///
/// Returns the trimmed name, the trimmed value and whether the operator was
/// `+=`. The earliest operator wins so `A = B := C` still names `A`.
fn assignment(line: &str) -> Option<(&str, &str, bool)> {
    let line = line.trim();
    let mut found: Option<(usize, usize, bool)> = None;
    for (marker, append) in [(":=", false), ("+=", true), ("=", false)] {
        if let Some(index) = line.find(marker) {
            if found.map_or(true, |(best, _, _)| index < best) {
                found = Some((index, marker.len(), append));
            }
        }
    }
    let (index, width, append) = found?;
    let name = line[..index].trim();
    if name.is_empty() {
        return None;
    }
    Some((name, line[index + width..].trim(), append))
}

/// API level from an `APP_PLATFORM` value such as `android-24`.
fn platform_level(value: &str) -> Option<u32> {
    // Take the trailing digit run so `android-24` and a bare `24` both work;
    // an unexpanded `$(VAR)` has no trailing digits and yields `None`.
    let digits = value
        .rsplit(|ch: char| !ch.is_ascii_digit())
        .next()
        .unwrap_or("");
    digits.parse().ok()
}

/// Sort and remove duplicates, keeping the lists stable for comparisons.
fn sort_dedupe(values: &mut Vec<String>) {
    values.sort();
    values.dedup();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_variable_forms() {
        let text = "\
LOCAL_MODULE := first
LOCAL_MODULE = second
LOCAL_MODULE_PATH := /tmp/out
APP_CFLAGS += -DDEBUG # trailing comment
APP_CFLAGS += -O2
RAW := $(LOCAL_PATH)/jni
";
        assert_eq!(variable(text, "LOCAL_MODULE").as_deref(), Some("second"));
        assert_eq!(
            variable(text, "LOCAL_MODULE_PATH").as_deref(),
            Some("/tmp/out")
        );
        assert_eq!(variable(text, "APP_CFLAGS").as_deref(), Some("-DDEBUG -O2"));
        assert_eq!(variable(text, "RAW").as_deref(), Some("$(LOCAL_PATH)/jni"));
        assert_eq!(variable(text, "MISSING"), None);
    }

    #[test]
    fn assignment_replaces_appended_value() {
        let text = "FLAGS += -O1\nFLAGS := -O2\nFLAGS += -Wall\n";
        assert_eq!(variable(text, "FLAGS").as_deref(), Some("-O2 -Wall"));
    }

    #[test]
    fn collects_every_module() {
        let model = parse(
            "LOCAL_MODULE := libone\n\
             LOCAL_MODULE := libtwo\n\
             LOCAL_MODULE := libone\n",
        );
        assert_eq!(model.modules, ["libone", "libtwo"]);
    }

    #[test]
    fn collects_abis() {
        let model = parse("APP_ABI := arm64-v8a, x86\nAPP_ABI += x86_64\n");
        assert_eq!(model.abis, ["arm64-v8a", "x86", "x86_64"]);
    }

    #[test]
    fn reads_platform() {
        assert_eq!(parse("APP_PLATFORM := android-24\n").platform, Some(24));
        assert_eq!(
            parse("APP_PLATFORM := $(TARGET_PLATFORM)\n").platform,
            None
        );
        assert_eq!(parse("").platform, None);
    }

    #[test]
    fn collects_flag_tokens() {
        let model = parse(
            "APP_CFLAGS := -DDEBUG -O2\n\
             APP_CPPFLAGS := -std=c++17\n\
             LOCAL_CFLAGS := -Wall -O2\n",
        );
        assert_eq!(model.flags, ["-DDEBUG", "-O2", "-Wall", "-std=c++17"]);
    }

    #[test]
    fn expands_abi_all() {
        assert_eq!(
            abi_list("all"),
            ["arm64-v8a", "armeabi-v7a", "x86", "x86_64"]
        );
        assert_eq!(
            abi_list("x86, all"),
            ["arm64-v8a", "armeabi-v7a", "x86", "x86_64"]
        );
        assert_eq!(abi_list("x86_64 arm64-v8a"), ["arm64-v8a", "x86_64"]);
        assert!(abi_list("").is_empty());
    }

    #[test]
    fn builds_ndk_command() {
        assert_eq!(
            ndk_build_command("app/src/main/jni", "arm64-v8a"),
            "ndk-build NDK_PROJECT_PATH=app/src/main/jni APP_ABI=arm64-v8a -j"
        );
    }

    #[test]
    fn build_commands_cover_every_abi_or_the_default() {
        let model = parse("APP_ABI := x86 arm64-v8a\n");
        assert_eq!(
            build_commands(&model, "jni"),
            [
                "ndk-build NDK_PROJECT_PATH=jni APP_ABI=arm64-v8a -j",
                "ndk-build NDK_PROJECT_PATH=jni APP_ABI=x86 -j"
            ]
        );
        // No ABI declared: ndk-build's default, one command.
        assert_eq!(
            build_commands(&NdkModel::default(), "jni"),
            ["ndk-build NDK_PROJECT_PATH=jni -j"]
        );
    }

    #[test]
    fn summarizes_model() {
        let model = parse(
            "LOCAL_MODULE := one\n\
             LOCAL_MODULE := two\n\
             APP_ABI := arm64-v8a x86\n\
             APP_PLATFORM := android-24\n",
        );
        assert_eq!(summary(&model), "2 module(s), 2 ABI(s), platform 24");
    }

    #[test]
    fn parses_empty_text() {
        let model = parse("");
        assert!(model.modules.is_empty());
        assert!(model.abis.is_empty());
        assert_eq!(model.platform, None);
        assert!(model.flags.is_empty());
        assert_eq!(summary(&model), "0 module(s), 0 ABI(s), platform none");
    }
}
