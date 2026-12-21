//! Live Edit foundation: compute minimal patches for a composable edit.
//!
//! Live Edit sends small source changes to a running app so a composable can be
//! re-rendered without a full rebuild. This module is the device-independent
//! half: it diffs the old and new text of one file into line-based [`Patch`]es,
//! applies them locally, and rejects edits that touch declarations or imports.
//!
//! Device application is planned as adb commands ([`apply_plan`]) and checked
//! against device output ([`verify`]), but nothing here spawns a process or
//! contacts a device; a real transport executes the returned commands.
//!
//! All offsets are character offsets, matching editor coordinates and keeping
//! ranges valid for non-ASCII source.

/// One replacement in a file: `replacement` takes the place of the character
/// range `start..end` in the old text. `end` is exclusive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Patch {
    pub path: String,
    pub start: usize,
    pub end: usize,
    pub replacement: String,
}

/// A running app that Live Edit can attach to: one device (`serial`), the
/// process it redefines, and whether that process was started debuggable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceTarget {
    pub serial: String,
    pub process: String,
    pub debuggable: bool,
}

/// Diff `old` against `new` line by line.
///
/// Lines are compared together with their trailing newline, so the common
/// prefix and suffix are preserved exactly and a change to the final newline is
/// a real change. The whole changed middle becomes one patch whose `start` and
/// `end` are character offsets into `old`. Identical texts produce no patches.
pub fn diff(path: &str, old: &str, new: &str) -> Vec<Patch> {
    if old == new {
        return Vec::new();
    }

    let old_lines: Vec<&str> = old.split_inclusive('\n').collect();
    let new_lines: Vec<&str> = new.split_inclusive('\n').collect();

    let mut prefix = 0;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }

    // Never let the suffix run into the prefix: for a pure insertion the same
    // line would otherwise be counted on both sides.
    let max_suffix = old_lines.len().min(new_lines.len()) - prefix;
    let mut suffix = 0;
    while suffix < max_suffix
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let start: usize = old_lines[..prefix]
        .iter()
        .map(|line| line.chars().count())
        .sum();
    let old_middle: String = old_lines[prefix..old_lines.len() - suffix].concat();
    let end = start + old_middle.chars().count();
    let replacement: String = new_lines[prefix..new_lines.len() - suffix].concat();

    vec![Patch {
        path: path.to_string(),
        start,
        end,
        replacement,
    }]
}

/// Apply `patches` to `text` and return the result.
///
/// Patches are applied from the end of the text backwards so an earlier
/// patch's offsets stay valid. Overlapping patches are skipped with the first
/// one in `patches` winning. Patches whose offsets are past the end of `text`,
/// or reversed, are ignored instead of panicking.
pub fn apply(text: &str, patches: &[Patch]) -> String {
    let mut accepted: Vec<&Patch> = Vec::with_capacity(patches.len());
    for patch in patches {
        if accepted.iter().any(|kept| overlaps(kept, patch)) {
            continue;
        }
        accepted.push(patch);
    }

    // Highest offsets first; for equal starts the wider range goes first so a
    // zero-length insertion at the same point lands in front of it.
    accepted.sort_by(|a, b| b.start.cmp(&a.start).then(b.end.cmp(&a.end)));

    let mut out = text.to_string();
    for patch in accepted {
        let start = match char_to_byte(&out, patch.start) {
            Some(byte) => byte,
            None => continue,
        };
        let end = match char_to_byte(&out, patch.end) {
            Some(byte) => byte,
            None => continue,
        };
        if start > end {
            continue;
        }
        out.replace_range(start..end, &patch.replacement);
    }
    out
}

/// Whether Live Edit can push this patch to a running app.
///
/// Edits inside a composable body are supported. Declarations and imports are
/// not: changing them needs a recompile, so the caller must fall back to a
/// normal build.
pub fn is_supported(patch: &Patch) -> bool {
    unsupported_reason(patch).is_none()
}

/// Why `patch` cannot be applied by Live Edit, or `None` when it can.
///
/// A [`Patch`] keeps only the replacement text, not the text it removes, so
/// this inspects the lines the patch introduces. A patch that deletes a
/// declaration has an empty replacement and cannot be recognised here.
pub fn unsupported_reason(patch: &Patch) -> Option<String> {
    unsupported_lines(&patch.replacement)
}

/// Why `patch` cannot be applied, also inspecting the text it removes.
///
/// [`unsupported_reason`] only sees the replacement, so a patch that deletes a
/// declaration or import looks supported. With the original document the
/// removed lines are checked too. An out-of-range or reversed patch is
/// rejected because it cannot be applied at all.
pub fn unsupported_reason_in(patch: &Patch, old: &str) -> Option<String> {
    if let Some(reason) = unsupported_reason(patch) {
        return Some(reason);
    }
    let (Some(start), Some(end)) = (char_to_byte(old, patch.start), char_to_byte(old, patch.end))
    else {
        return Some("patch offsets are outside the document".to_string());
    };
    if start > end {
        return Some("patch range is reversed".to_string());
    }
    unsupported_lines(&old[start..end])
}

/// Whether Live Edit can push `patch` given the document it was made from.
///
/// The deletion-aware form of [`is_supported`]; see
/// [`unsupported_reason_in`].
pub fn is_supported_in(patch: &Patch, old: &str) -> bool {
    unsupported_reason_in(patch, old).is_none()
}

/// Why the lines in `text` cannot be a live edit.
fn unsupported_lines(text: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim_start();
        if line.starts_with("fun ") {
            return Some("changes a function declaration".to_string());
        }
        if line.starts_with("@Composable") {
            return Some("changes a @Composable declaration".to_string());
        }
        if line.starts_with("class ") {
            return Some("changes a class declaration".to_string());
        }
        if line.starts_with("import ") {
            return Some("changes an import".to_string());
        }
    }
    None
}

/// One-line report such as `2 patch(es): 1 supported, 1 rejected`, followed by
/// the first rejection reason when something was rejected.
pub fn summary(patches: &[Patch]) -> String {
    let supported = patches.iter().filter(|patch| is_supported(patch)).count();
    let rejected = patches.len() - supported;
    let mut text = format!(
        "{} patch(es): {} supported, {} rejected",
        patches.len(),
        supported,
        rejected
    );
    if let Some(reason) = patches.iter().find_map(unsupported_reason) {
        text.push_str(&format!("; first rejected: {reason}"));
    }
    text
}

/// Whether Live Edit can attach to `target`.
///
/// A live edit needs a debuggable process on a named device; otherwise the
/// caller must fall back to a normal build and install.
pub fn can_live_edit(target: &DeviceTarget) -> Result<(), String> {
    if !target.debuggable {
        return Err(format!(
            "process {} on {} is not debuggable",
            target.process, target.serial
        ));
    }
    if target.process.trim().is_empty() {
        return Err("no process to attach to".to_string());
    }
    if target.serial.trim().is_empty() {
        return Err("no device serial".to_string());
    }
    Ok(())
}

/// Turn supported `patches` into the adb commands that apply them to `target`.
///
/// The plan pushes the live-edit dex, asks the running process to redefine its
/// classes over JVMTI, and restarts the activity so the new code is shown.
/// Unsupported patches reject the whole plan: the error lists every rejected
/// patch with its path and reason. An empty patch list produces no commands.
pub fn apply_plan(patches: &[Patch], target: &DeviceTarget) -> Result<Vec<String>, String> {
    can_live_edit(target)?;

    let rejected: Vec<&Patch> = patches
        .iter()
        .filter(|patch| !is_supported(patch))
        .collect();
    if !rejected.is_empty() {
        let reasons: Vec<String> = rejected
            .iter()
            .map(|patch| {
                let reason =
                    unsupported_reason(patch).unwrap_or_else(|| "unsupported edit".to_string());
                format!("{}: {reason}", patch.path)
            })
            .collect();
        return Err(format!(
            "{} patch(es) rejected: {}",
            rejected.len(),
            reasons.join("; ")
        ));
    }

    if patches.is_empty() {
        return Ok(Vec::new());
    }

    Ok(vec![
        format!(
            "adb -s {} push liveedit.dex /data/local/tmp/liveedit.dex",
            target.serial
        ),
        format!(
            "adb -s {} shell jvmti redefine {}",
            target.serial, target.process
        ),
        format!(
            "adb -s {} shell am start -n {}/.MainActivity",
            target.serial, target.process
        ),
    ])
}

/// Diff one file and plan the device commands for the edit.
///
/// The end-to-end entry point: [`diff`] the two source texts, reject any patch
/// that touches a declaration or import (checking both the added and the
/// removed lines with [`unsupported_reason_in`]), then turn the rest into adb
/// commands with [`apply_plan`]. An identical text produces no commands.
pub fn plan_edit(
    path: &str,
    old: &str,
    new: &str,
    target: &DeviceTarget,
) -> Result<Vec<String>, String> {
    let patches = diff(path, old, new);
    for patch in &patches {
        if let Some(reason) = unsupported_reason_in(patch, old) {
            return Err(format!("{}: {reason}", patch.path));
        }
    }
    apply_plan(&patches, target)
}

/// Which of `applied` commands the device `log` reports as succeeded.
///
/// Each command is matched case-insensitively against a log line. The line and
/// the output lines after it, up to the next command echo, must be free of
/// failure markers (`error`, `failed`, `exception`, `denied`, `not found`,
/// `offline`, `unauthorized`). Commands missing from the log are not returned;
/// the result keeps the order of `applied`.
pub fn verify(applied: &[String], log: &str) -> Vec<String> {
    let lines: Vec<String> = log.lines().map(|line| line.to_lowercase()).collect();
    let needles: Vec<String> = applied
        .iter()
        .map(|command| command.to_lowercase())
        .collect();

    applied
        .iter()
        .enumerate()
        .filter(|(index, _)| {
            let needle = &needles[*index];
            lines.iter().enumerate().any(|(start, line)| {
                line.contains(needle.as_str()) && reports_success(&lines, start, &needles)
            })
        })
        .map(|(_, command)| command.clone())
        .collect()
}

/// Failure words a device/adb log uses when a command did not take effect.
const FAILURE_MARKERS: [&str; 8] = [
    "error",
    "failed",
    "failure",
    "exception",
    "denied",
    "not found",
    "offline",
    "unauthorized",
];

/// Whether the output starting at `start` has no failure marker before the
/// next command echo.
fn reports_success(lines: &[String], start: usize, needles: &[String]) -> bool {
    let mut index = start;
    while index < lines.len() {
        if index > start && needles.iter().any(|needle| lines[index].contains(needle)) {
            break;
        }
        if FAILURE_MARKERS
            .iter()
            .any(|marker| lines[index].contains(marker))
        {
            return false;
        }
        index += 1;
    }
    true
}

/// Whether two patches claim any of the same text. A zero-length insertion
/// overlaps only when it falls strictly inside the other range; at a boundary
/// both edits can be applied without losing text.
fn overlaps(a: &Patch, b: &Patch) -> bool {
    if a.start == a.end {
        return b.start < a.start && a.start < b.end;
    }
    if b.start == b.end {
        return a.start < b.start && b.start < a.end;
    }
    a.start < b.end && b.start < a.end
}

/// Convert a character offset into a byte offset. `None` when it is past the
/// end of `text`.
fn char_to_byte(text: &str, char_offset: usize) -> Option<usize> {
    text.char_indices()
        .map(|(byte, _)| byte)
        .chain(std::iter::once(text.len()))
        .nth(char_offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diffs_one_changed_line() {
        let patches = diff("Greeting.kt", "a\nb\nc\n", "a\nB\nc\n");
        assert_eq!(patches.len(), 1);
        assert_eq!(patches[0].path, "Greeting.kt");
        assert_eq!(patches[0].start, 2);
        assert_eq!(patches[0].end, 4);
        assert_eq!(patches[0].replacement, "B\n");
    }

    #[test]
    fn identical_text_produces_no_patches() {
        assert!(diff("A.kt", "", "").is_empty());
        assert!(diff("A.kt", "same\ntext\n", "same\ntext\n").is_empty());
    }

    #[test]
    fn common_prefix_and_suffix_are_preserved() {
        let old = "line one\nline two\nline three\n";
        let new = "line one\nLINE TWO\nline three\n";
        let patches = diff("A.kt", old, new);
        assert_eq!(patches.len(), 1);
        let patch = &patches[0];
        let prefix: String = old.chars().take(patch.start).collect();
        let suffix: String = old.chars().skip(patch.end).collect();
        assert_eq!(prefix, "line one\n");
        assert_eq!(suffix, "line three\n");
    }

    #[test]
    fn apply_rebuilds_the_new_text() {
        let cases = [
            ("a\nb\nc\n", "a\nB\nc\n"),
            ("a\nc\n", "a\nb\nc\n"),
            ("a\nb\nc\n", "a\nc\n"),
            ("a\nb", "a\nB"),
            ("a\nb", "a\nb\n"),
            ("", "first\n"),
            ("gone\n", ""),
        ];
        for (old, new) in cases {
            let patches = diff("A.kt", old, new);
            assert_eq!(apply(old, &patches), new, "diff {old:?} -> {new:?}");
        }
    }

    #[test]
    fn applies_multiple_patches() {
        let patches = vec![
            Patch {
                path: "A.kt".to_string(),
                start: 0,
                end: 3,
                replacement: "ONE".to_string(),
            },
            Patch {
                path: "A.kt".to_string(),
                start: 8,
                end: 13,
                replacement: "THREE".to_string(),
            },
        ];
        assert_eq!(apply("one two three four", &patches), "ONE two THREE four");
    }

    #[test]
    fn overlapping_patch_is_skipped() {
        let first = Patch {
            path: "A.kt".to_string(),
            start: 0,
            end: 3,
            replacement: "X".to_string(),
        };
        let second = Patch {
            path: "A.kt".to_string(),
            start: 2,
            end: 5,
            replacement: "Y".to_string(),
        };
        // The first patch in the slice wins, whichever offsets it has.
        assert_eq!(apply("abcdef", &[first.clone(), second.clone()]), "Xdef");
        assert_eq!(apply("abcdef", &[second, first]), "abYf");
    }

    #[test]
    fn body_change_is_supported() {
        let patch = Patch {
            path: "Greeting.kt".to_string(),
            start: 20,
            end: 30,
            replacement: "    Text(\"Hello\")\n".to_string(),
        };
        assert!(is_supported(&patch));
        assert_eq!(unsupported_reason(&patch), None);
    }

    #[test]
    fn function_signature_change_is_unsupported() {
        let signature = Patch {
            path: "Greeting.kt".to_string(),
            start: 0,
            end: 0,
            replacement: "fun greet(name: String) {\n".to_string(),
        };
        assert!(!is_supported(&signature));
        assert!(unsupported_reason(&signature).unwrap().contains("function"));

        let annotation = Patch {
            path: "Greeting.kt".to_string(),
            start: 0,
            end: 0,
            replacement: "@Composable\n".to_string(),
        };
        assert!(!is_supported(&annotation));
    }

    #[test]
    fn import_change_is_unsupported() {
        let patch = Patch {
            path: "Greeting.kt".to_string(),
            start: 0,
            end: 0,
            replacement: "import androidx.compose.runtime.Composable\n".to_string(),
        };
        assert!(!is_supported(&patch));
        assert!(unsupported_reason(&patch).unwrap().contains("import"));
    }

    #[test]
    fn summary_counts_and_reports_first_rejection() {
        let patches = vec![
            Patch {
                path: "A.kt".to_string(),
                start: 0,
                end: 0,
                replacement: "    Text(\"Hi\")\n".to_string(),
            },
            Patch {
                path: "A.kt".to_string(),
                start: 0,
                end: 0,
                replacement: "import foo.Bar\n".to_string(),
            },
            Patch {
                path: "A.kt".to_string(),
                start: 0,
                end: 0,
                replacement: "fun baz() {\n".to_string(),
            },
        ];
        let text = summary(&patches);
        assert!(text.starts_with("3 patch(es): 1 supported, 2 rejected"));
        assert!(text.contains("first rejected: changes an import"));
        assert_eq!(summary(&[]), "0 patch(es): 0 supported, 0 rejected");
    }

    #[test]
    fn offsets_are_character_offsets() {
        let old = "é\nold\n";
        let new = "é\nnew\n";
        let patches = diff("A.kt", old, new);
        assert_eq!(patches.len(), 1);
        // `é` is one character but two bytes.
        assert_eq!(patches[0].start, 2);
        assert_eq!(apply(old, &patches), new);
    }

    #[test]
    fn out_of_range_patch_is_ignored() {
        let patch = Patch {
            path: "A.kt".to_string(),
            start: 99,
            end: 100,
            replacement: "x".to_string(),
        };
        assert_eq!(apply("abc", &[patch]), "abc");
    }

    fn target() -> DeviceTarget {
        DeviceTarget {
            serial: "emulator-5554".to_string(),
            process: "com.example.app".to_string(),
            debuggable: true,
        }
    }

    fn body_patch() -> Patch {
        Patch {
            path: "Greeting.kt".to_string(),
            start: 10,
            end: 20,
            replacement: "    Text(\"Hello\")\n".to_string(),
        }
    }

    #[test]
    fn can_live_edit_needs_a_debuggable_process() {
        let mut device = target();
        assert_eq!(can_live_edit(&device), Ok(()));

        device.debuggable = false;
        assert!(can_live_edit(&device).unwrap_err().contains("debuggable"));

        device.debuggable = true;
        device.process.clear();
        assert!(can_live_edit(&device).is_err());

        device.process = "com.example.app".to_string();
        device.serial.clear();
        assert!(can_live_edit(&device).is_err());
    }

    #[test]
    fn apply_plan_emits_push_redefine_and_restart() {
        let commands = apply_plan(&[body_patch()], &target()).unwrap();
        assert_eq!(commands.len(), 3);
        assert!(commands
            .iter()
            .all(|command| command.contains("emulator-5554")));
        assert!(commands[0].contains("push liveedit.dex"));
        assert!(commands[1].contains("jvmti redefine com.example.app"));
        assert!(commands[2].contains("am start -n com.example.app/.MainActivity"));
    }

    #[test]
    fn apply_plan_without_patches_is_empty() {
        assert!(apply_plan(&[], &target()).unwrap().is_empty());
    }

    #[test]
    fn apply_plan_rejects_unsupported_patches_with_paths_and_reasons() {
        let patches = vec![
            body_patch(),
            Patch {
                path: "Imports.kt".to_string(),
                start: 0,
                end: 0,
                replacement: "import foo.Bar\n".to_string(),
            },
            Patch {
                path: "Fun.kt".to_string(),
                start: 0,
                end: 0,
                replacement: "fun greet() {\n".to_string(),
            },
        ];
        let error = apply_plan(&patches, &target()).unwrap_err();
        assert!(error.starts_with("2 patch(es) rejected"));
        assert!(error.contains("Imports.kt: changes an import"));
        assert!(error.contains("Fun.kt: changes a function declaration"));
    }

    #[test]
    fn apply_plan_requires_a_debuggable_target() {
        let mut device = target();
        device.debuggable = false;
        assert!(apply_plan(&[body_patch()], &device).is_err());
    }

    #[test]
    fn verify_keeps_commands_without_failure_output() {
        let applied = apply_plan(&[body_patch()], &target()).unwrap();
        let log = format!(
            "{push}\n1 file pushed.\n{redefine}\nerror: process is not debuggable\n{restart}\nStarting: Intent\n",
            push = applied[0],
            redefine = applied[1],
            restart = applied[2]
        );
        assert_eq!(
            verify(&applied, &log),
            vec![applied[0].clone(), applied[2].clone()]
        );
    }

    #[test]
    fn verify_ignores_commands_missing_from_log() {
        let applied = apply_plan(&[body_patch()], &target()).unwrap();
        assert!(verify(&applied, "nothing ran").is_empty());
        assert!(verify(&[], "anything").is_empty());
    }

    #[test]
    fn verify_reports_offline_device_as_failed() {
        let applied = vec!["adb -s emulator-5554 push liveedit.dex".to_string()];
        let log = "adb -s emulator-5554 push liveedit.dex\nerror: device offline\n";
        assert!(verify(&applied, log).is_empty());
    }

    #[test]
    fn deleting_a_declaration_is_unsupported_with_the_old_text() {
        let old = "class A {\n    fun greet() {\n    }\n}\n";
        let new = "class A {\n}\n";
        let patches = diff("A.kt", old, new);
        assert_eq!(patches.len(), 1);
        // The replacement alone looks harmless: it only removes text.
        assert!(is_supported(&patches[0]));
        let reason = unsupported_reason_in(&patches[0], old).unwrap();
        assert!(reason.contains("function"), "{reason}");
    }

    #[test]
    fn deleting_an_import_is_unsupported_with_the_old_text() {
        let old = "import foo.Bar\n\nclass A\n";
        let new = "class A\n";
        let patches = diff("A.kt", old, new);
        let reason = unsupported_reason_in(&patches[0], old).unwrap();
        assert!(reason.contains("import"), "{reason}");
    }

    #[test]
    fn deleting_a_body_line_stays_supported() {
        let old = "class A {\n    Text(\"a\")\n    Text(\"b\")\n}\n";
        let new = "class A {\n    Text(\"b\")\n}\n";
        let patches = diff("A.kt", old, new);
        assert!(!patches.is_empty());
        assert!(patches.iter().all(|patch| is_supported_in(patch, old)));

        // Offsets outside the document cannot be applied.
        let bogus = Patch {
            path: "A.kt".to_string(),
            start: 99,
            end: 100,
            replacement: String::new(),
        };
        assert!(unsupported_reason_in(&bogus, old)
            .unwrap()
            .contains("outside"));
    }

    #[test]
    fn plan_edit_goes_from_source_to_device_commands() {
        let old = "class A {\n    Text(\"a\")\n}\n";
        let new = "class A {\n    Text(\"b\")\n}\n";
        let commands = plan_edit("A.kt", old, new, &target()).unwrap();
        assert_eq!(commands.len(), 3);
        assert!(commands[0].contains("push liveedit.dex"));

        // A declaration edit needs a rebuild before any device command.
        let error = plan_edit("A.kt", "fun greet() {\n}\n", "", &target()).unwrap_err();
        assert!(error.contains("function"), "{error}");
        // No change: nothing to send.
        assert!(plan_edit("A.kt", old, old, &target()).unwrap().is_empty());
    }
}
