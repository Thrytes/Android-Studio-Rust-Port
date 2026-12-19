//! Database cell editing for the Database Inspector (parity catalog RS-266).
//!
//! The inspector shows a table as rows of nullable text cells. Editing one is
//! more than writing the new text back: the value has to be typed for the
//! column, checked against its constraints, addressed to exactly one row and
//! finally turned into SQL that the running app can execute. This module is
//! that headless half - it never opens a connection and knows nothing about
//! the UI.
//!
//! # Column affinity
//!
//! SQLite assigns every declared column type one of five affinities using
//! rules that surprise people: `VARCHAR(20)` is TEXT, `BOOLEAN` is NUMERIC and
//! an empty type is BLOB. [`Affinity::of_declared_type`] follows the rules
//! from <https://www.sqlite.org/datatype3.html> exactly, in order:
//!
//! 1. contains `INT` -> INTEGER
//! 2. contains `CHAR`, `CLOB` or `TEXT` -> TEXT
//! 3. contains `BLOB` or is empty -> BLOB
//! 4. contains `REAL`, `FLOA` or `DOUB` -> REAL
//! 5. otherwise -> NUMERIC
//!
//! Matching is ASCII-case-insensitive, so `varchar(20)` and `VARCHAR(20)`
//! agree.
//!
//! # Cell input format
//!
//! [`parse_cell`] turns what the user typed into a [`Value`]:
//!
//! - `NULL` (any case, surrounding whitespace ignored) is SQL NULL for every
//!   affinity.
//! - `'text'` is an explicit text literal; a doubled `''` is one quote.
//!   Quoting is exact: no affinity conversion is applied, which is also how
//!   text is stored in a numeric column.
//! - `x'00AB'` (or `X'00ab'`) is a blob literal with an even number of hex
//!   digits; `x''` is the empty blob.
//! - A decimal number (`42`, `-7`, `1.5`, `.5`, `1e3`) is typed by the
//!   column's affinity the way SQLite would store it: TEXT stores its
//!   normalized text, REAL stores a real, and INTEGER/NUMERIC keep an integer
//!   when the value is integral and store a real otherwise.
//! - Anything else is text for TEXT and BLOB affinity. A column with numeric
//!   affinity rejects it, because `12abc` in an INTEGER column is nearly
//!   always a typo; quote it (`'12abc'`) to store it as text anyway.
//!
//! Unquoted text keeps its exact characters, surrounding whitespace
//! included; whitespace is only ignored when the input is recognised as
//! NULL, as a literal or as a number. Malformed input - an unterminated
//! quote, trailing junk after a literal, an odd blob - is an [`EditError`],
//! never a panic.
//!
//! # Generated SQL
//!
//! [`update_statement`] produces one statement per edit:
//!
//! ```text
//! UPDATE "users" SET "email" = 'a@b.c' WHERE "id" = 7
//! ```
//!
//! Identifiers are always double-quoted (an embedded `"` is doubled), text
//! literals double their quotes, blobs become `X'..'`, and a NULL key part
//! uses `IS NULL` because `= NULL` never matches. A row without a usable key
//! is addressed by `rowid`. Text containing a NUL byte is emitted as
//! `CAST(X'..' AS TEXT)` so the byte survives the round trip.
//!
//! [`PendingEdits`] stages several edits, one per cell, and renders them in
//! commit order; [`ResultSet`] ties the pieces together for one open table
//! and validates an edit against the rows already on screen.

use std::fmt::{self, Write as _};

// ---------------------------------------------------------------- affinity

/// How SQLite compares and stores a column's values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Affinity {
    Integer,
    Text,
    Blob,
    Real,
    Numeric,
}

impl Affinity {
    /// Affinity SQLite derives from a declared column type.
    ///
    /// The checks run in SQLite's documented order, so `INTEGER` wins over
    /// the `CHAR` in a hypothetical type containing both.
    pub fn of_declared_type(declared: &str) -> Affinity {
        let upper = declared.to_ascii_uppercase();
        if upper.contains("INT") {
            Affinity::Integer
        } else if upper.contains("CHAR") || upper.contains("CLOB") || upper.contains("TEXT") {
            Affinity::Text
        } else if upper.contains("BLOB") || upper.trim().is_empty() {
            Affinity::Blob
        } else if upper.contains("REAL") || upper.contains("FLOA") || upper.contains("DOUB") {
            Affinity::Real
        } else {
            Affinity::Numeric
        }
    }

    /// Lower-case name used in messages.
    pub fn name(self) -> &'static str {
        match self {
            Affinity::Integer => "integer",
            Affinity::Text => "text",
            Affinity::Blob => "blob",
            Affinity::Real => "real",
            Affinity::Numeric => "numeric",
        }
    }
}

impl fmt::Display for Affinity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

// ------------------------------------------------------------------- value

/// One SQLite value, i.e. one of the five storage classes.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl Value {
    /// True for SQL NULL.
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// SQLite storage-class name: `null`, `integer`, `real`, `text` or `blob`.
    pub fn storage_class(&self) -> &'static str {
        match self {
            Value::Null => "null",
            Value::Integer(_) => "integer",
            Value::Real(_) => "real",
            Value::Text(_) => "text",
            Value::Blob(_) => "blob",
        }
    }
}

// ------------------------------------------------------------------ column

/// One column of an editable result set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub declared_type: String,
    pub not_null: bool,
    pub primary_key: bool,
}

impl Column {
    /// A nullable, non-key column with the given declared type.
    pub fn new(name: &str, declared_type: &str) -> Self {
        Column {
            name: name.to_string(),
            declared_type: declared_type.to_string(),
            not_null: false,
            primary_key: false,
        }
    }

    /// The affinity SQLite applies to this column.
    pub fn affinity(&self) -> Affinity {
        Affinity::of_declared_type(&self.declared_type)
    }

    /// Check a new value against the column's constraints.
    ///
    /// Only NOT NULL is modelled here; uniqueness needs the other rows and is
    /// handled by [`ResultSet::stage`]. A primary-key column is treated as
    /// NOT NULL because it addresses rows, even in SQLite's corner case where
    /// a non-rowid primary key may hold NULL.
    pub fn check(&self, value: &Value) -> Result<(), EditError> {
        if value.is_null() && (self.not_null || self.primary_key) {
            return Err(EditError::NotNull {
                column: self.name.clone(),
            });
        }
        Ok(())
    }
}

// ------------------------------------------------------------------- error

/// Why a cell edit was rejected.
#[derive(Debug, Clone, PartialEq)]
pub enum EditError {
    /// A table or column name was empty.
    EmptyIdentifier,
    /// A row key had no columns.
    EmptyKey,
    /// The row index is outside the result set.
    NoSuchRow(usize),
    /// The column name does not belong to the result set.
    UnknownColumn(String),
    /// NULL was given for a NOT NULL (or primary-key) column.
    NotNull { column: String },
    /// Bare text was given for a column with numeric affinity.
    NotANumber { input: String, affinity: Affinity },
    /// A text literal was never closed.
    UnterminatedText { input: String },
    /// Something followed a closed literal.
    TrailingText { input: String },
    /// A blob literal had odd length or a non-hex digit.
    InvalidBlob { input: String },
    /// The new key value already addresses another row.
    DuplicateKey { column: String, value: String },
}

impl fmt::Display for EditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::EmptyIdentifier => {
                formatter.write_str("table and column names must not be empty")
            }
            EditError::EmptyKey => formatter.write_str("a row key needs at least one column"),
            EditError::NoSuchRow(row) => write!(formatter, "row {row} is not in the result set"),
            EditError::UnknownColumn(column) => write!(formatter, "unknown column `{column}`"),
            EditError::NotNull { column } => {
                write!(formatter, "column `{column}` does not accept NULL")
            }
            EditError::NotANumber { input, affinity } => {
                write!(formatter, "`{input}` is not a number for a {affinity} column")
            }
            EditError::UnterminatedText { input } => {
                write!(formatter, "unterminated text literal: {input}")
            }
            EditError::TrailingText { input } => {
                write!(formatter, "unexpected text after a literal: {input}")
            }
            EditError::InvalidBlob { input } => {
                write!(formatter, "not a valid blob literal: {input}")
            }
            EditError::DuplicateKey { column, value } => {
                write!(formatter, "column `{column}` already has the key value {value}")
            }
        }
    }
}

impl std::error::Error for EditError {}

// ----------------------------------------------------------------- parsing

/// Parse what the user typed into a value for a column of `affinity`.
///
/// See the module documentation for the accepted input format. The returned
/// value is already typed for the column; constraints such as NOT NULL are
/// checked separately by [`Column::check`].
pub fn parse_cell(input: &str, affinity: Affinity) -> Result<Value, EditError> {
    let trimmed = input.trim();
    if trimmed.eq_ignore_ascii_case("NULL") {
        return Ok(Value::Null);
    }
    if trimmed.starts_with('\'') {
        return parse_text_literal(trimmed);
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && matches!(bytes[0], b'x' | b'X') && bytes[1] == b'\'' {
        return parse_blob_literal(trimmed);
    }
    if let Some(number) = parse_number(trimmed) {
        return Ok(coerce_number(number, affinity));
    }
    match affinity {
        // No conversion for these two: BLOB affinity leaves text alone.
        Affinity::Text | Affinity::Blob => Ok(Value::Text(input.to_string())),
        _ => Err(EditError::NotANumber {
            input: trimmed.to_string(),
            affinity,
        }),
    }
}

/// Decode `'text'`, with `''` standing for one quote.
fn parse_text_literal(input: &str) -> Result<Value, EditError> {
    let mut chars = input.chars().peekable();
    chars.next(); // the opening quote, checked by the caller
    let mut text = String::new();
    loop {
        match chars.next() {
            None => {
                return Err(EditError::UnterminatedText {
                    input: input.to_string(),
                })
            }
            Some('\'') => {
                if chars.peek() == Some(&'\'') {
                    chars.next();
                    text.push('\'');
                } else if chars.all(|ch| ch.is_whitespace()) {
                    return Ok(Value::Text(text));
                } else {
                    return Err(EditError::TrailingText {
                        input: input.to_string(),
                    });
                }
            }
            Some(ch) => text.push(ch),
        }
    }
}

/// Decode `x'hex'.`
fn parse_blob_literal(input: &str) -> Result<Value, EditError> {
    let bytes = input.as_bytes();
    let valid_shape = bytes.len() >= 3 && bytes[1] == b'\'' && bytes[bytes.len() - 1] == b'\'';
    if !valid_shape {
        return Err(EditError::InvalidBlob {
            input: input.to_string(),
        });
    }
    let body = &bytes[2..bytes.len() - 1];
    if body.len() % 2 != 0 {
        return Err(EditError::InvalidBlob {
            input: input.to_string(),
        });
    }
    let mut blob = Vec::with_capacity(body.len() / 2);
    for pair in body.chunks(2) {
        let Some(high) = hex_digit(pair[0]) else {
            return Err(EditError::InvalidBlob {
                input: input.to_string(),
            });
        };
        let Some(low) = hex_digit(pair[1]) else {
            return Err(EditError::InvalidBlob {
                input: input.to_string(),
            });
        };
        blob.push(high << 4 | low);
    }
    Ok(Value::Blob(blob))
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// A parsed number before the column affinity is applied.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Number {
    Integer(i64),
    Real(f64),
}

impl Number {
    fn as_f64(self) -> f64 {
        match self {
            Number::Integer(value) => value as f64,
            Number::Real(value) => value,
        }
    }
}

/// Parse a decimal integer or real, or `None` for anything else.
///
/// Rust's float parser accepts `inf` and `NaN`, which are not SQL numbers, so
/// the grammar is checked first. Integers that do not fit in `i64` fall
/// through to a real, exactly like SQLite.
fn parse_number(text: &str) -> Option<Number> {
    if text.is_empty() {
        return None;
    }
    if let Ok(value) = text.parse::<i64>() {
        return Some(Number::Integer(value));
    }
    if !is_decimal_number(text) {
        return None;
    }
    text.parse::<f64>().ok().map(Number::Real)
}

/// `[+-]? ( digits [ '.' digits* ] | '.' digits ) ( [eE] [+-]? digits )?`
fn is_decimal_number(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut index = 0;
    if matches!(bytes.get(index), Some(b'+') | Some(b'-')) {
        index += 1;
    }
    let integer_start = index;
    while matches!(bytes.get(index), Some(b'0'..=b'9')) {
        index += 1;
    }
    let integer_digits = index - integer_start;
    let mut fraction_digits = 0;
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let fraction_start = index;
        while matches!(bytes.get(index), Some(b'0'..=b'9')) {
            index += 1;
        }
        fraction_digits = index - fraction_start;
    }
    if integer_digits == 0 && fraction_digits == 0 {
        return false;
    }
    if matches!(bytes.get(index), Some(b'e') | Some(b'E')) {
        index += 1;
        if matches!(bytes.get(index), Some(b'+') | Some(b'-')) {
            index += 1;
        }
        let exponent_start = index;
        while matches!(bytes.get(index), Some(b'0'..=b'9')) {
            index += 1;
        }
        if index == exponent_start {
            return false;
        }
    }
    index == bytes.len()
}

/// Apply a column's affinity to a parsed number.
fn coerce_number(number: Number, affinity: Affinity) -> Value {
    match affinity {
        Affinity::Text => Value::Text(number_text(number)),
        Affinity::Real => Value::Real(number.as_f64()),
        Affinity::Blob => match number {
            Number::Integer(value) => Value::Integer(value),
            Number::Real(value) => Value::Real(value),
        },
        Affinity::Integer | Affinity::Numeric => match number {
            Number::Integer(value) => Value::Integer(value),
            Number::Real(value) => {
                // SQLite keeps the real unless it converts losslessly to an
                // integer. `i64::MAX as f64` rounds up to 2^63, so the upper
                // bound is exclusive to keep 2^63 itself a real.
                let in_range = value >= -9_223_372_036_854_775_808.0
                    && value < 9_223_372_036_854_775_808.0;
                if value.is_finite() && value.fract() == 0.0 && in_range {
                    Value::Integer(value as i64)
                } else {
                    Value::Real(value)
                }
            }
        },
    }
}

fn number_text(number: Number) -> String {
    match number {
        Number::Integer(value) => value.to_string(),
        Number::Real(value) => real_text(value),
    }
}

// ---------------------------------------------------------------- rendering

/// Display text for one cell value.
///
/// Text is returned unchanged and blobs as `X'..'`. A real that is integral
/// keeps a `.0` so it still reads as a real. NaN is shown as `NULL` because
/// SQLite stores it as NULL, and infinities as `9e999` / `-9e999`.
pub fn format_value(value: &Value) -> String {
    match value {
        Value::Null => "NULL".to_string(),
        Value::Integer(value) => value.to_string(),
        Value::Real(value) => real_text(*value),
        Value::Text(text) => text.clone(),
        Value::Blob(bytes) => blob_literal(bytes),
    }
}

/// Shortest text that still reads back as a real.
fn real_text(value: f64) -> String {
    if value.is_nan() {
        return "NULL".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 {
            "9e999".to_string()
        } else {
            "-9e999".to_string()
        };
    }
    let text = format!("{value}");
    if text.contains('.') || text.contains('e') || text.contains('E') {
        text
    } else {
        format!("{text}.0")
    }
}

/// SQL literal for one value, safe to paste into a statement.
///
/// Text doubles its quotes, blobs become `X'..'`, and text containing a NUL
/// byte becomes `CAST(X'..' AS TEXT)` because a plain literal would be cut at
/// the NUL by SQLite's parser.
pub fn sql_literal(value: &Value) -> String {
    match value {
        Value::Null => "NULL".to_string(),
        Value::Integer(value) => value.to_string(),
        Value::Real(value) => real_text(*value),
        Value::Text(text) => {
            if text.contains('\0') {
                format!("CAST({} AS TEXT)", blob_literal(text.as_bytes()))
            } else {
                text_literal(text)
            }
        }
        Value::Blob(bytes) => blob_literal(bytes),
    }
}

fn text_literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\'');
    for ch in text.chars() {
        if ch == '\'' {
            out.push('\'');
        }
        out.push(ch);
    }
    out.push('\'');
    out
}

fn blob_literal(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(3 + bytes.len() * 2);
    out.push_str("X'");
    for byte in bytes {
        // Writing into a String cannot fail.
        let _ = write!(out, "{byte:02X}");
    }
    out.push('\'');
    out
}

/// Quote an SQL identifier with double quotes, doubling embedded quotes.
///
/// Everything is quoted, even a plain name, so a column called `select` or
/// `a b` needs no special case. An empty name becomes `""`.
pub fn quote_identifier(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 2);
    out.push('"');
    for ch in name.chars() {
        if ch == '"' {
            out.push('"');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

// --------------------------------------------------------------- row keys

/// How one row is addressed in an UPDATE.
#[derive(Debug, Clone, PartialEq)]
pub enum RowKey {
    /// The implicit SQLite rowid, for tables without a usable primary key.
    RowId(i64),
    /// Primary-key columns and their values, in key order.
    Columns(Vec<(String, Value)>),
}

impl RowKey {
    /// A key on the implicit rowid.
    pub fn rowid(id: i64) -> Self {
        RowKey::RowId(id)
    }

    /// A key on the given column values.
    pub fn columns(columns: Vec<(String, Value)>) -> Self {
        RowKey::Columns(columns)
    }

    /// SQL condition that matches exactly this row.
    ///
    /// Every part is `"column" = <literal>`, except NULL which needs
    /// `IS NULL` because `= NULL` is never true. An empty column list is an
    /// error: an UPDATE with no WHERE clause would change every row.
    pub fn where_clause(&self) -> Result<String, EditError> {
        match self {
            RowKey::RowId(id) => Ok(format!("rowid = {id}")),
            RowKey::Columns(columns) => {
                if columns.is_empty() {
                    return Err(EditError::EmptyKey);
                }
                let mut parts = Vec::with_capacity(columns.len());
                for (name, value) in columns {
                    if name.is_empty() {
                        return Err(EditError::EmptyIdentifier);
                    }
                    if value.is_null() {
                        parts.push(format!("{} IS NULL", quote_identifier(name)));
                    } else {
                        parts.push(format!(
                            "{} = {}",
                            quote_identifier(name),
                            sql_literal(value)
                        ));
                    }
                }
                Ok(parts.join(" AND "))
            }
        }
    }
}

/// Build the UPDATE for one cell change:
/// `UPDATE "table" SET "column" = <value> WHERE <key>`.
///
/// The key's WHERE clause is built by [`RowKey::where_clause`], so an empty
/// table name, column name or key is rejected rather than producing a
/// statement that touches every row.
pub fn update_statement(
    table: &str,
    column: &str,
    value: &Value,
    key: &RowKey,
) -> Result<String, EditError> {
    if table.is_empty() || column.is_empty() {
        return Err(EditError::EmptyIdentifier);
    }
    Ok(format!(
        "UPDATE {} SET {} = {} WHERE {}",
        quote_identifier(table),
        quote_identifier(column),
        sql_literal(value),
        key.where_clause()?
    ))
}

// ------------------------------------------------------------ staged edits

/// One staged change of a single cell.
#[derive(Debug, Clone, PartialEq)]
pub struct CellEdit {
    pub table: String,
    pub column: String,
    pub value: Value,
    pub key: RowKey,
}

impl CellEdit {
    pub fn new(table: &str, column: &str, value: Value, key: RowKey) -> Self {
        CellEdit {
            table: table.to_string(),
            column: column.to_string(),
            value,
            key,
        }
    }

    /// The UPDATE this edit will run.
    pub fn statement(&self) -> Result<String, EditError> {
        update_statement(&self.table, &self.column, &self.value, &self.key)
    }
}

/// Edits staged for commit, one per cell.
///
/// Staging the same table, column and row key again replaces the earlier edit
/// (names compare ASCII-case-insensitively, like SQLite identifiers) and
/// returns it, so the caller can offer an undo. Order is commit order and is
/// preserved when an edit is replaced.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PendingEdits {
    edits: Vec<CellEdit>,
}

impl PendingEdits {
    pub fn new() -> Self {
        PendingEdits::default()
    }

    /// Stage one edit, returning the edit it replaced, if any.
    pub fn stage(&mut self, edit: CellEdit) -> Option<CellEdit> {
        for slot in &mut self.edits {
            if slot.table.eq_ignore_ascii_case(&edit.table)
                && slot.column.eq_ignore_ascii_case(&edit.column)
                && slot.key == edit.key
            {
                return Some(std::mem::replace(slot, edit));
            }
        }
        self.edits.push(edit);
        None
    }

    /// The staged edit for one cell.
    pub fn get(&self, table: &str, column: &str, key: &RowKey) -> Option<&CellEdit> {
        self.edits.iter().find(|edit| {
            edit.table.eq_ignore_ascii_case(table)
                && edit.column.eq_ignore_ascii_case(column)
                && &edit.key == key
        })
    }

    /// Remove and return the staged edit for one cell.
    pub fn revert(&mut self, table: &str, column: &str, key: &RowKey) -> Option<CellEdit> {
        let index = self.edits.iter().position(|edit| {
            edit.table.eq_ignore_ascii_case(table)
                && edit.column.eq_ignore_ascii_case(column)
                && &edit.key == key
        })?;
        Some(self.edits.remove(index))
    }

    /// Drop every staged edit.
    pub fn revert_all(&mut self) {
        self.edits.clear();
    }

    pub fn len(&self) -> usize {
        self.edits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }

    /// Staged edits in commit order.
    pub fn edits(&self) -> &[CellEdit] {
        &self.edits
    }

    /// One UPDATE per staged edit, in commit order.
    ///
    /// The statements are independent: each WHERE clause uses the key as it
    /// was when staged. Editing a key column of a row and another column of
    /// the same row in one batch is therefore only safe in key-last order,
    /// which is the caller's decision.
    pub fn statements(&self) -> Result<Vec<String>, EditError> {
        self.edits.iter().map(CellEdit::statement).collect()
    }

    /// One-line count for the commit button, e.g. `2 pending edit(s) in 1 table(s)`.
    pub fn summary(&self) -> String {
        let mut tables: Vec<&str> = Vec::new();
        for edit in &self.edits {
            if !tables
                .iter()
                .any(|table| table.eq_ignore_ascii_case(&edit.table))
            {
                tables.push(&edit.table);
            }
        }
        format!("{} pending edit(s) in {} table(s)", self.edits.len(), tables.len())
    }
}

// -------------------------------------------------------------- result set

/// One row of an editable result set, addressed by its key.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub key: RowKey,
    pub values: Vec<Value>,
}

impl Row {
    pub fn new(key: RowKey, values: Vec<Value>) -> Self {
        Row { key, values }
    }

    /// The value at `index`, or `None` when the row is shorter.
    pub fn value(&self, index: usize) -> Option<&Value> {
        self.values.get(index)
    }
}

/// An open table being edited: its columns and the rows on screen.
///
/// [`ResultSet::stage`] is the single entry point that parses the typed text,
/// checks the column constraints and the primary-key uniqueness, and returns
/// the [`CellEdit`] ready for a [`PendingEdits`] queue.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultSet {
    pub table: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
}

impl ResultSet {
    /// An empty result set for `table`.
    pub fn new(table: &str, columns: Vec<Column>) -> Self {
        ResultSet {
            table: table.to_string(),
            columns,
            rows: Vec::new(),
        }
    }

    /// Index of a column by name, ignoring ASCII case.
    pub fn column_index(&self, name: &str) -> Option<usize> {
        self.columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case(name))
    }

    /// The named column, ignoring ASCII case.
    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns.get(self.column_index(name)?)
    }

    /// The value at `row`/`column`, or `None` when either is missing.
    pub fn value(&self, row: usize, column: &str) -> Option<&Value> {
        let index = self.column_index(column)?;
        self.rows.get(row)?.value(index)
    }

    /// Validate and turn typed text into a staged edit for one cell.
    ///
    /// The input is parsed with the column's affinity, checked against NOT
    /// NULL, and - when the column is part of a composite primary key - checked
    /// against every other row's key so two rows cannot end up with the same
    /// address. On success the returned edit carries the row's current key in
    /// its WHERE clause, not the edited one.
    pub fn stage(&self, row: usize, column: &str, input: &str) -> Result<CellEdit, EditError> {
        let Some(target) = self.rows.get(row) else {
            return Err(EditError::NoSuchRow(row));
        };
        let Some(index) = self.column_index(column) else {
            return Err(EditError::UnknownColumn(column.to_string()));
        };
        let column = &self.columns[index];
        let value = parse_cell(input, column.affinity())?;
        column.check(&value)?;

        if let RowKey::Columns(parts) = &target.key {
            if parts
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(&column.name))
            {
                let mut candidate = parts.clone();
                for part in &mut candidate {
                    if part.0.eq_ignore_ascii_case(&column.name) {
                        part.1 = value.clone();
                    }
                }
                for (other_index, other) in self.rows.iter().enumerate() {
                    if other_index != row && keys_match(&candidate, &other.key) {
                        return Err(EditError::DuplicateKey {
                            column: column.name.clone(),
                            value: format_value(&value),
                        });
                    }
                }
            }
        }

        Ok(CellEdit::new(
            &self.table,
            &column.name,
            value,
            target.key.clone(),
        ))
    }
}

/// Does a candidate composite key equal `other`?
fn keys_match(candidate: &[(String, Value)], other: &RowKey) -> bool {
    let RowKey::Columns(parts) = other else {
        return false;
    };
    candidate.len() == parts.len()
        && candidate
            .iter()
            .zip(parts)
            .all(|((left_name, left), (right_name, right))| {
                left_name.eq_ignore_ascii_case(right_name) && left == right
            })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn affinity_sample() -> Vec<(&'static str, Affinity)> {
        vec![
            ("INTEGER", Affinity::Integer),
            ("BIGINT", Affinity::Integer),
            ("UNSIGNED BIG INT", Affinity::Integer),
            ("int", Affinity::Integer),
            ("TEXT", Affinity::Text),
            ("VARCHAR(255)", Affinity::Text),
            ("CHARACTER(20)", Affinity::Text),
            ("CLOB", Affinity::Text),
            ("BLOB", Affinity::Blob),
            ("", Affinity::Blob),
            ("   ", Affinity::Blob),
            ("REAL", Affinity::Real),
            ("DOUBLE PRECISION", Affinity::Real),
            ("FLOAT", Affinity::Real),
            ("NUMERIC", Affinity::Numeric),
            ("DECIMAL(10,5)", Affinity::Numeric),
            ("BOOLEAN", Affinity::Numeric),
            ("DATE", Affinity::Numeric),
            ("BINARY", Affinity::Numeric),
        ]
    }

    fn users_columns() -> Vec<Column> {
        vec![
            Column {
                name: "id".to_string(),
                declared_type: "INTEGER".to_string(),
                not_null: true,
                primary_key: true,
            },
            Column {
                name: "email".to_string(),
                declared_type: "VARCHAR(120)".to_string(),
                not_null: true,
                primary_key: false,
            },
            Column::new("age", "INTEGER"),
            Column::new("balance", "NUMERIC"),
            Column::new("note", "TEXT"),
            Column::new("avatar", "BLOB"),
        ]
    }

    fn users_key(id: i64) -> RowKey {
        RowKey::columns(vec![("id".to_string(), Value::Integer(id))])
    }

    fn sample_row(id: i64, email: &str) -> Row {
        Row::new(
            users_key(id),
            vec![
                Value::Integer(id),
                Value::Text(email.to_string()),
                Value::Integer(30),
                Value::Real(12.5),
                Value::Text("hello".to_string()),
                Value::Null,
            ],
        )
    }

    #[test]
    fn affinity_follows_sqlite_rules() {
        for (declared, expected) in affinity_sample() {
            assert_eq!(
                Affinity::of_declared_type(declared),
                expected,
                "declared type {declared:?}"
            );
        }
    }

    #[test]
    fn affinity_names_are_stable() {
        assert_eq!(Affinity::Integer.to_string(), "integer");
        assert_eq!(Affinity::Text.to_string(), "text");
        assert_eq!(Affinity::Blob.to_string(), "blob");
        assert_eq!(Affinity::Real.to_string(), "real");
        assert_eq!(Affinity::Numeric.to_string(), "numeric");
    }

    #[test]
    fn null_keyword_is_recognised_for_every_affinity() {
        for affinity in [
            Affinity::Integer,
            Affinity::Text,
            Affinity::Blob,
            Affinity::Real,
            Affinity::Numeric,
        ] {
            assert_eq!(parse_cell("NULL", affinity), Ok(Value::Null));
            assert_eq!(parse_cell("  null  ", affinity), Ok(Value::Null));
        }
        // Quoting keeps the word as text.
        assert_eq!(
            parse_cell("'NULL'", Affinity::Text),
            Ok(Value::Text("NULL".to_string()))
        );
    }

    #[test]
    fn quoted_text_is_exact_and_unescapes()
    {
        assert_eq!(
            parse_cell("'it''s fine'", Affinity::Text),
            Ok(Value::Text("it's fine".to_string()))
        );
        assert_eq!(
            parse_cell("'42'", Affinity::Integer),
            Ok(Value::Text("42".to_string()))
        );
        assert_eq!(
            parse_cell("'héllo 😀'", Affinity::Text),
            Ok(Value::Text("héllo 😀".to_string()))
        );
        assert_eq!(
            parse_cell("''", Affinity::Text),
            Ok(Value::Text(String::new()))
        );
    }

    #[test]
    fn unterminated_text_literal_is_an_error() {
        assert_eq!(
            parse_cell("'abc", Affinity::Text),
            Err(EditError::UnterminatedText {
                input: "'abc".to_string()
            })
        );
        assert!(parse_cell("'", Affinity::Text).is_err());
    }

    #[test]
    fn trailing_text_after_literal_is_an_error() {
        assert_eq!(
            parse_cell("'a' || 'b'", Affinity::Text),
            Err(EditError::TrailingText {
                input: "'a' || 'b'".to_string()
            })
        );
        // Whitespace after the closing quote is fine.
        assert_eq!(
            parse_cell("'a'  ", Affinity::Text),
            Ok(Value::Text("a".to_string()))
        );
    }

    #[test]
    fn blob_literals_decode_hex() {
        assert_eq!(
            parse_cell("x'00AB'", Affinity::Blob),
            Ok(Value::Blob(vec![0x00, 0xAB]))
        );
        assert_eq!(
            parse_cell("X'deadbeef'", Affinity::Text),
            Ok(Value::Blob(vec![0xDE, 0xAD, 0xBE, 0xEF]))
        );
        assert_eq!(parse_cell("x''", Affinity::Blob), Ok(Value::Blob(Vec::new())));
    }

    #[test]
    fn malformed_blob_literals_are_errors() {
        for input in ["x'0'", "x'zz'", "x'00", "x'0G'", "x'"] {
            assert!(
                matches!(
                    parse_cell(input, Affinity::Blob),
                    Err(EditError::InvalidBlob { .. })
                ),
                "input {input:?}"
            );
        }
    }

    #[test]
    fn integer_input_stays_integer() {
        assert_eq!(parse_cell("42", Affinity::Integer), Ok(Value::Integer(42)));
        assert_eq!(parse_cell("+7", Affinity::Integer), Ok(Value::Integer(7)));
        assert_eq!(parse_cell("-3", Affinity::Integer), Ok(Value::Integer(-3)));
        assert_eq!(parse_cell("007", Affinity::Integer), Ok(Value::Integer(7)));
        assert_eq!(
            parse_cell("  42  ", Affinity::Integer),
            Ok(Value::Integer(42))
        );
    }

    #[test]
    fn integral_real_becomes_integer_for_numeric_affinity() {
        assert_eq!(parse_cell("2.0", Affinity::Numeric), Ok(Value::Integer(2)));
        assert_eq!(parse_cell("1e3", Affinity::Numeric), Ok(Value::Integer(1000)));
        assert_eq!(parse_cell("1.5", Affinity::Numeric), Ok(Value::Real(1.5)));
        assert_eq!(parse_cell("2.0", Affinity::Integer), Ok(Value::Integer(2)));
    }

    #[test]
    fn real_affinity_widens_integers() {
        assert_eq!(parse_cell("2", Affinity::Real), Ok(Value::Real(2.0)));
        assert_eq!(parse_cell("1.5", Affinity::Real), Ok(Value::Real(1.5)));
        assert_eq!(parse_cell(".5", Affinity::Real), Ok(Value::Real(0.5)));
        assert_eq!(parse_cell("1.", Affinity::Real), Ok(Value::Real(1.0)));
    }

    #[test]
    fn text_affinity_normalises_numbers() {
        assert_eq!(
            parse_cell("42", Affinity::Text),
            Ok(Value::Text("42".to_string()))
        );
        assert_eq!(
            parse_cell("1.50", Affinity::Text),
            Ok(Value::Text("1.5".to_string()))
        );
        assert_eq!(
            parse_cell("2", Affinity::Text),
            Ok(Value::Text("2".to_string()))
        );
    }

    #[test]
    fn blob_affinity_keeps_the_storage_class() {
        assert_eq!(parse_cell("42", Affinity::Blob), Ok(Value::Integer(42)));
        assert_eq!(
            parse_cell("hello", Affinity::Blob),
            Ok(Value::Text("hello".to_string()))
        );
    }

    #[test]
    fn text_keeps_its_exact_characters() {
        assert_eq!(
            parse_cell("  hello  ", Affinity::Text),
            Ok(Value::Text("  hello  ".to_string()))
        );
        assert_eq!(
            parse_cell("héllo", Affinity::Text),
            Ok(Value::Text("héllo".to_string()))
        );
        assert_eq!(
            parse_cell("", Affinity::Text),
            Ok(Value::Text(String::new()))
        );
    }

    #[test]
    fn numeric_affinity_rejects_bare_text() {
        for affinity in [Affinity::Integer, Affinity::Real, Affinity::Numeric] {
            assert_eq!(
                parse_cell("12abc", affinity),
                Err(EditError::NotANumber {
                    input: "12abc".to_string(),
                    affinity
                })
            );
            assert_eq!(
                parse_cell("", affinity),
                Err(EditError::NotANumber {
                    input: String::new(),
                    affinity
                })
            );
        }
    }

    #[test]
    fn quoted_text_bypasses_numeric_affinity() {
        assert_eq!(
            parse_cell("'12abc'", Affinity::Integer),
            Ok(Value::Text("12abc".to_string()))
        );
    }

    #[test]
    fn scientific_notation_is_a_number() {
        assert_eq!(parse_cell("1e3", Affinity::Real), Ok(Value::Real(1000.0)));
        assert_eq!(parse_cell("-1.5e-2", Affinity::Real), Ok(Value::Real(-0.015)));
        assert_eq!(parse_cell("+.5e2", Affinity::Real), Ok(Value::Real(50.0)));
    }

    #[test]
    fn non_finite_words_are_not_numbers() {
        for input in ["inf", "NaN", "Infinity", "1e", "e3", ".", "+", "1.2.3", "0x10"] {
            assert!(
                parse_cell(input, Affinity::Real).is_err(),
                "input {input:?} should not parse as a number"
            );
            assert_eq!(
                parse_cell(input, Affinity::Text),
                Ok(Value::Text(input.to_string())),
                "text affinity keeps {input:?}"
            );
        }
    }

    #[test]
    fn oversized_integer_becomes_real() {
        let value = parse_cell("9223372036854775808", Affinity::Numeric).unwrap();
        assert_eq!(value, Value::Real(9_223_372_036_854_775_808.0));
        // The negative edge still fits.
        assert_eq!(
            parse_cell("-9223372036854775808", Affinity::Integer),
            Ok(Value::Integer(i64::MIN))
        );
    }

    #[test]
    fn format_value_renders_each_storage_class() {
        assert_eq!(format_value(&Value::Null), "NULL");
        assert_eq!(format_value(&Value::Integer(-7)), "-7");
        assert_eq!(format_value(&Value::Real(2.0)), "2.0");
        assert_eq!(format_value(&Value::Real(1.25)), "1.25");
        assert_eq!(format_value(&Value::Text("a b".to_string())), "a b");
        assert_eq!(format_value(&Value::Blob(vec![0x00, 0xAB])), "X'00AB'");
        assert_eq!(format_value(&Value::Real(f64::NAN)), "NULL");
    }

    #[test]
    fn storage_class_names_match_sqlite() {
        assert_eq!(Value::Null.storage_class(), "null");
        assert_eq!(Value::Integer(1).storage_class(), "integer");
        assert_eq!(Value::Real(1.0).storage_class(), "real");
        assert_eq!(Value::Text(String::new()).storage_class(), "text");
        assert_eq!(Value::Blob(Vec::new()).storage_class(), "blob");
    }

    #[test]
    fn sql_literal_quotes_text_and_blobs() {
        assert_eq!(sql_literal(&Value::Null), "NULL");
        assert_eq!(sql_literal(&Value::Integer(7)), "7");
        assert_eq!(sql_literal(&Value::Real(2.5)), "2.5");
        assert_eq!(sql_literal(&Value::Real(2.0)), "2.0");
        assert_eq!(
            sql_literal(&Value::Text("it's a\nline".to_string())),
            "'it''s a\nline'"
        );
        assert_eq!(sql_literal(&Value::Blob(vec![0xDE, 0xAD])), "X'DEAD'");
    }

    #[test]
    fn sql_literal_handles_nul_text() {
        // A plain literal would be cut at the NUL, so the exact bytes are
        // cast back to text instead.
        assert_eq!(
            sql_literal(&Value::Text("a\0b".to_string())),
            "CAST(X'610062' AS TEXT)"
        );
    }

    #[test]
    fn sql_literal_maps_non_finite_reals() {
        assert_eq!(sql_literal(&Value::Real(f64::NAN)), "NULL");
        assert_eq!(sql_literal(&Value::Real(f64::INFINITY)), "9e999");
        assert_eq!(sql_literal(&Value::Real(f64::NEG_INFINITY)), "-9e999");
    }

    #[test]
    fn quote_identifier_doubles_quotes() {
        assert_eq!(quote_identifier("users"), "\"users\"");
        assert_eq!(quote_identifier("we\"ird"), "\"we\"\"ird\"");
        assert_eq!(quote_identifier("a b"), "\"a b\"");
        assert_eq!(quote_identifier(""), "\"\"");
        assert_eq!(quote_identifier("select"), "\"select\"");
    }

    #[test]
    fn where_clause_for_rowid() {
        assert_eq!(RowKey::rowid(9).where_clause().unwrap(), "rowid = 9");
    }

    #[test]
    fn where_clause_uses_is_null() {
        let key = RowKey::columns(vec![
            ("id".to_string(), Value::Integer(7)),
            ("tenant".to_string(), Value::Null),
        ]);
        assert_eq!(
            key.where_clause().unwrap(),
            "\"id\" = 7 AND \"tenant\" IS NULL"
        );
    }

    #[test]
    fn where_clause_rejects_an_empty_key() {
        assert_eq!(
            RowKey::columns(Vec::new()).where_clause(),
            Err(EditError::EmptyKey)
        );
        assert_eq!(
            RowKey::columns(vec![(String::new(), Value::Integer(1))]).where_clause(),
            Err(EditError::EmptyIdentifier)
        );
    }

    #[test]
    fn update_statement_is_fully_quoted() {
        let key = RowKey::columns(vec![("id".to_string(), Value::Integer(7))]);
        assert_eq!(
            update_statement("users", "email", &Value::Text("a@b.c".to_string()), &key).unwrap(),
            "UPDATE \"users\" SET \"email\" = 'a@b.c' WHERE \"id\" = 7"
        );
        assert_eq!(
            update_statement("my table", "a\"b", &Value::Null, &RowKey::rowid(3)).unwrap(),
            "UPDATE \"my table\" SET \"a\"\"b\" = NULL WHERE rowid = 3"
        );
    }

    #[test]
    fn update_statement_rejects_empty_identifiers() {
        assert_eq!(
            update_statement("", "email", &Value::Null, &RowKey::rowid(1)),
            Err(EditError::EmptyIdentifier)
        );
        assert_eq!(
            update_statement("users", "", &Value::Null, &RowKey::rowid(1)),
            Err(EditError::EmptyIdentifier)
        );
        assert_eq!(
            update_statement(
                "users",
                "email",
                &Value::Null,
                &RowKey::columns(Vec::new())
            ),
            Err(EditError::EmptyKey)
        );
    }

    #[test]
    fn column_check_enforces_not_null() {
        let email = Column::new("email", "TEXT");
        assert_eq!(email.check(&Value::Null), Ok(()));
        assert_eq!(email.check(&Value::Text(String::new())), Ok(()));

        let id = Column {
            not_null: true,
            ..Column::new("id", "INTEGER")
        };
        assert_eq!(
            id.check(&Value::Null),
            Err(EditError::NotNull {
                column: "id".to_string()
            })
        );

        let primary = Column {
            primary_key: true,
            ..Column::new("pk", "INTEGER")
        };
        assert!(primary.check(&Value::Null).is_err());
    }

    #[test]
    fn column_affinity_uses_the_declared_type() {
        assert_eq!(Column::new("email", "VARCHAR(120)").affinity(), Affinity::Text);
        assert_eq!(Column::new("id", "INTEGER").affinity(), Affinity::Integer);
        assert_eq!(Column::new("blob", "").affinity(), Affinity::Blob);
    }

    #[test]
    fn pending_edits_replace_the_same_cell() {
        let key = users_key(7);
        let mut pending = PendingEdits::new();
        assert!(pending
            .stage(CellEdit::new(
                "users",
                "email",
                Value::Text("old@x.y".to_string()),
                key.clone()
            ))
            .is_none());

        let replaced = pending.stage(CellEdit::new(
            "USERS",
            "EMAIL",
            Value::Text("new@x.y".to_string()),
            key.clone(),
        ));
        assert_eq!(
            replaced,
            Some(CellEdit::new(
                "users",
                "email",
                Value::Text("old@x.y".to_string()),
                key.clone()
            ))
        );
        assert_eq!(pending.len(), 1);
        assert!(pending
            .get("users", "email", &key)
            .unwrap()
            .table
            .eq("USERS"));
    }

    #[test]
    fn pending_edits_revert_one_or_all() {
        let key = users_key(7);
        let mut pending = PendingEdits::new();
        pending.stage(CellEdit::new(
            "users",
            "email",
            Value::Text("a@x.y".to_string()),
            key.clone(),
        ));
        pending.stage(CellEdit::new(
            "users",
            "age",
            Value::Integer(31),
            key.clone(),
        ));
        assert_eq!(pending.len(), 2);

        let reverted = pending.revert("users", "age", &key).unwrap();
        assert_eq!(reverted.value, Value::Integer(31));
        assert!(pending.revert("users", "age", &key).is_none());
        assert_eq!(pending.len(), 1);

        pending.revert_all();
        assert!(pending.is_empty());
        assert_eq!(pending.summary(), "0 pending edit(s) in 0 table(s)");
    }

    #[test]
    fn pending_edits_render_statements_and_summary() {
        let mut pending = PendingEdits::new();
        pending.stage(CellEdit::new(
            "users",
            "email",
            Value::Text("a@x.y".to_string()),
            users_key(7),
        ));
        pending.stage(CellEdit::new(
            "orders",
            "total",
            Value::Real(9.5),
            RowKey::rowid(2),
        ));
        assert_eq!(
            pending.statements().unwrap(),
            vec![
                "UPDATE \"users\" SET \"email\" = 'a@x.y' WHERE \"id\" = 7".to_string(),
                "UPDATE \"orders\" SET \"total\" = 9.5 WHERE rowid = 2".to_string(),
            ]
        );
        assert_eq!(pending.summary(), "2 pending edit(s) in 2 table(s)");
    }

    #[test]
    fn result_set_stages_a_valid_edit() {
        let mut set = ResultSet::new("users", users_columns());
        set.rows.push(sample_row(1, "a@x.y"));
        set.rows.push(sample_row(2, "b@x.y"));

        let edit = set.stage(0, "age", "31").unwrap();
        assert_eq!(edit.table, "users");
        assert_eq!(edit.column, "age");
        assert_eq!(edit.value, Value::Integer(31));
        assert_eq!(edit.key, users_key(1));
        assert_eq!(
            edit.statement().unwrap(),
            "UPDATE \"users\" SET \"age\" = 31 WHERE \"id\" = 1"
        );

        // Column lookup ignores case.
        assert_eq!(set.value(1, "EMAIL"), Some(&Value::Text("b@x.y".to_string())));
    }

    #[test]
    fn result_set_rejects_unknown_column_and_row() {
        let mut set = ResultSet::new("users", users_columns());
        set.rows.push(sample_row(1, "a@x.y"));
        assert_eq!(
            set.stage(0, "missing", "1"),
            Err(EditError::UnknownColumn("missing".to_string()))
        );
        assert_eq!(set.stage(9, "age", "1"), Err(EditError::NoSuchRow(9)));
    }

    #[test]
    fn result_set_rejects_null_for_not_null() {
        let mut set = ResultSet::new("users", users_columns());
        set.rows.push(sample_row(1, "a@x.y"));
        assert_eq!(
            set.stage(0, "email", "NULL"),
            Err(EditError::NotNull {
                column: "email".to_string()
            })
        );
    }

    #[test]
    fn result_set_detects_a_duplicate_key() {
        let mut set = ResultSet::new("users", users_columns());
        set.rows.push(sample_row(1, "a@x.y"));
        set.rows.push(sample_row(2, "b@x.y"));
        assert_eq!(
            set.stage(0, "id", "2"),
            Err(EditError::DuplicateKey {
                column: "id".to_string(),
                value: "2".to_string()
            })
        );
        // Changing it to an unused value is fine, and the WHERE clause still
        // uses the old key.
        let edit = set.stage(0, "id", "3").unwrap();
        assert_eq!(edit.value, Value::Integer(3));
        assert_eq!(edit.key, users_key(1));
    }

    #[test]
    fn malformed_input_never_panics() {
        let samples = [
            "",
            "'",
            "''",
            "'''",
            "x'",
            "x''",
            "x'0'",
            "x'zz'",
            "x'00",
            "\\",
            "\0",
            "é'",
            "'é",
            "--",
            "1e",
            ".",
            "+",
            "NULL ",
            " null",
            "1.2.3",
            "0x10",
            "😀",
            "X'0G'",
            "CAST(1 AS TEXT)",
            "'a' || 'b'",
        ];
        for sample in samples {
            for affinity in [
                Affinity::Integer,
                Affinity::Text,
                Affinity::Blob,
                Affinity::Real,
                Affinity::Numeric,
            ] {
                let _ = parse_cell(sample, affinity);
                let _ = Affinity::of_declared_type(sample);
                let _ = quote_identifier(sample);
                let _ = sql_literal(&Value::Text(sample.to_string()));
            }
        }
        // A very long unterminated literal is walked, not sliced.
        let long = format!("'{}", "a".repeat(10_000));
        assert!(matches!(
            parse_cell(&long, Affinity::Text),
            Err(EditError::UnterminatedText { .. })
        ));
    }
}
