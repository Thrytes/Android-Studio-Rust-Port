//! AIDL (Android Interface Definition Language) source model.
//!
//! AIDL describes the binder contract between an Android app and a service
//! that may run in another process. The build generates a `Stub`/`Proxy`
//! pair from each `.aidl` file, so the IDE has to understand the source to
//! navigate types, complete members and report mistakes before the build.
//!
//! # Format
//!
//! One compilation unit is a sequence of declarations:
//!
//! ```aidl
//! // IRemoteService.aidl
//! package com.example.remote;
//!
//! import com.example.remote.model.Item;
//! import android.os.IBinder;
//!
//! /** A parcelable payload. */
//! @JavaOnlyImmutable
//! parcelable Payload cpp_header "payload.h";
//!
//! oneway interface IRemoteService extends IBase, android.os.IInterface {
//!     const int VERSION = 2;
//!     const String TAG = "remote";
//!
//!     void ping();
//!     int add(int left, int right);
//!     @nullable String name();
//!     void push(in Item item, out int[] codes, inout List<Item> items);
//!     Map<String, List<Item>> index();
//! }
//!
//! enum Mode { OFF, ON = 2, AUTO, }
//! ```
//!
//! Supported grammar:
//!
//! * `package` and `import` directives (at most one package);
//! * `parcelable` declarations, including the optional
//!   `cpp_header "path.h"` clause;
//! * `interface` declarations, optionally `oneway`, with an `extends` list,
//!   `const` members and methods;
//! * `enum` declarations with explicit or implicit enumerator values;
//! * method parameters with the `in` (default), `out` and `inout` directions;
//! * type references: primitives, named types, `List<T>`, `Map<K, V>` and
//!   arrays (`T[]`), nested arbitrarily;
//! * annotations such as `@nullable` or `@JavaDerive(equals=true)` before a
//!   declaration, method or parameter;
//! * `//` and `/* ... */` comments, ignored everywhere.
//!
//! Parsing never panics on malformed input: [`parse`] returns a
//! [`ParseError`] with the 1-based line and column of the offending token.
//!
//! # Example
//!
//! ```text
//! let file = aidl::parse("interface I { int add(int a, int b); }").unwrap();
//! let interface = file.interface("I").unwrap();
//! assert_eq!(interface.methods[0].signature(), "int add(int a, int b)");
//! ```

use std::fmt;

/// Direction of a method parameter.
///
/// `in` is the default: the value is copied from the caller into the
/// service. `out` is filled by the service and copied back, and `inout`
/// does both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    In,
    Out,
    InOut,
}

impl Direction {
    /// The source keyword for this direction.
    pub fn keyword(self) -> &'static str {
        match self {
            Direction::In => "in",
            Direction::Out => "out",
            Direction::InOut => "inout",
        }
    }
}

/// A type reference: a name, optional generic arguments and array brackets.
///
/// `List<Map<String, Item>>[]` is `name = "List"`, one argument `Map<String,
/// Item>` and `dimensions = 1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AidlType {
    /// Base name as written, possibly package-qualified.
    pub name: String,
    /// Generic arguments between `<` and `>`, in order.
    pub arguments: Vec<AidlType>,
    /// Number of trailing `[]` pairs.
    pub dimensions: usize,
}

impl AidlType {
    /// A plain type reference with no arguments and no array brackets.
    pub fn named(name: impl Into<String>) -> Self {
        AidlType {
            name: name.into(),
            arguments: Vec::new(),
            dimensions: 0,
        }
    }

    /// Whether this is an unparameterized primitive such as `int`.
    pub fn is_primitive(&self) -> bool {
        self.arguments.is_empty() && self.dimensions == 0 && is_primitive_name(&self.name)
    }

    /// Whether this is a type the AIDL runtime provides (primitive,
    /// `String`, `CharSequence`, `List`, `Map`, `IBinder`, ...).
    pub fn is_builtin(&self) -> bool {
        self.arguments.is_empty() && self.dimensions == 0 && is_builtin_type(&self.name)
    }
}

impl fmt::Display for AidlType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.name)?;
        if !self.arguments.is_empty() {
            write!(f, "<")?;
            for (index, argument) in self.arguments.iter().enumerate() {
                if index > 0 {
                    write!(f, ", ")?;
                }
                write!(f, "{}", argument)?;
            }
            write!(f, ">")?;
        }
        for _ in 0..self.dimensions {
            write!(f, "[]")?;
        }
        Ok(())
    }
}

/// One method parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    /// Annotations in front of the parameter, e.g. `@nullable`.
    pub annotations: Vec<String>,
    /// Copy direction.
    pub direction: Direction,
    /// Declared type.
    pub ty: AidlType,
    /// Parameter name.
    pub name: String,
}

impl Param {
    /// The parameter as source spells it, e.g. `out int[] codes`.
    ///
    /// The default `in` direction is omitted.
    pub fn declaration(&self) -> String {
        match self.direction {
            Direction::In => format!("{} {}", self.ty, self.name),
            other => format!("{} {} {}", other.keyword(), self.ty, self.name),
        }
    }
}

/// One interface method.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Method {
    /// Annotations in front of the return type.
    pub annotations: Vec<String>,
    /// `oneway` methods return immediately and must return `void`.
    pub oneway: bool,
    /// Return type (`void` included).
    pub return_type: AidlType,
    /// Method name.
    pub name: String,
    /// Parameters in declaration order.
    pub params: Vec<Param>,
}

impl Method {
    /// A compact one-line declaration, e.g.
    /// `void push(Item item, out int[] codes)`.
    pub fn signature(&self) -> String {
        let params: Vec<String> = self.params.iter().map(Param::declaration).collect();
        let oneway = if self.oneway { "oneway " } else { "" };
        format!(
            "{}{} {}({})",
            oneway,
            self.return_type,
            self.name,
            params.join(", ")
        )
    }
}

/// A `const` member of an interface or enum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Constant {
    /// Annotations in front of the type.
    pub annotations: Vec<String>,
    /// Declared type.
    pub ty: AidlType,
    /// Constant name.
    pub name: String,
    /// Value text exactly as written (`2`, `"remote"`, `0x1L`, `-1`).
    pub value: String,
}

/// One enumerator of an [`Enum`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Enumerator {
    /// Annotations in front of the name.
    pub annotations: Vec<String>,
    /// Enumerator name.
    pub name: String,
    /// Explicit value text, or `None` when it is implicit.
    pub value: Option<String>,
}

/// An `enum` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Enum {
    /// Annotations in front of the declaration.
    pub annotations: Vec<String>,
    /// Enum name.
    pub name: String,
    /// Enumerators in declaration order.
    pub values: Vec<Enumerator>,
}

/// A `parcelable` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parcelable {
    /// Annotations in front of the declaration.
    pub annotations: Vec<String>,
    /// Declared name.
    pub name: String,
    /// Optional C++ header from the `cpp_header "..."` clause.
    pub cpp_header: Option<String>,
}

/// An `interface` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interface {
    /// Annotations in front of the declaration.
    pub annotations: Vec<String>,
    /// Whether the whole interface is `oneway`.
    pub oneway: bool,
    /// Interface name.
    pub name: String,
    /// Super interfaces from the `extends` clause.
    pub extends: Vec<String>,
    /// `const` members.
    pub constants: Vec<Constant>,
    /// Methods in declaration order.
    pub methods: Vec<Method>,
}

impl Interface {
    /// The method called `name`, if declared.
    pub fn method(&self, name: &str) -> Option<&Method> {
        self.methods.iter().find(|method| method.name == name)
    }
}

/// Any top-level declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Declaration {
    Interface(Interface),
    Parcelable(Parcelable),
    Enum(Enum),
}

impl Declaration {
    /// The declared name, without a package.
    pub fn name(&self) -> &str {
        match self {
            Declaration::Interface(interface) => &interface.name,
            Declaration::Parcelable(parcelable) => &parcelable.name,
            Declaration::Enum(enumeration) => &enumeration.name,
        }
    }
}

/// One `import` directive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    /// Fully qualified name as written.
    pub name: String,
}

impl Import {
    /// The last segment of the import, i.e. the type's short name.
    pub fn simple_name(&self) -> &str {
        self.name.rsplit('.').next().unwrap_or(&self.name)
    }
}

/// A parsed `.aidl` compilation unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AidlFile {
    /// Declared package, if any.
    pub package: Option<String>,
    /// Imports in source order.
    pub imports: Vec<Import>,
    /// Top-level declarations in source order.
    pub declarations: Vec<Declaration>,
}

impl AidlFile {
    /// The first declaration called `name`, whatever its kind.
    pub fn declaration(&self, name: &str) -> Option<&Declaration> {
        self.declarations
            .iter()
            .find(|declaration| declaration.name() == name)
    }

    /// The interface called `name`, if declared.
    pub fn interface(&self, name: &str) -> Option<&Interface> {
        self.declarations.iter().find_map(|declaration| match declaration {
            Declaration::Interface(interface) if interface.name == name => Some(interface),
            _ => None,
        })
    }

    /// The parcelable called `name`, if declared.
    pub fn parcelable(&self, name: &str) -> Option<&Parcelable> {
        self.declarations.iter().find_map(|declaration| match declaration {
            Declaration::Parcelable(parcelable) if parcelable.name == name => Some(parcelable),
            _ => None,
        })
    }

    /// Resolve a short type name to the fully qualified name the build uses.
    ///
    /// A name that already contains a dot, and a builtin, is returned as-is.
    /// Otherwise an import with that short name wins, then a declaration in
    /// this file (prefixed with the package), and `None` means unresolved.
    pub fn resolve_type(&self, name: &str) -> Option<String> {
        if name.is_empty() {
            return None;
        }
        if is_builtin_type(name) || name.contains('.') {
            return Some(name.to_string());
        }
        if let Some(import) = self
            .imports
            .iter()
            .find(|import| import.simple_name() == name)
        {
            return Some(import.name.clone());
        }
        if self.declarations.iter().any(|declaration| declaration.name() == name) {
            return Some(match &self.package {
                Some(package) => format!("{}.{}", package, name),
                None => name.to_string(),
            });
        }
        None
    }
}

/// Names of the AIDL primitive types.
pub const PRIMITIVES: &[&str] = &["boolean", "byte", "char", "int", "long", "float", "double"];

/// Whether `name` is an AIDL primitive.
pub fn is_primitive_name(name: &str) -> bool {
    PRIMITIVES.contains(&name)
}

/// Whether `name` is a type the AIDL runtime provides out of the box.
pub fn is_builtin_type(name: &str) -> bool {
    is_primitive_name(name)
        || matches!(
            name,
            "void"
                | "String"
                | "CharSequence"
                | "List"
                | "Map"
                | "IBinder"
                | "ParcelFileDescriptor"
        )
}

/// A parse failure with the position of the offending token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// 1-based line.
    pub line: usize,
    /// 1-based column, counted in characters.
    pub column: usize,
    /// What went wrong.
    pub message: String,
}

impl ParseError {
    /// Build an error for a position and message.
    pub fn new(line: usize, column: usize, message: impl Into<String>) -> Self {
        ParseError {
            line,
            column,
            message: message.into(),
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "line {}, column {}: {}",
            self.line, self.column, self.message
        )
    }
}

impl std::error::Error for ParseError {}

/// Parse one `.aidl` compilation unit.
///
/// See the [module documentation](self) for the supported grammar. Malformed
/// input returns a [`ParseError`]; it never panics.
pub fn parse(text: &str) -> Result<AidlFile, ParseError> {
    let tokens = lex(text)?;
    Parser::new(tokens).parse_file()
}

// ---------------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum TokenKind {
    Word(String),
    Number(String),
    Quoted(String),
    Char(String),
    Punct(char),
    End,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Token {
    kind: TokenKind,
    line: usize,
    column: usize,
}

static END_TOKEN: Token = Token {
    kind: TokenKind::End,
    line: 0,
    column: 0,
};

fn lex(text: &str) -> Result<Vec<Token>, ParseError> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0;
    let mut line = 1;
    let mut column = 1;

    while let Some(&current) = chars.get(index) {
        match current {
            '\n' => {
                line += 1;
                column = 1;
                index += 1;
            }
            ' ' | '\t' | '\r' => {
                column += 1;
                index += 1;
            }
            '/' if chars.get(index + 1) == Some(&'/') => {
                while let Some(&c) = chars.get(index) {
                    if c == '\n' {
                        break;
                    }
                    index += 1;
                    column += 1;
                }
            }
            '/' if chars.get(index + 1) == Some(&'*') => {
                let start_line = line;
                let start_column = column;
                index += 2;
                column += 2;
                let mut closed = false;
                while let Some(&c) = chars.get(index) {
                    if c == '*' && chars.get(index + 1) == Some(&'/') {
                        index += 2;
                        column += 2;
                        closed = true;
                        break;
                    }
                    if c == '\n' {
                        line += 1;
                        column = 1;
                    } else {
                        column += 1;
                    }
                    index += 1;
                }
                if !closed {
                    return Err(ParseError::new(
                        start_line,
                        start_column,
                        "unterminated block comment",
                    ));
                }
            }
            '"' => {
                let start_line = line;
                let start_column = column;
                index += 1;
                column += 1;
                let mut value = String::new();
                let mut closed = false;
                while let Some(&c) = chars.get(index) {
                    match c {
                        '"' => {
                            index += 1;
                            column += 1;
                            closed = true;
                            break;
                        }
                        '\\' => {
                            value.push(c);
                            index += 1;
                            column += 1;
                            if let Some(&escaped) = chars.get(index) {
                                value.push(escaped);
                                index += 1;
                                column += 1;
                            }
                        }
                        '\n' => break,
                        _ => {
                            value.push(c);
                            index += 1;
                            column += 1;
                        }
                    }
                }
                if !closed {
                    return Err(ParseError::new(
                        start_line,
                        start_column,
                        "unterminated string literal",
                    ));
                }
                tokens.push(Token {
                    kind: TokenKind::Quoted(value),
                    line: start_line,
                    column: start_column,
                });
            }
            '\'' => {
                let start_line = line;
                let start_column = column;
                index += 1;
                column += 1;
                let mut raw = String::from("'");
                let mut closed = false;
                while let Some(&c) = chars.get(index) {
                    match c {
                        '\'' => {
                            raw.push('\'');
                            index += 1;
                            column += 1;
                            closed = true;
                            break;
                        }
                        '\n' => break,
                        '\\' => {
                            raw.push('\\');
                            index += 1;
                            column += 1;
                            if let Some(&escaped) = chars.get(index) {
                                raw.push(escaped);
                                index += 1;
                                column += 1;
                            }
                        }
                        _ => {
                            raw.push(c);
                            index += 1;
                            column += 1;
                        }
                    }
                }
                if !closed {
                    return Err(ParseError::new(
                        start_line,
                        start_column,
                        "unterminated character literal",
                    ));
                }
                tokens.push(Token {
                    kind: TokenKind::Char(raw),
                    line: start_line,
                    column: start_column,
                });
            }
            _ if current.is_ascii_digit() => {
                let start_line = line;
                let start_column = column;
                let mut raw = String::new();
                while let Some(&c) = chars.get(index) {
                    if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
                        raw.push(c);
                        index += 1;
                        column += 1;
                    } else {
                        break;
                    }
                }
                tokens.push(Token {
                    kind: TokenKind::Number(raw),
                    line: start_line,
                    column: start_column,
                });
            }
            _ if current.is_alphabetic() || current == '_' => {
                let start_line = line;
                let start_column = column;
                let mut word = String::new();
                while let Some(&c) = chars.get(index) {
                    if c.is_alphanumeric() || c == '_' {
                        word.push(c);
                        index += 1;
                        column += 1;
                    } else {
                        break;
                    }
                }
                tokens.push(Token {
                    kind: TokenKind::Word(word),
                    line: start_line,
                    column: start_column,
                });
            }
            _ => {
                tokens.push(Token {
                    kind: TokenKind::Punct(current),
                    line,
                    column,
                });
                index += 1;
                column += 1;
            }
        }
    }

    tokens.push(Token {
        kind: TokenKind::End,
        line,
        column,
    });
    Ok(tokens)
}

fn token_text(kind: &TokenKind) -> String {
    match kind {
        TokenKind::Word(word) => word.clone(),
        TokenKind::Number(number) => number.clone(),
        TokenKind::Quoted(value) => format!("\"{}\"", value),
        TokenKind::Char(raw) => raw.clone(),
        TokenKind::Punct(c) => c.to_string(),
        TokenKind::End => String::new(),
    }
}

/// Join token texts, inserting a space only where two words would merge.
fn join_tokens(parts: &[String]) -> String {
    let mut out = String::new();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 && needs_space(&parts[index - 1], part) {
            out.push(' ');
        }
        out.push_str(part);
    }
    out
}

fn needs_space(previous: &str, next: &str) -> bool {
    let left = previous.chars().last().unwrap_or(' ');
    let right = next.chars().next().unwrap_or(' ');
    (left.is_ascii_alphanumeric() || left == '_') && (right.is_ascii_alphanumeric() || right == '_')
}

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn new(tokens: Vec<Token>) -> Self {
        Parser { tokens, pos: 0 }
    }

    fn peek(&self) -> &Token {
        self.tokens.get(self.pos).unwrap_or(&END_TOKEN)
    }

    fn advance(&mut self) -> Token {
        let token = self.peek().clone();
        if self.pos < self.tokens.len().saturating_sub(1) {
            self.pos += 1;
        }
        token
    }

    fn error(&self, message: impl Into<String>) -> ParseError {
        let token = self.peek();
        ParseError::new(token.line, token.column, message)
    }

    fn eat_punct(&mut self, expected: char) -> bool {
        if matches!(&self.peek().kind, TokenKind::Punct(c) if *c == expected) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect_punct(&mut self, expected: char) -> Result<(), ParseError> {
        if self.eat_punct(expected) {
            Ok(())
        } else {
            Err(self.error(format!("expected '{}'", expected)))
        }
    }

    fn eat_word(&mut self, expected: &str) -> bool {
        if matches!(&self.peek().kind, TokenKind::Word(word) if word == expected) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn word(&mut self) -> Result<String, ParseError> {
        match self.peek().kind.clone() {
            TokenKind::Word(word) => {
                self.advance();
                Ok(word)
            }
            _ => Err(self.error("expected an identifier")),
        }
    }

    fn qualified_name(&mut self) -> Result<String, ParseError> {
        let mut name = self.word()?;
        while self.eat_punct('.') {
            name.push('.');
            name.push_str(&self.word()?);
        }
        Ok(name)
    }

    /// Collect `@Name` and `@Name(args)` annotations.
    fn annotations(&mut self) -> Result<Vec<String>, ParseError> {
        let mut annotations = Vec::new();
        while self.eat_punct('@') {
            let name = self.qualified_name()?;
            let mut text = format!("@{}", name);
            if self.eat_punct('(') {
                let mut depth = 1usize;
                let mut parts: Vec<String> = Vec::new();
                loop {
                    let token = self.peek().clone();
                    if matches!(token.kind, TokenKind::End) {
                        return Err(self.error("unterminated annotation arguments"));
                    }
                    self.advance();
                    match &token.kind {
                        TokenKind::Punct('(') => {
                            depth += 1;
                            parts.push("(".to_string());
                        }
                        TokenKind::Punct(')') => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                            parts.push(")".to_string());
                        }
                        other => parts.push(token_text(other)),
                    }
                }
                text.push('(');
                text.push_str(&join_tokens(&parts));
                text.push(')');
            }
            annotations.push(text);
        }
        Ok(annotations)
    }

    /// Consume tokens until one of `stops` (not consumed) or the end.
    fn raw_until(&mut self, stops: &[char]) -> Result<String, ParseError> {
        let mut parts = Vec::new();
        loop {
            let token = self.peek().clone();
            match &token.kind {
                TokenKind::End => return Err(self.error("unexpected end of file")),
                TokenKind::Punct(c) if stops.contains(c) => break,
                _ => {
                    self.advance();
                    parts.push(token_text(&token.kind));
                }
            }
        }
        Ok(join_tokens(&parts))
    }

    fn parse_file(&mut self) -> Result<AidlFile, ParseError> {
        let mut file = AidlFile {
            package: None,
            imports: Vec::new(),
            declarations: Vec::new(),
        };
        loop {
            let kind = self.peek().kind.clone();
            match kind {
                TokenKind::End => break,
                TokenKind::Word(word) if word == "package" => {
                    self.advance();
                    let name = self.qualified_name()?;
                    self.expect_punct(';')?;
                    if file.package.is_some() {
                        return Err(self.error("duplicate package declaration"));
                    }
                    file.package = Some(name);
                }
                TokenKind::Word(word) if word == "import" => {
                    self.advance();
                    let name = self.qualified_name()?;
                    self.expect_punct(';')?;
                    file.imports.push(Import { name });
                }
                _ => file.declarations.push(self.parse_declaration()?),
            }
        }
        Ok(file)
    }

    fn parse_declaration(&mut self) -> Result<Declaration, ParseError> {
        let annotations = self.annotations()?;
        let oneway = self.eat_word("oneway");
        let kind = self.peek().kind.clone();
        match kind {
            TokenKind::Word(word) if word == "interface" => {
                self.advance();
                Ok(Declaration::Interface(
                    self.parse_interface(annotations, oneway)?,
                ))
            }
            TokenKind::Word(word) if word == "parcelable" && !oneway => {
                self.advance();
                Ok(Declaration::Parcelable(self.parse_parcelable(annotations)?))
            }
            TokenKind::Word(word) if word == "enum" && !oneway => {
                self.advance();
                Ok(Declaration::Enum(self.parse_enum(annotations)?))
            }
            _ => Err(self.error("expected 'interface', 'parcelable' or 'enum'")),
        }
    }

    fn parse_interface(
        &mut self,
        annotations: Vec<String>,
        oneway: bool,
    ) -> Result<Interface, ParseError> {
        let name = self.word()?;
        let mut extends = Vec::new();
        if self.eat_word("extends") {
            loop {
                extends.push(self.qualified_name()?);
                if !self.eat_punct(',') {
                    break;
                }
            }
        }
        self.expect_punct('{')?;
        let mut constants = Vec::new();
        let mut methods = Vec::new();
        loop {
            if self.eat_punct('}') {
                break;
            }
            if matches!(self.peek().kind, TokenKind::End) {
                return Err(self.error("unclosed interface body"));
            }
            let member_annotations = self.annotations()?;
            if self.eat_word("const") {
                constants.push(self.parse_constant(member_annotations)?);
                continue;
            }
            let member_oneway = self.eat_word("oneway");
            methods.push(self.parse_method(member_annotations, member_oneway)?);
        }
        Ok(Interface {
            annotations,
            oneway,
            name,
            extends,
            constants,
            methods,
        })
    }

    fn parse_method(
        &mut self,
        annotations: Vec<String>,
        oneway: bool,
    ) -> Result<Method, ParseError> {
        let return_type = self.parse_type(true)?;
        let name = self.word()?;
        self.expect_punct('(')?;
        let mut params = Vec::new();
        while !self.eat_punct(')') {
            params.push(self.parse_param()?);
            if !self.eat_punct(',') {
                self.expect_punct(')')?;
                break;
            }
        }
        // Stable AIDL allows an explicit transaction id: `void f() = 1;`.
        if self.eat_punct('=') {
            let _ = self.raw_until(&[';'])?;
        }
        self.expect_punct(';')?;
        Ok(Method {
            annotations,
            oneway,
            return_type,
            name,
            params,
        })
    }

    fn parse_param(&mut self) -> Result<Param, ParseError> {
        let annotations = self.annotations()?;
        let direction = if self.eat_word("inout") {
            Direction::InOut
        } else if self.eat_word("out") {
            Direction::Out
        } else if self.eat_word("in") {
            Direction::In
        } else {
            Direction::In
        };
        let ty = self.parse_type(false)?;
        let name = self.word()?;
        Ok(Param {
            annotations,
            direction,
            ty,
            name,
        })
    }

    fn parse_constant(&mut self, annotations: Vec<String>) -> Result<Constant, ParseError> {
        let ty = self.parse_type(false)?;
        let name = self.word()?;
        self.expect_punct('=')?;
        if matches!(self.peek().kind, TokenKind::Punct(';')) {
            return Err(self.error("expected a constant value"));
        }
        let value = self.raw_until(&[';'])?;
        self.expect_punct(';')?;
        Ok(Constant {
            annotations,
            ty,
            name,
            value,
        })
    }

    fn parse_enum(&mut self, annotations: Vec<String>) -> Result<Enum, ParseError> {
        let name = self.word()?;
        self.expect_punct('{')?;
        let mut values = Vec::new();
        loop {
            if self.eat_punct('}') {
                break;
            }
            if matches!(self.peek().kind, TokenKind::End) {
                return Err(self.error("unclosed enum body"));
            }
            let value_annotations = self.annotations()?;
            let value_name = self.word()?;
            let value = if self.eat_punct('=') {
                if matches!(self.peek().kind, TokenKind::Punct(',') | TokenKind::Punct('}')) {
                    return Err(self.error("expected an enumerator value"));
                }
                Some(self.raw_until(&[',', '}'])?)
            } else {
                None
            };
            values.push(Enumerator {
                annotations: value_annotations,
                name: value_name,
                value,
            });
            if self.eat_punct(',') {
                continue;
            }
            self.expect_punct('}')?;
            break;
        }
        Ok(Enum {
            annotations,
            name,
            values,
        })
    }

    fn parse_parcelable(&mut self, annotations: Vec<String>) -> Result<Parcelable, ParseError> {
        let name = self.qualified_name()?;
        let mut cpp_header = None;
        if self.eat_word("cpp_header") {
            match self.peek().kind.clone() {
                TokenKind::Quoted(header) => {
                    self.advance();
                    cpp_header = Some(header);
                }
                _ => return Err(self.error("expected a quoted header after 'cpp_header'")),
            }
        }
        self.expect_punct(';')?;
        Ok(Parcelable {
            annotations,
            name,
            cpp_header,
        })
    }

    fn parse_type(&mut self, allow_void: bool) -> Result<AidlType, ParseError> {
        let start = self.peek().clone();
        let name = self.qualified_name()?;
        let mut arguments = Vec::new();
        if self.eat_punct('<') {
            loop {
                arguments.push(self.parse_type(false)?);
                if self.eat_punct(',') {
                    continue;
                }
                self.expect_punct('>')?;
                break;
            }
        }
        let mut dimensions = 0;
        while self.eat_punct('[') {
            self.expect_punct(']')?;
            dimensions += 1;
        }
        if name == "void" && !allow_void {
            return Err(ParseError::new(
                start.line,
                start.column,
                "'void' is only allowed as a return type",
            ));
        }
        Ok(AidlType {
            name,
            arguments,
            dimensions,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
// IRemoteService.aidl
package com.example.remote;

import com.example.remote.model.Item;
import android.os.IBinder;

/** A remote service. */
@JavaOnlyImmutable
parcelable Payload cpp_header "payload.h";

oneway interface IRemoteService extends IBase, android.os.IInterface {
    const int VERSION = 2;
    const String TAG = "remote";

    void ping();
    int add(int left, int right);
    @nullable String name();
    void push(in Item item, out int[] codes, inout List<Item> items);
    Map<String, List<Item>> index();
}
"#;

    fn parsed(source: &str) -> AidlFile {
        match parse(source) {
            Ok(file) => file,
            Err(error) => panic!("expected valid AIDL, got {}", error),
        }
    }

    #[test]
    fn parses_a_minimal_interface() {
        let file = parsed("interface I { }");
        assert!(file.package.is_none());
        assert!(file.imports.is_empty());
        let interface = file.interface("I").unwrap();
        assert_eq!(interface.methods.len(), 0);
        assert!(!interface.oneway);
    }

    #[test]
    fn parses_package_and_imports() {
        let file = parsed("package a.b.c;\nimport x.y.Z;\nimport q.R;");
        assert_eq!(file.package.as_deref(), Some("a.b.c"));
        assert_eq!(file.imports.len(), 2);
        assert_eq!(file.imports[0].name, "x.y.Z");
        assert_eq!(file.imports[0].simple_name(), "Z");
    }

    #[test]
    fn parses_parcelable_with_cpp_header() {
        let file = parsed("parcelable Payload cpp_header \"payload.h\";");
        let parcelable = file.parcelable("Payload").unwrap();
        assert_eq!(parcelable.cpp_header.as_deref(), Some("payload.h"));
    }

    #[test]
    fn parses_oneway_interface_and_method() {
        let file = parsed("oneway interface I { oneway void ping(); }");
        let interface = file.interface("I").unwrap();
        assert!(interface.oneway);
        assert!(interface.methods[0].oneway);
    }

    #[test]
    fn parses_extends_list() {
        let file = parsed("interface I extends A, b.C, D { }");
        let interface = file.interface("I").unwrap();
        assert_eq!(interface.extends, vec!["A", "b.C", "D"]);
    }

    #[test]
    fn parses_method_parameters_and_directions() {
        let file =
            parsed("interface I { void push(in Item item, out int[] codes, inout List<Item> items); }");
        let method = &file.interface("I").unwrap().methods[0];
        assert_eq!(method.name, "push");
        assert_eq!(method.params.len(), 3);
        assert_eq!(method.params[0].direction, Direction::In);
        assert_eq!(method.params[1].direction, Direction::Out);
        assert_eq!(method.params[2].direction, Direction::InOut);
        assert_eq!(method.params[1].ty.to_string(), "int[]");
        assert_eq!(method.params[2].ty.to_string(), "List<Item>");
    }

    #[test]
    fn default_parameter_direction_is_in() {
        let file = parsed("interface I { void f(String name); }");
        let param = &file.interface("I").unwrap().methods[0].params[0];
        assert_eq!(param.direction, Direction::In);
        assert_eq!(param.declaration(), "String name");
    }

    #[test]
    fn parses_generic_and_array_types() {
        let file = parsed(
            "interface I { void f(List<String> names, Map<String, Item[]> table, int[][] grid); }",
        );
        let method = &file.interface("I").unwrap().methods[0];
        assert_eq!(method.params[0].ty.to_string(), "List<String>");
        assert_eq!(method.params[1].ty.to_string(), "Map<String, Item[]>");
        assert_eq!(method.params[2].ty.dimensions, 2);
    }

    #[test]
    fn parses_nested_generics() {
        let file = parsed("interface I { List<Map<String, List<Item>>> index(); }");
        let method = &file.interface("I").unwrap().methods[0];
        assert_eq!(method.return_type.to_string(), "List<Map<String, List<Item>>>");
        assert_eq!(method.return_type.arguments.len(), 1);
        assert_eq!(method.return_type.arguments[0].name, "Map");
    }

    #[test]
    fn ignores_comments() {
        let file = parsed(
            "// line\n/* block\n spanning lines */\n/** doc */\ninterface I {\n // inner\n void f(); /* after */\n}",
        );
        let interface = file.interface("I").unwrap();
        assert_eq!(interface.methods.len(), 1);
    }

    #[test]
    fn parses_constants() {
        let file = parsed(
            "interface I { const int VERSION = 2; const String TAG = \"remote\"; const long MASK = 0x1L; }",
        );
        let interface = file.interface("I").unwrap();
        assert_eq!(interface.constants.len(), 3);
        assert_eq!(interface.constants[0].name, "VERSION");
        assert_eq!(interface.constants[0].value, "2");
        assert_eq!(interface.constants[1].value, "\"remote\"");
        assert_eq!(interface.constants[2].ty.name, "long");
    }

    #[test]
    fn parses_enum_with_explicit_and_implicit_values() {
        let file = parsed("enum Mode { OFF, ON = 2, AUTO, }");
        match &file.declarations[0] {
            Declaration::Enum(enumeration) => {
                assert_eq!(enumeration.name, "Mode");
                assert_eq!(enumeration.values.len(), 3);
                assert_eq!(enumeration.values[0].value, None);
                assert_eq!(enumeration.values[1].value.as_deref(), Some("2"));
                assert_eq!(enumeration.values[2].value, None);
            }
            other => panic!("expected an enum, got {:?}", other),
        }
    }

    #[test]
    fn parses_annotations() {
        let file = parsed(
            "@VintfStability interface I { @nullable String name(); void set(@utf8InCpp String value); }",
        );
        let interface = file.interface("I").unwrap();
        assert_eq!(interface.annotations, vec!["@VintfStability"]);
        assert_eq!(interface.methods[0].annotations, vec!["@nullable"]);
        assert_eq!(interface.methods[1].params[0].annotations, vec!["@utf8InCpp"]);
    }

    #[test]
    fn parses_annotation_arguments() {
        let file = parsed("@JavaDerive(equals=true, toString=true) interface I { }");
        let interface = file.interface("I").unwrap();
        assert_eq!(interface.annotations, vec!["@JavaDerive(equals=true,toString=true)"]);
    }

    #[test]
    fn parses_void_return_type() {
        let file = parsed("interface I { void ping(); }");
        assert_eq!(file.interface("I").unwrap().methods[0].return_type.name, "void");
    }

    #[test]
    fn parses_the_full_sample() {
        let file = parsed(SAMPLE);
        assert_eq!(file.package.as_deref(), Some("com.example.remote"));
        assert_eq!(file.imports.len(), 2);
        assert!(file.parcelable("Payload").is_some());
        let interface = file.interface("IRemoteService").unwrap();
        assert!(interface.oneway);
        assert_eq!(interface.extends, vec!["IBase", "android.os.IInterface"]);
        assert_eq!(interface.constants.len(), 2);
        assert_eq!(interface.methods.len(), 5);
        assert!(interface.method("add").is_some());
        assert!(interface.method("missing").is_none());
    }

    #[test]
    fn empty_file_is_valid() {
        let file = parsed("");
        assert!(file.declarations.is_empty());
        assert!(file.package.is_none());
    }

    #[test]
    fn resolves_imported_type() {
        let file = parsed("package a.b;\nimport c.d.Item;\ninterface I { void f(Item item); }");
        assert_eq!(file.resolve_type("Item").as_deref(), Some("c.d.Item"));
        assert_eq!(file.resolve_type("String").as_deref(), Some("String"));
    }

    #[test]
    fn resolves_same_package_type() {
        let file = parsed("package a.b;\nparcelable Foo;\ninterface I { }");
        assert_eq!(file.resolve_type("Foo").as_deref(), Some("a.b.Foo"));
        assert_eq!(file.resolve_type("Unknown"), None);
    }

    #[test]
    fn keeps_qualified_names() {
        let file = parsed("interface I { void f(com.example.Item item); }");
        let param = &file.interface("I").unwrap().methods[0].params[0];
        assert_eq!(param.ty.name, "com.example.Item");
        let empty = parsed("");
        assert_eq!(empty.resolve_type("com.example.Item").as_deref(), Some("com.example.Item"));
    }

    #[test]
    fn primitive_and_builtin_classification() {
        let int = AidlType::named("int");
        assert!(int.is_primitive());
        assert!(int.is_builtin());
        let list = AidlType {
            name: "List".to_string(),
            arguments: vec![AidlType::named("int")],
            dimensions: 0,
        };
        assert!(!list.is_primitive());
        assert!(!list.is_builtin());
        assert!(AidlType::named("IBinder").is_builtin());
        assert!(!AidlType::named("Payload").is_builtin());
    }

    #[test]
    fn type_display_round_trips() {
        let ty = AidlType {
            name: "Map".to_string(),
            arguments: vec![
                AidlType::named("String"),
                AidlType {
                    name: "List".to_string(),
                    arguments: vec![AidlType::named("Item")],
                    dimensions: 1,
                },
            ],
            dimensions: 0,
        };
        assert_eq!(ty.to_string(), "Map<String, List<Item>[]>");
    }

    #[test]
    fn method_signature_shows_directions() {
        let file =
            parsed("interface I { void push(in Item item, out int[] codes, inout List<Item> items); }");
        let signature = file.interface("I").unwrap().methods[0].signature();
        assert_eq!(
            signature,
            "void push(Item item, out int[] codes, inout List<Item> items)"
        );
    }

    #[test]
    fn rejects_missing_semicolon() {
        let error = parse("interface I { void f() }").unwrap_err();
        assert!(error.message.contains("';'"), "{}", error);
    }

    #[test]
    fn rejects_unclosed_interface() {
        let error = parse("interface I { void f();").unwrap_err();
        assert!(error.message.contains("unclosed interface"), "{}", error);
    }

    #[test]
    fn rejects_bad_parameter_list() {
        assert!(parse("interface I { void f(int a int b); }").is_err());
        assert!(parse("interface I { void f(int a,); }").is_ok());
        assert!(parse("interface I { void f(, int a); }").is_err());
    }

    #[test]
    fn rejects_unterminated_block_comment() {
        let error = parse("interface I { /* no end").unwrap_err();
        assert!(error.message.contains("comment"), "{}", error);
    }

    #[test]
    fn rejects_unterminated_string() {
        let error = parse("parcelable P cpp_header \"oops;").unwrap_err();
        assert!(error.message.contains("string"), "{}", error);
    }

    #[test]
    fn rejects_duplicate_package() {
        let error = parse("package a.b;\npackage c.d;").unwrap_err();
        assert!(error.message.contains("duplicate"), "{}", error);
    }

    #[test]
    fn rejects_unknown_declaration() {
        let error = parse("service Foo { }").unwrap_err();
        assert!(error.message.contains("expected"), "{}", error);
    }

    #[test]
    fn rejects_void_parameter() {
        let error = parse("interface I { void f(void x); }").unwrap_err();
        assert!(error.message.contains("void"), "{}", error);
    }

    #[test]
    fn error_reports_line_and_column() {
        let error = parse("interface I {\n    int f( ;\n}").unwrap_err();
        assert_eq!(error.line, 2);
        assert!(error.column > 1);
        assert!(error.to_string().starts_with("line 2, column "));
    }

    #[test]
    fn malformed_input_never_panics() {
        let garbage = [
            "",
            "{",
            "}",
            "interface",
            "interface X {",
            "interface X { void f(",
            "interface X { void f() = ; }",
            "interface X { const int = 1; }",
            "interface X { const int X = ; }",
            "parcelable;",
            "parcelable X cpp_header;",
            "package;",
            "import;",
            "enum E { A = }",
            "enum E { A = , }",
            "enum E {",
            "@",
            "@nullable",
            "\"unterminated",
            "/* unterminated",
            "'x",
            "interface X { void f(int[]); }",
            "interface X extends { }",
            "oneway parcelable P;",
            "interface X { oneway const int A = 1; }",
            "interface X { void f() } trailing",
            "\u{0}\u{1}\u{2}",
        ];
        for source in garbage {
            let _ = parse(source);
        }

        // Every prefix of a realistic file must also fail or parse cleanly.
        for end in 0..=SAMPLE.len() {
            if SAMPLE.is_char_boundary(end) {
                let _ = parse(&SAMPLE[..end]);
            }
        }
    }
}
