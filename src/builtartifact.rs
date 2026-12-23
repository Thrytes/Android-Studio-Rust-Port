//! Locate the APK a variant produced from AGP build metadata.
//!
//! AGP writes `output-metadata.json` next to the APKs. The variant name sits at
//! the top of the document while each `elements` entry names one output file,
//! its version and (sometimes) its size. This module reads that shape without a
//! JSON dependency, so it can be compiled and tested on its own
//! (`rustc --test src/builtartifact.rs`).

/// One built output named by `output-metadata.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub path: String,
    pub variant: String,
    pub size: u64,
}

/// One object while the metadata text is scanned.
///
/// Scopes inherit `variantName`/`versionName` from their parent because AGP
/// keeps the variant at the document root and the file entries inside
/// `elements`. A pending output is finished when its object closes, so field
/// order inside the object does not matter.
#[derive(Default, Clone)]
struct Scope {
    variant: String,
    version: String,
    pending: Option<Pending>,
    /// A `size` seen before the matching `outputFile` in the same object.
    early_size: Option<u64>,
}

#[derive(Clone)]
struct Pending {
    path: String,
    size: u64,
    /// The version at the time the output was named; a later `variantName`
    /// still wins, but a later element's `versionName` must not leak back.
    version: String,
}

impl Scope {
    /// A nested object or array sees the parent's variant context but owns its
    /// own pending output.
    fn child(&self) -> Scope {
        Scope {
            variant: self.variant.clone(),
            version: self.version.clone(),
            pending: None,
            early_size: None,
        }
    }
}

/// Read every output named in AGP metadata text.
///
/// Entries are deduped by `(path, variant)`: the same output can be listed more
/// than once, and the larger reported size is the one that matches the file
/// actually written. A missing `size` stays 0 because not every AGP version
/// reports it.
pub fn parse_metadata(text: &str) -> Vec<Artifact> {
    let bytes = text.as_bytes();
    let mut scopes = vec![Scope::default()];
    let mut artifacts = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'{' | b'[' => {
                let child = scopes.last().map(Scope::child).unwrap_or_default();
                scopes.push(child);
                index += 1;
            }
            b'}' | b']' => {
                // The root scope stays until the end so unbalanced text is safe.
                if scopes.len() > 1 {
                    if let Some(scope) = scopes.pop() {
                        finish_scope(scope, &mut artifacts);
                    }
                }
                index += 1;
            }
            b'"' => {
                let Some((key, next)) = parse_string(text, index) else {
                    break;
                };
                index = skip_ws(text, next);
                if bytes.get(index) != Some(&b':') {
                    // A plain string, e.g. an array entry: not a field.
                    continue;
                }
                index = skip_ws(text, index + 1);
                match bytes.get(index).copied() {
                    Some(b'"') => {
                        let Some((value, next)) = parse_string(text, index) else {
                            break;
                        };
                        index = next;
                        apply_field(&mut scopes, &mut artifacts, &key, value);
                    }
                    Some(b'0'..=b'9') | Some(b'-') => {
                        let (number, next) = parse_number(text, index);
                        index = next;
                        if key == "size" {
                            apply_size(&mut scopes, number);
                        }
                    }
                    // Objects and arrays are opened by the next loop iteration;
                    // literals (true/false/null) need no handling.
                    _ => {}
                }
            }
            _ => index += 1,
        }
    }
    while let Some(scope) = scopes.pop() {
        finish_scope(scope, &mut artifacts);
    }
    dedupe(artifacts)
}

/// Pick the output that belongs to `variant`.
///
/// An exact variant match wins, then a variant that starts with the request
/// (`freeDebug` for `free`), then a path that merely mentions it. The last
/// fallback covers metadata whose variant name is missing but whose APK file
/// name still carries it.
pub fn locate<'a>(artifacts: &'a [Artifact], variant: &str) -> Option<&'a Artifact> {
    if variant.trim().is_empty() {
        return None;
    }
    let wanted = variant.to_ascii_lowercase();
    artifacts
        .iter()
        .find(|artifact| artifact.variant.eq_ignore_ascii_case(variant))
        .or_else(|| {
            artifacts
                .iter()
                .find(|artifact| artifact.variant.to_ascii_lowercase().starts_with(&wanted))
        })
        .or_else(|| {
            artifacts
                .iter()
                .find(|artifact| artifact.path.to_ascii_lowercase().contains(&wanted))
        })
}

/// Full path of an artifact below the variant's outputs directory.
///
/// Relative file names are joined with forward slashes so the result is stable
/// on Windows and in reports. An absolute path is already the answer and is
/// returned untouched.
pub fn resolve_path(outputs_dir: &str, artifact: &Artifact) -> String {
    if is_absolute(&artifact.path) {
        return artifact.path.clone();
    }
    let dir = outputs_dir.trim_end_matches(['/', '\\']).replace('\\', "/");
    let file = artifact.path.replace('\\', "/");
    let file = file.trim_start_matches('/');
    if dir.is_empty() {
        return file.to_string();
    }
    format!("{dir}/{file}")
}

/// One-line report: `variant  path  (size)`.
pub fn display(artifact: &Artifact) -> String {
    format!(
        "{}  {}  ({})",
        artifact.variant,
        artifact.path,
        human_size(artifact.size)
    )
}

/// The artifact a fresh build most likely produced.
///
/// Timestamps are not in the metadata, so size stands in for recency; the path
/// keeps the choice deterministic when two outputs are equally large.
pub fn newest(artifacts: &[Artifact]) -> Option<&Artifact> {
    artifacts.iter().max_by(|left, right| {
        left.size
            .cmp(&right.size)
            .then_with(|| left.path.cmp(&right.path))
    })
}

/// Apply a string field to the innermost object.
fn apply_field(scopes: &mut [Scope], artifacts: &mut Vec<Artifact>, key: &str, value: String) {
    let Some(scope) = scopes.last_mut() else {
        return;
    };
    match key {
        "variantName" => scope.variant = value,
        "versionName" => scope.version = value,
        "outputFile" => {
            // Two outputs in one object: finish the first before starting the next.
            if let Some(pending) = scope.pending.take() {
                push_pending(artifacts, scope, pending);
            }
            let size = scope.early_size.take().unwrap_or(0);
            scope.pending = Some(Pending {
                path: value,
                size,
                version: scope.version.clone(),
            });
        }
        _ => {}
    }
}

/// Attach a `size` number to the current output, or keep it for one that has
/// not been named yet.
fn apply_size(scopes: &mut [Scope], size: u64) {
    let Some(scope) = scopes.last_mut() else {
        return;
    };
    if let Some(pending) = scope.pending.as_mut() {
        // Repeated entries for one output may disagree; keep the larger number.
        pending.size = pending.size.max(size);
    } else {
        scope.early_size = Some(scope.early_size.map_or(size, |early| early.max(size)));
    }
}

/// Emit the pending output of a closing object.
fn finish_scope(mut scope: Scope, artifacts: &mut Vec<Artifact>) {
    if let Some(pending) = scope.pending.take() {
        push_pending(artifacts, &scope, pending);
    }
}

fn push_pending(artifacts: &mut Vec<Artifact>, scope: &Scope, pending: Pending) {
    // A variantName anywhere in the object wins over the element's versionName.
    let variant = if scope.variant.is_empty() {
        pending.version
    } else {
        scope.variant.clone()
    };
    artifacts.push(Artifact {
        path: pending.path,
        variant,
        size: pending.size,
    });
}

/// Collapse repeated `(path, variant)` entries, keeping the largest size.
fn dedupe(artifacts: Vec<Artifact>) -> Vec<Artifact> {
    let mut unique: Vec<Artifact> = Vec::new();
    for artifact in artifacts {
        match unique
            .iter_mut()
            .find(|kept| kept.path == artifact.path && kept.variant == artifact.variant)
        {
            Some(kept) => kept.size = kept.size.max(artifact.size),
            None => unique.push(artifact),
        }
    }
    unique
}

/// Sizes are shown in the largest unit that keeps the number readable, with
/// one decimal so two nearby builds do not look identical.
fn human_size(size: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let bytes = size as f64;
    if bytes >= MB {
        format!("{:.1} MB", bytes / MB)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes / KB)
    } else {
        format!("{size} B")
    }
}

/// Is `path` already rooted? `/`, `\` and `\\server` are rooted on their
/// platform; a drive letter such as `C:` is rooted too.
fn is_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.starts_with('/')
        || path.starts_with('\\')
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
}

/// Parse a JSON string starting at `start`; returns the text and the index
/// after the closing quote.
fn parse_string(text: &str, start: usize) -> Option<(String, usize)> {
    let mut chars = text[start..].char_indices();
    let (_, quote) = chars.next()?;
    if quote != '"' {
        return None;
    }
    let mut value = String::new();
    while let Some((offset, ch)) = chars.next() {
        match ch {
            '"' => return Some((value, start + offset + 1)),
            '\\' => {
                let (_, escaped) = chars.next()?;
                match escaped {
                    '"' => value.push('"'),
                    '\\' => value.push('\\'),
                    '/' => value.push('/'),
                    'b' => value.push('\u{8}'),
                    'f' => value.push('\u{c}'),
                    'n' => value.push('\n'),
                    'r' => value.push('\r'),
                    't' => value.push('\t'),
                    'u' => value.push(parse_unicode_escape(&mut chars)),
                    other => value.push(other),
                }
            }
            other => value.push(other),
        }
    }
    None
}

/// Decode the four hex digits after `\u`; lone surrogates become the
/// replacement character rather than failing the whole document.
fn parse_unicode_escape(chars: &mut std::str::CharIndices<'_>) -> char {
    let mut code = 0u32;
    for _ in 0..4 {
        let Some((_, hex)) = chars.next() else {
            return '\u{FFFD}';
        };
        let Some(digit) = hex.to_digit(16) else {
            return '\u{FFFD}';
        };
        code = code * 16 + digit;
    }
    char::from_u32(code).unwrap_or('\u{FFFD}')
}

fn skip_ws(text: &str, mut index: usize) -> usize {
    let bytes = text.as_bytes();
    while bytes
        .get(index)
        .is_some_and(|byte| byte.is_ascii_whitespace())
    {
        index += 1;
    }
    index
}

/// Read an unsigned integer; a huge size saturates instead of wrapping because
/// the number only ranks builds.
fn parse_number(text: &str, start: usize) -> (u64, usize) {
    let bytes = text.as_bytes();
    let mut index = start;
    let mut value = 0u64;
    if bytes.get(index) == Some(&b'-') {
        index += 1;
    }
    while let Some(byte) = bytes.get(index) {
        let Some(digit) = (*byte as char).to_digit(10) else {
            break;
        };
        value = value.saturating_mul(10).saturating_add(digit as u64);
        index += 1;
    }
    (value, index)
}

#[cfg(test)]
mod tests {
    use super::*;

    const METADATA: &str = r#"{
  "version": 3,
  "artifactType": { "type": "APK", "kind": "Directory" },
  "applicationId": "com.example.demo",
  "variantName": "debug",
  "elements": [
    {
      "type": "SINGLE",
      "filters": [],
      "versionCode": 1,
      "versionName": "1.0",
      "outputFile": "app-debug.apk",
      "size": 1572864
    },
    {
      "type": "SINGLE",
      "filters": [],
      "versionName": "1.0",
      "outputFile": "app-debug-androidTest.apk"
    }
  ]
}"#;

    fn artifact(path: &str, variant: &str, size: u64) -> Artifact {
        Artifact {
            path: path.to_string(),
            variant: variant.to_string(),
            size,
        }
    }

    #[test]
    fn parses_two_outputs() {
        let artifacts = parse_metadata(METADATA);
        assert_eq!(artifacts.len(), 2);
        assert_eq!(artifacts[0].path, "app-debug.apk");
        assert_eq!(artifacts[1].path, "app-debug-androidTest.apk");
    }

    #[test]
    fn takes_the_variant_name_from_the_document() {
        let artifacts = parse_metadata(METADATA);
        assert!(artifacts.iter().all(|artifact| artifact.variant == "debug"));
    }

    #[test]
    fn missing_size_is_zero() {
        let artifacts = parse_metadata(METADATA);
        assert_eq!(artifacts[0].size, 1_572_864);
        assert_eq!(artifacts[1].size, 0);
    }

    #[test]
    fn field_order_inside_an_object_does_not_matter() {
        let artifacts = parse_metadata(
            r#"{"outputFile":"late.apk","versionName":"2.0","variantName":"release","size":7}"#,
        );
        assert_eq!(artifacts, vec![artifact("late.apk", "release", 7)]);
    }

    #[test]
    fn duplicate_outputs_are_merged() {
        let text = r#"{"variantName":"debug","elements":[
            {"outputFile":"app-debug.apk","size":10},
            {"outputFile":"app-debug.apk","size":20}
        ]}"#;
        assert_eq!(
            parse_metadata(text),
            vec![artifact("app-debug.apk", "debug", 20)]
        );
    }

    #[test]
    fn locate_prefers_the_exact_variant() {
        let artifacts = vec![
            artifact("app-freeDebug.apk", "freeDebug", 10),
            artifact("app-debug.apk", "debug", 20),
        ];
        assert_eq!(
            locate(&artifacts, "debug").map(|found| found.path.as_str()),
            Some("app-debug.apk")
        );
        // Variant matching is case-insensitive.
        assert_eq!(
            locate(&artifacts, "DEBUG").map(|found| found.path.as_str()),
            Some("app-debug.apk")
        );
    }

    #[test]
    fn locate_falls_back_to_a_containing_variant() {
        let artifacts = vec![
            artifact("app-release.apk", "release", 1),
            artifact("app-freeDebug.apk", "freeDebug", 2),
        ];
        assert_eq!(
            locate(&artifacts, "debug").map(|found| found.path.as_str()),
            Some("app-freeDebug.apk")
        );
        assert_eq!(
            locate(&artifacts, "free").map(|found| found.path.as_str()),
            Some("app-freeDebug.apk")
        );
    }

    #[test]
    fn locate_returns_none_when_nothing_matches() {
        let artifacts = vec![artifact("app-debug.apk", "debug", 1)];
        assert_eq!(locate(&artifacts, "release"), None);
        assert_eq!(locate(&[], "debug"), None);
        assert_eq!(locate(&artifacts, ""), None);
    }

    #[test]
    fn resolve_path_joins_the_outputs_directory() {
        let flat = artifact("app-debug.apk", "debug", 1);
        assert_eq!(
            resolve_path(r"D:\project\app\build\outputs\apk\debug", &flat),
            "D:/project/app/build/outputs/apk/debug/app-debug.apk"
        );
        // Trailing separators are dropped; a nested relative path is kept.
        let nested = artifact(r"debug\app-debug.apk", "debug", 1);
        assert_eq!(
            resolve_path("out/apk/", &nested),
            "out/apk/debug/app-debug.apk"
        );
    }

    #[test]
    fn resolve_path_keeps_absolute_paths() {
        let windows = artifact(r"C:\build\app-debug.apk", "debug", 1);
        assert_eq!(resolve_path("out", &windows), r"C:\build\app-debug.apk");
        let unix = artifact("/tmp/app-debug.apk", "debug", 1);
        assert_eq!(resolve_path("out", &unix), "/tmp/app-debug.apk");
    }

    #[test]
    fn display_shows_variant_path_and_human_size() {
        assert_eq!(
            display(&artifact("app-debug.apk", "debug", 1_572_864)),
            "debug  app-debug.apk  (1.5 MB)"
        );
        assert_eq!(
            display(&artifact("app-debug.apk", "debug", 1536)),
            "debug  app-debug.apk  (1.5 KB)"
        );
        assert_eq!(
            display(&artifact("app-debug.apk", "debug", 512)),
            "debug  app-debug.apk  (512 B)"
        );
    }

    #[test]
    fn newest_picks_the_largest_artifact() {
        let artifacts = vec![
            artifact("old.apk", "debug", 10),
            artifact("new.apk", "debug", 300),
            artifact("mid.apk", "debug", 20),
        ];
        assert_eq!(
            newest(&artifacts).map(|found| found.path.as_str()),
            Some("new.apk")
        );
        assert_eq!(newest(&[]), None);
        // Equal sizes: the name breaks the tie deterministically.
        let tied = vec![artifact("a.apk", "debug", 5), artifact("b.apk", "debug", 5)];
        assert_eq!(
            newest(&tied).map(|found| found.path.as_str()),
            Some("b.apk")
        );
    }
}
