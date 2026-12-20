//! Expression parsing and static evaluation against a suspended stack frame.
//!
//! The variables view lets the user type an expression such as `count + 1` or
//! `user.name`. A suspended frame supplies names and values, but no live object
//! graph and no call machinery, so this module parses the full expression shape
//! and evaluates only what a static frame can answer: literals, integer
//! arithmetic, string concatenation, and name lookup. Calls and field access
//! still parse so the view can render them, then fail with a clear message when
//! evaluated.

/// One value produced for the variables view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Value {
    /// Value category: `int`, `string`, `bool`, `null` or `object`.
    pub kind: String,
    /// Payload in the form implied by `kind`.
    pub text: String,
}

/// A parsed expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Literal(Value),
    Name(String),
    Field(Box<Expr>, String),
    Call(Box<Expr>, Vec<Expr>),
    Binary(Box<Expr>, String, Box<Expr>),
}

/// Parse one expression, rejecting trailing input.
///
/// Grammar, loosest to tightest: `+ -`, then `* /`, then a literal, a name with
/// optional `.field` / `(args)` suffixes, or a parenthesized expression.
pub fn parse(input: &str) -> Result<Expr, String> {
    let mut parser = Parser::new(input);
    let expr = parser.expression()?;
    parser.skip_whitespace();
    if parser.peek().is_some() {
        return Err(parser.error("unexpected trailing input"));
    }
    Ok(expr)
}

/// Evaluate `expr` against the bindings of one suspended stack frame.
///
/// Names are matched case-sensitively. Later bindings shadow earlier ones,
/// matching how nested scopes arrive in a flattened frame. The frame is static:
/// calls and field access parse but cannot be evaluated.
pub fn evaluate(expr: &Expr, frame: &[(String, Value)]) -> Result<Value, String> {
    match expr {
        Expr::Literal(value) => Ok(value.clone()),
        Expr::Name(name) => frame
            .iter()
            .rev()
            .find(|(binding, _)| binding == name)
            .map(|(_, value)| value.clone())
            .ok_or_else(|| format!("name '{name}' is not in this frame")),
        Expr::Field(base, field) => {
            let receiver = evaluate(base, frame)?;
            if receiver.kind == "object" {
                Err(format!("field '{field}' on object is unsupported"))
            } else {
                Err(format!(
                    "field '{field}' is unsupported on {}",
                    type_name(&receiver)
                ))
            }
        }
        Expr::Call(_, _) => Err("calls cannot be evaluated in a static frame".to_string()),
        Expr::Binary(left, op, right) => {
            let left = evaluate(left, frame)?;
            let right = evaluate(right, frame)?;
            binary(&left, op, &right)
        }
    }
}

/// Render a value the way the variables view shows it.
pub fn display(value: &Value) -> String {
    match value.kind.as_str() {
        "int" => format!("int {}", value.text),
        "string" => format!("string \"{}\"", value.text),
        "bool" => format!("bool {}", value.text),
        "null" => "null".to_string(),
        "object" => format!("object {}", value.text),
        _ => format!("{} {}", value.kind, value.text),
    }
}

/// The value's kind, used for type labels and error messages.
pub fn type_name(value: &Value) -> &str {
    &value.kind
}

/// Collapse whitespace outside string literals and trim the ends.
///
/// Whitespace inside quotes is data, so `"a  b"` is preserved exactly; every
/// other run of whitespace becomes one space between tokens. A backslash keeps
/// the character after it inside the string, so `\"` does not end the literal.
pub fn normalize(input: &str) -> String {
    let mut out = String::new();
    let mut in_string = false;
    let mut escaped = false;
    let mut pending_space = false;
    for ch in input.trim().chars() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        if ch == '"' {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            in_string = true;
            out.push(ch);
        } else if ch.is_whitespace() {
            pending_space = true;
        } else {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(ch);
        }
    }
    out
}

/// Infer a value from text the variables view already formatted.
///
/// The debugger keeps only display text per local, so the kind is recovered
/// from the shape: `true`/`false` are bools, an integer is an int, `null` is
/// null, a `<tag> #<id>` reference is an object and everything else is a
/// string. Floats, chars and hex fall back to string: they stay visible but
/// cannot take part in arithmetic.
pub fn value_from_text(text: &str) -> Value {
    let trimmed = text.trim();
    let kind = if matches!(trimmed, "true" | "false") {
        "bool"
    } else if trimmed == "null" {
        "null"
    } else if trimmed.parse::<i64>().is_ok() {
        "int"
    } else if is_reference(trimmed) {
        "object"
    } else {
        "string"
    };
    Value {
        kind: kind.to_string(),
        text: trimmed.to_string(),
    }
}

/// Whether `text` is a JDWP reference such as `object #12` or `array #7`.
fn is_reference(text: &str) -> bool {
    let Some((tag, id)) = text.split_once(" #") else {
        return false;
    };
    matches!(tag, "object" | "string" | "array")
        && !id.is_empty()
        && id.chars().all(|ch| ch.is_ascii_digit())
}

/// Bind the variables of one suspended frame for [`evaluate`].
///
/// `variables` are `(name, displayed value)` pairs as the debugger stores
/// them; later duplicates shadow earlier ones, matching nested scopes.
pub fn frame_from_variables(variables: &[(String, String)]) -> Vec<(String, Value)> {
    variables
        .iter()
        .map(|(name, text)| (name.clone(), value_from_text(text)))
        .collect()
}

/// Parse, evaluate and render one expression against a suspended frame.
///
/// `variables` are `(name, displayed value)` pairs from the variables view.
/// The result is the same text [`display`] produces, ready to show after `=`.
pub fn evaluate_in_frame(input: &str, variables: &[(String, String)]) -> Result<String, String> {
    let expr = parse(input)?;
    let frame = frame_from_variables(variables);
    Ok(display(&evaluate(&expr, &frame)?))
}

/// Apply one binary operator to already-evaluated operands.
fn binary(left: &Value, op: &str, right: &Value) -> Result<Value, String> {
    match (left.kind.as_str(), right.kind.as_str()) {
        ("int", "int") => {
            let a = int_of(left)?;
            let b = int_of(right)?;
            let result = match op {
                "+" => a.checked_add(b),
                "-" => a.checked_sub(b),
                "*" => a.checked_mul(b),
                "/" => {
                    // Division by zero is a user error, not a panic.
                    if b == 0 {
                        return Err("division by zero".to_string());
                    }
                    a.checked_div(b)
                }
                _ => return Err(format!("unknown operator '{op}'")),
            };
            let result = result.ok_or_else(|| "integer overflow".to_string())?;
            Ok(Value {
                kind: "int".to_string(),
                text: result.to_string(),
            })
        }
        ("string", "string") if op == "+" => Ok(Value {
            kind: "string".to_string(),
            text: format!("{}{}", left.text, right.text),
        }),
        // Bools, nulls and objects have no operators here, and mixed types
        // never combine; say which two kinds were involved.
        _ => Err(format!(
            "operator '{op}' cannot combine {} and {}",
            type_name(left),
            type_name(right)
        )),
    }
}

/// Read an `int` value back from its text payload.
fn int_of(value: &Value) -> Result<i64, String> {
    value
        .text
        .parse::<i64>()
        .map_err(|_| format!("'{}' is not a valid int", value.text))
}

fn is_identifier_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

fn is_identifier_continue(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

/// Recursive-descent parser over characters, keeping an index for error text.
struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn new(input: &str) -> Self {
        Self {
            chars: input.chars().collect(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(ch) if ch.is_whitespace()) {
            self.pos += 1;
        }
    }

    fn error(&self, message: &str) -> String {
        self.error_at(self.pos, message)
    }

    fn error_at(&self, position: usize, message: &str) -> String {
        format!("{message} at position {position}")
    }

    fn expression(&mut self) -> Result<Expr, String> {
        self.additive()
    }

    fn additive(&mut self) -> Result<Expr, String> {
        let mut expr = self.multiplicative()?;
        loop {
            self.skip_whitespace();
            let Some(op @ ('+' | '-')) = self.peek() else {
                return Ok(expr);
            };
            self.bump();
            let right = self.multiplicative()?;
            expr = Expr::Binary(Box::new(expr), op.to_string(), Box::new(right));
        }
    }

    fn multiplicative(&mut self) -> Result<Expr, String> {
        let mut expr = self.primary()?;
        loop {
            self.skip_whitespace();
            let Some(op @ ('*' | '/')) = self.peek() else {
                return Ok(expr);
            };
            self.bump();
            let right = self.primary()?;
            expr = Expr::Binary(Box::new(expr), op.to_string(), Box::new(right));
        }
    }

    fn primary(&mut self) -> Result<Expr, String> {
        self.skip_whitespace();
        match self.peek() {
            Some('(') => {
                self.bump();
                let expr = self.expression()?;
                self.skip_whitespace();
                self.expect(')')?;
                Ok(expr)
            }
            Some('"') => self.string_literal(),
            Some(ch) if ch.is_ascii_digit() => self.integer_literal(),
            Some(ch) if is_identifier_start(ch) => self.name(),
            Some(ch) => Err(self.error(&format!("unexpected character '{ch}'"))),
            None => Err(self.error("unexpected end of input")),
        }
    }

    fn integer_literal(&mut self) -> Result<Expr, String> {
        let start = self.pos;
        while matches!(self.peek(), Some(ch) if ch.is_ascii_digit()) {
            self.bump();
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        Ok(Expr::Literal(Value {
            kind: "int".to_string(),
            text,
        }))
    }

    fn string_literal(&mut self) -> Result<Expr, String> {
        let start = self.pos;
        self.bump(); // opening quote
        let mut text = String::new();
        loop {
            match self.bump() {
                Some('"') => break,
                // The backslash escapes the next character verbatim, so `\"`
                // can live inside a string.
                Some('\\') => match self.bump() {
                    Some(escaped) => text.push(escaped),
                    None => return Err(self.error_at(start, "unterminated string literal")),
                },
                Some(ch) => text.push(ch),
                None => return Err(self.error_at(start, "unterminated string literal")),
            }
        }
        Ok(Expr::Literal(Value {
            kind: "string".to_string(),
            text,
        }))
    }

    fn name(&mut self) -> Result<Expr, String> {
        let ident = self.identifier()?;
        let mut expr = match ident.as_str() {
            "true" => {
                return Ok(Expr::Literal(Value {
                    kind: "bool".to_string(),
                    text: "true".to_string(),
                }))
            }
            "false" => {
                return Ok(Expr::Literal(Value {
                    kind: "bool".to_string(),
                    text: "false".to_string(),
                }))
            }
            "null" => {
                return Ok(Expr::Literal(Value {
                    kind: "null".to_string(),
                    text: String::new(),
                }))
            }
            _ => Expr::Name(ident),
        };
        loop {
            self.skip_whitespace();
            match self.peek() {
                Some('.') => {
                    self.bump();
                    let field = self.identifier()?;
                    expr = Expr::Field(Box::new(expr), field);
                }
                Some('(') => {
                    self.bump();
                    let args = self.arguments()?;
                    expr = Expr::Call(Box::new(expr), args);
                }
                _ => return Ok(expr),
            }
        }
    }

    fn arguments(&mut self) -> Result<Vec<Expr>, String> {
        let mut args = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some(')') {
            self.bump();
            return Ok(args);
        }
        loop {
            args.push(self.expression()?);
            self.skip_whitespace();
            match self.bump() {
                Some(',') => self.skip_whitespace(),
                Some(')') => return Ok(args),
                Some(ch) => {
                    return Err(self.error_at(
                        self.pos - 1,
                        &format!("expected ',' or ')' after argument, found '{ch}'"),
                    ))
                }
                None => return Err(self.error("expected ',' or ')' after argument")),
            }
        }
    }

    fn identifier(&mut self) -> Result<String, String> {
        self.skip_whitespace();
        match self.peek() {
            Some(ch) if is_identifier_start(ch) => {}
            Some(ch) => return Err(self.error(&format!("expected identifier, found '{ch}'"))),
            None => return Err(self.error("expected identifier, found end of input")),
        }
        let start = self.pos;
        while matches!(self.peek(), Some(ch) if is_identifier_continue(ch)) {
            self.bump();
        }
        Ok(self.chars[start..self.pos].iter().collect())
    }

    fn expect(&mut self, expected: char) -> Result<(), String> {
        match self.bump() {
            Some(ch) if ch == expected => Ok(()),
            Some(ch) => Err(self.error_at(
                self.pos - 1,
                &format!("expected '{expected}', found '{ch}'"),
            )),
            None => Err(self.error(&format!(
                "expected '{expected}', found end of input"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn int(text: &str) -> Value {
        Value {
            kind: "int".to_string(),
            text: text.to_string(),
        }
    }

    fn frame() -> Vec<(String, Value)> {
        vec![
            ("count".to_string(), int("41")),
            (
                "name".to_string(),
                Value {
                    kind: "string".to_string(),
                    text: "Ada".to_string(),
                },
            ),
            (
                "ok".to_string(),
                Value {
                    kind: "bool".to_string(),
                    text: "true".to_string(),
                },
            ),
        ]
    }

    #[test]
    fn parses_an_int_and_evaluates_it_through_the_frame() {
        let expr = parse("count + 1").unwrap();
        let value = evaluate(&expr, &frame()).unwrap();
        assert_eq!(value.kind, "int");
        assert_eq!(value.text, "42");
    }

    #[test]
    fn parses_a_string_with_an_escape() {
        let expr = parse(r#""a\"b""#).unwrap();
        assert_eq!(
            expr,
            Expr::Literal(Value {
                kind: "string".to_string(),
                text: "a\"b".to_string(),
            })
        );
    }

    #[test]
    fn multiplication_binds_tighter_than_addition() {
        let value = evaluate(&parse("1 + 2 * 3").unwrap(), &[]).unwrap();
        assert_eq!(value.text, "7");
    }

    #[test]
    fn parentheses_override_precedence() {
        let value = evaluate(&parse("(1 + 2) * 3").unwrap(), &[]).unwrap();
        assert_eq!(value.text, "9");
    }

    #[test]
    fn names_are_looked_up_case_sensitively() {
        let value = evaluate(&parse("count").unwrap(), &frame()).unwrap();
        assert_eq!(value.text, "41");

        let error = evaluate(&parse("Count").unwrap(), &frame()).unwrap_err();
        assert!(error.contains("Count"), "{error}");
        assert!(error.contains("not in this frame"), "{error}");
    }

    #[test]
    fn division_by_zero_is_an_error() {
        let error = evaluate(&parse("7 / 0").unwrap(), &[]).unwrap_err();
        assert_eq!(error, "division by zero");
    }

    #[test]
    fn plus_concatenates_strings() {
        let value = evaluate(&parse(r#""hi" + " there""#).unwrap(), &[]).unwrap();
        assert_eq!(value.kind, "string");
        assert_eq!(value.text, "hi there");
    }

    #[test]
    fn calls_are_unsupported() {
        let error = evaluate(&parse("f(1, 2)").unwrap(), &[]).unwrap_err();
        assert_eq!(error, "calls cannot be evaluated in a static frame");
    }

    #[test]
    fn field_access_is_unsupported() {
        let frame = vec![(
            "foo".to_string(),
            Value {
                kind: "object".to_string(),
                text: "Foo".to_string(),
            },
        )];
        let error = evaluate(&parse("foo.bar").unwrap(), &frame).unwrap_err();
        assert!(error.contains("bar"), "{error}");
        assert!(error.contains("unsupported"), "{error}");
    }

    #[test]
    fn display_forms_match_the_variables_view() {
        assert_eq!(display(&int("42")), "int 42");
        assert_eq!(
            display(&Value {
                kind: "string".to_string(),
                text: "hi".to_string(),
            }),
            "string \"hi\""
        );
        assert_eq!(
            display(&Value {
                kind: "bool".to_string(),
                text: "true".to_string(),
            }),
            "bool true"
        );
        assert_eq!(
            display(&Value {
                kind: "null".to_string(),
                text: String::new(),
            }),
            "null"
        );
        assert_eq!(
            display(&Value {
                kind: "object".to_string(),
                text: "Foo".to_string(),
            }),
            "object Foo"
        );
        assert_eq!(type_name(&int("42")), "int");
    }

    #[test]
    fn normalize_keeps_spaces_inside_strings() {
        assert_eq!(normalize("  a   +   \"b   c\"  "), "a + \"b   c\"");
        assert_eq!(normalize("f( 1 , 2 )"), "f( 1 , 2 )");
        assert_eq!(normalize(r#""a \" b""#), r#""a \" b""#);
    }

    #[test]
    fn parse_errors_name_the_position() {
        let error = parse("1 +").unwrap_err();
        assert!(error.contains("position"), "{error}");
    }

    #[test]
    fn value_from_text_recovers_the_variables_view_kinds() {
        assert_eq!(value_from_text("42"), int("42"));
        assert_eq!(value_from_text("-7"), int("-7"));
        assert_eq!(
            value_from_text("true"),
            Value {
                kind: "bool".to_string(),
                text: "true".to_string(),
            }
        );
        assert_eq!(value_from_text("null").kind, "null");
        assert_eq!(value_from_text("object #12").kind, "object");
        assert_eq!(value_from_text("string #3").kind, "object");
        assert_eq!(value_from_text("array #7").kind, "object");
        assert_eq!(value_from_text("Ada").kind, "string");
        // Floats, hex and empty text stay strings: no arithmetic is invented.
        assert_eq!(value_from_text("1.5").kind, "string");
        assert_eq!(value_from_text("deadbeef").kind, "string");
        assert_eq!(value_from_text("").kind, "string");
    }

    #[test]
    fn evaluate_in_frame_reads_the_suspended_locals() {
        let variables = vec![
            ("count".to_string(), "41".to_string()),
            ("name".to_string(), "Ada".to_string()),
            ("ok".to_string(), "true".to_string()),
        ];
        assert_eq!(
            evaluate_in_frame("count + 1", &variables).unwrap(),
            "int 42"
        );
        assert_eq!(
            evaluate_in_frame(r#""hi " + name"#, &variables).unwrap(),
            r#"string "hi Ada""#
        );
        assert_eq!(evaluate_in_frame("ok", &variables).unwrap(), "bool true");
    }

    #[test]
    fn evaluate_in_frame_prefers_the_innermost_binding() {
        let variables = vec![
            ("count".to_string(), "1".to_string()),
            ("count".to_string(), "2".to_string()),
        ];
        assert_eq!(
            evaluate_in_frame("count * 10", &variables).unwrap(),
            "int 20"
        );
    }

    #[test]
    fn evaluate_in_frame_rejects_unknown_names_and_objects() {
        let variables = vec![("obj".to_string(), "object #9".to_string())];
        let error = evaluate_in_frame("missing + 1", &variables).unwrap_err();
        assert!(error.contains("missing"), "{error}");
        let error = evaluate_in_frame("obj.field", &variables).unwrap_err();
        assert!(error.contains("unsupported"), "{error}");
        assert!(evaluate_in_frame("1 +", &variables).is_err());
    }
}
