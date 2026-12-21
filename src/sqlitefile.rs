//! Read-only SQLite 3 database file parser for the Database Inspector.
//!
//! Parses a SQLite 3 database image into plain tables of [`Value`]s: the
//! 100-byte header is validated first, the `sqlite_schema` b-tree on page 1 is
//! walked to discover user tables, and each table's table b-tree is walked to
//! decode its rows. Payloads that spill onto overflow pages are reassembled.
//!
//! Only the on-disk, read-only format is handled: no WAL replay, no
//! `WITHOUT ROWID` tables (their data lives in an index b-tree), no virtual
//! tables and no indexes. Tables that cannot be read (bad root page, cyclic
//! overflow chain, corrupt record) are skipped rather than failing the whole
//! database, so an inspector can still show the healthy remainder.
//!
//! Every offset is bounds-checked, so malformed input yields `Err` or a
//! skipped table instead of a panic.

use std::collections::HashSet;

/// The 16-byte magic string at the start of every SQLite 3 database.
const MAGIC: &[u8] = b"SQLite format 3\0";

/// One value stored in a SQLite record.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// SQL NULL.
    Null,
    /// Any signed integer, stored as serial types 1-6, 8 or 9.
    Integer(i64),
    /// IEEE-754 double, stored as serial type 7.
    Real(f64),
    /// UTF-8 (or UTF-16 decoded to UTF-8) text.
    Text(String),
    /// Arbitrary bytes.
    Blob(Vec<u8>),
}

/// One column of a user table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    /// Column name, from the `CREATE TABLE` SQL (or `columnN` as fallback).
    pub name: String,
    /// Declared type as written in the SQL, e.g. `INTEGER`; empty when unknown.
    pub declared_type: String,
}

/// One user table with its decoded rows.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    /// Table name from `sqlite_schema`.
    pub name: String,
    /// Columns in record order.
    pub columns: Vec<Column>,
    /// Rows in b-tree order; each row has one [`Value`] per stored field.
    pub rows: Vec<Vec<Value>>,
}

/// A parsed database image.
#[derive(Clone, Debug, PartialEq)]
pub struct Database {
    /// User tables in schema order.
    pub tables: Vec<Table>,
}

/// Parse a complete SQLite 3 database file held in memory.
///
/// Returns `Err` when the header is not a valid SQLite 3 header (wrong magic,
/// invalid page size, truncated file, ...). Individual tables that cannot be
/// read are skipped, so a partially corrupt file still yields the readable
/// tables.
pub fn parse(bytes: &[u8]) -> Result<Database, String> {
    let database = Db::new(bytes)?;
    let entries = database.schema_tables()?;
    let mut tables = Vec::new();
    for entry in entries {
        if let Some(table) = database.read_table(&entry) {
            tables.push(table);
        }
    }
    Ok(Database { tables })
}

/// Validated view over the raw file bytes.
struct Db<'a> {
    bytes: &'a [u8],
    page_size: usize,
    /// Page size minus the reserved bytes at the end of each page.
    usable: usize,
    page_count: usize,
    /// 1 = UTF-8, 2 = UTF-16le, 3 = UTF-16be (0 is treated as UTF-8).
    encoding: u8,
}

/// A parsed b-tree page header.
struct PageHeader {
    /// Offset of the header inside the page (100 for page 1, else 0).
    base: usize,
    page_type: u8,
    cells: usize,
    header_size: usize,
    right_child: u32,
}

/// One row of `sqlite_schema` that describes a user table.
struct SchemaEntry {
    name: String,
    root: u32,
    sql: Option<String>,
}

impl<'a> Db<'a> {
    /// Validate the 100-byte header and set up page geometry.
    fn new(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.is_empty() {
            return Err("not a SQLite database: the file is empty".to_string());
        }
        if bytes.len() < 100 {
            return Err(format!(
                "truncated SQLite header: {} of 100 bytes",
                bytes.len()
            ));
        }
        if bytes.get(..16) != Some(MAGIC) {
            return Err(
                "not a SQLite 3 database: bad magic (the file may be encrypted or use another format)"
                    .to_string(),
            );
        }
        let raw_page_size = u16::from_be_bytes([bytes[16], bytes[17]]);
        // The header stores 1 for 65536 because a page size does not fit in u16.
        let page_size = if raw_page_size == 1 {
            65536
        } else {
            raw_page_size as usize
        };
        if !(512..=65536).contains(&page_size) || !page_size.is_power_of_two() {
            return Err(format!(
                "invalid SQLite page size {page_size}: expected a power of two from 512 to 65536 (header value 1 means 65536)"
            ));
        }
        let reserved = bytes[20] as usize;
        if reserved >= page_size {
            return Err(format!(
                "invalid SQLite header: {reserved} reserved bytes per page with page size {page_size}"
            ));
        }
        if bytes.len() < page_size {
            return Err(format!(
                "truncated SQLite database: {} bytes is smaller than one {page_size}-byte page",
                bytes.len()
            ));
        }
        let encoding = bytes[56];
        if encoding > 3 {
            return Err(format!("unsupported SQLite text encoding {encoding}"));
        }
        Ok(Self {
            bytes,
            page_size,
            usable: page_size - reserved,
            page_count: bytes.len() / page_size,
            encoding,
        })
    }

    /// Return page `number` (1-based), fully bounds-checked.
    fn page(&self, number: u32) -> Result<&'a [u8], String> {
        let index = usize::try_from(number).map_err(|_| format!("page {number} out of range"))?;
        if index == 0 || index > self.page_count {
            return Err(format!(
                "page {number} out of range (the file has {} pages)",
                self.page_count
            ));
        }
        let start = (index - 1)
            .checked_mul(self.page_size)
            .ok_or_else(|| "page offset overflow".to_string())?;
        let end = start
            .checked_add(self.page_size)
            .ok_or_else(|| "page offset overflow".to_string())?;
        self.bytes
            .get(start..end)
            .ok_or_else(|| format!("page {number} is truncated"))
    }

    /// Parse the b-tree header of `page` (whose number is `page_no`).
    fn page_header(&self, page_no: u32, page: &[u8]) -> Result<PageHeader, String> {
        let base = if page_no == 1 { 100 } else { 0 };
        let head = page
            .get(base..base + 8)
            .ok_or_else(|| format!("page {page_no} is too short for a b-tree header"))?;
        let page_type = head[0];
        let header_size = match page_type {
            0x02 | 0x05 => 12,
            0x0A | 0x0D => 8,
            other => {
                return Err(format!(
                    "page {page_no} has invalid b-tree page type {other:#04x}"
                ))
            }
        };
        let cells = u16::from_be_bytes([head[3], head[4]]) as usize;
        let array_start = base + header_size;
        let array_len = cells
            .checked_mul(2)
            .ok_or_else(|| format!("page {page_no}: cell count overflow"))?;
        let array_end = array_start
            .checked_add(array_len)
            .ok_or_else(|| format!("page {page_no}: cell array overflow"))?;
        if array_end > page.len() {
            return Err(format!(
                "page {page_no}: cell pointer array runs past the page"
            ));
        }
        let right_child = if header_size == 12 {
            let raw = page
                .get(base + 8..base + 12)
                .ok_or_else(|| format!("page {page_no} is too short for an interior header"))?;
            u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]])
        } else {
            0
        };
        Ok(PageHeader {
            base,
            page_type,
            cells,
            header_size,
            right_child,
        })
    }

    /// Read the `index`-th cell pointer of a page.
    fn cell_offset(
        &self,
        page_no: u32,
        page: &[u8],
        header: &PageHeader,
        index: usize,
    ) -> Result<usize, String> {
        let pos = header.base + header.header_size + index * 2;
        let raw = page
            .get(pos..pos + 2)
            .ok_or_else(|| format!("page {page_no}: cell pointer {index} out of range"))?;
        let offset = u16::from_be_bytes([raw[0], raw[1]]) as usize;
        let min = header.base + header.header_size;
        if offset < min || offset >= page.len() {
            return Err(format!(
                "page {page_no}: cell {index} offset {offset} outside the page"
            ));
        }
        Ok(offset)
    }

    /// Walk a table b-tree and return every record payload, fully reassembled.
    fn table_records(&self, root: u32) -> Result<Vec<Vec<u8>>, String> {
        let mut records = Vec::new();
        let mut total_payload = 0usize;
        let payload_cap = self.bytes.len().saturating_mul(2).saturating_add(4096);
        let mut stack = vec![root];
        let mut visited: HashSet<u32> = HashSet::new();
        while let Some(page_no) = stack.pop() {
            if page_no == 0 {
                return Err("b-tree references page 0".to_string());
            }
            if !visited.insert(page_no) {
                return Err(format!("cycle in b-tree at page {page_no}"));
            }
            if visited.len() > self.page_count {
                return Err("b-tree references more pages than the file has".to_string());
            }
            let page = self.page(page_no)?;
            let header = self.page_header(page_no, page)?;
            match header.page_type {
                0x05 => {
                    // Interior table page: left children in cells, right-most in header.
                    if header.right_child == 0 {
                        return Err(format!(
                            "page {page_no}: interior page without a right-most child"
                        ));
                    }
                    stack.push(header.right_child);
                    for index in 0..header.cells {
                        let offset = self.cell_offset(page_no, page, &header, index)?;
                        let mut pos = offset;
                        let child = read_u32(page, &mut pos)?;
                        let _rowid = read_varint(page, &mut pos)?;
                        if child == 0 {
                            return Err(format!("page {page_no}: cell {index} has child page 0"));
                        }
                        stack.push(child);
                    }
                }
                0x0D => {
                    // Leaf table page: payload length, rowid, payload.
                    for index in 0..header.cells {
                        let offset = self.cell_offset(page_no, page, &header, index)?;
                        let mut pos = offset;
                        let payload_len = read_varint(page, &mut pos)?;
                        let _rowid = read_varint(page, &mut pos)?;
                        let payload = self.read_payload(page_no, page, pos, payload_len)?;
                        total_payload = total_payload
                            .checked_add(payload.len())
                            .ok_or_else(|| "table payload overflow".to_string())?;
                        if total_payload > payload_cap {
                            return Err("table payload exceeds the database size".to_string());
                        }
                        records.push(payload);
                    }
                }
                0x02 | 0x0A => {
                    return Err(format!(
                        "page {page_no} is an index b-tree (WITHOUT ROWID table or index)"
                    ))
                }
                other => {
                    return Err(format!(
                        "page {page_no} has unsupported b-tree type {other:#04x}"
                    ))
                }
            }
            if stack.len() > self.page_count.saturating_mul(2).saturating_add(16) {
                return Err("b-tree too large or cyclic".to_string());
            }
        }
        Ok(records)
    }

    /// Read a payload of `payload_len` bytes starting at `start`, following
    /// overflow pages when the payload does not fit locally.
    fn read_payload(
        &self,
        page_no: u32,
        page: &[u8],
        start: usize,
        payload_len: u64,
    ) -> Result<Vec<u8>, String> {
        let payload_len =
            usize::try_from(payload_len).map_err(|_| "payload too large".to_string())?;
        if payload_len > self.bytes.len() {
            return Err(format!(
                "page {page_no}: payload of {payload_len} bytes exceeds the database size"
            ));
        }
        let usable = self.usable;
        let max_local = usable - 35;
        let min_local = ((usable - 12) * 32 / 255) - 23;
        let local = if payload_len <= max_local {
            payload_len
        } else {
            let k = min_local + ((payload_len - min_local) % (usable - 4));
            if k <= max_local {
                k
            } else {
                min_local
            }
        };
        let local_end = start
            .checked_add(local)
            .ok_or_else(|| "payload offset overflow".to_string())?;
        let mut out = Vec::with_capacity(payload_len);
        out.extend_from_slice(
            page.get(start..local_end)
                .ok_or_else(|| format!("page {page_no}: payload runs past the page"))?,
        );
        if local < payload_len {
            let mut pos = local_end;
            let mut next = read_u32(page, &mut pos)?;
            let mut visited: HashSet<u32> = HashSet::new();
            let max_chain = (payload_len / (usable - 4)) + 2;
            let mut followed = 0usize;
            while out.len() < payload_len {
                if next == 0 {
                    return Err(format!("page {page_no}: overflow chain ended early"));
                }
                if !visited.insert(next) {
                    return Err(format!(
                        "page {page_no}: cycle in overflow chain at page {next}"
                    ));
                }
                followed += 1;
                if followed > max_chain {
                    return Err(format!(
                        "page {page_no}: overflow chain longer than expected"
                    ));
                }
                let overflow = self.page(next)?;
                let mut pos = 0usize;
                let following = read_u32(overflow, &mut pos)?;
                let take = (payload_len - out.len()).min(usable - 4);
                let end = pos
                    .checked_add(take)
                    .ok_or_else(|| "overflow offset overflow".to_string())?;
                out.extend_from_slice(
                    overflow
                        .get(pos..end)
                        .ok_or_else(|| format!("overflow page {next} is truncated"))?,
                );
                next = following;
            }
        }
        if out.len() != payload_len {
            return Err(format!("page {page_no}: payload length mismatch"));
        }
        Ok(out)
    }

    /// Walk `sqlite_schema` on page 1 and collect the user tables it declares.
    fn schema_tables(&self) -> Result<Vec<SchemaEntry>, String> {
        let records = self.table_records(1)?;
        let mut entries = Vec::new();
        for record in records {
            let values = match decode_record(&record, self.encoding) {
                Ok(values) => values,
                // A malformed schema row is skipped; the rest can still be read.
                Err(_) => continue,
            };
            let kind = match values.first() {
                Some(Value::Text(text)) => text.as_str(),
                _ => continue,
            };
            if kind != "table" {
                continue;
            }
            let name = match values.get(1) {
                Some(Value::Text(name)) => name.clone(),
                _ => continue,
            };
            if name.starts_with("sqlite_") {
                continue;
            }
            let root = match values.get(3) {
                Some(Value::Integer(root)) if *root > 0 && *root <= i64::from(u32::MAX) => {
                    *root as u32
                }
                _ => continue,
            };
            let sql = match values.get(4) {
                Some(Value::Text(sql)) => Some(sql.clone()),
                _ => None,
            };
            if let Some(sql) = &sql {
                if is_without_rowid(sql) {
                    continue;
                }
            }
            entries.push(SchemaEntry { name, root, sql });
        }
        Ok(entries)
    }

    /// Read one table, returning `None` when its b-tree or records are corrupt.
    fn read_table(&self, entry: &SchemaEntry) -> Option<Table> {
        let page = self.page(entry.root).ok()?;
        let header = self.page_header(entry.root, page).ok()?;
        // WITHOUT ROWID tables (and indexes) use an index b-tree.
        if header.page_type == 0x02 || header.page_type == 0x0A {
            return None;
        }
        let records = self.table_records(entry.root).ok()?;
        let mut rows = Vec::new();
        for record in records {
            rows.push(decode_record(&record, self.encoding).ok()?);
        }
        let mut columns = entry
            .sql
            .as_deref()
            .and_then(parse_columns)
            .unwrap_or_default();
        if columns.is_empty() {
            if let Some(first) = rows.first() {
                columns = (1..=first.len())
                    .map(|index| Column {
                        name: format!("column{index}"),
                        declared_type: String::new(),
                    })
                    .collect();
            }
        }
        Some(Table {
            name: entry.name.clone(),
            columns,
            rows,
        })
    }
}

/// Decode one SQLite varint (1-9 bytes, big-endian 7-bit groups).
fn read_varint(buf: &[u8], pos: &mut usize) -> Result<u64, String> {
    let mut value: u64 = 0;
    for index in 0..9 {
        let byte = *buf
            .get(*pos)
            .ok_or_else(|| "truncated varint".to_string())?;
        *pos += 1;
        if index == 8 {
            // Ninth byte contributes a full 8 bits.
            return Ok((value << 8) | u64::from(byte));
        }
        value = (value << 7) | u64::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err("varint longer than 9 bytes".to_string())
}

/// Read a big-endian u32, bounds-checked.
fn read_u32(buf: &[u8], pos: &mut usize) -> Result<u32, String> {
    let end = pos
        .checked_add(4)
        .ok_or_else(|| "offset overflow".to_string())?;
    let bytes = buf
        .get(*pos..end)
        .ok_or_else(|| "truncated 4-byte value".to_string())?;
    *pos = end;
    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// How one serial type is interpreted.
enum Kind {
    Null,
    Integer,
    Real,
    Text,
    Blob,
}

/// Byte length and interpretation of a record serial type.
fn serial_info(serial: u64) -> Result<(usize, Kind), String> {
    Ok(match serial {
        0 => (0, Kind::Null),
        1 => (1, Kind::Integer),
        2 => (2, Kind::Integer),
        3 => (3, Kind::Integer),
        4 => (4, Kind::Integer),
        5 => (6, Kind::Integer),
        6 => (8, Kind::Integer),
        7 => (8, Kind::Real),
        // 8 and 9 are the constants 0 and 1 and are handled by the caller.
        8 | 9 => (0, Kind::Integer),
        10 | 11 => return Err(format!("reserved serial type {serial}")),
        even if even % 2 == 0 => {
            let len = (even - 12) / 2;
            let len = usize::try_from(len).map_err(|_| "blob value too large".to_string())?;
            (len, Kind::Blob)
        }
        odd => {
            let len = (odd - 13) / 2;
            let len = usize::try_from(len).map_err(|_| "text value too large".to_string())?;
            (len, Kind::Text)
        }
    })
}

/// Decode a record (header of serial types followed by the value bodies).
fn decode_record(record: &[u8], encoding: u8) -> Result<Vec<Value>, String> {
    let mut pos = 0usize;
    let header_size = read_varint(record, &mut pos)?;
    let header_size =
        usize::try_from(header_size).map_err(|_| "record header too large".to_string())?;
    if header_size < pos || header_size > record.len() {
        return Err(format!(
            "invalid record header size {header_size} (record has {} bytes)",
            record.len()
        ));
    }
    let mut serials = Vec::new();
    while pos < header_size {
        let serial = read_varint(record, &mut pos)?;
        if pos > header_size {
            return Err("serial type crosses the record header".to_string());
        }
        serials.push(serial);
    }
    let mut body = header_size;
    let mut values = Vec::with_capacity(serials.len());
    for serial in serials {
        if serial == 8 {
            values.push(Value::Integer(0));
            continue;
        }
        if serial == 9 {
            values.push(Value::Integer(1));
            continue;
        }
        let (len, kind) = serial_info(serial)?;
        let end = body
            .checked_add(len)
            .ok_or_else(|| "record body offset overflow".to_string())?;
        let bytes = record
            .get(body..end)
            .ok_or_else(|| "truncated record body".to_string())?;
        values.push(match kind {
            Kind::Null => Value::Null,
            Kind::Integer => Value::Integer(signed_int(bytes)),
            Kind::Real => {
                let array: [u8; 8] = bytes
                    .try_into()
                    .map_err(|_| "invalid float width".to_string())?;
                Value::Real(f64::from_be_bytes(array))
            }
            Kind::Text => Value::Text(decode_text(bytes, encoding)?),
            Kind::Blob => Value::Blob(bytes.to_vec()),
        });
        body = end;
    }
    Ok(values)
}

/// Sign-extend a 1-8 byte big-endian integer.
fn signed_int(bytes: &[u8]) -> i64 {
    let mut value: i64 = if bytes.first().is_some_and(|byte| byte & 0x80 != 0) {
        -1
    } else {
        0
    };
    for &byte in bytes {
        value = (value << 8) | i64::from(byte);
    }
    value
}

/// Decode a text value using the database encoding from the header.
fn decode_text(bytes: &[u8], encoding: u8) -> Result<String, String> {
    match encoding {
        0 | 1 => Ok(String::from_utf8_lossy(bytes).into_owned()),
        2 | 3 => {
            if !bytes.len().is_multiple_of(2) {
                return Err("odd-length UTF-16 text value".to_string());
            }
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    if encoding == 2 {
                        u16::from_le_bytes([pair[0], pair[1]])
                    } else {
                        u16::from_be_bytes([pair[0], pair[1]])
                    }
                })
                .collect();
            Ok(String::from_utf16_lossy(&units))
        }
        other => Err(format!("unsupported text encoding {other}")),
    }
}

/// True when a `CREATE TABLE` statement is for a WITHOUT ROWID table.
fn is_without_rowid(sql: &str) -> bool {
    let compact: String = sql
        .to_ascii_uppercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    compact.ends_with("WITHOUTROWID")
}

/// Extract column names/types from a `CREATE TABLE ... (...)` statement.
///
/// Returns `None` when no column definition could be parsed, in which case the
/// caller falls back to `columnN` names based on the first row width.
fn parse_columns(sql: &str) -> Option<Vec<Column>> {
    let bytes = sql.as_bytes();
    let open = find_open_paren(bytes)?;
    let close = find_matching_paren(bytes, open)?;
    let body = sql.get(open + 1..close)?;
    let mut columns = Vec::new();
    for part in split_top_level(body) {
        if let Some(column) = parse_column(part) {
            columns.push(column);
        }
    }
    if columns.is_empty() {
        None
    } else {
        Some(columns)
    }
}

/// Find the first `(` outside quotes.
fn find_open_paren(bytes: &[u8]) -> Option<usize> {
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' | b'`' | b'[' => i = skip_quoted(bytes, i)?,
            b'(' => return Some(i),
            _ => i += 1,
        }
    }
    None
}

/// Find the `)` matching the `(` at `open`, skipping quoted text.
fn find_matching_paren(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' | b'`' | b'[' => i = skip_quoted(bytes, i)?,
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

/// If `start` is at a quote, return the index just past its closing partner.
fn skip_quoted(bytes: &[u8], start: usize) -> Option<usize> {
    let open = *bytes.get(start)?;
    let close = match open {
        b'"' => b'"',
        b'\'' => b'\'',
        b'`' => b'`',
        b'[' => b']',
        _ => return None,
    };
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == close {
            // A doubled delimiter is an escaped delimiter.
            if i + 1 < bytes.len() && bytes[i + 1] == close {
                i += 2;
                continue;
            }
            return Some(i + 1);
        }
        i += 1;
    }
    None
}

/// Split a column list on commas that are not inside parentheses or quotes.
fn split_top_level(body: &str) -> Vec<&str> {
    let bytes = body.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' | b'`' | b'[' => match skip_quoted(bytes, i) {
                Some(next) => i = next,
                None => i += 1,
            },
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b',' if depth == 0 => {
                parts.push(&body[start..i]);
                start = i + 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    parts.push(&body[start..]);
    parts
}

/// Parse one column definition; returns `None` for table-level constraints.
fn parse_column(segment: &str) -> Option<Column> {
    let text = segment.trim();
    if text.is_empty() {
        return None;
    }
    let bytes = text.as_bytes();
    let (name, name_end) = if matches!(bytes[0], b'"' | b'\'' | b'`' | b'[') {
        let end = skip_quoted(bytes, 0)?;
        let close = match bytes[0] {
            b'[' => b']',
            other => other,
        };
        let raw = text.get(1..end - 1)?;
        (unquote(raw, close as char), end)
    } else {
        let mut end = 0usize;
        while end < bytes.len() && !bytes[end].is_ascii_whitespace() && bytes[end] != b'(' {
            end += 1;
        }
        if end == 0 {
            return None;
        }
        let word = text.get(..end)?;
        if is_table_constraint(word) {
            return None;
        }
        (word.to_string(), end)
    };
    let rest = text.get(name_end..).unwrap_or("").trim_start();
    Some(Column {
        name,
        declared_type: declared_type(rest),
    })
}

/// True for the leading keyword of a table-level constraint.
fn is_table_constraint(word: &str) -> bool {
    matches!(
        word.to_ascii_uppercase().as_str(),
        "CONSTRAINT" | "PRIMARY" | "UNIQUE" | "CHECK" | "FOREIGN"
    )
}

/// Strip doubled closing delimiters from a quoted identifier.
fn unquote(raw: &str, close: char) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == close && chars.peek() == Some(&close) {
            out.push(close);
            chars.next();
        } else {
            out.push(c);
        }
    }
    out
}

/// Everything after the column name up to the first column constraint.
fn declared_type(rest: &str) -> String {
    const KEYWORDS: [&str; 9] = [
        "PRIMARY",
        "NOT",
        "UNIQUE",
        "CHECK",
        "DEFAULT",
        "COLLATE",
        "REFERENCES",
        "GENERATED",
        "AS",
    ];
    let bytes = rest.as_bytes();
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' | b'`' | b'[' => match skip_quoted(bytes, i) {
                Some(next) => i = next,
                None => i += 1,
            },
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            byte if depth == 0 && (byte.is_ascii_alphabetic() || byte == b'_') => {
                let start = i;
                let mut end = i;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
                {
                    end += 1;
                }
                let upper = rest[start..end].to_ascii_uppercase();
                if KEYWORDS.contains(&upper.as_str()) {
                    return rest.get(..start).unwrap_or("").trim().to_string();
                }
                i = end;
            }
            _ => i += 1,
        }
    }
    rest.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE_SIZE: usize = 512;

    /// Value used to build test records.
    enum TestValue {
        Null,
        Int(i64),
        Real(f64),
        Text(String),
        Blob(Vec<u8>),
    }

    fn text(value: &str) -> TestValue {
        TestValue::Text(value.to_string())
    }

    /// SQLite varint encoder (inverse of [`read_varint`]).
    fn varint(mut value: u64) -> Vec<u8> {
        if value < (1 << 56) {
            let mut groups = Vec::new();
            loop {
                groups.push((value & 0x7F) as u8);
                value >>= 7;
                if value == 0 {
                    break;
                }
            }
            groups.reverse();
            let last = groups.len() - 1;
            for (index, group) in groups.iter_mut().enumerate() {
                if index != last {
                    *group |= 0x80;
                }
            }
            groups
        } else {
            // 9-byte form: eight 7-bit groups then the low 8 bits.
            let low = (value & 0xFF) as u8;
            let mut high = value >> 8;
            let mut groups = [0u8; 8];
            for index in (0..8).rev() {
                groups[index] = ((high & 0x7F) as u8) | 0x80;
                high >>= 7;
            }
            let mut out = groups.to_vec();
            out.push(low);
            out
        }
    }

    /// Encode a record from test values.
    fn record(values: &[TestValue]) -> Vec<u8> {
        let mut serials: Vec<u8> = Vec::new();
        let mut body: Vec<u8> = Vec::new();
        for value in values {
            match value {
                TestValue::Null => serials.extend(varint(0)),
                TestValue::Int(number) => {
                    if *number == 0 {
                        serials.extend(varint(8));
                    } else if *number == 1 {
                        serials.extend(varint(9));
                    } else {
                        serials.extend(varint(6));
                        body.extend_from_slice(&number.to_be_bytes());
                    }
                }
                TestValue::Real(number) => {
                    serials.extend(varint(7));
                    body.extend_from_slice(&number.to_be_bytes());
                }
                TestValue::Text(value) => {
                    serials.extend(varint(13 + 2 * value.len() as u64));
                    body.extend_from_slice(value.as_bytes());
                }
                TestValue::Blob(value) => {
                    serials.extend(varint(12 + 2 * value.len() as u64));
                    body.extend_from_slice(value);
                }
            }
        }
        // The header size includes the varint that encodes it.
        let mut header_size = serials.len() + 1;
        loop {
            let encoded = varint(header_size as u64);
            let new_size = serials.len() + encoded.len();
            if new_size == header_size {
                let mut out = encoded;
                out.extend_from_slice(&serials);
                out.extend_from_slice(&body);
                return out;
            }
            header_size = new_size;
        }
    }

    /// Build one b-tree page whose header starts at `base`.
    fn btree_page(
        base: usize,
        page_type: u8,
        cells: &[Vec<u8>],
        right_child: Option<u32>,
    ) -> Vec<u8> {
        let mut page = vec![0u8; PAGE_SIZE];
        page[base] = page_type;
        let header_size = match page_type {
            0x02 | 0x05 => 12,
            _ => 8,
        };
        page[base + 3..base + 5].copy_from_slice(&(cells.len() as u16).to_be_bytes());
        if let Some(child) = right_child {
            page[base + 8..base + 12].copy_from_slice(&child.to_be_bytes());
        }
        let mut content = PAGE_SIZE;
        for (index, cell) in cells.iter().enumerate() {
            content -= cell.len();
            page[content..content + cell.len()].copy_from_slice(cell);
            let pointer = base + header_size + index * 2;
            page[pointer..pointer + 2].copy_from_slice(&(content as u16).to_be_bytes());
        }
        page[base + 5..base + 7].copy_from_slice(&(content as u16).to_be_bytes());
        page
    }

    /// An interior table cell: left child plus rowid key.
    fn interior_cell(child: u32, key: u64) -> Vec<u8> {
        let mut cell = child.to_be_bytes().to_vec();
        cell.extend(varint(key));
        cell
    }

    /// A table leaf cell: payload length, rowid, then the record payload.
    fn leaf_cell(record: &[u8], rowid: u64) -> Vec<u8> {
        let mut cell = varint(record.len() as u64);
        cell.extend(varint(rowid));
        cell.extend_from_slice(record);
        cell
    }

    /// The 100-byte file header for a database of `page_count` pages.
    fn file_header(page_count: u32) -> Vec<u8> {
        let mut header = vec![0u8; 100];
        header[..16].copy_from_slice(&b"SQLite format 3\0"[..]);
        header[16..18].copy_from_slice(&(PAGE_SIZE as u16).to_be_bytes());
        header[18] = 1; // legacy write version
        header[19] = 1; // legacy read version
        header[21] = 64;
        header[22] = 32;
        header[23] = 32;
        header[24..28].copy_from_slice(&1u32.to_be_bytes()); // change counter
        header[28..32].copy_from_slice(&page_count.to_be_bytes());
        header[40..44].copy_from_slice(&1u32.to_be_bytes()); // schema cookie
        header[44..48].copy_from_slice(&4u32.to_be_bytes()); // schema format
        header[56..60].copy_from_slice(&1u32.to_be_bytes()); // UTF-8
        header[92..96].copy_from_slice(&1u32.to_be_bytes()); // version-valid-for
        header[96..100].copy_from_slice(&3_045_000u32.to_be_bytes());
        header
    }

    /// A database with:
    /// - page 1: schema (users, items, a WITHOUT ROWID table)
    /// - page 2: interior page for `users`, page 3/4: its leaves
    /// - page 5: leaf for `items` (text, int, real, blob, null)
    /// - page 6: index leaf for the WITHOUT ROWID table
    fn fixture() -> Vec<u8> {
        let schema = vec![
            leaf_cell(
                &record(&[
                    text("table"),
                    text("users"),
                    text("users"),
                    TestValue::Int(2),
                    text("CREATE TABLE users (id INTEGER)"),
                ]),
                1,
            ),
            leaf_cell(
                &record(&[
                    text("table"),
                    text("items"),
                    text("items"),
                    TestValue::Int(5),
                    text("CREATE TABLE items (name TEXT, age INTEGER, score REAL, data BLOB)"),
                ]),
                2,
            ),
            leaf_cell(
                &record(&[
                    text("table"),
                    text("wr"),
                    text("wr"),
                    TestValue::Int(6),
                    text("CREATE TABLE wr (k TEXT PRIMARY KEY) WITHOUT ROWID"),
                ]),
                3,
            ),
        ];
        let mut page1 = btree_page(100, 0x0D, &schema, None);
        page1[..100].copy_from_slice(&file_header(6));
        let page2 = btree_page(0, 0x05, &[interior_cell(3, 10)], Some(4));
        let page3 = btree_page(
            0,
            0x0D,
            &[leaf_cell(&record(&[TestValue::Int(1)]), 1)],
            None,
        );
        let page4 = btree_page(
            0,
            0x0D,
            &[leaf_cell(&record(&[TestValue::Int(42)]), 2)],
            None,
        );
        let page5 = btree_page(
            0,
            0x0D,
            &[
                leaf_cell(
                    &record(&[
                        text("alice"),
                        TestValue::Int(30),
                        TestValue::Real(1.5),
                        TestValue::Blob(vec![0xDE, 0xAD]),
                    ]),
                    1,
                ),
                leaf_cell(
                    &record(&[
                        text("bob"),
                        TestValue::Null,
                        TestValue::Real(-0.25),
                        TestValue::Blob(Vec::new()),
                    ]),
                    2,
                ),
            ],
            None,
        );
        let page6 = btree_page(0, 0x0A, &[], None);
        [page1, page2, page3, page4, page5, page6].concat()
    }

    /// Local payload size for a table leaf cell on a 512-byte page.
    fn local_payload_len(payload_len: usize) -> usize {
        let usable = PAGE_SIZE;
        let max_local = usable - 35;
        let min_local = ((usable - 12) * 32 / 255) - 23;
        if payload_len <= max_local {
            payload_len
        } else {
            let k = min_local + ((payload_len - min_local) % (usable - 4));
            if k <= max_local {
                k
            } else {
                min_local
            }
        }
    }

    #[test]
    fn parses_tables_columns_and_values() {
        let database = parse(&fixture()).expect("fixture should parse");
        assert_eq!(
            database.tables.len(),
            2,
            "the WITHOUT ROWID table must be skipped"
        );

        let users = &database.tables[0];
        assert_eq!(users.name, "users");
        assert_eq!(
            users.columns,
            vec![Column {
                name: "id".to_string(),
                declared_type: "INTEGER".to_string(),
            }]
        );
        // Rows came from two different leaf pages hanging off an interior page.
        assert_eq!(
            users.rows,
            vec![vec![Value::Integer(1)], vec![Value::Integer(42)],]
        );

        let items = &database.tables[1];
        assert_eq!(items.name, "items");
        let names: Vec<&str> = items.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["name", "age", "score", "data"]);
        assert_eq!(items.columns[1].declared_type, "INTEGER");
        assert_eq!(
            items.rows[0],
            vec![
                Value::Text("alice".to_string()),
                Value::Integer(30),
                Value::Real(1.5),
                Value::Blob(vec![0xDE, 0xAD]),
            ]
        );
        assert_eq!(
            items.rows[1],
            vec![
                Value::Text("bob".to_string()),
                Value::Null,
                Value::Real(-0.25),
                Value::Blob(Vec::new()),
            ]
        );
    }

    #[test]
    fn follows_overflow_chains() {
        let big: String = (0..1200).map(|i| (b'a' + (i % 26) as u8) as char).collect();
        let payload = record(&[TestValue::Text(big.clone())]);
        let local = local_payload_len(payload.len());
        assert!(local < payload.len(), "test payload must overflow");
        let chunks: Vec<&[u8]> = payload[local..].chunks(PAGE_SIZE - 4).collect();
        assert!(chunks.len() >= 2);

        let first_overflow = 3u32;
        let mut cell = varint(payload.len() as u64);
        cell.extend(varint(1));
        cell.extend_from_slice(&payload[..local]);
        cell.extend_from_slice(&first_overflow.to_be_bytes());

        let schema = vec![leaf_cell(
            &record(&[
                text("table"),
                text("big"),
                text("big"),
                TestValue::Int(2),
                text("CREATE TABLE big (data TEXT)"),
            ]),
            1,
        )];
        let mut page1 = btree_page(100, 0x0D, &schema, None);
        page1[..100].copy_from_slice(&file_header((2 + chunks.len()) as u32));
        let page2 = btree_page(0, 0x0D, &[cell], None);
        let mut file = page1;
        file.extend(page2);
        for (index, chunk) in chunks.iter().enumerate() {
            let mut page = vec![0u8; PAGE_SIZE];
            let next = if index + 1 < chunks.len() {
                first_overflow + 1 + index as u32
            } else {
                0
            };
            page[..4].copy_from_slice(&next.to_be_bytes());
            page[4..4 + chunk.len()].copy_from_slice(chunk);
            file.extend(page);
        }

        let database = parse(&file).expect("overflow fixture should parse");
        assert_eq!(database.tables.len(), 1);
        assert_eq!(database.tables[0].rows.len(), 1);
        assert_eq!(database.tables[0].rows[0][0], Value::Text(big));
    }

    #[test]
    fn overflow_cycle_is_skipped_without_hanging() {
        let big = "z".repeat(1200);
        let payload = record(&[TestValue::Text(big)]);
        let local = local_payload_len(payload.len());
        let mut cell = varint(payload.len() as u64);
        cell.extend(varint(1));
        cell.extend_from_slice(&payload[..local]);
        cell.extend_from_slice(&3u32.to_be_bytes());

        let schema = vec![leaf_cell(
            &record(&[
                text("table"),
                text("cyclic"),
                text("cyclic"),
                TestValue::Int(2),
                text("CREATE TABLE cyclic (data TEXT)"),
            ]),
            1,
        )];
        let mut page1 = btree_page(100, 0x0D, &schema, None);
        page1[..100].copy_from_slice(&file_header(3));
        let page2 = btree_page(0, 0x0D, &[cell], None);
        // The overflow page points back at itself.
        let mut page3 = vec![0u8; PAGE_SIZE];
        page3[..4].copy_from_slice(&3u32.to_be_bytes());
        let result = parse(&[page1, page2, page3].concat());
        assert!(
            result.map(|db| db.tables.is_empty()).unwrap_or(true),
            "a cyclic overflow chain must be skipped, not loop forever"
        );
    }

    #[test]
    fn malformed_input_is_rejected_or_skipped_without_panicking() {
        assert!(parse(&[]).is_err());

        let mut bad_magic = fixture();
        bad_magic[0] = b'X';
        assert!(parse(&bad_magic).is_err());

        assert!(parse(&fixture()[..50]).is_err());

        let mut zero_page_size = fixture();
        zero_page_size[16] = 0;
        zero_page_size[17] = 0;
        assert!(parse(&zero_page_size).is_err());

        let mut bad_page_size = fixture();
        bad_page_size[16] = 0x02;
        bad_page_size[17] = 0x01; // 513: not a power of two
        assert!(parse(&bad_page_size).is_err());

        // Header is intact but later pages are missing: tables are skipped.
        let truncated = &fixture()[..PAGE_SIZE + 40];
        let parsed = parse(truncated);
        assert!(parsed
            .map(|database| database.tables.is_empty())
            .unwrap_or(true));
    }

    #[test]
    fn out_of_range_rootpage_is_skipped_without_panicking() {
        let schema = vec![leaf_cell(
            &record(&[
                text("table"),
                text("ghost"),
                text("ghost"),
                TestValue::Int(99),
                text("CREATE TABLE ghost (x INTEGER)"),
            ]),
            1,
        )];
        let mut page1 = btree_page(100, 0x0D, &schema, None);
        page1[..100].copy_from_slice(&file_header(1));
        let result = parse(&page1);
        assert!(
            result.map(|db| db.tables.is_empty()).unwrap_or(true),
            "a table with an out-of-range root page must be skipped"
        );
    }

    #[test]
    fn parses_quoted_column_names_and_constraints() {
        let sql = r#"CREATE TABLE t (
            "quoted name" TEXT NOT NULL,
            [bracket] INT DEFAULT 0,
            `backtick` BLOB,
            'single' REAL,
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            UNIQUE(id),
            FOREIGN KEY (id) REFERENCES other(id)
        )"#;
        let columns = parse_columns(sql).expect("column list should parse");
        let names: Vec<&str> = columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["quoted name", "bracket", "backtick", "single", "id"]
        );
        assert_eq!(columns[0].declared_type, "TEXT");
        assert_eq!(columns[1].declared_type, "INT");
        assert_eq!(columns[2].declared_type, "BLOB");
        assert_eq!(columns[3].declared_type, "REAL");
        assert_eq!(columns[4].declared_type, "INTEGER");
    }

    #[test]
    fn falls_back_to_column_names_from_row_width() {
        let schema = vec![leaf_cell(
            &record(&[
                text("table"),
                text("odd"),
                text("odd"),
                TestValue::Int(2),
                text("not a create statement"),
            ]),
            1,
        )];
        let mut page1 = btree_page(100, 0x0D, &schema, None);
        page1[..100].copy_from_slice(&file_header(2));
        let page2 = btree_page(
            0,
            0x0D,
            &[leaf_cell(
                &record(&[TestValue::Int(7), text("x"), TestValue::Null]),
                1,
            )],
            None,
        );
        let database = parse(&[page1, page2].concat()).expect("fallback fixture should parse");
        assert_eq!(database.tables.len(), 1);
        let names: Vec<&str> = database.tables[0]
            .columns
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(names, vec!["column1", "column2", "column3"]);
        assert_eq!(database.tables[0].rows[0][0], Value::Integer(7));
        assert_eq!(database.tables[0].rows[0][1], Value::Text("x".to_string()));
        assert_eq!(database.tables[0].rows[0][2], Value::Null);
    }

    #[test]
    fn varint_round_trips_and_the_ninth_byte_is_full_width() {
        for value in [
            0u64,
            1,
            127,
            128,
            16_383,
            16_384,
            u32::MAX as u64,
            (1 << 56) - 1,
            1 << 56,
            u64::MAX,
        ] {
            let encoded = varint(value);
            let mut pos = 0;
            assert_eq!(
                read_varint(&encoded, &mut pos).unwrap(),
                value,
                "value {value}"
            );
            assert_eq!(pos, encoded.len(), "value {value}");
        }
        // Nine-byte form: the last byte contributes a full eight bits.
        let encoded = [0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x01];
        let mut pos = 0;
        assert_eq!(read_varint(&encoded, &mut pos).unwrap(), 1);
        // Truncated or past-the-end reads are errors, not panics.
        let mut pos = 0;
        assert!(read_varint(&[], &mut pos).is_err());
        let mut pos = 3;
        assert!(read_varint(&[0x80], &mut pos).is_err());
    }

    #[test]
    fn reserved_and_absurd_serial_types_are_errors() {
        for serial in [10u64, 11, u64::MAX - 1, u64::MAX] {
            let mut encoded = varint(2);
            encoded.extend(varint(serial));
            encoded.extend_from_slice(&[0u8; 4]);
            assert!(decode_record(&encoded, 1).is_err(), "serial {serial}");
        }
    }

    #[test]
    fn signed_integers_are_sign_extended() {
        // 3-byte serial holding 0x800000: the top bit means -8388608.
        let mut encoded = varint(2);
        encoded.extend(varint(3));
        encoded.extend_from_slice(&[0x80, 0x00, 0x00]);
        assert_eq!(
            decode_record(&encoded, 1).unwrap(),
            vec![Value::Integer(-8_388_608)]
        );
        // 6-byte serial of all ones is -1.
        let mut encoded = varint(2);
        encoded.extend(varint(5));
        encoded.extend_from_slice(&[0xFF; 6]);
        assert_eq!(
            decode_record(&encoded, 1).unwrap(),
            vec![Value::Integer(-1)]
        );
        // 8-byte serial of all ones is -1 too.
        let mut encoded = varint(2);
        encoded.extend(varint(6));
        encoded.extend_from_slice(&[0xFF; 8]);
        assert_eq!(
            decode_record(&encoded, 1).unwrap(),
            vec![Value::Integer(-1)]
        );
    }

    #[test]
    fn utf16_text_encodings_decode_and_odd_length_is_an_error() {
        assert_eq!(decode_text(&[b'h', 0, b'i', 0], 2).unwrap(), "hi");
        assert_eq!(decode_text(&[0, b'h', 0, b'i'], 3).unwrap(), "hi");
        assert!(decode_text(b"h", 2).is_err());
        // A lone surrogate unit is lossy, not an error.
        assert!(decode_text(&[0xFF, 0xFF], 2).is_ok());
        // Unknown encodings are errors.
        assert!(decode_text(b"x", 4).is_err());
    }

    #[test]
    fn accepts_a_65536_byte_page_size() {
        // A page size of 65536 is stored as 1 in the u16 header field.
        let page_size = 65536usize;
        let mut page = vec![0u8; page_size];
        let mut header = file_header(1);
        header[16..18].copy_from_slice(&1u16.to_be_bytes());
        page[..100].copy_from_slice(&header);
        page[100] = 0x0D; // table leaf with no cells
        let database = parse(&page).expect("a 64 KiB page must be accepted");
        assert!(database.tables.is_empty());
    }

    #[test]
    fn absurd_cell_count_is_rejected() {
        let mut page = vec![0u8; PAGE_SIZE];
        page[..100].copy_from_slice(&file_header(1));
        page[100] = 0x0D;
        page[103..105].copy_from_slice(&u16::MAX.to_be_bytes());
        // The cell pointer array alone cannot fit in a 512-byte page.
        assert!(parse(&page).is_err());
    }

    #[test]
    fn cell_pointer_into_the_header_is_rejected() {
        let schema = vec![leaf_cell(
            &record(&[
                text("table"),
                text("t"),
                text("t"),
                TestValue::Int(2),
                text("CREATE TABLE t (x)"),
            ]),
            1,
        )];
        let mut page1 = btree_page(100, 0x0D, &schema, None);
        page1[..100].copy_from_slice(&file_header(1));
        page1[108..110].copy_from_slice(&100u16.to_be_bytes());
        // 100 is below the first legal cell offset (108), so page 1 is rejected.
        assert!(parse(&page1).is_err());
    }

    #[test]
    fn btree_cycle_is_skipped_not_looped() {
        let schema = vec![leaf_cell(
            &record(&[
                text("table"),
                text("t"),
                text("t"),
                TestValue::Int(2),
                text("CREATE TABLE t (x)"),
            ]),
            1,
        )];
        let mut page1 = btree_page(100, 0x0D, &schema, None);
        page1[..100].copy_from_slice(&file_header(3));
        // Page 2 is an interior page whose right-most child is itself.
        let page2 = btree_page(0, 0x05, &[], Some(2));
        let page3 = btree_page(0, 0x0D, &[], None);
        let database = parse(&[page1, page2, page3].concat()).expect("header should parse");
        assert!(database.tables.is_empty());
    }

    #[test]
    fn reserved_bytes_per_page_do_not_panic() {
        // Reserved space shrinks the usable area; every payload formula must
        // stay non-negative and terminate.
        for reserved in [1u8, 32, 200, 255] {
            let mut file = fixture();
            file[20] = reserved;
            let _ = parse(&file);
        }
    }

    /// A record of exactly `target` bytes: one blob field padded to fit.
    fn record_of_length(target: usize) -> Vec<u8> {
        for blob_len in 0..=target {
            let encoded = record(&[TestValue::Blob(vec![0u8; blob_len])]);
            if encoded.len() == target {
                return encoded;
            }
            if encoded.len() > target {
                break;
            }
        }
        panic!("cannot build a {target}-byte record");
    }

    /// A one-table database whose single row payload is `payload`, with
    /// `overflow_pages` chained pages starting at page 3.
    fn one_table_database(payload: &[u8], overflow_pages: u32) -> Vec<u8> {
        let schema = vec![leaf_cell(
            &record(&[
                text("table"),
                text("big"),
                text("big"),
                TestValue::Int(2),
                text("CREATE TABLE big (data BLOB)"),
            ]),
            1,
        )];
        let mut page1 = btree_page(100, 0x0D, &schema, None);
        page1[..100].copy_from_slice(&file_header(2 + overflow_pages));
        let local = local_payload_len(payload.len());
        let mut cell = varint(payload.len() as u64);
        cell.extend(varint(1));
        cell.extend_from_slice(&payload[..local]);
        cell.extend_from_slice(&3u32.to_be_bytes());
        let page2 = btree_page(0, 0x0D, &[cell], None);
        let mut file = page1;
        file.extend(page2);
        let mut remaining = &payload[local..];
        for index in 0..overflow_pages {
            let mut page = vec![0u8; PAGE_SIZE];
            let next = if index + 1 < overflow_pages {
                4 + index
            } else {
                0
            };
            page[..4].copy_from_slice(&next.to_be_bytes());
            let take = remaining.len().min(PAGE_SIZE - 4);
            page[4..4 + take].copy_from_slice(&remaining[..take]);
            remaining = &remaining[take..];
            file.extend(page);
        }
        assert!(remaining.is_empty(), "not enough overflow pages");
        file
    }

    #[test]
    fn local_payload_boundaries_are_reassembled() {
        let usable = PAGE_SIZE;
        let max_local = usable - 35;
        // Around max_local, and around the point where the modulo formula
        // wraps back to max_local, the k/min_local choice flips.
        for target in [
            max_local - 1,
            max_local,
            max_local + 1,
            max_local + 2,
            max_local + (usable - 4),
            max_local + (usable - 4) + 1,
        ] {
            let payload = record_of_length(target);
            let expected = decode_record(&payload, 1).unwrap();
            let local = local_payload_len(target);
            let overflow = (target - local).div_ceil(usable - 4);
            let file = one_table_database(&payload, overflow as u32 + 1);
            let database = parse(&file).expect("database should parse");
            assert_eq!(database.tables.len(), 1, "target {target}");
            assert_eq!(database.tables[0].rows, vec![expected], "target {target}");
        }
    }

    /// Deterministic linear congruential generator, so the fuzz tests replay
    /// the exact same mutations on every run.
    struct Lcg(u64);

    impl Lcg {
        fn new(seed: u64) -> Self {
            Self(seed)
        }

        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            self.0
        }

        fn below(&mut self, bound: usize) -> usize {
            (self.next() >> 33) as usize % bound.max(1)
        }
    }

    /// Apply pseudo-random byte mutations: bit flips, splices, truncation,
    /// insertion, deletion and repeated-byte runs.
    fn mutate(sample: &[u8], rng: &mut Lcg, rounds: usize) -> Vec<u8> {
        let mut bytes = sample.to_vec();
        for _ in 0..rounds {
            match rng.below(6) {
                0 if !bytes.is_empty() => {
                    let index = rng.below(bytes.len());
                    bytes[index] ^= 1 << rng.below(8);
                }
                1 if !bytes.is_empty() => {
                    let index = rng.below(bytes.len());
                    bytes[index] = rng.next() as u8;
                }
                2 => {
                    let keep = rng.below(bytes.len() + 1);
                    bytes.truncate(keep);
                }
                3 => {
                    let index = rng.below(bytes.len() + 1);
                    for _ in 0..=rng.below(8) {
                        bytes.insert(index, rng.next() as u8);
                    }
                }
                4 if !bytes.is_empty() => {
                    let index = rng.below(bytes.len());
                    let len = rng.below(8).min(bytes.len() - index);
                    bytes.drain(index..index + len);
                }
                _ if !bytes.is_empty() => {
                    let index = rng.below(bytes.len());
                    let len = rng.below(16).min(bytes.len() - index);
                    let value = rng.next() as u8;
                    for byte in &mut bytes[index..index + len] {
                        *byte = value;
                    }
                }
                _ => {}
            }
        }
        bytes
    }

    #[test]
    fn fuzz_mutated_database_files_never_panic() {
        let sample = fixture();
        let mut rng = Lcg::new(0xC0FFEE);
        for _ in 0..3000 {
            let rounds = 1 + rng.below(8);
            let mutated = mutate(&sample, &mut rng, rounds);
            // Any Err or skipped table is fine; a panic is the bug.
            let _ = parse(&mutated);
        }
    }

    #[test]
    fn fuzz_mutated_create_statements_never_panic() {
        let sample = "CREATE TABLE t (\"a b\" TEXT NOT NULL, [c] INT DEFAULT 0, d BLOB, \
                      PRIMARY KEY(d), FOREIGN KEY (d) REFERENCES x(y), `e` REAL) WITHOUT ROWID";
        let mut rng = Lcg::new(7);
        for _ in 0..3000 {
            let rounds = 1 + rng.below(8);
            let mutated = mutate(sample.as_bytes(), &mut rng, rounds);
            let text = String::from_utf8_lossy(&mutated);
            let _ = is_without_rowid(&text);
            let _ = parse_columns(&text);
        }
    }

    #[test]
    fn fuzz_random_records_and_varints_never_panic() {
        let mut rng = Lcg::new(99);
        for _ in 0..3000 {
            let len = rng.below(48);
            let record: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
            let _ = decode_record(&record, rng.below(4) as u8);
            let _ = decode_text(&record, rng.below(5) as u8);
            let mut pos = rng.below(record.len() + 2);
            let _ = read_varint(&record, &mut pos);
            let mut pos = rng.below(record.len() + 2);
            let _ = read_u32(&record, &mut pos);
        }
    }
}
