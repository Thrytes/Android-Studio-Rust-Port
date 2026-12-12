//! DEX code inspection: classes, methods and references from `dexdump` text.
//!
//! The DEX viewer in the IDE browses packaged classes without running a
//! device: `dexdump -d` prints a class descriptor, its methods and the
//! disassembled method bodies, and this module turns that text into plain
//! [`DexClass`] values. Names are shown the way a Java developer reads them,
//! so DEX descriptors (`Lcom/app/Main;`, `[I`) are demangled first, and
//! obfuscated names can be resolved through a ProGuard/R8 mapping file.
//!
//! The dump is untrusted text produced by an external tool: every parser here
//! tolerates truncated lines, missing labels and stray input instead of
//! panicking.

/// One packaged class with its method names and the types it references.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DexClass {
    /// Demangled class name, e.g. `com.app.Main`.
    pub name: String,
    /// Method names in dump order, e.g. `onCreate`.
    pub methods: Vec<String>,
    /// Demangled type references, deduplicated and sorted.
    pub references: Vec<String>,
}

/// Java name of a primitive DEX descriptor letter.
fn primitive_name(descriptor: &str) -> Option<&'static str> {
    Some(match descriptor {
        "V" => "void",
        "Z" => "boolean",
        "B" => "byte",
        "S" => "short",
        "C" => "char",
        "I" => "int",
        "J" => "long",
        "F" => "float",
        "D" => "double",
        _ => return None,
    })
}

/// Demangle one non-array descriptor, or `None` when it is not understood.
fn element_name(descriptor: &str) -> Option<String> {
    if let Some(name) = primitive_name(descriptor) {
        return Some(name.to_string());
    }
    let class = descriptor.strip_prefix('L')?.strip_suffix(';')?;
    if class.is_empty() {
        return None;
    }
    Some(class.replace('/', "."))
}

/// Turn a DEX descriptor into a readable Java type name.
///
/// `Lcom/app/Main;` becomes `com.app.Main`, `[I` becomes `int[]`, and
/// `Ljava/lang/String;` becomes `java.lang.String`. Anything not recognised
/// as a descriptor is returned unchanged so odd dump text stays visible.
pub fn demangle(descriptor: &str) -> String {
    // Array dimensions are `[` prefixes; the element descriptor follows.
    let dimensions = descriptor
        .bytes()
        .take_while(|&byte| byte == b'[')
        .count();
    let Some(mut name) = element_name(&descriptor[dimensions..]) else {
        return descriptor.to_string();
    };
    for _ in 0..dimensions {
        name.push_str("[]");
    }
    name
}

/// Text inside the first `'...'` pair on `line`.
fn quoted(line: &str) -> Option<&str> {
    let start = line.find('\'')?;
    let rest = &line[start + 1..];
    let end = rest.find('\'')?;
    Some(&rest[..end])
}

/// Descriptor from a `Class descriptor  : '...'` line.
fn class_descriptor(trimmed: &str) -> Option<&str> {
    let rest = trimmed.strip_prefix("Class descriptor")?;
    quoted(rest)
}

/// Section state from a class-level header line.
///
/// `Some(true)` opens a method section, `Some(false)` closes it for a
/// non-method section (fields, interfaces). Method subsections such as
/// `code -`, `catches -` or `positions -` are not class-level and return
/// `None`, so they keep the current method body open.
fn section_kind(trimmed: &str) -> Option<bool> {
    if trimmed.starts_with("Direct methods") || trimmed.starts_with("Virtual methods") {
        Some(true)
    } else if trimmed.starts_with("Interfaces")
        || trimmed.starts_with("Static fields")
        || trimmed.starts_with("Instance fields")
    {
        Some(false)
    } else {
        None
    }
}

/// Method name from a `#0 : name : 'onCreate'` line.
///
/// The label must contain the `name` word before the quoted value; `type`,
/// field and instruction lines fail that check.
fn method_name(trimmed: &str) -> Option<&str> {
    let quote = trimmed.find('\'')?;
    let labelled = trimmed[..quote]
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .any(|word| word == "name");
    if labelled {
        quoted(trimmed)
    } else {
        None
    }
}

/// True when a line inside a method body can name referenced types.
///
/// `dexdump` uses `type` for the method prototype, `method@`/`Method` for
/// call references, `type@` for caught exceptions, and `invoke-*` for call
/// instructions that always carry a method reference.
fn is_reference_line(trimmed: &str) -> bool {
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("type")
        || lower.contains("method")
        || lower.contains("type@")
        || lower.contains("invoke-")
}

/// A class name body (between `L` and `;`) is plausible.
fn is_class_name(body: &str) -> bool {
    !body.is_empty()
        && body
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '$' | '_' | '/' | '-' | '.'))
}

/// Every `L...;` descriptor on `line`, keeping `[` array prefixes.
fn descriptors_in(line: &str) -> Vec<&str> {
    let bytes = line.as_bytes();
    let mut found = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'L' {
            index += 1;
            continue;
        }
        // Walk back over array brackets so `[Ljava/lang/String;` stays whole.
        let mut start = index;
        while start > 0 && bytes[start - 1] == b'[' {
            start -= 1;
        }
        let Some(end) = line[index..].find(';').map(|offset| index + offset) else {
            // An unterminated descriptor cannot be trusted; stop scanning.
            break;
        };
        if is_class_name(&line[index + 1..end]) {
            found.push(&line[start..=end]);
            index = end + 1;
        } else {
            index += 1;
        }
    }
    found
}

/// Parse `dexdump` output into classes with methods and references.
///
/// A `Class descriptor` line starts a class, `name` lines inside
/// `Direct methods`/`Virtual methods` become method names, and reference
/// lines carrying `L...;` descriptors inside a method body become type
/// references. References are deduplicated and sorted; classes are sorted by
/// name so the browser gets a stable list.
pub fn parse_dexdump(text: &str) -> Vec<DexClass> {
    let mut classes: Vec<DexClass> = Vec::new();
    let mut in_methods = false;
    let mut in_body = false;

    for line in text.lines() {
        let trimmed = line.trim();

        if let Some(descriptor) = class_descriptor(trimmed) {
            if !descriptor.is_empty() {
                classes.push(DexClass {
                    name: demangle(descriptor),
                    methods: Vec::new(),
                    references: Vec::new(),
                });
            }
            in_methods = false;
            in_body = false;
            continue;
        }

        // Stray text before the first class has nothing to attach to.
        let Some(class) = classes.last_mut() else {
            continue;
        };

        if let Some(is_methods) = section_kind(trimmed) {
            in_methods = is_methods;
            in_body = false;
            continue;
        }

        if !in_methods {
            continue;
        }

        if let Some(name) = method_name(trimmed) {
            class.methods.push(name.to_string());
            in_body = true;
            continue;
        }

        if in_body && is_reference_line(trimmed) {
            for descriptor in descriptors_in(line) {
                class.references.push(demangle(descriptor));
            }
        }
    }

    for class in &mut classes {
        class.references.sort();
        class.references.dedup();
    }
    classes.sort_by(|a, b| a.name.cmp(&b.name));
    classes
}

/// Find a class by demangled name, accepting a raw descriptor too.
fn find_class<'a>(classes: &'a [DexClass], class: &str) -> Option<&'a DexClass> {
    let wanted = demangle(class);
    classes.iter().find(|entry| entry.name == wanted)
}

/// Method names of `class`, or an empty list when the class is absent.
pub fn methods_of<'a>(classes: &'a [DexClass], class: &str) -> Vec<&'a str> {
    match find_class(classes, class) {
        Some(entry) => entry.methods.iter().map(String::as_str).collect(),
        None => Vec::new(),
    }
}

/// References of `class`, or an empty list when the class is absent.
pub fn references_of<'a>(classes: &'a [DexClass], class: &str) -> Vec<&'a str> {
    match find_class(classes, class) {
        Some(entry) => entry.references.iter().map(String::as_str).collect(),
        None => Vec::new(),
    }
}

/// Resolve a name through ProGuard/R8 mapping text.
///
/// Class lines look like `com.app.Main -> a.b:`. The lookup works in both
/// directions: an obfuscated name returns the original and an original name
/// returns the obfuscated one. Member lines (no trailing `:`) are ignored.
pub fn deobfuscate(mapping: &str, name: &str) -> Option<String> {
    for line in mapping.lines() {
        let line = line.trim();
        let Some((original, obfuscated)) = line.split_once("->") else {
            continue;
        };
        let Some(obfuscated) = obfuscated.trim().strip_suffix(':') else {
            // Member mappings end without `:` and are not class renames.
            continue;
        };
        let original = original.trim();
        let obfuscated = obfuscated.trim();
        if obfuscated == name {
            return Some(original.to_string());
        }
        if original == name {
            return Some(obfuscated.to_string());
        }
    }
    None
}

/// One-line overview such as `3 class(es), 12 method(s), 5 reference(s)`.
pub fn summary(classes: &[DexClass]) -> String {
    let methods: usize = classes.iter().map(|class| class.methods.len()).sum();
    let references: usize = classes.iter().map(|class| class.references.len()).sum();
    format!(
        "{} class(es), {} method(s), {} reference(s)",
        classes.len(),
        methods,
        references
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Small dexdump excerpt with two classes, overloaded-free methods and
    /// repeated references that must collapse.
    const SAMPLE: &str = "\
Processing 'classes.dex'...
Class #0            -
  Class descriptor  : 'Lcom/app/Main;'
  Access flags      : 0x0001 (PUBLIC)
  Superclass        : 'Ljava/lang/Object;'
  Direct methods    -
    #0              : name          : '<init>'
      type          : '()V'
      code          -
0000: invoke-direct {v0}, Ljava/lang/Object;.<init>:()V // method@0001
    #1              : name          : 'onCreate'
      type          : '(Landroid/os/Bundle;)V'
      code          -
0002: invoke-virtual {v1}, Lcom/app/Logger;->log(Ljava/lang/String;)V // method@0003
  Virtual methods   -
    #0              : name          : 'toString'
      type          : '()Ljava/lang/String;'
Class #1            -
  Class descriptor  : 'Lcom/app/Logger;'
  Direct methods    -
    #0              : name          : 'log'
      type          : '(Ljava/lang/String;)V'
";

    #[test]
    fn demangles_class_descriptor() {
        assert_eq!(demangle("Lcom/app/Main;"), "com.app.Main");
        assert_eq!(demangle("Ljava/lang/String;"), "java.lang.String");
    }

    #[test]
    fn demangles_arrays() {
        assert_eq!(demangle("[I"), "int[]");
        assert_eq!(demangle("[[Ljava/lang/String;"), "java.lang.String[][]");
    }

    #[test]
    fn demangles_primitives() {
        assert_eq!(demangle("I"), "int");
        assert_eq!(demangle("Z"), "boolean");
        assert_eq!(demangle("V"), "void");
    }

    #[test]
    fn unknown_descriptors_are_kept() {
        assert_eq!(demangle("Q"), "Q");
        assert_eq!(demangle("[Q"), "[Q");
        assert_eq!(demangle(""), "");
    }

    #[test]
    fn parses_two_classes_with_methods() {
        let classes = parse_dexdump(SAMPLE);
        assert_eq!(classes.len(), 2);
        // Sorted by demangled class name.
        assert_eq!(classes[0].name, "com.app.Logger");
        assert_eq!(classes[1].name, "com.app.Main");
        assert_eq!(classes[0].methods, ["log"]);
        assert_eq!(classes[1].methods, ["<init>", "onCreate", "toString"]);
    }

    #[test]
    fn references_are_deduped_and_sorted() {
        let classes = parse_dexdump(SAMPLE);
        let main = &classes[1];
        // java.lang.String appears twice (invoke argument and toString return).
        assert_eq!(
            main.references,
            [
                "android.os.Bundle",
                "com.app.Logger",
                "java.lang.Object",
                "java.lang.String"
            ]
        );
    }

    #[test]
    fn methods_of_finds_class() {
        let classes = parse_dexdump(SAMPLE);
        assert_eq!(
            methods_of(&classes, "com.app.Main"),
            ["<init>", "onCreate", "toString"]
        );
        // Raw descriptors are accepted too.
        assert_eq!(methods_of(&classes, "Lcom/app/Logger;"), ["log"]);
        assert!(methods_of(&classes, "missing.Class").is_empty());
    }

    #[test]
    fn references_of_finds_class() {
        let classes = parse_dexdump(SAMPLE);
        assert_eq!(
            references_of(&classes, "com.app.Logger"),
            ["java.lang.String"]
        );
        assert!(references_of(&classes, "missing.Class").is_empty());
    }

    #[test]
    fn deobfuscates_both_directions() {
        let mapping = "\
com.app.Main -> a.b:
    android.os.Bundle onCreate(android.os.Bundle) -> a
com.app.Util -> c.d:
";
        assert_eq!(deobfuscate(mapping, "a.b"), Some("com.app.Main".into()));
        assert_eq!(deobfuscate(mapping, "com.app.Main"), Some("a.b".into()));
        assert_eq!(deobfuscate(mapping, "c.d"), Some("com.app.Util".into()));
    }

    #[test]
    fn deobfuscate_missing_name_or_member_line() {
        let mapping = "com.app.Main -> a.b:\n    void run() -> a\n";
        assert_eq!(deobfuscate(mapping, "missing"), None);
        // Member mappings are not class renames.
        assert_eq!(deobfuscate(mapping, "a"), None);
    }

    #[test]
    fn summarizes_counts() {
        let classes = vec![
            DexClass {
                name: "a.A".into(),
                methods: vec!["m1".into(), "m2".into()],
                references: vec!["x.Y".into()],
            },
            DexClass {
                name: "b.B".into(),
                methods: vec!["m3".into()],
                references: vec!["x.Y".into(), "z.Z".into()],
            },
        ];
        assert_eq!(summary(&classes), "2 class(es), 3 method(s), 3 reference(s)");
        assert_eq!(summary(&[]), "0 class(es), 0 method(s), 0 reference(s)");
    }

    #[test]
    fn malformed_text_does_not_panic() {
        let text = "\
Class descriptor  : 'Lcom/app/Broken;'
Direct methods    -
name : 'x'
type : 'Lbroken
Class #9 -
  Class descriptor  : ''
";
        let classes = parse_dexdump(text);
        assert_eq!(classes.len(), 1);
        assert_eq!(classes[0].name, "com.app.Broken");
        assert_eq!(classes[0].methods, ["x"]);
        assert!(classes[0].references.is_empty());
        // Completely unrelated input is ignored.
        assert!(parse_dexdump("not a dex dump").is_empty());
    }
}
