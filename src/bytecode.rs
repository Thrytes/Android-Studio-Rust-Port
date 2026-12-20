//! Java bytecode decompiler view: members reconstructed from `javap` output.
//!
//! A dependency class is often opened without its sources, so the IDE shows
//! the bytecode view instead: `javap` prints one class header and one line per
//! field, constructor and method, and this module turns that text into
//! [`Member`] values the view can navigate. JVM descriptors are rebuilt from
//! the Java signatures so members can also be matched by descriptor.

/// One field or method reconstructed from `javap` output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Member name; constructors use the class simple name.
    pub name: String,
    /// JVM descriptor, e.g. `(ILjava/lang/String;)V`, or `I` for a field.
    pub descriptor: String,
    /// First access modifier word (`public`, `private`, `protected`), if any.
    pub access: String,
}

/// Modifier words `javap` prints before a member type or name.
fn is_modifier(word: &str) -> bool {
    matches!(
        word,
        "public"
            | "private"
            | "protected"
            | "static"
            | "final"
            | "abstract"
            | "synchronized"
            | "native"
            | "strictfp"
            | "transient"
            | "volatile"
            | "default"
            | "sealed"
            | "non-sealed"
    )
}

/// Split off the first whitespace-separated word.
fn split_first(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    if text.is_empty() {
        return None;
    }
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    Some((&text[..end], &text[end..]))
}

/// Split off the last whitespace-separated word.
fn split_last(text: &str) -> Option<(&str, &str)> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    // Keep the separator out of both halves so the prefix stays a type text.
    let start = text.rfind(char::is_whitespace).map_or(0, |index| index + 1);
    Some((text[..start].trim_end(), &text[start..]))
}

/// Drop leading modifier words, leaving the type or return type.
fn strip_modifiers(text: &str) -> &str {
    let mut rest = text.trim();
    while let Some((word, tail)) = split_first(rest) {
        if !is_modifier(word) {
            break;
        }
        rest = tail.trim_start();
    }
    rest
}

/// First `public`/`private`/`protected` word in a declaration.
fn access_word(declaration: &str) -> String {
    for word in declaration.split_whitespace() {
        if matches!(word, "public" | "private" | "protected") {
            return word.to_string();
        }
    }
    String::new()
}

/// Remove generic arguments; they do not appear in a JVM descriptor.
fn strip_generics(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0usize;
    for ch in text.chars() {
        match ch {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

/// Length of one JVM type descriptor at the start of `text`.
fn descriptor_type_len(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut at = 0;
    while bytes.get(at) == Some(&b'[') {
        at += 1;
    }
    match bytes.get(at)? {
        b'V' | b'Z' | b'B' | b'C' | b'S' | b'I' | b'J' | b'F' | b'D' => Some(at + 1),
        b'L' => text[at..].find(';').map(|end| at + end + 1),
        _ => None,
    }
}

/// Whether `text` is a complete, valid JVM type descriptor.
fn is_descriptor_type(text: &str) -> bool {
    descriptor_type_len(text) == Some(text.len())
}

/// Whether `text` is a concatenation of JVM type descriptors (a parameter list).
fn is_descriptor_list(text: &str) -> bool {
    let mut rest = text.trim();
    while !rest.is_empty() {
        let Some(len) = descriptor_type_len(rest) else {
            return false;
        };
        rest = &rest[len..];
    }
    true
}

/// JVM descriptor for one Java type (`int[]` becomes `[I`).
fn type_code(java_type: &str) -> String {
    let ty = strip_generics(java_type);
    let ty = ty.trim();
    if ty.is_empty() {
        return "V".to_string();
    }
    // Arrays wrap the element descriptor, including varargs.
    if let Some(element) = ty.strip_suffix("[]") {
        return format!("[{}", type_code(element));
    }
    if let Some(element) = ty.strip_suffix("...") {
        return format!("[{}", type_code(element));
    }
    match ty {
        "void" => return "V".to_string(),
        "boolean" => return "Z".to_string(),
        "byte" => return "B".to_string(),
        "char" => return "C".to_string(),
        "short" => return "S".to_string(),
        "int" => return "I".to_string(),
        "long" => return "J".to_string(),
        "float" => return "F".to_string(),
        "double" => return "D".to_string(),
        _ => {}
    }
    // A descriptor can arrive through a parameter list; keep it verbatim.
    if is_descriptor_type(ty) {
        return ty.to_string();
    }
    format!("L{};", ty.replace('.', "/"))
}

/// Split a Java parameter list on top-level commas.
fn split_params(params: &str) -> Vec<&str> {
    let mut result = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (index, ch) in params.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                result.push(params[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    result.push(params[start..].trim());
    result.retain(|param| !param.is_empty());
    result
}

/// Type part of one parameter, dropping an optional parameter name.
fn param_type(param: &str) -> &str {
    let param = strip_modifiers(param.trim());
    match split_last(param) {
        Some((type_text, _name)) if !type_text.is_empty() => type_text,
        _ => param,
    }
}

/// JVM descriptor for a Java signature.
///
/// `void bar(int, java.lang.String)` becomes `(ILjava/lang/String;)V`; a bare
/// type such as `int[]` becomes the field descriptor `[I`.
pub fn descriptor(java_signature: &str) -> String {
    let signature = java_signature.trim();
    let Some(open) = signature.find('(') else {
        return type_code(signature);
    };
    // `javap` keeps the closing parenthesis before `throws`, so match from the
    // right; a truncated line still yields the parameter text.
    let close = signature
        .rfind(')')
        .filter(|&end| end >= open)
        .unwrap_or(signature.len());
    let before = signature[..open].trim();
    let params = &signature[open + 1..close];
    let after = signature[close..].trim_start_matches(')').trim();
    let return_type = split_last(before)
        .map(|(prefix, _name)| strip_modifiers(prefix))
        .unwrap_or("");
    let mut out = String::from("(");
    // A descriptor parameter list can be passed straight through; a Java list
    // needs each parameter converted.
    if is_descriptor_list(params) {
        out.push_str(params);
    } else {
        for param in split_params(params) {
            out.push_str(&type_code(param_type(param)));
        }
    }
    out.push(')');
    if is_descriptor_type(after) {
        out.push_str(after);
    } else if return_type.is_empty() {
        // Constructors have no return type in Java source.
        out.push('V');
    } else {
        out.push_str(&type_code(return_type));
    }
    out
}

/// Class name from a `javap` class header line.
fn class_name(line: &str) -> Option<String> {
    let mut words = line.split_whitespace();
    while let Some(word) = words.next() {
        if matches!(word, "class" | "interface" | "enum" | "record") {
            let name = words.next()?;
            // Generic parameters are not part of the class name.
            return Some(strip_generics(name).trim().to_string());
        }
    }
    None
}

/// Last segment of a binary class name (`com.app.Foo` becomes `Foo`).
fn simple_name(class: &str) -> &str {
    class.rsplit('.').next().unwrap_or(class)
}

/// Turn one member declaration line into a [`Member`].
fn parse_member(line: &str, class: &str) -> Option<Member> {
    let declaration = line.trim_end_matches(';').trim();
    // Constant fields may print `= value`; it is not part of the signature.
    let declaration = declaration.split('=').next().unwrap_or(declaration).trim();
    if declaration.is_empty() || declaration.contains('{') || declaration.contains('}') {
        return None;
    }
    let access = access_word(declaration);

    let Some(open) = declaration.find('(') else {
        // Field: the name is the last word, the type everything before it.
        let (type_text, name) = split_last(declaration)?;
        return Some(Member {
            name: name.to_string(),
            descriptor: descriptor(strip_modifiers(type_text)),
            access,
        });
    };

    // Methods and constructors: the name directly precedes the parameter list.
    let close = declaration
        .rfind(')')
        .filter(|&end| end >= open)
        .unwrap_or(declaration.len());
    let before = declaration[..open].trim();
    let params = &declaration[open + 1..close];
    let (return_prefix, name) = split_last(before)?;
    let return_type = strip_modifiers(return_prefix);

    // A missing return type marks a constructor; `javap` may print it with the
    // full class name, but the view navigates it by simple name.
    let is_constructor = return_type.is_empty();
    let member_name = if is_constructor && !class.is_empty() {
        simple_name(class).to_string()
    } else {
        name.to_string()
    };
    let java_signature = if is_constructor {
        format!("{member_name}({params})")
    } else {
        format!("{return_type} {name}({params})")
    };
    Some(Member {
        name: member_name,
        descriptor: descriptor(&java_signature),
        access,
    })
}

/// Parse `javap` output into the class name and its members.
///
/// Members are sorted by name and then descriptor so overloads appear next to
/// each other regardless of the order the disassembler printed them.
pub fn parse_javap(text: &str) -> (String, Vec<Member>) {
    let mut class = String::new();
    let mut members = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty()
            || line == "{"
            || line == "}"
            || line.starts_with("//")
            || line.starts_with("Compiled from")
            || line.starts_with("Code:")
            || line.contains(" // ")
        {
            continue;
        }
        if let Some(name) = class_name(line) {
            if class.is_empty() {
                class = name;
            }
            continue;
        }
        // Member declarations end with `;`; section headers and brace lines
        // must not become members.
        if !line.ends_with(';') {
            continue;
        }
        if let Some(member) = parse_member(line, &class) {
            members.push(member);
        }
    }
    members.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.descriptor.cmp(&right.descriptor))
    });
    (class, members)
}

/// Demangle one descriptor at the start of `text`.
///
/// Returns the Java name and the number of bytes consumed.
fn demangle_one(text: &str) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    let mut at = 0;
    while bytes.get(at) == Some(&b'[') {
        at += 1;
    }
    let (name, end) = match bytes.get(at)? {
        b'V' => ("void".to_string(), at + 1),
        b'Z' => ("boolean".to_string(), at + 1),
        b'B' => ("byte".to_string(), at + 1),
        b'C' => ("char".to_string(), at + 1),
        b'S' => ("short".to_string(), at + 1),
        b'I' => ("int".to_string(), at + 1),
        b'J' => ("long".to_string(), at + 1),
        b'F' => ("float".to_string(), at + 1),
        b'D' => ("double".to_string(), at + 1),
        b'L' => {
            let end = text[at..].find(';')? + at;
            (text[at + 1..end].replace('/', "."), end + 1)
        }
        _ => return None,
    };
    Some((format!("{name}{}", "[]".repeat(at)), end))
}

/// Java name for a single complete descriptor, or the input unchanged.
fn demangle_type(descriptor: &str) -> String {
    match demangle_one(descriptor) {
        Some((name, used)) if used == descriptor.len() => name,
        _ => descriptor.to_string(),
    }
}

/// Turn a JVM descriptor into a Java type name.
///
/// `(ILjava/lang/String;)V` becomes `void(int, java.lang.String)`; field
/// descriptors such as `[I` become `int[]`.
pub fn demangle(descriptor: &str) -> String {
    let descriptor = descriptor.trim();
    let Some(open) = descriptor.find('(') else {
        return demangle_type(descriptor);
    };
    let Some(close) = descriptor.rfind(')').filter(|&end| end >= open) else {
        return demangle_type(descriptor);
    };
    let mut params = Vec::new();
    let mut rest = &descriptor[open + 1..close];
    while !rest.is_empty() {
        let Some((name, used)) = demangle_one(rest) else {
            // Unknown descriptor text stays visible instead of being guessed.
            return descriptor.to_string();
        };
        params.push(name);
        rest = &rest[used..];
    }
    format!(
        "{}({})",
        demangle_type(&descriptor[close + 1..]),
        params.join(", ")
    )
}

/// Java-style signature of a member: `void run(int)` or
/// `java.lang.String name`.
///
/// The descriptor is demangled and the member name put back where Java source
/// would show it, so the view reads like the original declaration.
pub fn signature(member: &Member) -> String {
    let demangled = demangle(&member.descriptor);
    if member.descriptor.contains('(') {
        match demangled.split_once('(') {
            Some((return_type, params)) => {
                format!("{return_type} {}({params}", member.name)
            }
            None => demangled,
        }
    } else {
        format!("{demangled} {}", member.name)
    }
}

/// All overloads of `name`, in the members' existing order.
pub fn members_named<'a>(members: &'a [Member], name: &str) -> Vec<&'a Member> {
    members
        .iter()
        .filter(|member| member.name == name)
        .collect()
}

/// One-line overview such as `com.app.Foo: 5 member(s), 3 method(s), 2 field(s)`.
pub fn summary(class: &str, members: &[Member]) -> String {
    // Methods carry a parameter list in their descriptor; fields do not.
    let methods = members
        .iter()
        .filter(|member| member.descriptor.contains('('))
        .count();
    let fields = members.len() - methods;
    format!(
        "{class}: {} member(s), {methods} method(s), {fields} field(s)",
        members.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member<'a>(members: &'a [Member], name: &str) -> &'a Member {
        members
            .iter()
            .find(|member| member.name == name)
            .unwrap_or_else(|| panic!("missing member {name}"))
    }

    #[test]
    fn parses_class_and_two_members() {
        let text = "\
public class com.app.Foo extends java.lang.Object {
  public void bar();
  private int baz(java.lang.String);
}";
        let (class, members) = parse_javap(text);
        assert_eq!(class, "com.app.Foo");
        assert_eq!(members.len(), 2);
        // Sorted by name, so declaration order does not leak into the view.
        assert_eq!(members[0].name, "bar");
        assert_eq!(members[0].descriptor, "()V");
        assert_eq!(members[1].name, "baz");
        assert_eq!(members[1].descriptor, "(Ljava/lang/String;)I");
    }

    #[test]
    fn parses_constructors_with_simple_name() {
        let text = "\
public final class com.app.Foo {
  public com.app.Foo();
  public Foo(int);
}";
        let (class, members) = parse_javap(text);
        assert_eq!(class, "com.app.Foo");
        assert_eq!(members.len(), 2);
        // Both are constructors; overloads sort by descriptor.
        assert_eq!(members[0].name, "Foo");
        assert_eq!(members[0].descriptor, "()V");
        assert_eq!(members[1].name, "Foo");
        assert_eq!(members[1].descriptor, "(I)V");
    }

    #[test]
    fn signature_demangles_methods_and_fields() {
        let text = "\
public class com.app.Foo {
  public void run(int);
  private java.lang.String name;
}";
        let (_, members) = parse_javap(text);
        assert_eq!(signature(member(&members, "run")), "void run(int)");
        assert_eq!(
            signature(member(&members, "name")),
            "java.lang.String name"
        );
    }

    #[test]
    fn parses_field_members() {
        let text = "\
public class Foo {
  private int count;
  public static final java.lang.String NAME;
}";
        let (_, members) = parse_javap(text);
        assert_eq!(members.len(), 2);
        // Fields have no parameter list in their descriptor.
        assert_eq!(member(&members, "count").descriptor, "I");
        assert_eq!(member(&members, "NAME").descriptor, "Ljava/lang/String;");
    }

    #[test]
    fn keeps_access_modifier() {
        let text = "\
public class Foo {
  private int hidden;
  protected void guarded();
  public Foo();
}";
        let (_, members) = parse_javap(text);
        assert_eq!(member(&members, "hidden").access, "private");
        assert_eq!(member(&members, "guarded").access, "protected");
        assert_eq!(member(&members, "Foo").access, "public");
    }

    #[test]
    fn builds_descriptors_for_primitives_and_arrays() {
        assert_eq!(descriptor("boolean"), "Z");
        assert_eq!(descriptor("byte"), "B");
        assert_eq!(descriptor("char"), "C");
        assert_eq!(descriptor("short"), "S");
        assert_eq!(descriptor("int"), "I");
        assert_eq!(descriptor("long"), "J");
        assert_eq!(descriptor("float"), "F");
        assert_eq!(descriptor("double"), "D");
        assert_eq!(descriptor("void"), "V");
        assert_eq!(descriptor("int[]"), "[I");
        assert_eq!(descriptor("java.lang.String[][]"), "[[Ljava/lang/String;");
    }

    #[test]
    fn builds_descriptors_for_methods_and_constructors() {
        assert_eq!(
            descriptor("void bar(int, java.lang.String)"),
            "(ILjava/lang/String;)V"
        );
        assert_eq!(descriptor("Foo()"), "()V");
        assert_eq!(descriptor("Foo(int)"), "(I)V");
        assert_eq!(descriptor("()V"), "()V");
    }

    #[test]
    fn demangles_method_descriptor() {
        assert_eq!(
            demangle("(ILjava/lang/String;)V"),
            "void(int, java.lang.String)"
        );
        assert_eq!(
            demangle("([I[[Ljava/lang/String;)V"),
            "void(int[], java.lang.String[][])"
        );
        assert_eq!(demangle("()V"), "void()");
        assert_eq!(demangle("[I"), "int[]");
    }

    #[test]
    fn finds_members_by_name() {
        let members = vec![
            Member {
                name: "bar".to_string(),
                descriptor: "()V".to_string(),
                access: "public".to_string(),
            },
            Member {
                name: "bar".to_string(),
                descriptor: "(I)V".to_string(),
                access: "public".to_string(),
            },
            Member {
                name: "baz".to_string(),
                descriptor: "()V".to_string(),
                access: "private".to_string(),
            },
        ];
        let found = members_named(&members, "bar");
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|member| member.name == "bar"));
        assert!(members_named(&members, "missing").is_empty());
    }

    #[test]
    fn summarises_method_and_field_counts() {
        let members = vec![
            Member {
                name: "count".to_string(),
                descriptor: "I".to_string(),
                access: "private".to_string(),
            },
            Member {
                name: "NAME".to_string(),
                descriptor: "Ljava/lang/String;".to_string(),
                access: "public".to_string(),
            },
            Member {
                name: "bar".to_string(),
                descriptor: "()V".to_string(),
                access: "public".to_string(),
            },
            Member {
                name: "baz".to_string(),
                descriptor: "(I)V".to_string(),
                access: "public".to_string(),
            },
            Member {
                name: "Foo".to_string(),
                descriptor: "()V".to_string(),
                access: "public".to_string(),
            },
        ];
        assert_eq!(
            summary("com.app.Foo", &members),
            "com.app.Foo: 5 member(s), 3 method(s), 2 field(s)"
        );
    }

    #[test]
    fn empty_text_has_no_members() {
        let (class, members) = parse_javap("");
        assert_eq!(class, "");
        assert!(members.is_empty());
        // Whitespace and braces alone are just as empty.
        let (class, members) = parse_javap("  {\n\n}\n");
        assert_eq!(class, "");
        assert!(members.is_empty());
    }
}
