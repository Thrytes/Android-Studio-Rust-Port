//! Android data binding expressions (catalog RS-523).
//!
//! Data binding lets a layout XML file bind view attributes to variables
//! declared in its `<data>` section:
//!
//! ```xml
//! <layout xmlns:android="http://schemas.android.com/apk/res/android"
//!         xmlns:app="http://schemas.android.com/apk/res-auto">
//!     <data>
//!         <import type="com.example.model.User"/>
//!         <import type="android.view.View" alias="Ui"/>
//!         <variable name="user" type="User"/>
//!         <variable name="count" type="int"/>
//!     </data>
//!     <TextView
//!         android:text="@{user.name}"
//!         android:enabled="@{count > 0}"
//!         android:visibility="@{user.active ? Ui.VISIBLE : Ui.GONE}"/>
//!     <ImageView app:imageUrl="@{user.avatarUrl}"/>
//! </layout>
//! ```
//!
//! This module is the pure model behind that feature: it scans a layout,
//! parses every `@{...}` expression, resolves variables through the `<data>`
//! imports and checks the result against the attribute's setter - a built-in
//! `android:*` setter or a custom `@BindingAdapter`.
//!
//! # Layout format
//!
//! * `<import type="a.b.C"/>` makes `C` (or `alias`) resolve to `a.b.C`.
//! * `<variable name="user" type="User"/>` declares a binding variable. A
//!   type without a dot is looked up in the imports, then in the well-known
//!   names (`int`, `String`, `boolean`, ...); anything else is a class in the
//!   default package. A trailing `?` marks the type nullable.
//! * Any other element attribute of the form `name="@{expression}"` is a
//!   binding. `@={expression}` is a two-way binding.
//! * XML entities (`&amp;`, `&lt;`, `&#36;`, ...) are decoded before the
//!   expression is parsed, exactly as they are in a real layout file.
//!
//! Only whole-attribute bindings are modelled. A value that mixes text and
//! `@{...}` (for example `android:text="Hi @{user.name}"`) is reported as
//! [`IssueKind::UnsupportedEmbedded`].
//!
//! # Expression format
//!
//! Literals: integer (`42`, `0x1F`), long (`42L`), float (`1.5f`), double
//! (`1.5`, `1e3`), boolean (`true`), `null`, string (`"text"`, with Java
//! escapes including `\uXXXX`) and char (`'c'`).
//!
//! Operators, from loosest to tightest:
//!
//! | Level | Operators |
//! |---|---|
//! | 1 | `condition ? then : else` |
//! | 2 | `??` (right associative) |
//! | 3 | `\|\|` |
//! | 4 | `&&` |
//! | 5 | `==` `!=` |
//! | 6 | `<` `<=` `>` `>=` |
//! | 7 | `+` `-` |
//! | 8 | `*` `/` `%` |
//! | 9 | prefix `!` `-` `+` |
//! | 10 | postfix `.name` `?.name` `(args)` `[index]` |
//!
//! # Type checking
//!
//! [`Type`] models the Java/Kotlin value domain with a nullable flag.
//! [`TypeRegistry`] supplies the members and methods of the classes the
//! expressions touch, and [`SetterRegistry`] supplies the expected type of each
//! view attribute (the built-in `android:*` table plus adapters added by the
//! caller). [`Checker`] then ties it together: it reports unknown variables,
//! unknown members or methods, operand and setter type mismatches, and two-way
//! bindings whose expression is not assignable or whose attribute has no
//! inverse setter.
//!
//! Subtyping between named classes is resolved through the supertypes
//! registered in [`TypeRegistry`]; without a registration only exact class
//! matches and the implicit `Object` top type are known.

use std::collections::BTreeSet;
use std::fmt;

/// The value domain of a data binding expression.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TypeKind {
    /// `boolean`.
    Boolean,
    /// `int`.
    Int,
    /// `long`.
    Long,
    /// `float`.
    Float,
    /// `double`.
    Double,
    /// `char`.
    Char,
    /// `java.lang.String`; also used for `CharSequence` setters.
    String,
    /// `java.lang.Object`, the top reference type.
    Object,
    /// The `null` literal.
    Null,
    /// `void`, only ever a method return type.
    Void,
    /// A named class, interface or enum, stored by fully qualified name.
    Class(String),
}

impl TypeKind {
    /// Whether this is a primitive that cannot hold `null`.
    pub fn is_primitive(&self) -> bool {
        matches!(
            self,
            TypeKind::Boolean
                | TypeKind::Int
                | TypeKind::Long
                | TypeKind::Float
                | TypeKind::Double
                | TypeKind::Char
        )
    }
}

/// A value type: a [`TypeKind`] plus whether it may be `null`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Type {
    /// The underlying value domain.
    pub kind: TypeKind,
    /// True when the value may be `null`.
    pub nullable: bool,
}

impl Type {
    /// A type with the given kind and no nullability.
    pub fn of(kind: TypeKind) -> Type {
        Type {
            kind,
            nullable: false,
        }
    }

    /// `boolean`.
    pub fn boolean() -> Type {
        Type::of(TypeKind::Boolean)
    }

    /// `int`.
    pub fn int() -> Type {
        Type::of(TypeKind::Int)
    }

    /// `long`.
    pub fn long() -> Type {
        Type::of(TypeKind::Long)
    }

    /// `float`.
    pub fn float() -> Type {
        Type::of(TypeKind::Float)
    }

    /// `double`.
    pub fn double() -> Type {
        Type::of(TypeKind::Double)
    }

    /// `char`.
    pub fn char() -> Type {
        Type::of(TypeKind::Char)
    }

    /// `java.lang.String`.
    pub fn string() -> Type {
        Type::of(TypeKind::String)
    }

    /// `java.lang.Object`.
    pub fn object() -> Type {
        Type::of(TypeKind::Object)
    }

    /// The type of the `null` literal.
    pub fn null() -> Type {
        Type::of(TypeKind::Null)
    }

    /// `void`.
    pub fn void() -> Type {
        Type::of(TypeKind::Void)
    }

    /// A named class type such as `com.example.User`.
    pub fn custom(name: &str) -> Type {
        Type::of(TypeKind::Class(name.to_string()))
    }

    /// The same type, marked nullable.
    pub fn as_nullable(mut self) -> Type {
        self.nullable = true;
        self
    }

    /// Parse a type as written in a `<variable type="...">` attribute.
    ///
    /// Well-known primitive, boxed and Kotlin names map onto the core kinds;
    /// anything else becomes a [`TypeKind::Class`]. A trailing `?` marks the
    /// type nullable.
    pub fn from_written(written: &str) -> Type {
        let trimmed = written.trim();
        let (base, nullable) = match trimmed.strip_suffix('?') {
            Some(base) => (base.trim(), true),
            None => (trimmed, false),
        };
        let kind = match base {
            "boolean" | "Boolean" | "java.lang.Boolean" | "kotlin.Boolean" => TypeKind::Boolean,
            "int" | "Integer" | "java.lang.Integer" | "kotlin.Int" => TypeKind::Int,
            "long" | "Long" | "java.lang.Long" | "kotlin.Long" => TypeKind::Long,
            "float" | "Float" | "java.lang.Float" | "kotlin.Float" => TypeKind::Float,
            "double" | "Double" | "java.lang.Double" | "kotlin.Double" => TypeKind::Double,
            "char" | "Character" | "java.lang.Character" | "kotlin.Char" => TypeKind::Char,
            "String" | "java.lang.String" | "kotlin.String" | "CharSequence"
            | "java.lang.CharSequence" | "kotlin.CharSequence" => TypeKind::String,
            "Object" | "java.lang.Object" | "Any" | "kotlin.Any" => TypeKind::Object,
            "void" | "Void" | "Unit" | "kotlin.Unit" => TypeKind::Void,
            "null" => TypeKind::Null,
            other => TypeKind::Class(other.to_string()),
        };
        Type { kind, nullable }
    }

    /// Whether the value is a reference (can be `null`).
    pub fn is_reference(&self) -> bool {
        matches!(
            self.kind,
            TypeKind::String
                | TypeKind::Object
                | TypeKind::Class(_)
                | TypeKind::Null
                | TypeKind::Void
        )
    }

    /// Whether the kind is a primitive.
    pub fn is_primitive(&self) -> bool {
        self.kind.is_primitive()
    }

    /// Whether the kind participates in arithmetic promotion.
    pub fn is_numeric(&self) -> bool {
        numeric_rank(&self.kind).is_some()
    }

    /// Whether the value is the `null` literal.
    pub fn is_null(&self) -> bool {
        self.kind == TypeKind::Null
    }

    /// A display name such as `int`, `java.lang.String?` or `com.example.User`.
    pub fn name(&self) -> String {
        let base = match &self.kind {
            TypeKind::Boolean => "boolean".to_string(),
            TypeKind::Int => "int".to_string(),
            TypeKind::Long => "long".to_string(),
            TypeKind::Float => "float".to_string(),
            TypeKind::Double => "double".to_string(),
            TypeKind::Char => "char".to_string(),
            TypeKind::String => "String".to_string(),
            TypeKind::Object => "Object".to_string(),
            TypeKind::Null => "null".to_string(),
            TypeKind::Void => "void".to_string(),
            TypeKind::Class(name) => name.clone(),
        };
        if self.nullable {
            format!("{base}?")
        } else {
            base
        }
    }

    /// Whether a value of this type can be passed where `target` is expected.
    ///
    /// Structural rules only: exact kinds, numeric widening, `char` to `int`,
    /// `null` to references, everything reference-like to `Object`. Nominal
    /// subtyping between classes needs [`TypeRegistry::is_assignable`].
    pub fn assignable_to(&self, target: &Type) -> bool {
        if self.kind == target.kind {
            // A nullable primitive would have to be unboxed; that can throw.
            return !(self.nullable && target.kind.is_primitive());
        }
        match (&self.kind, &target.kind) {
            (TypeKind::Null, _) => target.nullable || target.is_reference(),
            (_, TypeKind::Object) => self.is_reference(),
            (TypeKind::Int, TypeKind::Long | TypeKind::Float | TypeKind::Double) => true,
            (TypeKind::Long, TypeKind::Float | TypeKind::Double) => true,
            (TypeKind::Float, TypeKind::Double) => true,
            (TypeKind::Char, TypeKind::Int) => true,
            _ => false,
        }
    }

    /// The common type of two branches, or `None` when they are unrelated.
    ///
    /// Used for the ternary operator and `??`: identical kinds keep the
    /// nullability of either side, `null` unifies with anything, numeric
    /// kinds widen, and two unrelated references become `Object`.
    pub fn unify(&self, other: &Type) -> Option<Type> {
        if self.kind == other.kind {
            return Some(Type {
                kind: self.kind.clone(),
                nullable: self.nullable || other.nullable,
            });
        }
        match (&self.kind, &other.kind) {
            (TypeKind::Null, _) => return Some(other.clone().as_nullable()),
            (_, TypeKind::Null) => return Some(self.clone().as_nullable()),
            _ => {}
        }
        if let (Some(left), Some(right)) = (numeric_rank(&self.kind), numeric_rank(&other.kind)) {
            let kind = if left >= right {
                self.kind.clone()
            } else {
                other.kind.clone()
            };
            return Some(Type {
                kind,
                nullable: self.nullable || other.nullable,
            });
        }
        if self.assignable_to(other) {
            return Some(other.clone());
        }
        if other.assignable_to(self) {
            return Some(self.clone());
        }
        if self.is_reference() && other.is_reference() {
            return Some(Type {
                kind: TypeKind::Object,
                nullable: self.nullable || other.nullable,
            });
        }
        None
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name())
    }
}

fn numeric_rank(kind: &TypeKind) -> Option<u8> {
    match kind {
        TypeKind::Int => Some(1),
        TypeKind::Long => Some(2),
        TypeKind::Float => Some(3),
        TypeKind::Double => Some(4),
        _ => None,
    }
}

/// A literal value in an expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Literal {
    /// `42`.
    Int(i64),
    /// `42L`.
    Long(i64),
    /// `1.5f`.
    Float(f64),
    /// `1.5`.
    Double(f64),
    /// `true`.
    Bool(bool),
    /// `'c'`.
    Char(char),
    /// `"text"`.
    Str(String),
    /// `null`.
    Null,
}

impl Literal {
    /// The type of the literal.
    pub fn ty(&self) -> Type {
        match self {
            Literal::Int(_) => Type::int(),
            Literal::Long(_) => Type::long(),
            Literal::Float(_) => Type::float(),
            Literal::Double(_) => Type::double(),
            Literal::Bool(_) => Type::boolean(),
            Literal::Char(_) => Type::char(),
            Literal::Str(_) => Type::string(),
            Literal::Null => Type::null(),
        }
    }

    /// Render the literal back to source-like text.
    pub fn describe(&self) -> String {
        match self {
            Literal::Int(value) => value.to_string(),
            Literal::Long(value) => format!("{value}L"),
            Literal::Float(value) => format!("{value}f"),
            Literal::Double(value) => value.to_string(),
            Literal::Bool(value) => value.to_string(),
            Literal::Char(value) => format!("'{value}'"),
            Literal::Str(value) => format!("{value:?}"),
            Literal::Null => "null".to_string(),
        }
    }
}

/// A prefix operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    /// `!`.
    Not,
    /// `-`.
    Negate,
    /// `+`.
    Plus,
}

impl UnaryOp {
    /// The source symbol.
    pub fn symbol(&self) -> &'static str {
        match self {
            UnaryOp::Not => "!",
            UnaryOp::Negate => "-",
            UnaryOp::Plus => "+",
        }
    }
}

/// A binary operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    /// `+`.
    Add,
    /// `-`.
    Sub,
    /// `*`.
    Mul,
    /// `/`.
    Div,
    /// `%`.
    Rem,
    /// `==`.
    Eq,
    /// `!=`.
    Ne,
    /// `<`.
    Lt,
    /// `<=`.
    Le,
    /// `>`.
    Gt,
    /// `>=`.
    Ge,
    /// `&&`.
    And,
    /// `||`.
    Or,
    /// `??`.
    Coalesce,
}

impl BinaryOp {
    /// The source symbol.
    pub fn symbol(&self) -> &'static str {
        match self {
            BinaryOp::Add => "+",
            BinaryOp::Sub => "-",
            BinaryOp::Mul => "*",
            BinaryOp::Div => "/",
            BinaryOp::Rem => "%",
            BinaryOp::Eq => "==",
            BinaryOp::Ne => "!=",
            BinaryOp::Lt => "<",
            BinaryOp::Le => "<=",
            BinaryOp::Gt => ">",
            BinaryOp::Ge => ">=",
            BinaryOp::And => "&&",
            BinaryOp::Or => "||",
            BinaryOp::Coalesce => "??",
        }
    }
}

/// A parsed data binding expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    /// A literal value.
    Literal(Literal),
    /// A variable, import alias or class name.
    Var(String),
    /// `receiver.name` or `receiver?.name`.
    Member {
        /// The expression the member is read from.
        receiver: Box<Expr>,
        /// The field or constant name.
        name: String,
        /// True for `?.`.
        safe: bool,
    },
    /// `callee(args)`; a method call when `callee` is a [`Expr::Member`].
    Call {
        /// The member (or constructor name) being called.
        callee: Box<Expr>,
        /// The argument expressions.
        args: Vec<Expr>,
    },
    /// `receiver[index]`.
    Index {
        /// The indexed expression.
        receiver: Box<Expr>,
        /// The index expression.
        index: Box<Expr>,
    },
    /// A prefix operation.
    Unary {
        /// The operator.
        op: UnaryOp,
        /// Its operand.
        operand: Box<Expr>,
    },
    /// A binary operation.
    Binary {
        /// The operator.
        op: BinaryOp,
        /// Left operand.
        left: Box<Expr>,
        /// Right operand.
        right: Box<Expr>,
    },
    /// `condition ? then_expr : else_expr`.
    Ternary {
        /// The condition.
        condition: Box<Expr>,
        /// Value when the condition is true.
        then_expr: Box<Expr>,
        /// Value when the condition is false.
        else_expr: Box<Expr>,
    },
    /// A parenthesized expression.
    Group(Box<Expr>),
}

impl Expr {
    /// Parse one expression.
    pub fn parse(source: &str) -> Result<Expr, ParseError> {
        let tokens = lex(source)?;
        let mut parser = Parser { tokens, pos: 0 };
        parser.parse()
    }

    /// Whether the expression denotes a location that can be written to.
    ///
    /// Two-way bindings need an lvalue: a variable or a non-safe member/index
    /// chain rooted in one.
    pub fn is_assignable(&self) -> bool {
        match self {
            Expr::Var(_) => true,
            Expr::Member {
                receiver, safe, ..
            } => !*safe && receiver.is_assignable(),
            Expr::Index { receiver, .. } => receiver.is_assignable(),
            Expr::Group(inner) => inner.is_assignable(),
            _ => false,
        }
    }

    /// Render the expression back to source-like text.
    pub fn describe(&self) -> String {
        match self {
            Expr::Literal(literal) => literal.describe(),
            Expr::Var(name) => name.clone(),
            Expr::Member {
                receiver,
                name,
                safe,
            } => format!(
                "{}{}{}",
                receiver.describe(),
                if *safe { "?." } else { "." },
                name
            ),
            Expr::Call { callee, args } => {
                let args: Vec<String> = args.iter().map(Expr::describe).collect();
                format!("{}({})", callee.describe(), args.join(", "))
            }
            Expr::Index { receiver, index } => {
                format!("{}[{}]", receiver.describe(), index.describe())
            }
            Expr::Unary { op, operand } => format!("{}{}", op.symbol(), operand.describe()),
            Expr::Binary { op, left, right } => {
                format!("{} {} {}", left.describe(), op.symbol(), right.describe())
            }
            Expr::Ternary {
                condition,
                then_expr,
                else_expr,
            } => format!(
                "{} ? {} : {}",
                condition.describe(),
                then_expr.describe(),
                else_expr.describe()
            ),
            Expr::Group(inner) => format!("({})", inner.describe()),
        }
    }
}

/// Parse one data binding expression.
pub fn parse_expression(source: &str) -> Result<Expr, ParseError> {
    Expr::parse(source)
}

/// A syntax error with the character offset where it was detected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    /// What went wrong.
    pub message: String,
    /// Zero-based character offset into the expression.
    pub offset: usize,
}

impl ParseError {
    /// Build an error.
    pub fn new(message: impl Into<String>, offset: usize) -> ParseError {
        ParseError {
            message: message.into(),
            offset,
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at offset {}", self.message, self.offset)
    }
}

impl std::error::Error for ParseError {}

// ---------------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum TokenKind {
    Ident(String),
    Int(i64),
    Long(i64),
    Float(f64),
    Double(f64),
    Str(String),
    Char(char),
    Bool(bool),
    Null,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Dot,
    SafeDot,
    Question,
    Colon,
    QuestionQuestion,
    Not,
    Minus,
    Plus,
    Star,
    Slash,
    Percent,
    Lt,
    Le,
    Gt,
    Ge,
    EqEq,
    NotEq,
    AndAnd,
    OrOr,
    Eof,
}

impl TokenKind {
    fn symbol(&self) -> &'static str {
        match self {
            TokenKind::LParen => "(",
            TokenKind::RParen => ")",
            TokenKind::LBracket => "[",
            TokenKind::RBracket => "]",
            TokenKind::Comma => ",",
            TokenKind::Dot => ".",
            TokenKind::SafeDot => "?.",
            TokenKind::Question => "?",
            TokenKind::Colon => ":",
            TokenKind::QuestionQuestion => "??",
            TokenKind::Not => "!",
            TokenKind::Minus => "-",
            TokenKind::Plus => "+",
            TokenKind::Star => "*",
            TokenKind::Slash => "/",
            TokenKind::Percent => "%",
            TokenKind::Lt => "<",
            TokenKind::Le => "<=",
            TokenKind::Gt => ">",
            TokenKind::Ge => ">=",
            TokenKind::EqEq => "==",
            TokenKind::NotEq => "!=",
            TokenKind::AndAnd => "&&",
            TokenKind::OrOr => "||",
            _ => "",
        }
    }

    fn describe(&self) -> String {
        match self {
            TokenKind::Ident(name) => format!("identifier `{name}`"),
            TokenKind::Int(value) => format!("integer `{value}`"),
            TokenKind::Long(value) => format!("long `{value}L`"),
            TokenKind::Float(value) => format!("float `{value}f`"),
            TokenKind::Double(value) => format!("double `{value}`"),
            TokenKind::Str(value) => format!("string {value:?}"),
            TokenKind::Char(value) => format!("char {value:?}"),
            TokenKind::Bool(value) => format!("`{value}`"),
            TokenKind::Null => "`null`".to_string(),
            TokenKind::Eof => "end of expression".to_string(),
            other => format!("`{}`", other.symbol()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Token {
    kind: TokenKind,
    offset: usize,
}

fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch == '$' || ch.is_alphabetic()
}

fn is_ident_continue(ch: char) -> bool {
    ch == '_' || ch == '$' || ch.is_alphanumeric()
}

fn lex(source: &str) -> Result<Vec<Token>, ParseError> {
    let chars: Vec<(usize, char)> = source.char_indices().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let (offset, ch) = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        let simple = match ch {
            '(' => Some(TokenKind::LParen),
            ')' => Some(TokenKind::RParen),
            '[' => Some(TokenKind::LBracket),
            ']' => Some(TokenKind::RBracket),
            ',' => Some(TokenKind::Comma),
            ':' => Some(TokenKind::Colon),
            '+' => Some(TokenKind::Plus),
            '-' => Some(TokenKind::Minus),
            '*' => Some(TokenKind::Star),
            '/' => Some(TokenKind::Slash),
            '%' => Some(TokenKind::Percent),
            _ => None,
        };
        if let Some(kind) = simple {
            tokens.push(Token { kind, offset });
            i += 1;
            continue;
        }
        let next = chars.get(i + 1).map(|(_, ch)| *ch);
        match ch {
            '.' => {
                tokens.push(Token {
                    kind: TokenKind::Dot,
                    offset,
                });
                i += 1;
            }
            '?' => {
                let kind = match next {
                    Some('.') => {
                        i += 2;
                        TokenKind::SafeDot
                    }
                    Some('?') => {
                        i += 2;
                        TokenKind::QuestionQuestion
                    }
                    _ => {
                        i += 1;
                        TokenKind::Question
                    }
                };
                tokens.push(Token { kind, offset });
            }
            '&' => {
                if next == Some('&') {
                    tokens.push(Token {
                        kind: TokenKind::AndAnd,
                        offset,
                    });
                    i += 2;
                } else {
                    return Err(ParseError::new("expected `&&`", offset));
                }
            }
            '|' => {
                if next == Some('|') {
                    tokens.push(Token {
                        kind: TokenKind::OrOr,
                        offset,
                    });
                    i += 2;
                } else {
                    return Err(ParseError::new("expected `||`", offset));
                }
            }
            '=' => {
                if next == Some('=') {
                    tokens.push(Token {
                        kind: TokenKind::EqEq,
                        offset,
                    });
                    i += 2;
                } else {
                    return Err(ParseError::new(
                        "assignment is not part of an expression",
                        offset,
                    ));
                }
            }
            '!' => {
                let kind = if next == Some('=') {
                    i += 2;
                    TokenKind::NotEq
                } else {
                    i += 1;
                    TokenKind::Not
                };
                tokens.push(Token { kind, offset });
            }
            '<' => {
                let kind = if next == Some('=') {
                    i += 2;
                    TokenKind::Le
                } else {
                    i += 1;
                    TokenKind::Lt
                };
                tokens.push(Token { kind, offset });
            }
            '>' => {
                let kind = if next == Some('=') {
                    i += 2;
                    TokenKind::Ge
                } else {
                    i += 1;
                    TokenKind::Gt
                };
                tokens.push(Token { kind, offset });
            }
            '"' => {
                let (kind, next_index) = lex_string(&chars, i, offset)?;
                tokens.push(Token { kind, offset });
                i = next_index;
            }
            '\'' => {
                let (kind, next_index) = lex_char(&chars, i, offset)?;
                tokens.push(Token { kind, offset });
                i = next_index;
            }
            ch if ch.is_ascii_digit() => {
                let (kind, next_index) = lex_number(&chars, i, offset)?;
                tokens.push(Token { kind, offset });
                i = next_index;
            }
            ch if is_ident_start(ch) => {
                let start = i;
                i += 1;
                while i < chars.len() && is_ident_continue(chars[i].1) {
                    i += 1;
                }
                let text: String = chars[start..i].iter().map(|(_, ch)| *ch).collect();
                let kind = match text.as_str() {
                    "true" => TokenKind::Bool(true),
                    "false" => TokenKind::Bool(false),
                    "null" => TokenKind::Null,
                    _ => TokenKind::Ident(text),
                };
                tokens.push(Token { kind, offset });
            }
            other => {
                return Err(ParseError::new(
                    format!("unexpected character `{other}`"),
                    offset,
                ))
            }
        }
    }
    tokens.push(Token {
        kind: TokenKind::Eof,
        offset: source.len(),
    });
    Ok(tokens)
}

fn lex_string(
    chars: &[(usize, char)],
    start: usize,
    offset: usize,
) -> Result<(TokenKind, usize), ParseError> {
    let mut i = start + 1;
    let mut out = String::new();
    while i < chars.len() {
        let ch = chars[i].1;
        if ch == '"' {
            return Ok((TokenKind::Str(out), i + 1));
        }
        if ch == '\\' {
            i += 1;
            if i >= chars.len() {
                break;
            }
            let escape = chars[i].1;
            if escape == 'u' {
                i += 1;
                let mut code = 0u32;
                let mut digits = 0;
                while digits < 4 && i < chars.len() {
                    match chars[i].1.to_digit(16) {
                        Some(digit) => {
                            code = code * 16 + digit;
                            i += 1;
                            digits += 1;
                        }
                        None => break,
                    }
                }
                if digits == 4 {
                    if let Some(decoded) = char::from_u32(code) {
                        out.push(decoded);
                    }
                }
                continue;
            }
            out.push(match escape {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                'b' => '\u{8}',
                'f' => '\u{c}',
                '0' => '\0',
                other => other,
            });
            i += 1;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    Err(ParseError::new("unterminated string literal", offset))
}

fn lex_char(
    chars: &[(usize, char)],
    start: usize,
    offset: usize,
) -> Result<(TokenKind, usize), ParseError> {
    let mut i = start + 1;
    if i >= chars.len() {
        return Err(ParseError::new("unterminated character literal", offset));
    }
    let mut value = chars[i].1;
    if value == '\\' {
        i += 1;
        if i >= chars.len() {
            return Err(ParseError::new("unterminated character literal", offset));
        }
        value = match chars[i].1 {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            '0' => '\0',
            other => other,
        };
    }
    i += 1;
    if i < chars.len() && chars[i].1 == '\'' {
        Ok((TokenKind::Char(value), i + 1))
    } else {
        Err(ParseError::new("unterminated character literal", offset))
    }
}

fn lex_number(
    chars: &[(usize, char)],
    start: usize,
    offset: usize,
) -> Result<(TokenKind, usize), ParseError> {
    let mut i = start;
    if chars[i].1 == '0' && matches!(chars.get(i + 1).map(|(_, ch)| *ch), Some('x' | 'X')) {
        i += 2;
        let digits_start = i;
        while i < chars.len() && chars[i].1.is_ascii_hexdigit() {
            i += 1;
        }
        let digits: String = chars[digits_start..i].iter().map(|(_, ch)| *ch).collect();
        let value = i64::from_str_radix(&digits, 16)
            .map_err(|_| ParseError::new("integer literal out of range", offset))?;
        return Ok((TokenKind::Int(value), i));
    }
    while i < chars.len() && chars[i].1.is_ascii_digit() {
        i += 1;
    }
    let mut is_float = false;
    if i + 1 < chars.len() && chars[i].1 == '.' && chars[i + 1].1.is_ascii_digit() {
        is_float = true;
        i += 1;
        while i < chars.len() && chars[i].1.is_ascii_digit() {
            i += 1;
        }
    }
    if i < chars.len() && matches!(chars[i].1, 'e' | 'E') {
        let mut probe = i + 1;
        if probe < chars.len() && matches!(chars[probe].1, '+' | '-') {
            probe += 1;
        }
        if probe < chars.len() && chars[probe].1.is_ascii_digit() {
            is_float = true;
            i = probe;
            while i < chars.len() && chars[i].1.is_ascii_digit() {
                i += 1;
            }
        }
    }
    let text: String = chars[start..i].iter().map(|(_, ch)| *ch).collect();
    let suffix = chars.get(i).map(|(_, ch)| *ch);
    match suffix {
        Some('L' | 'l') => {
            let value = text
                .parse::<i64>()
                .map_err(|_| ParseError::new("integer literal out of range", offset))?;
            Ok((TokenKind::Long(value), i + 1))
        }
        Some('f' | 'F') => {
            let value = text
                .parse::<f64>()
                .map_err(|_| ParseError::new("invalid float literal", offset))?;
            Ok((TokenKind::Float(value), i + 1))
        }
        Some('d' | 'D') => {
            let value = text
                .parse::<f64>()
                .map_err(|_| ParseError::new("invalid double literal", offset))?;
            Ok((TokenKind::Double(value), i + 1))
        }
        _ if is_float => {
            let value = text
                .parse::<f64>()
                .map_err(|_| ParseError::new("invalid double literal", offset))?;
            Ok((TokenKind::Double(value), i))
        }
        _ => {
            let value = text
                .parse::<i64>()
                .map_err(|_| ParseError::new("integer literal out of range", offset))?;
            Ok((TokenKind::Int(value), i))
        }
    }
}

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> &TokenKind {
        &self.tokens[self.pos].kind
    }

    fn offset(&self) -> usize {
        self.tokens[self.pos].offset
    }

    fn advance(&mut self) -> TokenKind {
        let kind = self.tokens[self.pos].kind.clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        kind
    }

    fn eat(&mut self, expected: &TokenKind) -> bool {
        if self.peek() == expected {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, expected: &TokenKind) -> Result<(), ParseError> {
        if self.eat(expected) {
            Ok(())
        } else {
            Err(ParseError::new(
                format!(
                    "expected `{}`, found {}",
                    expected.symbol(),
                    self.peek().describe()
                ),
                self.offset(),
            ))
        }
    }

    fn parse(&mut self) -> Result<Expr, ParseError> {
        let expr = self.ternary()?;
        if !matches!(self.peek(), TokenKind::Eof) {
            return Err(ParseError::new(
                format!("unexpected {}", self.peek().describe()),
                self.offset(),
            ));
        }
        Ok(expr)
    }

    fn ternary(&mut self) -> Result<Expr, ParseError> {
        let condition = self.coalesce()?;
        if self.eat(&TokenKind::Question) {
            let then_expr = self.ternary()?;
            self.expect(&TokenKind::Colon)?;
            let else_expr = self.ternary()?;
            Ok(Expr::Ternary {
                condition: Box::new(condition),
                then_expr: Box::new(then_expr),
                else_expr: Box::new(else_expr),
            })
        } else {
            Ok(condition)
        }
    }

    fn coalesce(&mut self) -> Result<Expr, ParseError> {
        let left = self.or()?;
        if self.eat(&TokenKind::QuestionQuestion) {
            let right = self.coalesce()?;
            Ok(Expr::Binary {
                op: BinaryOp::Coalesce,
                left: Box::new(left),
                right: Box::new(right),
            })
        } else {
            Ok(left)
        }
    }

    fn or(&mut self) -> Result<Expr, ParseError> {
        let mut expr = self.and()?;
        while self.eat(&TokenKind::OrOr) {
            let right = self.and()?;
            expr = Expr::Binary {
                op: BinaryOp::Or,
                left: Box::new(expr),
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    fn and(&mut self) -> Result<Expr, ParseError> {
        let mut expr = self.equality()?;
        while self.eat(&TokenKind::AndAnd) {
            let right = self.equality()?;
            expr = Expr::Binary {
                op: BinaryOp::And,
                left: Box::new(expr),
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    fn equality(&mut self) -> Result<Expr, ParseError> {
        let mut expr = self.relational()?;
        loop {
            let op = match self.peek() {
                TokenKind::EqEq => BinaryOp::Eq,
                TokenKind::NotEq => BinaryOp::Ne,
                _ => break,
            };
            self.advance();
            let right = self.relational()?;
            expr = Expr::Binary {
                op,
                left: Box::new(expr),
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    fn relational(&mut self) -> Result<Expr, ParseError> {
        let mut expr = self.additive()?;
        loop {
            let op = match self.peek() {
                TokenKind::Lt => BinaryOp::Lt,
                TokenKind::Le => BinaryOp::Le,
                TokenKind::Gt => BinaryOp::Gt,
                TokenKind::Ge => BinaryOp::Ge,
                _ => break,
            };
            self.advance();
            let right = self.additive()?;
            expr = Expr::Binary {
                op,
                left: Box::new(expr),
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    fn additive(&mut self) -> Result<Expr, ParseError> {
        let mut expr = self.multiplicative()?;
        loop {
            let op = match self.peek() {
                TokenKind::Plus => BinaryOp::Add,
                TokenKind::Minus => BinaryOp::Sub,
                _ => break,
            };
            self.advance();
            let right = self.multiplicative()?;
            expr = Expr::Binary {
                op,
                left: Box::new(expr),
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    fn multiplicative(&mut self) -> Result<Expr, ParseError> {
        let mut expr = self.unary()?;
        loop {
            let op = match self.peek() {
                TokenKind::Star => BinaryOp::Mul,
                TokenKind::Slash => BinaryOp::Div,
                TokenKind::Percent => BinaryOp::Rem,
                _ => break,
            };
            self.advance();
            let right = self.unary()?;
            expr = Expr::Binary {
                op,
                left: Box::new(expr),
                right: Box::new(right),
            };
        }
        Ok(expr)
    }

    fn unary(&mut self) -> Result<Expr, ParseError> {
        let op = match self.peek() {
            TokenKind::Not => Some(UnaryOp::Not),
            TokenKind::Minus => Some(UnaryOp::Negate),
            TokenKind::Plus => Some(UnaryOp::Plus),
            _ => None,
        };
        if let Some(op) = op {
            self.advance();
            let operand = self.unary()?;
            Ok(Expr::Unary {
                op,
                operand: Box::new(operand),
            })
        } else {
            self.postfix()
        }
    }

    fn postfix(&mut self) -> Result<Expr, ParseError> {
        let mut expr = self.primary()?;
        loop {
            match self.peek().clone() {
                TokenKind::Dot => {
                    self.advance();
                    let name = self.identifier()?;
                    expr = Expr::Member {
                        receiver: Box::new(expr),
                        name,
                        safe: false,
                    };
                }
                TokenKind::SafeDot => {
                    self.advance();
                    let name = self.identifier()?;
                    expr = Expr::Member {
                        receiver: Box::new(expr),
                        name,
                        safe: true,
                    };
                }
                TokenKind::LParen => {
                    self.advance();
                    let args = self.arguments()?;
                    expr = Expr::Call {
                        callee: Box::new(expr),
                        args,
                    };
                }
                TokenKind::LBracket => {
                    self.advance();
                    let index = self.ternary()?;
                    self.expect(&TokenKind::RBracket)?;
                    expr = Expr::Index {
                        receiver: Box::new(expr),
                        index: Box::new(index),
                    };
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    fn identifier(&mut self) -> Result<String, ParseError> {
        match self.peek().clone() {
            TokenKind::Ident(name) => {
                self.advance();
                Ok(name)
            }
            other => Err(ParseError::new(
                format!("expected identifier, found {}", other.describe()),
                self.offset(),
            )),
        }
    }

    fn arguments(&mut self) -> Result<Vec<Expr>, ParseError> {
        let mut args = Vec::new();
        if self.eat(&TokenKind::RParen) {
            return Ok(args);
        }
        loop {
            args.push(self.ternary()?);
            if self.eat(&TokenKind::Comma) {
                continue;
            }
            self.expect(&TokenKind::RParen)?;
            return Ok(args);
        }
    }

    fn primary(&mut self) -> Result<Expr, ParseError> {
        let offset = self.offset();
        let token = self.advance();
        match token {
            TokenKind::Ident(name) => Ok(Expr::Var(name)),
            TokenKind::Int(value) => Ok(Expr::Literal(Literal::Int(value))),
            TokenKind::Long(value) => Ok(Expr::Literal(Literal::Long(value))),
            TokenKind::Float(value) => Ok(Expr::Literal(Literal::Float(value))),
            TokenKind::Double(value) => Ok(Expr::Literal(Literal::Double(value))),
            TokenKind::Str(value) => Ok(Expr::Literal(Literal::Str(value))),
            TokenKind::Char(value) => Ok(Expr::Literal(Literal::Char(value))),
            TokenKind::Bool(value) => Ok(Expr::Literal(Literal::Bool(value))),
            TokenKind::Null => Ok(Expr::Literal(Literal::Null)),
            TokenKind::LParen => {
                let expr = self.ternary()?;
                self.expect(&TokenKind::RParen)?;
                Ok(Expr::Group(Box::new(expr)))
            }
            other => Err(ParseError::new(
                format!("expected an expression, found {}", other.describe()),
                offset,
            )),
        }
    }
}

// ---------------------------------------------------------------------------
// Issues
// ---------------------------------------------------------------------------

/// What went wrong while parsing or checking a binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IssueKind {
    /// The expression did not parse.
    Parse(ParseError),
    /// `@{}` with nothing inside.
    EmptyExpression,
    /// Text mixed with an expression in one attribute.
    UnsupportedEmbedded(String),
    /// An `<import>` or `<variable>` tag is missing data.
    MalformedDataTag(String),
    /// The same variable name is declared twice.
    DuplicateVariable(String),
    /// The variable was never declared.
    UnknownVariable(String),
    /// The class has no such field or constant.
    UnknownMember {
        /// The class searched.
        class: String,
        /// The missing member.
        member: String,
    },
    /// The class has no method with that name and arity.
    UnknownMethod {
        /// The class searched.
        class: String,
        /// The missing method.
        method: String,
        /// Number of arguments supplied.
        argc: usize,
    },
    /// No setter is registered for the attribute.
    UnknownAttribute(String),
    /// The value is not an array, list or string.
    NotIndexable(String),
    /// An operator was applied to an unsupported type.
    InvalidOperand {
        /// The operator symbol.
        operator: String,
        /// The offending type.
        found: Type,
    },
    /// A value was passed where an incompatible type is expected.
    TypeMismatch {
        /// What the context needs.
        expected: Type,
        /// What the expression produces.
        found: Type,
    },
    /// A two-way binding target cannot be written.
    NotAssignable(String),
    /// The attribute has no inverse (getter) setter.
    TwoWayNotSupported(String),
}

/// One problem found in a layout, located by line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    /// One-based line in the layout source.
    pub line: usize,
    /// The attribute or data tag involved, when there is one.
    pub attribute: Option<String>,
    /// What went wrong.
    pub kind: IssueKind,
}

impl Issue {
    /// An issue without an attribute.
    pub fn new(line: usize, kind: IssueKind) -> Issue {
        Issue {
            line,
            attribute: None,
            kind,
        }
    }

    /// An issue attached to an attribute.
    pub fn on(line: usize, attribute: &str, kind: IssueKind) -> Issue {
        Issue {
            line,
            attribute: Some(attribute.to_string()),
            kind,
        }
    }

    /// A one-line human description.
    pub fn message(&self) -> String {
        match &self.kind {
            IssueKind::Parse(error) => error.to_string(),
            IssueKind::EmptyExpression => "empty binding expression".to_string(),
            IssueKind::UnsupportedEmbedded(text) => {
                format!("only a whole-attribute binding is supported, found `{text}`")
            }
            IssueKind::MalformedDataTag(reason) => format!("malformed <data> entry: {reason}"),
            IssueKind::DuplicateVariable(name) => {
                format!("variable `{name}` is declared more than once")
            }
            IssueKind::UnknownVariable(name) => format!("unknown variable `{name}`"),
            IssueKind::UnknownMember { class, member } => {
                format!("`{class}` has no member `{member}`")
            }
            IssueKind::UnknownMethod {
                class,
                method,
                argc,
            } => format!("`{class}` has no method `{method}` taking {argc} argument(s)"),
            IssueKind::UnknownAttribute(name) => format!("no setter is known for attribute `{name}`"),
            IssueKind::NotIndexable(ty) => format!("`{ty}` cannot be indexed"),
            IssueKind::InvalidOperand { operator, found } => {
                format!("operator `{operator}` cannot be applied to `{}`", found.name())
            }
            IssueKind::TypeMismatch { expected, found } => {
                format!("expected `{}`, found `{}`", expected.name(), found.name())
            }
            IssueKind::NotAssignable(expr) => format!("`{expr}` is not an assignable expression"),
            IssueKind::TwoWayNotSupported(attribute) => {
                format!("`{attribute}` does not support two-way binding")
            }
        }
    }
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.attribute {
            Some(attribute) => write!(f, "line {}: {}: {}", self.line, attribute, self.message()),
            None => write!(f, "line {}: {}", self.line, self.message()),
        }
    }
}

// ---------------------------------------------------------------------------
// Layout scanning
// ---------------------------------------------------------------------------

/// One `<import>` of the `<data>` section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    /// Short name used in expressions.
    pub alias: String,
    /// Fully qualified type name.
    pub qualified: String,
    /// One-based line in the layout.
    pub line: usize,
}

/// One `<variable>` of the `<data>` section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variable {
    /// Name used in expressions.
    pub name: String,
    /// Type exactly as written in the attribute.
    pub written_type: String,
    /// Type resolved through the imports.
    pub ty: Type,
    /// One-based line in the layout.
    pub line: usize,
}

/// One bound view attribute.
#[derive(Clone, Debug, PartialEq)]
pub struct BoundAttribute {
    /// Attribute name including its namespace prefix, e.g. `android:text`.
    pub attribute: String,
    /// Enclosing view tag, e.g. `TextView`.
    pub view: Option<String>,
    /// The expression between `@{` and `}`.
    pub expression: String,
    /// True for `@={...}`.
    pub two_way: bool,
    /// One-based line in the layout.
    pub line: usize,
}

impl BoundAttribute {
    /// Whether this is a two-way binding.
    pub fn is_two_way(&self) -> bool {
        self.two_way
    }
}

/// The parsed model of one layout file.
#[derive(Clone, Debug, Default)]
pub struct BindingFile {
    /// `<import>` entries in document order.
    pub imports: Vec<Import>,
    /// `<variable>` entries in document order.
    pub variables: Vec<Variable>,
    /// Bound attributes in document order.
    pub bindings: Vec<BoundAttribute>,
    /// Problems found while scanning, before type checking.
    pub issues: Vec<Issue>,
}

impl BindingFile {
    /// Scan a layout source.
    pub fn parse(source: &str) -> BindingFile {
        let tags = scan_tags(source);
        let mut imports: Vec<Import> = Vec::new();
        let mut variables: Vec<Variable> = Vec::new();
        let mut bindings: Vec<BoundAttribute> = Vec::new();
        let mut issues: Vec<Issue> = Vec::new();

        for tag in &tags {
            match tag.name.as_str() {
                "import" => match attr(tag, "type") {
                    Some(qualified) => {
                        let alias = attr(tag, "alias")
                            .map(|alias| alias.to_string())
                            .unwrap_or_else(|| simple_name(qualified).to_string());
                        imports.push(Import {
                            alias,
                            qualified: qualified.to_string(),
                            line: tag.line,
                        });
                    }
                    None => issues.push(Issue::new(
                        tag.line,
                        IssueKind::MalformedDataTag("<import> needs a type attribute".to_string()),
                    )),
                },
                "variable" => match (attr(tag, "name"), attr(tag, "type")) {
                    (Some(name), Some(written)) => {
                        if variables.iter().any(|variable| variable.name == name) {
                            issues.push(Issue::on(
                                tag.line,
                                &format!("variable {name}"),
                                IssueKind::DuplicateVariable(name.to_string()),
                            ));
                        }
                        variables.push(Variable {
                            name: name.to_string(),
                            written_type: written.to_string(),
                            ty: Type::object(),
                            line: tag.line,
                        });
                    }
                    _ => issues.push(Issue::new(
                        tag.line,
                        IssueKind::MalformedDataTag(
                            "<variable> needs name and type attributes".to_string(),
                        ),
                    )),
                },
                _ => {
                    for (name, value, line) in &tag.attrs {
                        if let Some(binding) =
                            binding_from_attribute(tag, name, value, *line, &mut issues)
                        {
                            bindings.push(binding);
                        }
                    }
                }
            }
        }

        let mut file = BindingFile {
            imports,
            variables,
            bindings,
            issues,
        };
        let resolved: Vec<Type> = file
            .variables
            .iter()
            .map(|variable| file.resolve_written_type(&variable.written_type))
            .collect();
        for (variable, ty) in file.variables.iter_mut().zip(resolved) {
            variable.ty = ty;
        }
        file
    }

    /// Look up a declared variable.
    pub fn variable(&self, name: &str) -> Option<&Variable> {
        self.variables.iter().find(|variable| variable.name == name)
    }

    /// Look up an import by its alias.
    pub fn import(&self, alias: &str) -> Option<&Import> {
        self.imports.iter().find(|import| import.alias == alias)
    }

    /// Resolve a type as written in a `<variable>` attribute.
    ///
    /// Dotted names and well-known names resolve directly; a simple name first
    /// checks the `<import>` aliases. A trailing `?` marks the type nullable.
    pub fn resolve_written_type(&self, written: &str) -> Type {
        let trimmed = written.trim();
        let nullable = trimmed.ends_with('?');
        let base = trimmed.trim_end_matches('?').trim();
        if base.contains('.') {
            let mut ty = Type::from_written(base);
            ty.nullable = ty.nullable || nullable;
            return ty;
        }
        let known = Type::from_written(base);
        if !matches!(known.kind, TypeKind::Class(_)) {
            return Type {
                kind: known.kind,
                nullable: known.nullable || nullable,
            };
        }
        match self.import(base) {
            Some(import) => Type {
                kind: TypeKind::Class(import.qualified.clone()),
                nullable,
            },
            None => known,
        }
    }

    /// Whether the file declares no data and binds nothing.
    pub fn is_empty(&self) -> bool {
        self.imports.is_empty() && self.variables.is_empty() && self.bindings.is_empty()
    }
}

/// Scan a layout source into a [`BindingFile`].
pub fn parse_layout(source: &str) -> BindingFile {
    BindingFile::parse(source)
}

#[derive(Debug)]
struct Tag {
    name: String,
    attrs: Vec<(String, String, usize)>,
    line: usize,
}

fn attr<'a>(tag: &'a Tag, name: &str) -> Option<&'a str> {
    tag.attrs
        .iter()
        .find(|(tag_name, _, _)| tag_name == name)
        .map(|(_, value, _)| value.as_str())
}

fn simple_name(qualified: &str) -> &str {
    qualified.rsplit('.').next().unwrap_or(qualified)
}

fn binding_from_attribute(
    tag: &Tag,
    name: &str,
    value: &str,
    line: usize,
    issues: &mut Vec<Issue>,
) -> Option<BoundAttribute> {
    let trimmed = value.trim();
    let (two_way, rest) = if let Some(rest) = trimmed.strip_prefix("@={") {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix("@{") {
        (false, rest)
    } else {
        if trimmed.contains("@{") {
            issues.push(Issue::on(
                line,
                name,
                IssueKind::UnsupportedEmbedded(trimmed.to_string()),
            ));
        }
        return None;
    };
    let inner = match rest.strip_suffix('}') {
        Some(inner) => inner,
        None => {
            issues.push(Issue::on(
                line,
                name,
                IssueKind::Parse(ParseError::new(
                    "unterminated binding expression",
                    value.len(),
                )),
            ));
            return None;
        }
    };
    Some(BoundAttribute {
        attribute: name.to_string(),
        view: Some(tag.name.clone()),
        expression: inner.trim().to_string(),
        two_way,
        line,
    })
}

fn scan_tags(source: &str) -> Vec<Tag> {
    let bytes = source.as_bytes();
    let mut tags = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if source[i..].starts_with("<!--") {
            match source[i + 4..].find("-->") {
                Some(end) => {
                    i = i + 4 + end + 3;
                    continue;
                }
                None => break,
            }
        }
        if source[i..].starts_with("<![CDATA[") {
            match source[i + 9..].find("]]>") {
                Some(end) => {
                    i = i + 9 + end + 3;
                    continue;
                }
                None => break,
            }
        }
        if source[i..].starts_with("<?") {
            match source[i + 2..].find("?>") {
                Some(end) => {
                    i = i + 2 + end + 2;
                    continue;
                }
                None => break,
            }
        }
        let tag_start = i;
        i += 1;
        let closing = i < bytes.len() && bytes[i] == b'/';
        if closing {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'!' {
            match source[i..].find('>') {
                Some(end) => {
                    i = i + end + 1;
                    continue;
                }
                None => break,
            }
        }
        let name_start = i;
        while i < bytes.len() && !matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/') {
            i += 1;
        }
        let name = source[name_start..i].to_string();
        let mut attrs = Vec::new();
        loop {
            while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            if bytes[i] == b'>' {
                i += 1;
                break;
            }
            if bytes[i] == b'/' {
                i += 1;
                continue;
            }
            let attr_start = i;
            while i < bytes.len()
                && !matches!(bytes[i], b'=' | b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n')
            {
                i += 1;
            }
            let attr_name = source[attr_start..i].to_string();
            while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
                i += 1;
            }
            let mut value = String::new();
            if i < bytes.len() && bytes[i] == b'=' {
                i += 1;
                while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
                    i += 1;
                }
                if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                    let quote = bytes[i];
                    i += 1;
                    let value_start = i;
                    while i < bytes.len() && bytes[i] != quote {
                        i += 1;
                    }
                    value = decode_entities(&source[value_start..i]);
                    if i < bytes.len() {
                        i += 1;
                    }
                }
            }
            if !attr_name.is_empty() {
                attrs.push((attr_name, value, line_of(source, attr_start)));
            }
        }
        if !closing && !name.is_empty() {
            tags.push(Tag {
                name,
                attrs,
                line: line_of(source, tag_start),
            });
        }
    }
    tags
}

fn decode_entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        rest = &rest[index..];
        let decoded = rest.find(';').and_then(|end| {
            let entity = &rest[1..end];
            let ch = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => {
                    entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            ch.map(|ch| (ch, end))
        });
        match decoded {
            Some((ch, end)) => {
                out.push(ch);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn line_of(source: &str, offset: usize) -> usize {
    let end = offset.min(source.len());
    source.as_bytes()[..end]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count()
        + 1
}

// ---------------------------------------------------------------------------
// Class model
// ---------------------------------------------------------------------------

/// A field or constant of a class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    /// Field name.
    pub name: String,
    /// Field type.
    pub ty: Type,
}

/// A method of a class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Method {
    /// Method name.
    pub name: String,
    /// Parameter types in declaration order.
    pub params: Vec<Type>,
    /// Return type.
    pub returns: Type,
}

/// What the checker knows about one class.
#[derive(Clone, Debug, Default)]
pub struct ClassInfo {
    /// Fully qualified name.
    pub name: String,
    /// Direct superclasses and interfaces.
    pub supertypes: Vec<String>,
    /// Fields and constants.
    pub fields: Vec<Field>,
    /// Methods.
    pub methods: Vec<Method>,
}

impl ClassInfo {
    /// An empty class description.
    pub fn new(name: &str) -> ClassInfo {
        ClassInfo {
            name: name.to_string(),
            ..ClassInfo::default()
        }
    }

    /// Declare a parent type.
    pub fn extends(mut self, name: &str) -> ClassInfo {
        self.supertypes.push(name.to_string());
        self
    }

    /// Declare a field.
    pub fn field(mut self, name: &str, ty: Type) -> ClassInfo {
        self.fields.push(Field {
            name: name.to_string(),
            ty,
        });
        self
    }

    /// Declare a method.
    pub fn method(mut self, name: &str, params: Vec<Type>, returns: Type) -> ClassInfo {
        self.methods.push(Method {
            name: name.to_string(),
            params,
            returns,
        });
        self
    }
}

/// The classes the checker can resolve members and methods against.
#[derive(Clone, Debug, Default)]
pub struct TypeRegistry {
    classes: Vec<ClassInfo>,
}

impl TypeRegistry {
    /// An empty registry.
    pub fn new() -> TypeRegistry {
        TypeRegistry::default()
    }

    /// Register or replace a class by name.
    pub fn add(&mut self, class: ClassInfo) {
        self.classes.retain(|existing| existing.name != class.name);
        self.classes.push(class);
    }

    /// Look up a class by fully qualified name.
    pub fn class(&self, name: &str) -> Option<&ClassInfo> {
        self.classes.iter().find(|class| class.name == name)
    }

    /// Number of registered classes.
    pub fn len(&self) -> usize {
        self.classes.len()
    }

    /// Whether no class is registered.
    pub fn is_empty(&self) -> bool {
        self.classes.is_empty()
    }

    /// Resolve a field or constant, walking supertypes.
    pub fn field(&self, class: &str, name: &str) -> Option<Type> {
        for current in self.hierarchy(class) {
            if let Some(info) = self.class(&current) {
                if let Some(field) = info.fields.iter().find(|field| field.name == name) {
                    return Some(field.ty.clone());
                }
            }
        }
        None
    }

    /// All methods with this name and arity, walking supertypes.
    pub fn methods(&self, class: &str, name: &str, argc: usize) -> Vec<&Method> {
        let mut found = Vec::new();
        for current in self.hierarchy(class) {
            if let Some(info) = self.class(&current) {
                for method in &info.methods {
                    if method.name == name && method.params.len() == argc {
                        found.push(method);
                    }
                }
            }
        }
        found
    }

    /// Whether `source` can be passed where `target` is expected.
    ///
    /// Structural assignability plus nominal subtyping through the registered
    /// supertypes.
    pub fn is_assignable(&self, source: &Type, target: &Type) -> bool {
        if source.assignable_to(target) {
            return true;
        }
        if let (TypeKind::Class(source), TypeKind::Class(target)) = (&source.kind, &target.kind) {
            return self.is_subclass(source, target);
        }
        false
    }

    /// Whether `class` is `of` or one of its registered ancestors.
    pub fn is_subclass(&self, class: &str, of: &str) -> bool {
        self.hierarchy(class).into_iter().any(|current| current == of)
    }

    /// Self plus all reachable supertypes, cycle-safe.
    pub fn hierarchy(&self, class: &str) -> Vec<String> {
        let mut visited = BTreeSet::new();
        let mut pending = vec![class.to_string()];
        let mut order = Vec::new();
        while let Some(current) = pending.pop() {
            if !visited.insert(current.clone()) {
                continue;
            }
            if let Some(info) = self.class(&current) {
                pending.extend(info.supertypes.iter().rev().cloned());
            }
            order.push(current);
        }
        order
    }
}

// ---------------------------------------------------------------------------
// Setters
// ---------------------------------------------------------------------------

/// One attribute setter that a binding can target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setter {
    /// Attribute name, e.g. `android:text` or `app:imageUrl`.
    pub attribute: String,
    /// Type the expression must produce.
    pub value: Type,
    /// Type the view reports back for a two-way binding.
    pub getter: Option<Type>,
    /// Optional view class the setter applies to.
    pub view: Option<String>,
    /// Whether the attribute supports `@={...}`.
    pub two_way: bool,
}

impl Setter {
    /// A one-way setter.
    pub fn new(attribute: &str, value: Type) -> Setter {
        Setter {
            attribute: attribute.to_string(),
            value,
            getter: None,
            view: None,
            two_way: false,
        }
    }

    /// Restrict the setter to one view class.
    pub fn for_view(mut self, view: &str) -> Setter {
        self.view = Some(view.to_string());
        self
    }

    /// Enable two-way binding with the view's inverse type.
    pub fn two_way(mut self, getter: Type) -> Setter {
        self.getter = Some(getter);
        self.two_way = true;
        self
    }
}

/// A custom `@BindingAdapter` declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindingAdapter {
    /// Attribute it handles, e.g. `app:imageUrl`.
    pub attribute: String,
    /// Type of the expression value (the adapter's second parameter).
    pub value: Type,
    /// Optional view class (the adapter's first parameter).
    pub view: Option<String>,
    /// Inverse type for two-way adapters.
    pub getter: Option<Type>,
}

impl BindingAdapter {
    /// An adapter for one attribute.
    pub fn new(attribute: &str, value: Type) -> BindingAdapter {
        BindingAdapter {
            attribute: attribute.to_string(),
            value,
            view: None,
            getter: None,
        }
    }

    /// Apply the adapter only to one view class.
    pub fn for_view(mut self, view: &str) -> BindingAdapter {
        self.view = Some(view.to_string());
        self
    }

    /// Enable two-way binding through an inverse method.
    pub fn two_way(mut self, getter: Type) -> BindingAdapter {
        self.getter = Some(getter);
        self
    }

    /// Turn the declaration into a [`Setter`].
    pub fn into_setter(self) -> Setter {
        let two_way = self.getter.is_some();
        Setter {
            attribute: self.attribute,
            value: self.value,
            getter: self.getter,
            view: self.view,
            two_way,
        }
    }
}

/// Every setter the checker knows: the built-in `android:*` table plus any
/// adapters added by the caller.
#[derive(Clone, Debug)]
pub struct SetterRegistry {
    setters: Vec<Setter>,
}

impl SetterRegistry {
    /// The built-in Android attribute table.
    pub fn new() -> SetterRegistry {
        let mut registry = SetterRegistry {
            setters: Vec::new(),
        };
        registry.add(
            Setter::new("android:text", Type::string().as_nullable())
                .two_way(Type::string().as_nullable()),
        );
        registry.add(Setter::new("android:hint", Type::string().as_nullable()));
        registry.add(Setter::new("android:enabled", Type::boolean()));
        registry.add(Setter::new("android:visibility", Type::int()));
        registry.add(Setter::new("android:alpha", Type::float()));
        registry.add(Setter::new("android:checked", Type::boolean()).two_way(Type::boolean()));
        registry.add(Setter::new("android:selected", Type::boolean()).two_way(Type::boolean()));
        registry.add(Setter::new("android:progress", Type::int()));
        registry.add(Setter::new("android:max", Type::int()));
        registry.add(Setter::new("android:rating", Type::float()));
        registry.add(Setter::new("android:padding", Type::int()));
        registry.add(Setter::new("android:textColor", Type::int()));
        registry.add(Setter::new("android:backgroundTint", Type::int()));
        registry.add(Setter::new("android:tag", Type::object().as_nullable()));
        registry
    }

    /// Add or replace a setter for the same attribute and view.
    pub fn add(&mut self, setter: Setter) {
        self.setters.retain(|existing| {
            !(existing.attribute == setter.attribute && existing.view == setter.view)
        });
        self.setters.push(setter);
    }

    /// Add a [`BindingAdapter`].
    pub fn add_adapter(&mut self, adapter: BindingAdapter) {
        self.add(adapter.into_setter());
    }

    /// Find the setter for an attribute, preferring one registered for the
    /// exact view class over a view-independent setter.
    pub fn find(&self, attribute: &str, view: Option<&str>) -> Option<&Setter> {
        let mut fallback = None;
        for setter in &self.setters {
            if setter.attribute != attribute {
                continue;
            }
            match (&setter.view, view) {
                (Some(expected), Some(actual)) if expected == actual => return Some(setter),
                (None, _) => {
                    if fallback.is_none() {
                        fallback = Some(setter);
                    }
                }
                _ => {}
            }
        }
        fallback
    }

    /// Number of registered setters.
    pub fn len(&self) -> usize {
        self.setters.len()
    }

    /// Whether no setter is registered.
    pub fn is_empty(&self) -> bool {
        self.setters.is_empty()
    }
}

impl Default for SetterRegistry {
    fn default() -> SetterRegistry {
        SetterRegistry::new()
    }
}

// ---------------------------------------------------------------------------
// Checker
// ---------------------------------------------------------------------------

/// Parses and type-checks the bindings of a [`BindingFile`].
pub struct Checker<'a> {
    /// Classes used to resolve members, methods and subtyping.
    pub classes: &'a TypeRegistry,
    /// Setters used to check attribute targets.
    pub setters: &'a SetterRegistry,
}

impl<'a> Checker<'a> {
    /// Build a checker.
    pub fn new(classes: &'a TypeRegistry, setters: &'a SetterRegistry) -> Checker<'a> {
        Checker { classes, setters }
    }

    /// Check every binding, returning scan issues plus binding issues sorted
    /// by line.
    pub fn check_file(&self, file: &BindingFile) -> Vec<Issue> {
        let mut issues = file.issues.clone();
        for binding in &file.bindings {
            if let Err(issue) = self.check_attribute(file, binding) {
                issues.push(issue);
            }
        }
        issues.sort_by_key(|issue| issue.line);
        issues
    }

    /// Check one binding and return the expression type on success.
    pub fn check_attribute(
        &self,
        file: &BindingFile,
        binding: &BoundAttribute,
    ) -> Result<Type, Issue> {
        let text = binding.expression.trim();
        if text.is_empty() {
            return Err(located(binding, IssueKind::EmptyExpression));
        }
        let expr = Expr::parse(text).map_err(|error| located(binding, IssueKind::Parse(error)))?;
        let ty = self
            .infer(file, &expr)
            .map_err(|kind| located(binding, kind))?;
        let setter = self
            .setters
            .find(&binding.attribute, binding.view.as_deref())
            .ok_or_else(|| {
                located(
                    binding,
                    IssueKind::UnknownAttribute(binding.attribute.clone()),
                )
            })?;
        if !self.classes.is_assignable(&ty, &setter.value) {
            return Err(located(
                binding,
                IssueKind::TypeMismatch {
                    expected: setter.value.clone(),
                    found: ty,
                },
            ));
        }
        if binding.two_way {
            let getter = match (&setter.getter, setter.two_way) {
                (Some(getter), true) => getter.clone(),
                _ => {
                    return Err(located(
                        binding,
                        IssueKind::TwoWayNotSupported(binding.attribute.clone()),
                    ))
                }
            };
            if !expr.is_assignable() {
                return Err(located(
                    binding,
                    IssueKind::NotAssignable(expr.describe()),
                ));
            }
            if !self.classes.is_assignable(&getter, &ty) {
                return Err(located(
                    binding,
                    IssueKind::TypeMismatch {
                        expected: ty,
                        found: getter,
                    },
                ));
            }
        }
        Ok(ty)
    }

    /// Infer the type of one expression in the scope of `file`.
    fn infer(&self, file: &BindingFile, expr: &Expr) -> Result<Type, IssueKind> {
        match expr {
            Expr::Literal(literal) => Ok(literal.ty()),
            Expr::Var(name) => {
                if let Some(variable) = file.variable(name) {
                    Ok(variable.ty.clone())
                } else if let Some(import) = file.import(name) {
                    Ok(Type::custom(&import.qualified))
                } else {
                    Err(IssueKind::UnknownVariable(name.clone()))
                }
            }
            Expr::Group(inner) => self.infer(file, inner),
            Expr::Member {
                receiver,
                name,
                safe,
            } => {
                let receiver = self.infer(file, receiver)?;
                let class = self.class_of(&receiver).ok_or_else(|| IssueKind::UnknownMember {
                    class: receiver.name(),
                    member: name.clone(),
                })?;
                match self.classes.field(&class, name) {
                    Some(ty) => Ok(widen_null(ty, receiver.nullable || *safe)),
                    None => Err(IssueKind::UnknownMember {
                        class,
                        member: name.clone(),
                    }),
                }
            }
            Expr::Call { callee, args } => {
                let arg_types: Vec<Type> = args
                    .iter()
                    .map(|arg| self.infer(file, arg))
                    .collect::<Result<_, _>>()?;
                match callee.as_ref() {
                    Expr::Member {
                        receiver,
                        name,
                        safe,
                    } => {
                        let receiver = self.infer(file, receiver)?;
                        let class = self.class_of(&receiver).ok_or_else(|| {
                            IssueKind::UnknownMethod {
                                class: receiver.name(),
                                method: name.clone(),
                                argc: args.len(),
                            }
                        })?;
                        let candidates = self.classes.methods(&class, name, args.len());
                        if candidates.is_empty() {
                            return Err(IssueKind::UnknownMethod {
                                class,
                                method: name.clone(),
                                argc: args.len(),
                            });
                        }
                        let mut mismatch: Option<(Type, Type)> = None;
                        for method in candidates {
                            let mut ok = true;
                            for (arg, param) in arg_types.iter().zip(&method.params) {
                                if !self.classes.is_assignable(arg, param) {
                                    ok = false;
                                    if mismatch.is_none() {
                                        mismatch = Some((param.clone(), arg.clone()));
                                    }
                                    break;
                                }
                            }
                            if ok {
                                return Ok(widen_null(
                                    method.returns.clone(),
                                    receiver.nullable || *safe,
                                ));
                            }
                        }
                        let (expected, found) = mismatch
                            .unwrap_or_else(|| (Type::object(), Type::object()));
                        Err(IssueKind::TypeMismatch { expected, found })
                    }
                    Expr::Var(name) => {
                        if self.classes.class(name).is_some() {
                            Ok(Type::custom(name))
                        } else {
                            Err(IssueKind::UnknownMethod {
                                class: "<static>".to_string(),
                                method: name.clone(),
                                argc: args.len(),
                            })
                        }
                    }
                    other => Err(IssueKind::UnknownMethod {
                        class: other.describe(),
                        method: "<call>".to_string(),
                        argc: args.len(),
                    }),
                }
            }
            Expr::Index { receiver, index } => {
                let receiver = self.infer(file, receiver)?;
                let index = self.infer(file, index)?;
                if !index.is_numeric() {
                    return Err(IssueKind::InvalidOperand {
                        operator: "[]".to_string(),
                        found: index,
                    });
                }
                match receiver.kind {
                    TypeKind::String => Ok(Type::char()),
                    _ => Err(IssueKind::NotIndexable(receiver.name())),
                }
            }
            Expr::Unary { op, operand } => {
                let operand = self.infer(file, operand)?;
                match op {
                    UnaryOp::Not => {
                        if operand.kind == TypeKind::Boolean {
                            Ok(Type::boolean())
                        } else {
                            Err(IssueKind::InvalidOperand {
                                operator: op.symbol().to_string(),
                                found: operand,
                            })
                        }
                    }
                    UnaryOp::Negate | UnaryOp::Plus => {
                        if operand.is_numeric() {
                            Ok(Type {
                                kind: operand.kind,
                                nullable: false,
                            })
                        } else {
                            Err(IssueKind::InvalidOperand {
                                operator: op.symbol().to_string(),
                                found: operand,
                            })
                        }
                    }
                }
            }
            Expr::Binary { op, left, right } => {
                let left = self.infer(file, left)?;
                let right = self.infer(file, right)?;
                self.binary(*op, left, right)
            }
            Expr::Ternary {
                condition,
                then_expr,
                else_expr,
            } => {
                let condition = self.infer(file, condition)?;
                if condition.kind != TypeKind::Boolean {
                    return Err(IssueKind::InvalidOperand {
                        operator: "?:".to_string(),
                        found: condition,
                    });
                }
                let then_type = self.infer(file, then_expr)?;
                let else_type = self.infer(file, else_expr)?;
                then_type
                    .unify(&else_type)
                    .ok_or(IssueKind::TypeMismatch {
                        expected: then_type,
                        found: else_type,
                    })
            }
        }
    }

    fn binary(&self, op: BinaryOp, left: Type, right: Type) -> Result<Type, IssueKind> {
        match op {
            BinaryOp::Add => {
                if left.kind == TypeKind::String || right.kind == TypeKind::String {
                    return Ok(Type::string());
                }
                self.numeric_result(op, &left, &right)
            }
            BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => {
                self.numeric_result(op, &left, &right)
            }
            BinaryOp::Eq | BinaryOp::Ne => {
                if self.comparable(&left, &right) {
                    Ok(Type::boolean())
                } else {
                    Err(IssueKind::InvalidOperand {
                        operator: op.symbol().to_string(),
                        found: if left.is_null() { right } else { left },
                    })
                }
            }
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                if (left.is_numeric() && right.is_numeric())
                    || (left.kind == TypeKind::String && right.kind == TypeKind::String)
                {
                    Ok(Type::boolean())
                } else {
                    Err(IssueKind::InvalidOperand {
                        operator: op.symbol().to_string(),
                        found: if !left.is_numeric() && left.kind != TypeKind::String {
                            left
                        } else {
                            right
                        },
                    })
                }
            }
            BinaryOp::And | BinaryOp::Or => {
                if left.kind == TypeKind::Boolean && right.kind == TypeKind::Boolean {
                    Ok(Type::boolean())
                } else {
                    Err(IssueKind::InvalidOperand {
                        operator: op.symbol().to_string(),
                        found: if left.kind != TypeKind::Boolean {
                            left
                        } else {
                            right
                        },
                    })
                }
            }
            BinaryOp::Coalesce => {
                if !(left.nullable || left.is_null()) {
                    return Err(IssueKind::InvalidOperand {
                        operator: op.symbol().to_string(),
                        found: left,
                    });
                }
                let base = if left.is_null() {
                    right.clone()
                } else {
                    Type {
                        kind: left.kind,
                        nullable: false,
                    }
                };
                base.unify(&right).ok_or(IssueKind::TypeMismatch {
                    expected: base,
                    found: right,
                })
            }
        }
    }

    fn numeric_result(&self, op: BinaryOp, left: &Type, right: &Type) -> Result<Type, IssueKind> {
        match (numeric_rank(&left.kind), numeric_rank(&right.kind)) {
            (Some(left_rank), Some(right_rank)) => {
                let kind = if left_rank >= right_rank {
                    left.kind.clone()
                } else {
                    right.kind.clone()
                };
                Ok(Type { kind, nullable: false })
            }
            _ => Err(IssueKind::InvalidOperand {
                operator: op.symbol().to_string(),
                found: if !left.is_numeric() {
                    left.clone()
                } else {
                    right.clone()
                },
            }),
        }
    }

    fn comparable(&self, left: &Type, right: &Type) -> bool {
        left.kind == right.kind
            || (left.is_numeric() && right.is_numeric())
            || left.is_null()
            || right.is_null()
            || self.classes.is_assignable(left, right)
            || self.classes.is_assignable(right, left)
    }

    fn class_of(&self, ty: &Type) -> Option<String> {
        match &ty.kind {
            TypeKind::Class(name) => Some(name.clone()),
            TypeKind::String => Some("java.lang.String".to_string()),
            TypeKind::Object => Some("java.lang.Object".to_string()),
            _ => None,
        }
    }
}

/// Check a file with explicitly supplied registries.
pub fn check(file: &BindingFile, classes: &TypeRegistry, setters: &SetterRegistry) -> Vec<Issue> {
    Checker::new(classes, setters).check_file(file)
}

fn located(binding: &BoundAttribute, kind: IssueKind) -> Issue {
    Issue {
        line: binding.line,
        attribute: Some(binding.attribute.clone()),
        kind,
    }
}

fn widen_null(mut ty: Type, nullable: bool) -> Type {
    if nullable && ty.is_reference() {
        ty.nullable = true;
    }
    ty
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUT: &str = r#"
<?xml version="1.0" encoding="utf-8"?>
<layout xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:app="http://schemas.android.com/apk/res-auto">
    <data>
        <import type="com.example.model.User"/>
        <import type="android.view.View"/>
        <variable name="user" type="User"/>
        <variable name="count" type="int"/>
    </data>
    <LinearLayout
        android:layout_width="match_parent"
        android:layout_height="wrap_content">
        <TextView
            android:id="@+id/name"
            android:text="@{user.name}"
            android:enabled="@{count > 0}"
            android:visibility="@{count == 0 ? View.GONE : View.VISIBLE}"/>
        <ImageView
            app:imageUrl="@{user.avatarUrl}"
            android:alpha="@{count / 2f}"/>
    </LinearLayout>
</layout>
"#;

    const SCOPE: &str = r#"
<layout>
    <data>
        <import type="android.view.View"/>
        <variable name="user" type="com.example.model.User"/>
        <variable name="count" type="int"/>
    </data>
</layout>
"#;

    fn classes() -> TypeRegistry {
        let mut registry = TypeRegistry::new();
        registry.add(
            ClassInfo::new("com.example.model.User")
                .field("name", Type::string())
                .field("nickname", Type::string().as_nullable())
                .field("avatarUrl", Type::string().as_nullable())
                .field("age", Type::int())
                .field("active", Type::boolean())
                .method("greet", vec![Type::string()], Type::string())
                .method("score", vec![], Type::int()),
        );
        registry.add(
            ClassInfo::new("android.view.View")
                .field("VISIBLE", Type::int())
                .field("GONE", Type::int()),
        );
        registry
    }

    fn setters() -> SetterRegistry {
        let mut registry = SetterRegistry::new();
        registry.add_adapter(BindingAdapter::new("app:imageUrl", Type::string()).for_view("ImageView"));
        registry.add_adapter(BindingAdapter::new("app:count", Type::int()).two_way(Type::int()));
        registry
    }

    fn scope() -> BindingFile {
        BindingFile::parse(SCOPE)
    }

    fn expr_type(expression: &str) -> Result<Type, IssueKind> {
        let classes = classes();
        let setters = setters();
        let file = scope();
        let checker = Checker::new(&classes, &setters);
        let expr = Expr::parse(expression).expect("test expression should parse");
        checker.infer(&file, &expr)
    }

    fn check(source: &str) -> Vec<Issue> {
        let classes = classes();
        let setters = setters();
        let file = BindingFile::parse(source);
        Checker::new(&classes, &setters).check_file(&file)
    }

    /// Check view markup inside the standard data scope (`user`, `count`,
    /// `View`).
    fn check_view(markup: &str) -> Vec<Issue> {
        let source = format!(
            r#"<layout><data>
                <import type="android.view.View"/>
                <variable name="user" type="com.example.model.User"/>
                <variable name="count" type="int"/>
            </data>{markup}</layout>"#
        );
        check(&source)
    }

    #[test]
    fn parses_data_section_and_bindings() {
        let file = BindingFile::parse(LAYOUT);
        assert_eq!(file.imports.len(), 2);
        assert_eq!(file.variables.len(), 2);
        assert_eq!(file.bindings.len(), 5);
        assert!(file.issues.is_empty(), "{:?}", file.issues);
        assert!(!file.is_empty());
        assert!(file.variable("user").is_some());
        assert!(file.variable("missing").is_none());
    }

    #[test]
    fn resolves_import_alias_in_variable_type() {
        let file = BindingFile::parse(LAYOUT);
        let user = file.variable("user").unwrap();
        assert_eq!(user.ty, Type::custom("com.example.model.User"));
        let count = file.variable("count").unwrap();
        assert_eq!(count.ty, Type::int());
        assert_eq!(file.import("View").unwrap().qualified, "android.view.View");
        assert_eq!(
            file.resolve_written_type("View?"),
            Type::custom("android.view.View").as_nullable()
        );
        assert_eq!(
            file.resolve_written_type("java.lang.String"),
            Type::string()
        );
    }

    #[test]
    fn member_access_uses_declared_field() {
        assert_eq!(expr_type("user.name"), Ok(Type::string()));
        assert_eq!(expr_type("user.age"), Ok(Type::int()));
        assert_eq!(expr_type("user.active"), Ok(Type::boolean()));
    }

    #[test]
    fn string_concatenation_yields_string() {
        assert_eq!(expr_type(r#""n=" + count"#), Ok(Type::string()));
        assert_eq!(
            expr_type(r#"user.name + " (" + user.age + ")""#),
            Ok(Type::string())
        );
    }

    #[test]
    fn numeric_operands_promote() {
        assert_eq!(expr_type("count / 2"), Ok(Type::int()));
        assert_eq!(expr_type("count / 2.0f"), Ok(Type::float()));
        assert_eq!(expr_type("count + 2L"), Ok(Type::long()));
        assert_eq!(expr_type("count * 2.0"), Ok(Type::double()));
    }

    #[test]
    fn ternary_unifies_branches() {
        assert_eq!(
            expr_type("user.active ? user.name : user.nickname"),
            Ok(Type::string().as_nullable())
        );
        assert_eq!(
            expr_type("user.active ? 1 : 2.0f"),
            Ok(Type::float())
        );
    }

    #[test]
    fn elvis_strips_nullability() {
        assert_eq!(
            expr_type(r#"user.nickname ?? "anon""#),
            Ok(Type::string())
        );
        assert_eq!(
            expr_type("user.nickname ?? user.name"),
            Ok(Type::string())
        );
        assert!(matches!(
            expr_type("user.name ?? \"x\""),
            Err(IssueKind::InvalidOperand { .. })
        ));
    }

    #[test]
    fn safe_access_is_nullable() {
        assert_eq!(
            expr_type("user?.name"),
            Ok(Type::string().as_nullable())
        );
        assert_eq!(expr_type("user.avatarUrl"), Ok(Type::string().as_nullable()));
        assert_eq!(expr_type("user?.age"), Ok(Type::int()));
    }

    #[test]
    fn static_constant_member() {
        assert_eq!(expr_type("View.VISIBLE"), Ok(Type::int()));
        assert!(matches!(
            expr_type("View.NOT_A_CONSTANT"),
            Err(IssueKind::UnknownMember { .. })
        ));
    }

    #[test]
    fn index_on_string_yields_char() {
        assert_eq!(expr_type(r#""abc"[0]"#), Ok(Type::char()));
        assert_eq!(
            expr_type("count[0]"),
            Err(IssueKind::NotIndexable("int".to_string()))
        );
    }

    #[test]
    fn literals_have_types() {
        assert_eq!(expr_type("42"), Ok(Type::int()));
        assert_eq!(expr_type("42L"), Ok(Type::long()));
        assert_eq!(expr_type("1.5f"), Ok(Type::float()));
        assert_eq!(expr_type("1.5"), Ok(Type::double()));
        assert_eq!(expr_type("\"hi\""), Ok(Type::string()));
        assert_eq!(expr_type("true"), Ok(Type::boolean()));
        assert_eq!(expr_type("'c'"), Ok(Type::char()));
        assert_eq!(expr_type("null"), Ok(Type::null()));
        assert_eq!(expr_type("0x1F"), Ok(Type::int()));
    }

    #[test]
    fn operator_precedence_shapes_ast() {
        match Expr::parse("1 + 2 * 3").unwrap() {
            Expr::Binary {
                op: BinaryOp::Add,
                right,
                ..
            } => assert!(matches!(
                *right,
                Expr::Binary {
                    op: BinaryOp::Mul,
                    ..
                }
            )),
            other => panic!("unexpected {other:?}"),
        }
        match Expr::parse("a ? b : c ?? d").unwrap() {
            Expr::Ternary { else_expr, .. } => assert!(matches!(
                *else_expr,
                Expr::Binary {
                    op: BinaryOp::Coalesce,
                    ..
                }
            )),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn unknown_variable_is_reported() {
        let issues = check(r#"<TextView android:text="@{ghost.name}"/>"#);
        assert_eq!(issues.len(), 1);
        assert_eq!(
            issues[0].kind,
            IssueKind::UnknownVariable("ghost".to_string())
        );
        assert_eq!(issues[0].attribute.as_deref(), Some("android:text"));
        assert!(issues[0].message().contains("unknown variable"));
        assert!(issues[0].to_string().contains("android:text"));
    }

    #[test]
    fn unknown_member_names_the_class() {
        assert_eq!(
            expr_type("user.nope"),
            Err(IssueKind::UnknownMember {
                class: "com.example.model.User".to_string(),
                member: "nope".to_string(),
            })
        );
    }

    #[test]
    fn method_argument_type_is_checked() {
        assert_eq!(expr_type("user.greet(user.name)"), Ok(Type::string()));
        assert_eq!(
            expr_type("user.greet(user.age)"),
            Err(IssueKind::TypeMismatch {
                expected: Type::string(),
                found: Type::int(),
            })
        );
    }

    #[test]
    fn method_arity_is_checked() {
        assert_eq!(
            expr_type("user.greet()"),
            Err(IssueKind::UnknownMethod {
                class: "com.example.model.User".to_string(),
                method: "greet".to_string(),
                argc: 0,
            })
        );
        assert_eq!(expr_type("user.score()"), Ok(Type::int()));
    }

    #[test]
    fn text_setter_accepts_string() {
        let issues = check_view(r#"<TextView android:text="@{user.name}"/>"#);
        assert!(issues.is_empty(), "{issues:?}");
    }

    #[test]
    fn text_setter_rejects_int() {
        let issues = check_view(r#"<TextView android:text="@{user.age}"/>"#);
        assert_eq!(issues.len(), 1);
        assert_eq!(
            issues[0].kind,
            IssueKind::TypeMismatch {
                expected: Type::string().as_nullable(),
                found: Type::int(),
            }
        );
    }

    #[test]
    fn binding_adapter_is_type_checked() {
        let ok = check_view(r#"<ImageView app:imageUrl="@{user.avatarUrl}"/>"#);
        assert!(ok.is_empty(), "{ok:?}");
        let bad = check_view(r#"<ImageView app:imageUrl="@{user.age}"/>"#);
        assert_eq!(bad.len(), 1);
        assert!(matches!(
            bad[0].kind,
            IssueKind::TypeMismatch { ref expected, ref found }
                if *expected == Type::string() && *found == Type::int()
        ));
    }

    #[test]
    fn binding_adapter_is_view_specific() {
        let issues = check_view(r#"<TextView app:imageUrl="@{user.avatarUrl}"/>"#);
        assert_eq!(
            issues[0].kind,
            IssueKind::UnknownAttribute("app:imageUrl".to_string())
        );
    }

    #[test]
    fn two_way_binding_accepts_assignable_lvalue() {
        let issues = check_view(r#"<TextView android:text="@={user.name}"/>"#);
        assert!(issues.is_empty(), "{issues:?}");
        let issues = check_view(r#"<View app:count="@={count}"/>"#);
        assert!(issues.is_empty(), "{issues:?}");
    }

    #[test]
    fn two_way_binding_rejects_non_lvalue() {
        let issues = check_view(r#"<View app:count="@={count + 1}"/>"#);
        assert_eq!(issues.len(), 1);
        assert_eq!(
            issues[0].kind,
            IssueKind::NotAssignable("count + 1".to_string())
        );
    }

    #[test]
    fn two_way_binding_requires_inverse_setter() {
        let issues = check_view(r#"<TextView android:visibility="@={count}"/>"#);
        assert_eq!(issues.len(), 1);
        assert_eq!(
            issues[0].kind,
            IssueKind::TwoWayNotSupported("android:visibility".to_string())
        );
    }

    #[test]
    fn unknown_attribute_is_reported() {
        let issues = check_view(r#"<TextView app:missing="@{user.name}"/>"#);
        assert_eq!(
            issues[0].kind,
            IssueKind::UnknownAttribute("app:missing".to_string())
        );
    }

    #[test]
    fn xml_entities_are_decoded() {
        let issues =
            check_view(r#"<TextView android:enabled="@{count &gt; 0 &amp;&amp; user.active}"/>"#);
        assert!(issues.is_empty(), "{issues:?}");
        let file = BindingFile::parse(
            r#"<TextView android:enabled="@{count &gt; 0 &amp;&amp; user.active}"/>"#,
        );
        assert_eq!(
            file.bindings[0].expression,
            "count > 0 && user.active"
        );
    }

    #[test]
    fn duplicate_variable_is_reported() {
        let file = BindingFile::parse(
            r#"<layout><data>
                <variable name="user" type="com.example.model.User"/>
                <variable name="user" type="int"/>
            </data></layout>"#,
        );
        assert!(file.issues.iter().any(|issue| matches!(
            issue.kind,
            IssueKind::DuplicateVariable(ref name) if name == "user"
        )));
    }

    #[test]
    fn missing_data_section_reports_unknown_variable() {
        let issues = check(r#"<TextView android:text="@{user.name}"/>"#);
        assert_eq!(
            issues[0].kind,
            IssueKind::UnknownVariable("user".to_string())
        );
    }

    #[test]
    fn unterminated_binding_is_reported() {
        let file = BindingFile::parse(r#"<TextView android:text="@{user.name"/>"#);
        assert_eq!(file.bindings.len(), 0);
        assert_eq!(file.issues.len(), 1);
        assert!(matches!(file.issues[0].kind, IssueKind::Parse(_)));
    }

    #[test]
    fn empty_expression_is_reported() {
        let issues = check(r#"<TextView android:text="@{}"/>"#);
        assert_eq!(issues[0].kind, IssueKind::EmptyExpression);
    }

    #[test]
    fn malformed_input_never_panics() {
        for source in [
            "user.",
            "@",
            "1 +",
            "user..name",
            "\"unterminated",
            "user[",
            "&& user",
            "???",
            "",
            "a ?? ",
            "用户.名字",
            "1e",
            "0x",
            "()",
            "user.greet(, 1)",
            "\\u",
        ] {
            let _ = Expr::parse(source);
        }
        for layout in [
            "<TextView android:text=\"@{user.\" />",
            "<data><variable name=\"x\"/></data>",
            "<!-- unterminated",
            "<TextView android:text=\"@{user.name}\"",
            "<layout><data><import/></data></layout>",
            "<TextView android:text=\"Hi @{user.name}\"/>",
            "",
        ] {
            let _ = BindingFile::parse(layout);
        }
        // A huge literal must be a parse error, not a panic.
        assert!(Expr::parse("999999999999999999999999").is_err());
    }

    #[test]
    fn comments_and_single_quotes_are_handled() {
        let source = r#"<layout>
            <!-- <variable name="ghost" type="int"/> -->
            <data><variable name="user" type="com.example.model.User"/></data>
            <TextView android:text='@{user.name}'/>
        </layout>"#;
        let file = BindingFile::parse(source);
        assert_eq!(file.variables.len(), 1);
        assert!(file.variable("ghost").is_none());
        assert_eq!(file.bindings.len(), 1);
        assert_eq!(file.bindings[0].expression, "user.name");
        assert_eq!(file.bindings[0].view.as_deref(), Some("TextView"));
    }

    #[test]
    fn assignability_respects_nullability() {
        assert!(Type::string()
            .as_nullable()
            .assignable_to(&Type::string()));
        assert!(!Type::int().as_nullable().assignable_to(&Type::int()));
        assert!(Type::null().assignable_to(&Type::string()));
        assert!(!Type::null().assignable_to(&Type::int()));
        assert!(Type::int().assignable_to(&Type::long()));
        assert!(!Type::long().assignable_to(&Type::int()));
        assert!(Type::custom("com.example.User").assignable_to(&Type::object()));
    }

    #[test]
    fn check_file_collects_multiple_issues() {
        let source = r#"<layout>
            <data><variable name="user" type="com.example.model.User"/></data>
            <TextView
                android:text="@{user.age}"
                android:enabled="@{missing.flag}"
                app:nope="@{user.name}"/>
        </layout>"#;
        let issues = check(source);
        assert_eq!(issues.len(), 3, "{issues:?}");
        assert!(issues.iter().any(|issue| matches!(
            issue.kind,
            IssueKind::TypeMismatch { .. }
        )));
        assert!(issues.iter().any(|issue| matches!(
            issue.kind,
            IssueKind::UnknownVariable(_)
        )));
        assert!(issues.iter().any(|issue| matches!(
            issue.kind,
            IssueKind::UnknownAttribute(_)
        )));
        // Sorted by line.
        assert!(issues.windows(2).all(|pair| pair[0].line <= pair[1].line));
    }

    #[test]
    fn parse_error_reports_offset() {
        let error = Expr::parse("user.").unwrap_err();
        assert!(error.offset > 0);
        assert!(error.message.contains("identifier"));
        assert!(error.to_string().contains("offset"));
    }

    #[test]
    fn nominal_subtyping_uses_registry() {
        let mut registry = TypeRegistry::new();
        registry.add(ClassInfo::new("com.example.Base"));
        registry.add(ClassInfo::new("com.example.Child").extends("com.example.Base"));
        assert!(registry.is_subclass("com.example.Child", "com.example.Base"));
        assert!(!registry.is_subclass("com.example.Base", "com.example.Child"));
        assert!(registry.is_assignable(&Type::custom("com.example.Child"), &Type::custom("com.example.Base")));
        assert_eq!(registry.hierarchy("com.example.Child"), vec!["com.example.Child".to_string(), "com.example.Base".to_string()]);
    }
}
