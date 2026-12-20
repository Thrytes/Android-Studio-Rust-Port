//! JNI declaration navigation.
//!
//! Maps managed `native`/`external` declarations (Java/Kotlin) to their C/C++
//! JNI implementations and back. This module is deliberately self-contained
//! (it has no `crate::` references), so `rustc --test src/jninav.rs` can compile
//! it as its own crate root.

/// A managed declaration of a native method.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeDecl {
    pub class: String,
    pub method: String,
    pub signature: String,
}

/// Collects native declarations from Java or Kotlin source text.
///
/// Recognises Kotlin `external fun` and Java `native` methods. The owning class
/// is the nearest `class X` / `object X` header above the declaration, and the
/// signature is the JNI parameter type list.
pub fn parse_declarations(text: &str) -> Vec<NativeDecl> {
    let mut decls = Vec::new();
    let mut class = String::new();

    for line in text.lines() {
        let code = code_part(line);
        let trimmed = code.trim();
        if trimmed.is_empty() || trimmed.starts_with('*') || trimmed.starts_with("/*") {
            continue;
        }

        // A class/object header updates the owner used by declarations below it.
        if let Some(name) = class_name(trimmed) {
            class = name;
        }

        if let Some(decl) = parse_kotlin_declaration(trimmed, &class) {
            decls.push(decl);
        } else if let Some(decl) = parse_java_declaration(trimmed, &class) {
            decls.push(decl);
        }
    }

    decls
}

/// Builds the JNI symbol for a class and method (`Java_com_app_Main_foo`).
///
/// Package dots become underscores; `$` is kept so inner classes stay visible.
pub fn jni_name(class: &str, method: &str) -> String {
    format!("Java_{}_{}", class.replace('.', "_"), method)
}

/// Collects C/C++ JNI implementation symbols with their 1-based line numbers.
///
/// Accepts both `JNIEXPORT ... JNICALL Java_...` and bare
/// `Java_...(JNIEnv` definitions.
pub fn parse_implementations(text: &str) -> Vec<(String, usize)> {
    let mut implementations = Vec::new();

    for (index, line) in text.lines().enumerate() {
        let code = code_part(line);
        let trimmed = code.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('*') || trimmed.starts_with("/*") {
            continue;
        }
        if let Some(symbol) = implementation_symbol(code) {
            implementations.push((symbol, index + 1));
        }
    }

    implementations
}

/// Finds the implementation for `decl`, if one is present.
///
/// The plain JNI name is accepted, as is the overloaded form
/// `Java_..._foo__<signature hash>`.
pub fn resolve<'a>(
    decl: &NativeDecl,
    implementations: &'a [(String, usize)],
) -> Option<&'a (String, usize)> {
    let base = jni_name(&decl.class, &decl.method);
    let overloaded = format!("{}__{}", base, signature_hash(&decl.signature));

    // A hashed symbol names this exact overload, so it is more specific than
    // the plain symbol, which may belong to a different overload.
    implementations
        .iter()
        .find(|(symbol, _)| symbol == &overloaded)
        .or_else(|| implementations.iter().find(|(symbol, _)| symbol == &base))
}

/// The declaration a JNI implementation symbol belongs to.
///
/// Matches the plain `Java_..._method` name and the overloaded
/// `..._method__<hash>` form. `None` when no parsed declaration owns it.
pub fn declaration_of<'a>(symbol: &str, decls: &'a [NativeDecl]) -> Option<&'a NativeDecl> {
    decls.iter().find(|decl| {
        let base = jni_name(&decl.class, &decl.method);
        symbol == base || symbol.starts_with(&format!("{base}__"))
    })
}

/// Hashes a JNI signature with FNV-1a (32-bit), as lowercase hex.
///
/// At least two digits are produced so short hashes stay readable.
pub fn signature_hash(signature: &str) -> String {    const FNV_OFFSET_BASIS: u32 = 0x811c_9dc5;
    const FNV_PRIME: u32 = 0x0100_0193;

    let mut hash = FNV_OFFSET_BASIS;
    for byte in signature.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    format!("{:02x}", hash)
}

/// One-line tally of declarations, implementations and unresolved declarations.
pub fn summary(decls: &[NativeDecl], implementations: &[(String, usize)]) -> String {
    let unresolved = decls
        .iter()
        .filter(|decl| resolve(decl, implementations).is_none())
        .count();
    format!(
        "{} native declaration(s), {} implementation(s), {} unresolved",
        decls.len(),
        implementations.len(),
        unresolved
    )
}

/// Drops a trailing `//` comment so parsers only see code.
fn code_part(line: &str) -> &str {
    match line.find("//") {
        Some(index) => &line[..index],
        None => line,
    }
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Finds `word` surrounded by non-identifier characters.
fn find_word(line: &str, word: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(offset) = line[from..].find(word) {
        let pos = from + offset;
        let end = pos + word.len();
        let before_ok = line[..pos]
            .chars()
            .next_back()
            .map_or(true, |c| !is_ident_char(c));
        let after_ok = line[end..]
            .chars()
            .next()
            .map_or(true, |c| !is_ident_char(c));
        if before_ok && after_ok {
            return Some(pos);
        }
        from = end;
    }
    None
}

/// Returns the identifier declared by a `class`/`object` header.
fn class_name(line: &str) -> Option<String> {
    for keyword in ["class", "object"] {
        let mut from = 0;
        while let Some(offset) = line[from..].find(keyword) {
            let pos = from + offset;
            from = pos + keyword.len();
            let before_ok = line[..pos]
                .chars()
                .next_back()
                .map_or(true, |c| !is_ident_char(c));
            if !before_ok {
                continue;
            }
            let rest = line[from..].trim_start();
            let name: String = rest
                .chars()
                .take_while(|c| is_ident_char(*c))
                .collect();
            // `Foo::class` and `object : Foo` have no declared name.
            if name
                .chars()
                .next()
                .map_or(false, |c| c.is_alphabetic() || c == '_')
            {
                return Some(name);
            }
        }
    }
    None
}

/// Parses a Kotlin `external fun` declaration.
fn parse_kotlin_declaration(line: &str, class: &str) -> Option<NativeDecl> {
    let fun_pos = find_word(line, "fun")?;
    // `external` marks the Kotlin JNI entry point.
    if !line[..fun_pos]
        .split_whitespace()
        .any(|word| word == "external")
    {
        return None;
    }

    let after = line[fun_pos + "fun".len()..].trim_start();
    let method: String = after.chars().take_while(|c| is_ident_char(*c)).collect();
    if method.is_empty() {
        return None;
    }

    let open = after.find('(')?;
    let close = matching_paren(after, open)?;
    let signature = join_signature(&kotlin_param_types(&after[open + 1..close]));

    Some(NativeDecl {
        class: class.to_string(),
        method,
        signature,
    })
}

/// Parses a Java `native` method declaration.
fn parse_java_declaration(line: &str, class: &str) -> Option<NativeDecl> {
    let native_pos = find_word(line, "native")?;
    let open = line.find('(')?;
    if native_pos > open {
        return None;
    }
    let close = matching_paren(line, open)?;

    // In `native ReturnType name(...)` the method is the last identifier
    // before the parameter list.
    let method = last_ident(&line[..open])?;
    if method == "native" {
        return None;
    }

    let signature = join_signature(&java_param_types(&line[open + 1..close]));
    Some(NativeDecl {
        class: class.to_string(),
        method,
        signature,
    })
}

/// Index of the `)` matching the `(` at `open`.
fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, c) in text[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Splits a parameter list on top-level commas.
fn split_params(params: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;

    for (index, c) in params.char_indices() {
        match c {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(params[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }

    let tail = params[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts.retain(|part| !part.is_empty());
    parts
}

/// Drops leading annotations (`@NonNull`, `@IntRange(from = 0)`) from a parameter.
fn strip_annotations(mut param: &str) -> &str {
    loop {
        param = param.trim_start();
        if !param.starts_with('@') {
            return param;
        }
        let rest = &param[1..];
        let name_end = rest
            .char_indices()
            .find(|(_, c)| c.is_whitespace() || *c == '(')
            .map_or(rest.len(), |(index, _)| index);
        let mut tail = &rest[name_end..];
        if tail.starts_with('(') {
            if let Some(close) = matching_paren(tail, 0) {
                tail = &tail[close + 1..];
            }
        }
        param = tail;
    }
}

/// Index of the first `:` outside generics/parentheses.
fn top_level_colon(text: &str) -> Option<usize> {
    let mut depth = 0i32;
    for (index, c) in text.char_indices() {
        match c {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            ':' if depth == 0 => return Some(index),
            _ => {}
        }
    }
    None
}

/// Cuts a Kotlin default value (`= 0`) off a parameter type.
fn before_default(text: &str) -> &str {
    let mut depth = 0i32;
    for (index, c) in text.char_indices() {
        match c {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            '=' if depth == 0 => return text[..index].trim(),
            _ => {}
        }
    }
    text.trim()
}

/// The type of one Kotlin parameter (`x: Int`).
fn kotlin_param_type(param: &str) -> String {
    let param = strip_annotations(param);
    let ty = match top_level_colon(param) {
        Some(index) => &param[index + 1..],
        None => param,
    };
    kotlin_type_to_jni(before_default(ty))
}

/// Maps a Kotlin type name to its JNI descriptor.
fn kotlin_type_to_jni(ty: &str) -> String {
    // Nullability and variance do not change the JNI descriptor.
    let ty = ty
        .trim()
        .trim_end_matches('?')
        .trim()
        .trim_start_matches("out ")
        .trim();

    match ty {
        "Int" => return "I".to_string(),
        "Boolean" => return "Z".to_string(),
        "Long" => return "J".to_string(),
        "String" => return "Ljava/lang/String;".to_string(),
        "Byte" => return "B".to_string(),
        "Char" => return "C".to_string(),
        "Short" => return "S".to_string(),
        "Float" => return "F".to_string(),
        "Double" => return "D".to_string(),
        "Unit" => return "V".to_string(),
        "Any" => return "Ljava/lang/Object;".to_string(),
        _ => {}
    }

    // Arrays put the element descriptor behind the `[` marker.
    if let Some(inner) = ty
        .strip_prefix("Array<")
        .and_then(|rest| rest.strip_suffix('>'))
    {
        return format!("[{}", kotlin_type_to_jni(inner));
    }
    let primitive_array = match ty {
        "IntArray" => Some("I"),
        "BooleanArray" => Some("Z"),
        "LongArray" => Some("J"),
        "ByteArray" => Some("B"),
        "CharArray" => Some("C"),
        "ShortArray" => Some("S"),
        "FloatArray" => Some("F"),
        "DoubleArray" => Some("D"),
        _ => None,
    };
    if let Some(code) = primitive_array {
        return format!("[{}", code);
    }

    // Imports are unavailable here, so keep the written name as the class path.
    let base = ty.split('<').next().unwrap_or(ty).trim();
    format!("L{};", base.replace('.', "/"))
}

/// The JNI descriptor for one Java parameter (`int[] xs`).
fn java_param_type(param: &str) -> Option<String> {
    let param = strip_annotations(param).trim();
    if param.is_empty() {
        return None;
    }

    // The parameter name is the last whitespace-separated token.
    let name_start = param
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(index, c)| index + c.len_utf8());
    let ty = param[..name_start].trim();
    if ty.is_empty() {
        // Unnamed stub parameter: the whole text is the type.
        Some(java_type_to_jni(param))
    } else {
        Some(java_type_to_jni(ty))
    }
}

/// Maps a Java type name to its JNI descriptor.
fn java_type_to_jni(ty: &str) -> String {
    let mut ty = ty.trim();
    if let Some(rest) = ty.strip_prefix("final ") {
        ty = rest.trim();
    }
    // Generic arguments do not appear in a JNI descriptor.
    let base = ty.split('<').next().unwrap_or(ty).trim();

    if let Some(element) = base.strip_suffix("[]") {
        return format!("[{}", java_type_to_jni(element));
    }
    if let Some(element) = base.strip_suffix("...") {
        return format!("[{}", java_type_to_jni(element));
    }

    match base {
        "int" => "I".to_string(),
        "boolean" => "Z".to_string(),
        "long" => "J".to_string(),
        "String" => "Ljava/lang/String;".to_string(),
        "byte" => "B".to_string(),
        "char" => "C".to_string(),
        "short" => "S".to_string(),
        "float" => "F".to_string(),
        "double" => "D".to_string(),
        "void" => "V".to_string(),
        _ => format!("L{};", base.replace('.', "/")),
    }
}

fn kotlin_param_types(params: &str) -> Vec<String> {
    split_params(params)
        .into_iter()
        .map(kotlin_param_type)
        .collect()
}

fn java_param_types(params: &str) -> Vec<String> {
    split_params(params)
        .into_iter()
        .filter_map(java_param_type)
        .collect()
}

/// Joins parameter descriptors into a signature.
///
/// Object descriptors already end in `;`, so only primitive codes need an
/// explicit separator; this avoids accidental `;;` sequences.
fn join_signature(codes: &[String]) -> String {
    let mut signature = String::new();
    for code in codes {
        if !signature.is_empty() && !signature.ends_with(';') {
            signature.push(';');
        }
        signature.push_str(code);
    }
    signature
}

/// The last identifier in `text` (the method name before a Java parameter list).
fn last_ident(text: &str) -> Option<String> {
    let trimmed = text.trim_end();
    let start = trimmed
        .char_indices()
        .rev()
        .find(|(_, c)| !is_ident_char(*c))
        .map_or(0, |(index, c)| index + c.len_utf8());
    let ident = &trimmed[start..];
    if ident.is_empty() {
        None
    } else {
        Some(ident.to_string())
    }
}

/// Extracts the JNI symbol from one C/C++ line, if present.
fn implementation_symbol(line: &str) -> Option<String> {
    // Normal form: `JNIEXPORT ... JNICALL Java_...`.
    if let Some(pos) = find_word(line, "JNICALL") {
        let rest = line[pos + "JNICALL".len()..].trim_start();
        let symbol: String = rest.chars().take_while(|c| is_ident_char(*c)).collect();
        if symbol.starts_with("Java_") {
            return Some(symbol);
        }
    }

    // Bare definition: `Java_...(JNIEnv`.
    let mut from = 0;
    while let Some(offset) = line[from..].find("Java_") {
        let start = from + offset;
        from = start + "Java_".len();
        let before_ok = line[..start]
            .chars()
            .next_back()
            .map_or(true, |c| !is_ident_char(c));
        if !before_ok {
            continue;
        }
        let symbol: String = line[start..].chars().take_while(|c| is_ident_char(*c)).collect();
        let rest = &line[start + symbol.len()..];
        if rest.starts_with("(JNIEnv") {
            return Some(symbol);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_kotlin_declaration() {
        let source = "\
class Main {
    external fun foo(x: Int): String
}";
        let decls = parse_declarations(source);
        assert_eq!(decls.len(), 1);
        assert_eq!(decls[0].class, "Main");
        assert_eq!(decls[0].method, "foo");
        assert_eq!(decls[0].signature, "I");
    }

    #[test]
    fn parse_java_declaration() {
        let source = "class Main {\n    private native String foo(int x);\n}";
        let decls = parse_declarations(source);
        assert_eq!(decls.len(), 1);
        assert_eq!(decls[0].class, "Main");
        assert_eq!(decls[0].method, "foo");
        assert_eq!(decls[0].signature, "I");
    }

    #[test]
    fn class_from_above() {
        let source = "\
object Outer {
    class Inner {
        external fun ping()
    }
}
class After {
    external fun pong()
}";
        let decls = parse_declarations(source);
        assert_eq!(decls.len(), 2);
        // The nearest header wins, not the outermost object.
        assert_eq!(decls[0].class, "Inner");
        assert_eq!(decls[1].class, "After");
    }

    #[test]
    fn signature_types() {
        let source = "\
class Types {
    external fun a(x: Int)
    external fun b(s: String)
    external fun c(flag: Boolean, count: Long)
}";
        let decls = parse_declarations(source);
        assert_eq!(decls[0].signature, "I");
        assert_eq!(decls[1].signature, "Ljava/lang/String;");
        assert_eq!(decls[2].signature, "Z;J");
    }

    #[test]
    fn jni_name_with_package_and_inner_class() {
        assert_eq!(jni_name("com.app.Main", "foo"), "Java_com_app_Main_foo");
        assert_eq!(
            jni_name("com.app.Main$Inner", "bar"),
            "Java_com_app_Main$Inner_bar"
        );
    }

    #[test]
    fn parse_implementations_lines() {
        let source = "\
// generated header
JNIEXPORT jstring JNICALL Java_com_app_Main_foo
    (JNIEnv *env, jobject thiz);

JNIEXPORT void JNICALL Java_com_app_Main_bar(JNIEnv *env,
    jclass clazz) {
}

Java_com_app_Main_baz(JNIEnv *env, jobject thiz) {
}
";
        let implementations = parse_implementations(source);
        assert_eq!(
            implementations,
            vec![
                ("Java_com_app_Main_foo".to_string(), 2),
                ("Java_com_app_Main_bar".to_string(), 5),
                ("Java_com_app_Main_baz".to_string(), 9),
            ]
        );
    }

    #[test]
    fn resolve_exact() {
        let decl = NativeDecl {
            class: "com.app.Main".to_string(),
            method: "foo".to_string(),
            signature: "I".to_string(),
        };
        let implementations = vec![("Java_com_app_Main_foo".to_string(), 12)];
        let found = resolve(&decl, &implementations).expect("implementation");
        assert_eq!(found.1, 12);
    }

    #[test]
    fn resolve_overload_suffix() {
        let decl = NativeDecl {
            class: "com.app.Main".to_string(),
            method: "foo".to_string(),
            signature: "ILjava/lang/String;".to_string(),
        };
        let symbol = format!(
            "Java_com_app_Main_foo__{}",
            signature_hash(&decl.signature)
        );
        let implementations = vec![(symbol.clone(), 34)];
        let found = resolve(&decl, &implementations).expect("overloaded implementation");
        assert_eq!(found.0, symbol);
        assert_eq!(found.1, 34);
    }

    #[test]
    fn resolve_none() {
        let decl = NativeDecl {
            class: "com.app.Main".to_string(),
            method: "missing".to_string(),
            signature: "I".to_string(),
        };
        let implementations = vec![("Java_com_app_Main_foo".to_string(), 1)];
        assert!(resolve(&decl, &implementations).is_none());
    }

    #[test]
    fn declaration_of_maps_an_implementation_back() {
        let decls = parse_declarations(
            "class Main {\n    external fun foo(x: Int)\n    external fun bar()\n}",
        );
        let implementations = parse_implementations(
            "JNIEXPORT void JNICALL Java_Main_foo(JNIEnv *env, jobject thiz) {\n}\nJava_Main_bar__abc(JNIEnv *env) {\n}\n",
        );
        let found = declaration_of(&implementations[0].0, &decls).expect("foo");
        assert_eq!(found.method, "foo");
        // The overloaded form maps back to the same base declaration.
        let found = declaration_of(&implementations[1].0, &decls).expect("bar overload");
        assert_eq!(found.method, "bar");
        assert!(declaration_of("Java_Other_x", &decls).is_none());
    }

    #[test]
    fn signature_hash_deterministic() {
        let first = signature_hash("ILjava/lang/String;");
        let second = signature_hash("ILjava/lang/String;");
        assert_eq!(first, second);
        assert!(first.len() >= 2);
        assert!(first.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(first, signature_hash("Z"));
    }

    #[test]
    fn summary() {
        let decls = vec![
            NativeDecl {
                class: "com.app.Main".to_string(),
                method: "foo".to_string(),
                signature: "I".to_string(),
            },
            NativeDecl {
                class: "com.app.Main".to_string(),
                method: "bar".to_string(),
                signature: "Z".to_string(),
            },
        ];
        let implementations = vec![("Java_com_app_Main_foo".to_string(), 3)];
        // Qualify the module function: this test's own name shadows the glob import.
        assert_eq!(
            super::summary(&decls, &implementations),
            "2 native declaration(s), 1 implementation(s), 1 unresolved"
        );
    }
}
