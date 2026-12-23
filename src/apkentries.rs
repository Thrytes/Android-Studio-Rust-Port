//! Entry listing for the APK Analyzer, read straight from the ZIP central directory.
//!
//! An APK is a ZIP archive, so the entry list can be recovered without inflating
//! anything: the end of central directory record points at a table that already
//! holds every name and both sizes. Only that table is parsed here; local headers
//! and entry data are never touched.

const EOCD_SIG: u32 = 0x0605_4b50;
const CENTRAL_SIG: u32 = 0x0201_4b50;
const EOCD_LEN: usize = 22;
const CENTRAL_HEADER_LEN: usize = 46;
const ZIP64_U16: u16 = 0xffff;
const ZIP64_U32: u32 = 0xffff_ffff;

/// One file inside an APK.
#[derive(Debug, Clone)]
pub struct ApkEntry {
    pub name: String,
    pub compressed: u64,
    pub uncompressed: u64,
}

impl ApkEntry {
    /// Bytes saved by compression; negative when the stored form is larger.
    ///
    /// The APK holds `compressed` bytes, so this is the difference between
    /// what the file is when inflated and what it costs in the package.
    pub fn saved(&self) -> i64 {
        self.uncompressed as i64 - self.compressed as i64
    }

    /// Compressed size as a percentage of the uncompressed size.
    ///
    /// `0.0` for an empty entry, where the ratio is undefined.
    pub fn ratio(&self) -> f32 {
        if self.uncompressed == 0 {
            return 0.0;
        }
        (self.compressed as f64 / self.uncompressed as f64 * 100.0) as f32
    }
}

/// Why an entry's APK contribution differs from its uncompressed size.
///
/// ZIP entries are either stored (both sizes equal) or deflated: usually
/// smaller in the APK, but already-compressed payloads such as PNG or JAR
/// entries can grow by a few framing bytes.
pub fn size_explanation(entry: &ApkEntry) -> String {
    if entry.compressed == entry.uncompressed {
        return format!(
            "{} is stored: {} bytes on disk and in memory",
            entry.name, entry.compressed
        );
    }
    if entry.compressed < entry.uncompressed {
        let saved = entry.uncompressed - entry.compressed;
        return format!(
            "{}: {} bytes in the APK vs {} uncompressed ({} bytes saved, {:.1}%)",
            entry.name,
            entry.compressed,
            entry.uncompressed,
            saved,
            entry.ratio()
        );
    }
    format!(
        "{}: {} bytes in the APK vs {} uncompressed ({} bytes larger - already-compressed data)",
        entry.name,
        entry.compressed,
        entry.uncompressed,
        entry.compressed - entry.uncompressed
    )
}

/// Read every entry from the ZIP central directory of `bytes`.
///
/// The central directory is authoritative for names and sizes, and it is the
/// only part of the archive that has to be walked to build the Analyzer list.
pub fn entries(bytes: &[u8]) -> Result<Vec<ApkEntry>, String> {
    Ok(records(bytes)?
        .into_iter()
        .map(|record| ApkEntry {
            name: record.name,
            compressed: record.compressed,
            uncompressed: record.uncompressed,
        })
        .collect())
}

/// One central-directory record with what extraction needs beyond the listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryRecord {
    pub name: String,
    pub method: u16,
    pub crc32: u32,
    pub compressed: u64,
    pub uncompressed: u64,
    /// Offset of the local file header in the archive.
    pub local_offset: usize,
}

/// Read every central-directory record, keeping method, CRC and data offset.
pub fn records(bytes: &[u8]) -> Result<Vec<EntryRecord>, String> {
    let eocd = find_eocd(bytes)?;
    let count = read_u16(bytes, eocd + 10, "central directory entry count")?;
    let cd_size = read_u32(bytes, eocd + 12, "central directory size")?;
    let cd_offset = read_u32(bytes, eocd + 16, "central directory offset")?;

    // ZIP64 moves the real values into an extra record; refusing loudly is
    // better than reporting the 0xffffffff placeholder as a real offset.
    if count == ZIP64_U16 || cd_size == ZIP64_U32 || cd_offset == ZIP64_U32 {
        return Err("zip64 is not supported".to_string());
    }

    let cd_offset = cd_offset as usize;
    let cd_end = cd_offset
        .checked_add(cd_size as usize)
        .ok_or_else(|| "central directory range overflows".to_string())?;
    if cd_end > bytes.len() {
        return Err(format!(
            "central directory spans {cd_offset}..{cd_end}, past the end of the file ({} bytes)",
            bytes.len()
        ));
    }

    let mut at = cd_offset;
    let mut result = Vec::with_capacity(count as usize);
    for index in 0..count {
        // Check the fixed header against the declared directory end first, so a
        // short directory is reported as truncated instead of reading EOCD bytes.
        let header_end = at
            .checked_add(CENTRAL_HEADER_LEN)
            .ok_or_else(|| format!("central directory entry {index} offset overflows"))?;
        if header_end > cd_end {
            return Err(format!(
                "central directory entry {index} is truncated: header at {at} does not fit \
                 before the directory end {cd_end}"
            ));
        }

        let signature = read_u32(bytes, at, "central directory signature")?;
        if signature != CENTRAL_SIG {
            return Err(format!(
                "bad central directory signature at offset {at}: expected \
                 0x{CENTRAL_SIG:08x}, found 0x{signature:08x}"
            ));
        }

        let method = read_u16(bytes, at + 10, "compression method")?;
        let crc32 = read_u32(bytes, at + 16, "crc32")?;
        let compressed = read_u32(bytes, at + 20, "compressed size")?;
        let uncompressed = read_u32(bytes, at + 24, "uncompressed size")?;
        if compressed == ZIP64_U32 || uncompressed == ZIP64_U32 {
            return Err("zip64 is not supported".to_string());
        }

        let name_len = read_u16(bytes, at + 28, "file name length")? as usize;
        let extra_len = read_u16(bytes, at + 30, "extra field length")? as usize;
        let comment_len = read_u16(bytes, at + 32, "file comment length")? as usize;

        let name_at = at
            .checked_add(CENTRAL_HEADER_LEN)
            .ok_or_else(|| format!("central directory entry {index} name offset overflows"))?;
        let name_bytes = read_bytes(bytes, name_at, name_len, "file name")?;
        // ZIP names are not guaranteed UTF-8; lossy decoding keeps an entry in
        // the list instead of dropping it over one bad byte.
        let name = String::from_utf8_lossy(name_bytes).into_owned();

        let record_end = name_at
            .checked_add(name_len)
            .and_then(|end| end.checked_add(extra_len))
            .and_then(|end| end.checked_add(comment_len))
            .ok_or_else(|| format!("central directory entry {index} length overflows"))?;
        if record_end > cd_end {
            return Err(format!(
                "central directory entry {index} (`{name}`) is truncated: record ends at \
                 {record_end}, central directory ends at {cd_end}"
            ));
        }

        let local_offset = read_u32(bytes, at + 42, "local header offset")? as usize;
        result.push(EntryRecord {
            name,
            method,
            crc32,
            compressed: compressed as u64,
            uncompressed: uncompressed as u64,
            local_offset,
        });
        at = record_end;
    }
    Ok(result)
}

/// Total uncompressed size of every entry.
pub fn total_uncompressed(entries: &[ApkEntry]) -> u64 {
    // Saturating: only hand-built entries can overflow, and a clamped total is
    // more useful in the Analyzer than a panic.
    entries.iter().fold(0u64, |total, entry| {
        total.saturating_add(entry.uncompressed)
    })
}

/// Total compressed (APK) size of every entry.
pub fn total_compressed(entries: &[ApkEntry]) -> u64 {
    entries
        .iter()
        .fold(0u64, |total, entry| total.saturating_add(entry.compressed))
}

/// `(compressed, uncompressed)` totals for the whole APK.
pub fn apk_totals(entries: &[ApkEntry]) -> (u64, u64) {
    (total_compressed(entries), total_uncompressed(entries))
}

/// One explanation line per entry, in archive order.
pub fn compression_rows(entries: &[ApkEntry]) -> Vec<String> {
    entries.iter().map(size_explanation).collect()
}

/// The `count` entries with the largest compression saving, largest first.
///
/// Ties fall back to the entry name so the list is deterministic; entries that
/// grew stay at the end and only appear when `count` covers them.
pub fn most_saved(entries: &[ApkEntry], count: usize) -> Vec<ApkEntry> {
    let mut sorted = entries.to_vec();
    sorted.sort_by(|a, b| b.saved().cmp(&a.saved()).then_with(|| a.name.cmp(&b.name)));
    sorted.truncate(count);
    sorted
}

/// The `count` largest entries by uncompressed size, largest first.
pub fn largest(entries: &[ApkEntry], count: usize) -> Vec<ApkEntry> {
    let mut sorted = entries.to_vec();
    // Stable sort keeps archive order for equal sizes, so the list is deterministic.
    sorted.sort_by_key(|a| std::cmp::Reverse(a.uncompressed));
    sorted.truncate(count);
    sorted
}

/// One APK component and the sizes of the entries that belong to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentSize {
    /// Component name: `dex`, `resources`, `native`, `assets`, `manifest`,
    /// `signing`, `kotlin` or `other`.
    pub component: String,
    pub entries: usize,
    pub compressed: u64,
    pub uncompressed: u64,
}

impl ComponentSize {
    /// This component's share of `total` uncompressed bytes, as a percentage.
    pub fn share(&self, total: u64) -> f32 {
        if total == 0 {
            return 0.0;
        }
        (self.uncompressed as f64 / total as f64 * 100.0) as f32
    }
}

/// The Analyzer component an APK entry belongs to.
///
/// Follows the APK layout Android packages use: code, resources, native
/// libraries, assets, the manifest, signing metadata and the Kotlin builtins,
/// with anything unrecognised kept as `other` instead of being dropped.
pub fn component_of(name: &str) -> &'static str {
    let normalized = name.replace('\\', "/");
    if normalized == "AndroidManifest.xml" {
        return "manifest";
    }
    if normalized == "resources.arsc" || normalized.starts_with("res/") {
        return "resources";
    }
    if normalized.starts_with("lib/") {
        return "native";
    }
    if normalized.starts_with("assets/") {
        return "assets";
    }
    if normalized.starts_with("META-INF/") {
        return "signing";
    }
    if normalized.starts_with("kotlin/") {
        return "kotlin";
    }
    if normalized.ends_with(".dex") {
        return "dex";
    }
    "other"
}

/// Aggregate entries per component, largest uncompressed first.
///
/// Sums saturate like [`total_uncompressed`], and equal sizes fall back to the
/// component name so the table order is deterministic.
pub fn by_component(entries: &[ApkEntry]) -> Vec<ComponentSize> {
    let mut groups: Vec<ComponentSize> = Vec::new();
    for entry in entries {
        let component = component_of(&entry.name);
        match groups.iter_mut().find(|group| group.component == component) {
            Some(group) => {
                group.entries += 1;
                group.compressed = group.compressed.saturating_add(entry.compressed);
                group.uncompressed = group.uncompressed.saturating_add(entry.uncompressed);
            }
            None => groups.push(ComponentSize {
                component: component.to_string(),
                entries: 1,
                compressed: entry.compressed,
                uncompressed: entry.uncompressed,
            }),
        }
    }
    groups.sort_by(|a, b| {
        b.uncompressed
            .cmp(&a.uncompressed)
            .then_with(|| a.component.cmp(&b.component))
    });
    groups
}

/// Why an entry could not be extracted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtractError {
    NotFound(String),
    UnsupportedMethod(u16),
    Truncated(String),
    Corrupt(String),
    CrcMismatch { expected: u32, actual: u32 },
}

impl ExtractError {
    /// Short message for the dialog.
    pub fn message(&self) -> String {
        match self {
            ExtractError::NotFound(name) => format!("{name} is not in this APK."),
            ExtractError::UnsupportedMethod(method) => {
                format!("Unsupported compression method {method}.")
            }
            ExtractError::Truncated(what) => format!("Truncated APK: {what}."),
            ExtractError::Corrupt(what) => format!("Corrupt entry: {what}."),
            ExtractError::CrcMismatch { expected, actual } => {
                format!("CRC mismatch: expected 0x{expected:08x}, got 0x{actual:08x}.")
            }
        }
    }
}

const LOCAL_SIG: u32 = 0x0403_4b50;

/// Read one entry's bytes from the APK and verify them.
///
/// Stored entries are copied, deflated ones are inflated, and both are
/// checked against the central directory's size and CRC so a saved file is
/// byte-identical to what the APK holds.
pub fn extract(bytes: &[u8], name: &str) -> Result<Vec<u8>, ExtractError> {
    let record = records(bytes)
        .map_err(ExtractError::Corrupt)?
        .into_iter()
        .find(|record| record.name == name)
        .ok_or_else(|| ExtractError::NotFound(name.to_string()))?;

    let local = record.local_offset;
    let signature = read_u32(bytes, local, "local header").map_err(ExtractError::Truncated)?;
    if signature != LOCAL_SIG {
        return Err(ExtractError::Corrupt(format!(
            "local header signature at {local}"
        )));
    }
    let name_len =
        read_u16(bytes, local + 26, "local name length").map_err(ExtractError::Truncated)? as usize;
    let extra_len = read_u16(bytes, local + 28, "local extra length")
        .map_err(ExtractError::Truncated)? as usize;
    let start = local + 30 + name_len + extra_len;
    let end = start
        .checked_add(record.compressed as usize)
        .ok_or_else(|| ExtractError::Truncated("entry size".to_string()))?;
    let data = bytes
        .get(start..end)
        .ok_or_else(|| ExtractError::Truncated(format!("entry data {start}..{end}")))?;

    let raw = match record.method {
        0 => data.to_vec(),
        8 => inflate(data).map_err(ExtractError::Corrupt)?,
        other => return Err(ExtractError::UnsupportedMethod(other)),
    };
    if raw.len() as u64 != record.uncompressed {
        return Err(ExtractError::Corrupt(format!(
            "size {} != declared {}",
            raw.len(),
            record.uncompressed
        )));
    }
    let actual = crc32(&raw);
    if actual != record.crc32 {
        return Err(ExtractError::CrcMismatch {
            expected: record.crc32,
            actual,
        });
    }
    Ok(raw)
}

/// CRC-32 (IEEE) as stored in a ZIP central directory.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

/// LSB-first bit reader for a raw DEFLATE stream.
struct Bits<'a> {
    data: &'a [u8],
    index: usize,
    buffer: u32,
    count: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Bits {
            data,
            index: 0,
            buffer: 0,
            count: 0,
        }
    }

    /// Next `n` bits (`n <= 16`), low bit first.
    fn need(&mut self, n: u32) -> Option<u32> {
        while self.count < n {
            let byte = *self.data.get(self.index)? as u32;
            self.index += 1;
            self.buffer |= byte << self.count;
            self.count += 8;
        }
        let value = if n == 0 {
            0
        } else {
            self.buffer & ((1u32 << n) - 1)
        };
        self.buffer >>= n;
        self.count -= n;
        Some(value)
    }

    /// Drop bits up to the next byte boundary.
    fn align(&mut self) {
        let drop = self.count % 8;
        self.buffer >>= drop;
        self.count -= drop;
    }
}

/// Canonical Huffman table for one DEFLATE alphabet.
struct Huffman {
    /// Code count per bit length, index 1..=15.
    counts: [u16; 16],
    /// Symbols ordered by (length, symbol).
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Self {
        let mut counts = [0u16; 16];
        for &length in lengths {
            counts[length as usize] += 1;
        }
        counts[0] = 0;
        let mut offsets = [0u16; 16];
        for length in 1..16 {
            offsets[length] = offsets[length - 1] + counts[length - 1];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length != 0 {
                symbols[offsets[length as usize] as usize] = symbol as u16;
                offsets[length as usize] += 1;
            }
        }
        Huffman { counts, symbols }
    }

    fn decode(&self, bits: &mut Bits) -> Option<u16> {
        let mut code = 0u32;
        let mut first = 0u32;
        let mut index = 0usize;
        for length in 1..=15 {
            code = (code << 1) | bits.need(1)?;
            let count = self.counts[length] as u32;
            if code >= first && code < first + count {
                return self.symbols.get(index + (code - first) as usize).copied();
            }
            index += count as usize;
            first = (first + count) << 1;
        }
        None
    }
}

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

fn fixed_trees() -> (Huffman, Huffman) {
    let mut litlen = [0u8; 288];
    for (symbol, length) in litlen.iter_mut().enumerate() {
        *length = match symbol {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        };
    }
    (Huffman::new(&litlen), Huffman::new(&[5u8; 32]))
}

fn dynamic_trees(bits: &mut Bits) -> Result<(Huffman, Huffman), String> {
    const ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let hlit = bits.need(5).ok_or("truncated dynamic header")? as usize + 257;
    let hdist = bits.need(5).ok_or("truncated dynamic header")? as usize + 1;
    let hclen = bits.need(4).ok_or("truncated dynamic header")? as usize + 4;
    let mut code_lengths = [0u8; 19];
    for &index in ORDER.iter().take(hclen) {
        code_lengths[index] = bits.need(3).ok_or("truncated code lengths")? as u8;
    }
    let code_tree = Huffman::new(&code_lengths);
    let mut lengths = vec![0u8; hlit + hdist];
    let mut index = 0;
    while index < lengths.len() {
        let symbol = code_tree.decode(bits).ok_or("bad code-length code")?;
        match symbol {
            0..=15 => {
                lengths[index] = symbol as u8;
                index += 1;
            }
            16 => {
                if index == 0 {
                    return Err("repeat before first length".to_string());
                }
                let previous = lengths[index - 1];
                let repeat = bits.need(2).ok_or("truncated repeat")? as usize + 3;
                if index + repeat > lengths.len() {
                    return Err("repeat overruns the lengths".to_string());
                }
                for _ in 0..repeat {
                    lengths[index] = previous;
                    index += 1;
                }
            }
            17 | 18 => {
                let (extra, base) = if symbol == 17 { (3, 3) } else { (7, 11) };
                let repeat = bits.need(extra).ok_or("truncated repeat")? as usize + base;
                if index + repeat > lengths.len() {
                    return Err("repeat overruns the lengths".to_string());
                }
                index += repeat; // Zero-filled already.
            }
            _ => return Err("bad code-length symbol".to_string()),
        }
    }
    Ok((
        Huffman::new(&lengths[..hlit]),
        Huffman::new(&lengths[hlit..]),
    ))
}

fn decode_block(
    bits: &mut Bits,
    litlen: &Huffman,
    dist: &Huffman,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    loop {
        let symbol = litlen.decode(bits).ok_or("bad literal/length code")?;
        match symbol {
            0..=255 => out.push(symbol as u8),
            256 => return Ok(()),
            257..=285 => {
                let index = (symbol - 257) as usize;
                let length = LENGTH_BASE[index] as usize
                    + bits
                        .need(LENGTH_EXTRA[index] as u32)
                        .ok_or("truncated length")? as usize;
                let dsym = dist.decode(bits).ok_or("bad distance code")? as usize;
                if dsym >= 30 {
                    return Err("invalid distance symbol".to_string());
                }
                let distance = DIST_BASE[dsym] as usize
                    + bits
                        .need(DIST_EXTRA[dsym] as u32)
                        .ok_or("truncated distance")? as usize;
                if distance == 0 || distance > out.len() {
                    return Err("distance past the output".to_string());
                }
                for _ in 0..length {
                    let byte = out[out.len() - distance];
                    out.push(byte);
                }
            }
            _ => return Err("invalid length symbol".to_string()),
        }
    }
}

/// Inflate a raw DEFLATE stream (RFC 1951).
pub fn inflate(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut bits = Bits::new(data);
    let mut out = Vec::new();
    loop {
        let last = bits.need(1).ok_or("truncated block header")?;
        match bits.need(2).ok_or("truncated block header")? {
            0 => {
                bits.align();
                let len = bits.need(16).ok_or("truncated stored length")? as usize;
                let nlen = bits.need(16).ok_or("truncated stored length")? as usize;
                if len != (!nlen & 0xffff) {
                    return Err("stored length mismatch".to_string());
                }
                for _ in 0..len {
                    out.push(bits.need(8).ok_or("truncated stored data")? as u8);
                }
            }
            1 => {
                let (litlen, dist) = fixed_trees();
                decode_block(&mut bits, &litlen, &dist, &mut out)?;
            }
            2 => {
                let (litlen, dist) = dynamic_trees(&mut bits)?;
                decode_block(&mut bits, &litlen, &dist, &mut out)?;
            }
            _ => return Err("invalid block type".to_string()),
        }
        if last == 1 {
            break;
        }
    }
    Ok(out)
}

/// Locate the end of central directory record by scanning backwards.
///
/// The record sits at the end of the file, before an optional archive comment,
/// so the search starts at the earliest position it could occupy.
fn find_eocd(bytes: &[u8]) -> Result<usize, String> {
    if bytes.len() < EOCD_LEN {
        return Err(format!(
            "not a zip file: {} bytes is too short for an end of central directory record",
            bytes.len()
        ));
    }

    let mut at = bytes.len() - EOCD_LEN;
    loop {
        // The range is always in bounds here, so this read only fails on a bug.
        if read_u32(bytes, at, "end of central directory signature")? == EOCD_SIG {
            let comment_len =
                read_u16(bytes, at + 20, "end of central directory comment length")? as usize;
            // A signature that happens to sit inside the archive comment would
            // not line up with the recorded comment length, so it is skipped.
            let record_end = at
                .checked_add(EOCD_LEN)
                .and_then(|end| end.checked_add(comment_len));
            if record_end == Some(bytes.len()) {
                return Ok(at);
            }
        }
        if at == 0 {
            break;
        }
        at -= 1;
    }
    Err("not a zip file: end of central directory record not found".to_string())
}

fn read_bytes<'a>(bytes: &'a [u8], at: usize, len: usize, what: &str) -> Result<&'a [u8], String> {
    let end = at
        .checked_add(len)
        .ok_or_else(|| format!("{what} at offset {at} overflows"))?;
    bytes.get(at..end).ok_or_else(|| {
        format!(
            "{what} is truncated: needs bytes {at}..{end}, file is {} bytes",
            bytes.len()
        )
    })
}

fn read_u16(bytes: &[u8], at: usize, what: &str) -> Result<u16, String> {
    let slice = read_bytes(bytes, at, 2, what)?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], at: usize, what: &str) -> Result<u32, String> {
    let slice = read_bytes(bytes, at, 4, what)?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_u16(out: &mut Vec<u8>, value: u16) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn put_u32(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn push_local(out: &mut Vec<u8>, name: &str, data: &[u8]) {
        put_u32(out, 0x0403_4b50);
        put_u16(out, 20); // version needed
        put_u16(out, 0); // flags
        put_u16(out, 0); // stored
        put_u16(out, 0); // mod time
        put_u16(out, 0); // mod date
        put_u32(out, 0); // crc, not checked by the entry list
        put_u32(out, data.len() as u32);
        put_u32(out, data.len() as u32);
        put_u16(out, name.len() as u16);
        put_u16(out, 0); // extra field
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
    }

    fn push_central(out: &mut Vec<u8>, name: &str, size: u32, local_offset: u32) {
        put_u32(out, CENTRAL_SIG);
        put_u16(out, 20); // version made by
        put_u16(out, 20); // version needed
        put_u16(out, 0); // flags
        put_u16(out, 0); // stored
        put_u16(out, 0); // mod time
        put_u16(out, 0); // mod date
        put_u32(out, 0); // crc
        put_u32(out, size); // compressed size
        put_u32(out, size); // uncompressed size
        put_u16(out, name.len() as u16);
        put_u16(out, 0); // extra field
        put_u16(out, 0); // comment
        put_u16(out, 0); // disk number
        put_u16(out, 0); // internal attributes
        put_u32(out, 0); // external attributes
        put_u32(out, local_offset);
        out.extend_from_slice(name.as_bytes());
    }

    fn push_eocd(out: &mut Vec<u8>, count: u16, cd_size: u32, cd_offset: u32) {
        put_u32(out, EOCD_SIG);
        put_u16(out, 0); // this disk
        put_u16(out, 0); // central directory disk
        put_u16(out, count); // entries on this disk
        put_u16(out, count); // entries total
        put_u32(out, cd_size);
        put_u32(out, cd_offset);
        put_u16(out, 0); // comment length
    }

    /// Minimal stored ZIP: local headers and data, then the central directory.
    fn build_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in files {
            let local_offset = out.len() as u32;
            push_local(&mut out, name, data);
            push_central(&mut central, name, data.len() as u32, local_offset);
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        push_eocd(&mut out, files.len() as u16, cd_size, cd_offset);
        out
    }

    fn sample() -> Vec<u8> {
        build_zip(&[
            ("AndroidManifest.xml", &[1u8; 10][..]),
            ("classes.dex", &[2u8; 30][..]),
        ])
    }

    fn eocd_at(zip: &[u8]) -> usize {
        // The zips built above carry no archive comment.
        zip.len() - EOCD_LEN
    }

    #[test]
    fn reads_names_and_sizes_from_the_central_directory() {
        let parsed = entries(&sample()).unwrap();

        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "AndroidManifest.xml");
        assert_eq!(parsed[0].compressed, 10);
        assert_eq!(parsed[0].uncompressed, 10);
        assert_eq!(parsed[1].name, "classes.dex");
        assert_eq!(parsed[1].compressed, 30);
        assert_eq!(parsed[1].uncompressed, 30);
        assert_eq!(total_uncompressed(&parsed), 40);
    }

    #[test]
    fn missing_eocd_is_an_error() {
        let zip = sample();
        let err = entries(&zip[..zip.len() - EOCD_LEN]).unwrap_err();
        assert!(err.contains("end of central directory"), "{err}");
    }

    #[test]
    fn truncated_central_directory_is_an_error() {
        let zip = sample();
        let eocd = eocd_at(&zip);
        let cd_size = read_u32(&zip, eocd + 12, "test").unwrap();
        let cd_offset = read_u32(&zip, eocd + 16, "test").unwrap() as usize;

        // Keep the EOCD claiming two entries, but cut four bytes off the
        // directory itself; the second record can no longer fit.
        let cut = cd_offset + cd_size as usize - 4;
        let mut broken = zip[..cut].to_vec();
        push_eocd(&mut broken, 2, cd_size - 4, cd_offset as u32);

        let err = entries(&broken).unwrap_err();
        assert!(err.contains("truncated"), "{err}");
    }

    #[test]
    fn zip64_markers_are_rejected() {
        let mut by_count = sample();
        let eocd = eocd_at(&by_count);
        by_count[eocd + 10..eocd + 12].copy_from_slice(&ZIP64_U16.to_le_bytes());
        assert_eq!(entries(&by_count).unwrap_err(), "zip64 is not supported");

        let mut by_size = sample();
        let eocd = eocd_at(&by_size);
        let cd_offset = read_u32(&by_size, eocd + 16, "test").unwrap() as usize;
        by_size[cd_offset + 20..cd_offset + 24].copy_from_slice(&ZIP64_U32.to_le_bytes());
        assert_eq!(entries(&by_size).unwrap_err(), "zip64 is not supported");
    }

    #[test]
    fn largest_sorts_by_uncompressed_size_and_caps() {
        let list = vec![
            ApkEntry {
                name: "small".into(),
                compressed: 1,
                uncompressed: 5,
            },
            ApkEntry {
                name: "big".into(),
                compressed: 1,
                uncompressed: 100,
            },
            ApkEntry {
                name: "middle".into(),
                compressed: 1,
                uncompressed: 40,
            },
        ];

        let top = largest(&list, 2);
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].name, "big");
        assert_eq!(top[1].name, "middle");
        assert_eq!(largest(&list, 10).len(), 3);
        // The input keeps its own order.
        assert_eq!(list[0].name, "small");
    }

    #[test]
    fn components_attribute_entries_by_apk_layout() {
        assert_eq!(component_of("classes.dex"), "dex");
        assert_eq!(component_of("classes2.dex"), "dex");
        assert_eq!(component_of("AndroidManifest.xml"), "manifest");
        assert_eq!(component_of("resources.arsc"), "resources");
        assert_eq!(component_of("res/drawable/icon.png"), "resources");
        assert_eq!(component_of("lib/x86_64/libfoo.so"), "native");
        assert_eq!(component_of("assets/data.json"), "assets");
        assert_eq!(component_of("META-INF/CERT.RSA"), "signing");
        assert_eq!(component_of("kotlin/kotlin.kotlin_builtins"), "kotlin");
        assert_eq!(component_of("unknown.bin"), "other");
    }

    #[test]
    fn by_component_sums_and_sorts_sizes() {
        let entries = vec![
            ApkEntry {
                name: "classes.dex".into(),
                compressed: 10,
                uncompressed: 100,
            },
            ApkEntry {
                name: "classes2.dex".into(),
                compressed: 5,
                uncompressed: 50,
            },
            ApkEntry {
                name: "res/layout/main.xml".into(),
                compressed: 4,
                uncompressed: 20,
            },
            ApkEntry {
                name: "AndroidManifest.xml".into(),
                compressed: 1,
                uncompressed: 8,
            },
        ];

        let groups = by_component(&entries);

        assert_eq!(groups[0].component, "dex");
        assert_eq!(groups[0].entries, 2);
        assert_eq!(groups[0].compressed, 15);
        assert_eq!(groups[0].uncompressed, 150);
        assert_eq!(groups[1].component, "resources");
        assert_eq!(groups[2].component, "manifest");

        // The attribution accounts for every byte and every share.
        let total: u64 = groups.iter().map(|group| group.uncompressed).sum();
        assert_eq!(total, total_uncompressed(&entries));
        let share: f32 = groups.iter().map(|group| group.share(total)).sum();
        assert!((share - 100.0).abs() < 0.01, "{share}");

        assert!(by_component(&[]).is_empty());
        assert_eq!(
            ComponentSize {
                component: "empty".to_string(),
                entries: 0,
                compressed: 0,
                uncompressed: 0,
            }
            .share(0),
            0.0
        );
    }

    #[test]
    fn explains_compressed_and_stored_sizes() {
        let deflated = ApkEntry {
            name: "res/x.xml".into(),
            compressed: 40,
            uncompressed: 100,
        };
        assert_eq!(deflated.saved(), 60);
        assert_eq!(deflated.ratio(), 40.0);
        assert!(size_explanation(&deflated).contains("60 bytes saved"));

        let stored = ApkEntry {
            name: "resources.arsc".into(),
            compressed: 100,
            uncompressed: 100,
        };
        assert_eq!(stored.saved(), 0);
        assert!(size_explanation(&stored).contains("stored"));

        let larger = ApkEntry {
            name: "assets/photo.png".into(),
            compressed: 105,
            uncompressed: 100,
        };
        assert_eq!(larger.saved(), -5);
        assert!(size_explanation(&larger).contains("larger"));

        let empty = ApkEntry {
            name: "empty".into(),
            compressed: 0,
            uncompressed: 0,
        };
        assert_eq!(empty.ratio(), 0.0);
    }

    #[test]
    fn totals_cover_both_sizes() {
        let list = vec![
            ApkEntry {
                name: "a".into(),
                compressed: 10,
                uncompressed: 100,
            },
            ApkEntry {
                name: "b".into(),
                compressed: 5,
                uncompressed: 5,
            },
        ];
        assert_eq!(total_compressed(&list), 15);
        assert_eq!(apk_totals(&list), (15, 105));
        assert_eq!(apk_totals(&[]), (0, 0));
    }

    #[test]
    fn compression_rows_explain_every_entry_in_order() {
        let list = vec![
            ApkEntry {
                name: "res/x.xml".into(),
                compressed: 40,
                uncompressed: 100,
            },
            ApkEntry {
                name: "assets/photo.png".into(),
                compressed: 105,
                uncompressed: 100,
            },
        ];
        let rows = compression_rows(&list);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].starts_with("res/x.xml:") && rows[0].contains("60 bytes saved"));
        assert!(rows[1].contains("already-compressed"));
        assert!(compression_rows(&[]).is_empty());
    }

    #[test]
    fn most_saved_ranks_by_saved_bytes() {
        let list = vec![
            ApkEntry {
                name: "grew".into(),
                compressed: 12,
                uncompressed: 10,
            },
            ApkEntry {
                name: "small".into(),
                compressed: 9,
                uncompressed: 10,
            },
            ApkEntry {
                name: "big".into(),
                compressed: 1,
                uncompressed: 100,
            },
        ];
        let top = most_saved(&list, 2);
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].name, "big");
        assert_eq!(top[1].name, "small");
        // The input keeps its own order.
        assert_eq!(list[0].name, "grew");
        assert_eq!(most_saved(&list, 10).len(), 3);
    }

    #[test]
    fn records_keep_method_crc_and_offset() {
        let zip = sample();
        let records = records(&zip).unwrap();
        assert_eq!(records.len(), 2);
        // The test builder writes stored entries with a zero CRC.
        assert_eq!(records[0].method, 0);
        assert_eq!(records[0].crc32, 0);
        assert!(records[0].local_offset < records[1].local_offset);
    }

    #[test]
    fn crc32_matches_the_known_check_value() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn inflates_stored_fixed_and_dynamic_blocks() {
        // Stored block: BFINAL=1, BTYPE=00, len 3, nlen, "hi!".
        let stored = [0x01, 0x03, 0x00, 0xfc, 0xff, b'h', b'i', b'!'];
        assert_eq!(inflate(&stored).unwrap(), b"hi!");

        // Fixed Huffman block for "hello hi" (raw deflate, .NET fixture).
        let fixed = [0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x57, 0xc8, 0xc8, 0x04, 0x00];
        assert_eq!(inflate(&fixed).unwrap(), b"hello hi");

        // Dynamic Huffman block for the repeated pangram (50 bytes).
        let dynamic = [
            0x2b, 0xc9, 0x48, 0x55, 0x28, 0x2c, 0xcd, 0x4c, 0xce, 0x56, 0x48, 0x2a, 0xca, 0x2f,
            0xcf, 0x53, 0x48, 0xcb, 0xaf, 0x50, 0xc8, 0x2a, 0xcd, 0x2d, 0x28, 0x56, 0xc8, 0x2f,
            0x4b, 0x2d, 0x52, 0x28, 0x01, 0x4a, 0xe7, 0x24, 0x56, 0x55, 0x2a, 0xa4, 0xe4, 0xa7,
            0x83, 0x39, 0xa3, 0x6a, 0x49, 0x53, 0x0b, 0x00,
        ];
        let expected = "the quick brown fox jumps over the lazy dog ".repeat(8);
        assert_eq!(inflate(&dynamic).unwrap(), expected.as_bytes());
    }

    #[test]
    fn inflate_rejects_bad_input() {
        // BTYPE=11 is reserved.
        assert!(inflate(&[0x07]).is_err());
        assert!(inflate(&[]).is_err());
        // Truncated fixed block.
        assert!(inflate(&[0xcb, 0x48, 0xcd]).is_err());
    }

    #[test]
    fn extracts_a_stored_entry_and_checks_the_crc() {
        let data = b"manifest bytes";
        let mut zip = build_zip(&[("AndroidManifest.xml", data)]);
        // The builder writes a zero CRC; patch in the real one.
        let eocd = zip.len() - EOCD_LEN;
        let cd_offset = read_u32(&zip, eocd + 16, "test").unwrap() as usize;
        zip[cd_offset + 16..cd_offset + 20].copy_from_slice(&crc32(data).to_le_bytes());
        assert_eq!(extract(&zip, "AndroidManifest.xml").unwrap(), data);
        assert_eq!(
            extract(&zip, "missing.xml").unwrap_err(),
            ExtractError::NotFound("missing.xml".to_string())
        );
        // A wrong CRC is reported, not ignored.
        zip[cd_offset + 16..cd_offset + 20].copy_from_slice(&0u32.to_le_bytes());
        match extract(&zip, "AndroidManifest.xml").unwrap_err() {
            ExtractError::CrcMismatch { expected, actual } => {
                assert_eq!(expected, 0);
                assert_eq!(actual, crc32(data));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn extracts_a_deflated_entry() {
        let original = b"hello hi";
        let deflated = [0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x57, 0xc8, 0xc8, 0x04, 0x00];
        let name = "classes.dex";
        let mut out = Vec::new();
        put_u32(&mut out, LOCAL_SIG);
        put_u16(&mut out, 20);
        put_u16(&mut out, 0);
        put_u16(&mut out, 8); // deflated
        put_u16(&mut out, 0);
        put_u16(&mut out, 0);
        put_u32(&mut out, crc32(original));
        put_u32(&mut out, deflated.len() as u32);
        put_u32(&mut out, original.len() as u32);
        put_u16(&mut out, name.len() as u16);
        put_u16(&mut out, 0);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&deflated);

        let mut central = Vec::new();
        put_u32(&mut central, CENTRAL_SIG);
        put_u16(&mut central, 20);
        put_u16(&mut central, 20);
        put_u16(&mut central, 0);
        put_u16(&mut central, 8); // deflated
        put_u16(&mut central, 0);
        put_u16(&mut central, 0);
        put_u32(&mut central, crc32(original));
        put_u32(&mut central, deflated.len() as u32);
        put_u32(&mut central, original.len() as u32);
        put_u16(&mut central, name.len() as u16);
        put_u16(&mut central, 0);
        put_u16(&mut central, 0);
        put_u16(&mut central, 0);
        put_u16(&mut central, 0);
        put_u32(&mut central, 0);
        put_u32(&mut central, 0); // local header offset
        central.extend_from_slice(name.as_bytes());

        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        push_eocd(&mut out, 1, cd_size, cd_offset);
        assert_eq!(extract(&out, name).unwrap(), original);
    }
}
