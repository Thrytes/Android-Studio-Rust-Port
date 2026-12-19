//! Native symbol resolution for Android shared libraries (catalog RS-252).
//!
//! "Native symbol resolution" turns an address inside a loaded `.so` into
//! the function that contains it. Debuggers, `debuggerd` tombstones and the
//! Memory Profiler all need this; this module is the pure model behind that
//! view, reading the ELF file's own tables instead of parsing `nm` output.
//!
//! # Format
//!
//! An ELF file starts with an identification block (`\x7fELF`, class, byte
//! order, version) followed by a class-dependent header. The header points
//! at two tables:
//!
//! * **Program headers** describe loadable segments (`PT_LOAD`) and note
//!   segments (`PT_NOTE`). A `PT_LOAD` segment maps a file range to a virtual
//!   address; that mapping translates a runtime address back into the
//!   library's link-time address space.
//! * **Section headers** describe regions. Symbol tables are `SHT_SYMTAB`
//!   (static, includes local symbols) and `SHT_DYNSYM` (dynamic, the
//!   exported subset). Each entry is 16 bytes (ELF32) or 24 bytes (ELF64) and
//!   stores a name offset into a linked string table, a value (address), a
//!   size, and a packed `st_info` byte: the high nibble is the binding
//!   (local/global/weak) and the low nibble is the type (function/object/...).
//!
//! The build id is a `GNU` note of type 3. It identifies exactly which build
//! of a library produced a frame, which is how a symbol directory matches
//! debug symbols to the stripped `.so` on the device.
//!
//! This module supports little- and big-endian ELF32/ELF64. Every read is
//! bounds-checked: malformed input produces an [`ElfError`] (or, for optional
//! data such as notes, is ignored) and never panics.

use std::fmt;

/// ELF file class, from `e_ident[EI_CLASS]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElfClass {
    /// 32-bit ELF (`ELFCLASS32`).
    Elf32,
    /// 64-bit ELF (`ELFCLASS64`).
    Elf64,
}

/// The kind of entity a symbol names, from the low nibble of `st_info`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolKind {
    /// `STT_NOTYPE`: no type was declared.
    NoType,
    /// `STT_OBJECT`: a data object (variable, array, ...).
    Object,
    /// `STT_FUNC`: a function or other executable code.
    Function,
    /// `STT_SECTION`: a section marker.
    Section,
    /// `STT_FILE`: a source file name.
    File,
    /// `STT_COMMON`: an uninitialised common block.
    Common,
    /// `STT_TLS`: thread-local storage.
    Tls,
    /// Any type this module does not interpret.
    Unknown(u8),
}

impl SymbolKind {
    fn from_raw(raw: u8) -> Self {
        match raw {
            0 => Self::NoType,
            1 => Self::Object,
            2 => Self::Function,
            3 => Self::Section,
            4 => Self::File,
            5 => Self::Common,
            6 => Self::Tls,
            other => Self::Unknown(other),
        }
    }

    /// Whether the symbol names executable code.
    pub fn is_code(self) -> bool {
        matches!(self, Self::Function)
    }

    /// A short human-readable label.
    pub fn label(self) -> &'static str {
        match self {
            Self::NoType => "notype",
            Self::Object => "object",
            Self::Function => "func",
            Self::Section => "section",
            Self::File => "file",
            Self::Common => "common",
            Self::Tls => "tls",
            Self::Unknown(_) => "unknown",
        }
    }
}

/// Symbol binding (visibility), from the high nibble of `st_info`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolBinding {
    /// `STB_LOCAL`: file-private.
    Local,
    /// `STB_GLOBAL`: visible to other objects.
    Global,
    /// `STB_WEAK`: like global, but may be overridden.
    Weak,
    /// Any binding this module does not interpret.
    Unknown(u8),
}

impl SymbolBinding {
    fn from_raw(raw: u8) -> Self {
        match raw {
            0 => Self::Local,
            1 => Self::Global,
            2 => Self::Weak,
            other => Self::Unknown(other),
        }
    }
}

/// Which symbol table an entry came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolSource {
    /// `SHT_SYMTAB`: the complete table, including local symbols.
    Static,
    /// `SHT_DYNSYM`: the table exported for dynamic linking.
    Dynamic,
}

/// One named symbol from a symbol table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    /// Demangled name as stored in the string table (decoded lossily).
    pub name: String,
    /// `st_value`: the symbol's address in the library's address space.
    pub address: u64,
    /// `st_size`: the extent of the symbol, or 0 when unknown.
    pub size: u64,
    /// The symbol's type.
    pub kind: SymbolKind,
    /// The symbol's binding.
    pub binding: SymbolBinding,
    /// `st_shndx`: the defining section, `0` for undefined references.
    pub section_index: u16,
    /// Which table produced the entry.
    pub source: SymbolSource,
}

/// A loadable (`PT_LOAD`) segment of the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    /// File offset of the segment.
    pub offset: u64,
    /// Virtual address the segment is mapped at.
    pub address: u64,
    /// Bytes of the segment that exist in the file.
    pub file_size: u64,
    /// Bytes the segment occupies in memory.
    pub memory_size: u64,
    /// Whether the segment is executable.
    pub executable: bool,
}

impl Segment {
    /// Whether a link-time virtual address falls inside this segment.
    pub fn contains_address(&self, address: u64) -> bool {
        self.memory_size > 0 && address >= self.address && address - self.address < self.memory_size
    }

    /// Whether a file offset falls inside this segment's file image.
    pub fn contains_offset(&self, offset: u64) -> bool {
        self.file_size > 0 && offset >= self.offset && offset - self.offset < self.file_size
    }
}

/// A resolved address: the enclosing symbol plus the offset into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resolved<'a> {
    /// The symbol whose range (or address) encloses the queried address.
    pub symbol: &'a Symbol,
    /// The link-time address that was resolved.
    pub address: u64,
    /// Byte offset from `symbol.address` (`address - symbol.address`).
    pub offset: u64,
}

/// Why an ELF file could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ElfError {
    /// The input does not start with the `\x7fELF` magic.
    NotElf,
    /// `EI_CLASS` is neither 1 (32-bit) nor 2 (64-bit).
    UnsupportedClass(u8),
    /// `EI_DATA` is neither 1 (little-endian) nor 2 (big-endian).
    UnsupportedEndianness(u8),
    /// `EI_VERSION` is not 1.
    UnsupportedVersion(u8),
    /// A read ran past the end of the file.
    Truncated(&'static str),
    /// The program header table is inconsistent.
    BadProgramHeaderTable(&'static str),
    /// The section header table is inconsistent.
    BadSectionTable(&'static str),
    /// A symbol table or its string table is inconsistent.
    BadSymbolTable(&'static str),
}

impl fmt::Display for ElfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotElf => write!(f, "not an ELF file"),
            Self::UnsupportedClass(class) => write!(f, "unsupported ELF class {class}"),
            Self::UnsupportedEndianness(data) => {
                write!(f, "unsupported ELF byte order {data}")
            }
            Self::UnsupportedVersion(version) => {
                write!(f, "unsupported ELF version {version}")
            }
            Self::Truncated(what) => write!(f, "truncated ELF file: {what}"),
            Self::BadProgramHeaderTable(what) => {
                write!(f, "invalid program header table: {what}")
            }
            Self::BadSectionTable(what) => write!(f, "invalid section header table: {what}"),
            Self::BadSymbolTable(what) => write!(f, "invalid symbol table: {what}"),
        }
    }
}

impl std::error::Error for ElfError {}

/// The symbol tables, load segments and build id of one shared library.
///
/// Built by [`ElfSymbols::parse`]; the tables are read once and queries are
/// then answered in memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElfSymbols {
    class: ElfClass,
    big_endian: bool,
    machine: u16,
    build_id: Option<Vec<u8>>,
    symbols: Vec<Symbol>,
    segments: Vec<Segment>,
}

impl ElfSymbols {
    /// Parse an ELF image, reading both symbol tables and all `PT_LOAD`
    /// segments.
    ///
    /// A file with no symbol table is accepted: it simply has no symbols to
    /// resolve. Structural inconsistencies (a symbol table pointing at a
    /// missing string table, a table outside the file) are errors; individual
    /// symbols with a bad name offset are skipped.
    pub fn parse(bytes: &[u8]) -> Result<Self, ElfError> {
        if bytes.len() < 16 || !bytes.starts_with(b"\x7fELF") {
            return Err(ElfError::NotElf);
        }
        let class = match bytes[4] {
            1 => ElfClass::Elf32,
            2 => ElfClass::Elf64,
            other => return Err(ElfError::UnsupportedClass(other)),
        };
        let big_endian = match bytes[5] {
            1 => false,
            2 => true,
            other => return Err(ElfError::UnsupportedEndianness(other)),
        };
        if bytes[6] != 1 {
            return Err(ElfError::UnsupportedVersion(bytes[6]));
        }
        let is64 = class == ElfClass::Elf64;

        let mut cursor = Cursor::new(bytes, big_endian);
        cursor.skip(16)?;
        let _e_type = cursor.u16()?;
        let machine = cursor.u16()?;
        let _e_version = cursor.u32()?;

        let (phoff, shoff, phentsize, phnum, shentsize, shnum);
        if is64 {
            let _entry = cursor.u64()?;
            phoff = cursor.u64()?;
            shoff = cursor.u64()?;
            let _flags = cursor.u32()?;
            let _ehsize = cursor.u16()?;
            phentsize = cursor.u16()?;
            phnum = cursor.u16()?;
            shentsize = cursor.u16()?;
            shnum = cursor.u16()?;
            let _shstrndx = cursor.u16()?;
        } else {
            let _entry = cursor.u32()?;
            phoff = u64::from(cursor.u32()?);
            shoff = u64::from(cursor.u32()?);
            let _flags = cursor.u32()?;
            let _ehsize = cursor.u16()?;
            phentsize = cursor.u16()?;
            phnum = cursor.u16()?;
            shentsize = cursor.u16()?;
            shnum = cursor.u16()?;
            let _shstrndx = cursor.u16()?;
        }

        let programs = read_program_headers(bytes, phoff, phentsize, phnum, is64, big_endian)?;
        let sections = read_section_headers(bytes, shoff, shentsize, shnum, is64, big_endian)?;

        let segments: Vec<Segment> = programs
            .iter()
            .filter(|program| program.kind == PT_LOAD)
            .map(|program| Segment {
                offset: program.offset,
                address: program.vaddr,
                file_size: program.filesz,
                memory_size: program.memsz,
                executable: program.flags & 1 != 0,
            })
            .collect();

        let build_id = read_build_id(bytes, &programs, &sections, big_endian);

        let mut symbols = Vec::new();
        for section in &sections {
            if section.kind != SHT_SYMTAB && section.kind != SHT_DYNSYM {
                continue;
            }
            read_symbol_table(bytes, &sections, section, is64, big_endian, &mut symbols)?;
        }

        // Address order makes the resolver's tie-breaking deterministic.
        symbols.sort_by(|a, b| {
            a.address
                .cmp(&b.address)
                .then_with(|| preference(b).cmp(&preference(a)))
                .then_with(|| a.size.cmp(&b.size))
                .then_with(|| a.name.cmp(&b.name))
        });

        Ok(Self {
            class,
            big_endian,
            machine,
            build_id,
            symbols,
            segments,
        })
    }

    /// The ELF class this image was read as.
    pub fn class(&self) -> ElfClass {
        self.class
    }

    /// Whether the image is big-endian.
    pub fn is_big_endian(&self) -> bool {
        self.big_endian
    }

    /// The `e_machine` value (`EM_AARCH64` is 183, `EM_X86_64` is 62, ...).
    pub fn machine(&self) -> u16 {
        self.machine
    }

    /// The GNU build id, if the image carries one.
    pub fn build_id(&self) -> Option<&[u8]> {
        self.build_id.as_deref()
    }

    /// The GNU build id as lowercase hex, if present.
    pub fn build_id_hex(&self) -> Option<String> {
        self.build_id.as_ref().map(|id| {
            let mut hex = String::with_capacity(id.len() * 2);
            for byte in id {
                hex.push_str(&format!("{byte:02x}"));
            }
            hex
        })
    }

    /// All named, defined symbols, sorted by address.
    pub fn symbols(&self) -> &[Symbol] {
        &self.symbols
    }

    /// The loadable segments, in program-header order.
    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    /// First symbol with this exact name, preferring static symbols.
    pub fn find_symbol(&self, name: &str) -> Option<&Symbol> {
        self.symbols
            .iter()
            .filter(|symbol| symbol.name == name)
            .max_by_key(|symbol| preference(symbol))
    }

    /// Resolve a link-time address to its enclosing symbol.
    ///
    /// A symbol whose `[address, address + size)` range contains the query
    /// wins, and the smallest such range wins over a larger one. If no symbol
    /// has a covering range (for example an address past a zero-sized entry),
    /// the nearest symbol at or below the address is returned. Addresses
    /// before every symbol resolve to `None`.
    pub fn resolve(&self, address: u64) -> Option<&Symbol> {
        let mut best: Option<&Symbol> = None;
        for symbol in &self.symbols {
            if symbol.address > address {
                continue;
            }
            match best {
                Some(current) if !beats(symbol, current, address) => {}
                _ => best = Some(symbol),
            }
        }
        best
    }

    /// Resolve an address as seen at runtime.
    ///
    /// `runtime_address` is the address reported by the device (a tombstone,
    /// LLDB, or `dumpsys`) and `load_bias` is where the library was mapped.
    /// The two are subtracted to recover the link-time address.
    pub fn resolve_runtime(&self, runtime_address: u64, load_bias: u64) -> Option<Resolved<'_>> {
        let address = runtime_address.checked_sub(load_bias)?;
        let symbol = self.resolve(address)?;
        Some(Resolved {
            symbol,
            address,
            offset: address - symbol.address,
        })
    }

    /// Format a runtime address as `symbol+0xoffset`, or `symbol` when the
    /// address is the symbol's start.
    pub fn symbolicate(&self, runtime_address: u64, load_bias: u64) -> Option<String> {
        let resolved = self.resolve_runtime(runtime_address, load_bias)?;
        if resolved.offset == 0 {
            Some(resolved.symbol.name.clone())
        } else {
            Some(format!(
                "{}+0x{:x}",
                resolved.symbol.name, resolved.offset
            ))
        }
    }

    /// Map a file offset to a link-time virtual address through `PT_LOAD`.
    ///
    /// Useful when a capture reports a file offset rather than an address.
    pub fn offset_to_address(&self, file_offset: u64) -> Option<u64> {
        for segment in &self.segments {
            if segment.contains_offset(file_offset) {
                return Some(segment.address + (file_offset - segment.offset));
            }
        }
        None
    }
}

// ---------------------------------------------------------------- internals

const PT_LOAD: u32 = 1;
const PT_NOTE: u32 = 4;
const SHT_SYMTAB: u32 = 2;
const SHT_STRTAB: u32 = 3;
const SHT_NOTE: u32 = 7;
const SHT_DYNSYM: u32 = 11;
const NOTE_GNU_BUILD_ID: u32 = 3;

/// A bounds-checked reader over a byte range with a fixed byte order.
struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
    big_endian: bool,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8], big_endian: bool) -> Self {
        Self {
            bytes,
            pos: 0,
            big_endian,
        }
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], ElfError> {
        let end = self
            .pos
            .checked_add(count)
            .ok_or(ElfError::Truncated("length overflow"))?;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or(ElfError::Truncated("unexpected end of ELF data"))?;
        self.pos = end;
        Ok(slice)
    }

    fn skip(&mut self, count: usize) -> Result<(), ElfError> {
        self.take(count).map(|_| ())
    }

    fn u8(&mut self) -> Result<u8, ElfError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, ElfError> {
        let bytes = self.take(2)?;
        let pair = [bytes[0], bytes[1]];
        Ok(if self.big_endian {
            u16::from_be_bytes(pair)
        } else {
            u16::from_le_bytes(pair)
        })
    }

    fn u32(&mut self) -> Result<u32, ElfError> {
        let bytes = self.take(4)?;
        let word = [bytes[0], bytes[1], bytes[2], bytes[3]];
        Ok(if self.big_endian {
            u32::from_be_bytes(word)
        } else {
            u32::from_le_bytes(word)
        })
    }

    fn u64(&mut self) -> Result<u64, ElfError> {
        let bytes = self.take(8)?;
        let mut word = [0u8; 8];
        word.copy_from_slice(bytes);
        Ok(if self.big_endian {
            u64::from_be_bytes(word)
        } else {
            u64::from_le_bytes(word)
        })
    }

    /// Advance to the next multiple of `align` (used by ELF notes).
    fn align(&mut self, align: usize) {
        let remainder = self.pos % align;
        if remainder != 0 {
            self.pos = self.pos.saturating_add(align - remainder);
        }
        self.pos = self.pos.min(self.bytes.len());
    }
}

struct ProgramHeader {
    kind: u32,
    flags: u32,
    offset: u64,
    vaddr: u64,
    filesz: u64,
    memsz: u64,
}

struct SectionHeader {
    kind: u32,
    offset: u64,
    size: u64,
    link: u32,
    entsize: u64,
}

fn to_usize(value: u64) -> Result<usize, ElfError> {
    usize::try_from(value).map_err(|_| ElfError::Truncated("offset does not fit in memory"))
}

fn file_slice(bytes: &[u8], offset: u64, size: u64) -> Result<&[u8], ElfError> {
    let start = to_usize(offset)?;
    let len = to_usize(size)?;
    let end = start.checked_add(len).ok_or(ElfError::Truncated("range overflow"))?;
    bytes
        .get(start..end)
        .ok_or(ElfError::Truncated("range outside the file"))
}

fn read_program_headers(
    bytes: &[u8],
    offset: u64,
    entry_size: u16,
    count: u16,
    is64: bool,
    big_endian: bool,
) -> Result<Vec<ProgramHeader>, ElfError> {
    let mut headers = Vec::new();
    if count == 0 {
        return Ok(headers);
    }
    let minimum = if is64 { 56 } else { 32 };
    if usize::from(entry_size) < minimum {
        return Err(ElfError::BadProgramHeaderTable(
            "entry is smaller than the ELF header layout",
        ));
    }
    let base = to_usize(offset)?;
    for index in 0..usize::from(count) {
        let start = base
            .checked_add(index * usize::from(entry_size))
            .ok_or(ElfError::BadProgramHeaderTable("entry offset overflow"))?;
        let mut cursor = Cursor {
            bytes,
            pos: start,
            big_endian,
        };
        let header = if is64 {
            let kind = cursor.u32()?;
            let flags = cursor.u32()?;
            let offset = cursor.u64()?;
            let vaddr = cursor.u64()?;
            let _paddr = cursor.u64()?;
            let filesz = cursor.u64()?;
            let memsz = cursor.u64()?;
            let _align = cursor.u64()?;
            ProgramHeader {
                kind,
                flags,
                offset,
                vaddr,
                filesz,
                memsz,
            }
        } else {
            let kind = cursor.u32()?;
            let offset = u64::from(cursor.u32()?);
            let vaddr = u64::from(cursor.u32()?);
            let _paddr = cursor.u32()?;
            let filesz = u64::from(cursor.u32()?);
            let memsz = u64::from(cursor.u32()?);
            let flags = cursor.u32()?;
            let _align = cursor.u32()?;
            ProgramHeader {
                kind,
                flags,
                offset,
                vaddr,
                filesz,
                memsz,
            }
        };
        headers.push(header);
    }
    Ok(headers)
}

fn read_section_headers(
    bytes: &[u8],
    offset: u64,
    entry_size: u16,
    count: u16,
    is64: bool,
    big_endian: bool,
) -> Result<Vec<SectionHeader>, ElfError> {
    let mut headers = Vec::new();
    if count == 0 {
        return Ok(headers);
    }
    let minimum = if is64 { 64 } else { 40 };
    if usize::from(entry_size) < minimum {
        return Err(ElfError::BadSectionTable(
            "entry is smaller than the ELF header layout",
        ));
    }
    let base = to_usize(offset)?;
    for index in 0..usize::from(count) {
        let start = base
            .checked_add(index * usize::from(entry_size))
            .ok_or(ElfError::BadSectionTable("entry offset overflow"))?;
        let mut cursor = Cursor {
            bytes,
            pos: start,
            big_endian,
        };
        let header = if is64 {
            let _name = cursor.u32()?;
            let kind = cursor.u32()?;
            let _flags = cursor.u64()?;
            let _addr = cursor.u64()?;
            let offset = cursor.u64()?;
            let size = cursor.u64()?;
            let link = cursor.u32()?;
            let _info = cursor.u32()?;
            let _addralign = cursor.u64()?;
            let entsize = cursor.u64()?;
            SectionHeader {
                kind,
                offset,
                size,
                link,
                entsize,
            }
        } else {
            let _name = cursor.u32()?;
            let kind = cursor.u32()?;
            let _flags = cursor.u32()?;
            let _addr = cursor.u32()?;
            let offset = u64::from(cursor.u32()?);
            let size = u64::from(cursor.u32()?);
            let link = cursor.u32()?;
            let _info = cursor.u32()?;
            let _addralign = cursor.u32()?;
            let entsize = u64::from(cursor.u32()?);
            SectionHeader {
                kind,
                offset,
                size,
                link,
                entsize,
            }
        };
        headers.push(header);
    }
    Ok(headers)
}

fn read_symbol_table(
    bytes: &[u8],
    sections: &[SectionHeader],
    section: &SectionHeader,
    is64: bool,
    big_endian: bool,
    out: &mut Vec<Symbol>,
) -> Result<(), ElfError> {
    let strings_section = sections
        .get(section.link as usize)
        .ok_or(ElfError::BadSymbolTable(
            "symbol table links to a missing string table",
        ))?;
    if strings_section.kind != SHT_STRTAB {
        return Err(ElfError::BadSymbolTable(
            "symbol table does not link to a string table",
        ));
    }
    let strings = file_slice(bytes, strings_section.offset, strings_section.size)?;
    let table = file_slice(bytes, section.offset, section.size)?;
    let minimum = if is64 { 24 } else { 16 };
    let entry_size = if section.entsize == 0 {
        minimum
    } else {
        to_usize(section.entsize)?
    };
    if entry_size < minimum {
        return Err(ElfError::BadSymbolTable(
            "entry is smaller than the symbol layout",
        ));
    }
    let source = if section.kind == SHT_SYMTAB {
        SymbolSource::Static
    } else {
        SymbolSource::Dynamic
    };
    let count = table.len() / entry_size;
    for index in 0..count {
        let start = index * entry_size;
        let entry = &table[start..start + entry_size];
        let mut cursor = Cursor::new(entry, big_endian);
        let (name_offset, value, size, info, section_index);
        if is64 {
            name_offset = cursor.u32()?;
            info = cursor.u8()?;
            let _other = cursor.u8()?;
            section_index = cursor.u16()?;
            value = cursor.u64()?;
            size = cursor.u64()?;
        } else {
            name_offset = cursor.u32()?;
            value = u64::from(cursor.u32()?);
            size = u64::from(cursor.u32()?);
            info = cursor.u8()?;
            let _other = cursor.u8()?;
            section_index = cursor.u16()?;
        }
        // Undefined references (SHN_UNDEF) have no address in this library.
        if section_index == 0 {
            continue;
        }
        let Some(name) = c_string(strings, name_offset as usize) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        out.push(Symbol {
            name: String::from_utf8_lossy(name).into_owned(),
            address: value,
            size,
            kind: SymbolKind::from_raw(info & 0x0f),
            binding: SymbolBinding::from_raw(info >> 4),
            section_index,
            source,
        });
    }
    Ok(())
}

/// Read a NUL-terminated string at `offset`, or `None` when out of range.
fn c_string(strings: &[u8], offset: usize) -> Option<&[u8]> {
    let tail = strings.get(offset..)?;
    let end = tail.iter().position(|byte| *byte == 0)?;
    Some(&tail[..end])
}

fn read_build_id(
    bytes: &[u8],
    programs: &[ProgramHeader],
    sections: &[SectionHeader],
    big_endian: bool,
) -> Option<Vec<u8>> {
    for program in programs.iter().filter(|p| p.kind == PT_NOTE) {
        if let Some(data) = bytes
            .get(to_usize(program.offset).ok()?..)
            .and_then(|tail| tail.get(..to_usize(program.filesz).ok()?))
        {
            if let Some(id) = note_build_id(data, big_endian) {
                return Some(id);
            }
        }
    }
    for section in sections.iter().filter(|s| s.kind == SHT_NOTE) {
        if let Ok(data) = file_slice(bytes, section.offset, section.size) {
            if let Some(id) = note_build_id(data, big_endian) {
                return Some(id);
            }
        }
    }
    None
}

/// Scan a notes blob for a `GNU` note of type 3 (the build id).
///
/// Notes are a header (`namesz`, `descsz`, `type`) followed by the name and
/// descriptor, each padded to four bytes. A malformed note ends the scan
/// without failing the parse: the build id is optional data.
fn note_build_id(data: &[u8], big_endian: bool) -> Option<Vec<u8>> {
    let mut cursor = Cursor::new(data, big_endian);
    while cursor.remaining() >= 12 {
        let name_size = cursor.u32().ok()? as usize;
        let desc_size = cursor.u32().ok()? as usize;
        let kind = cursor.u32().ok()?;
        let name = cursor.take(name_size).ok()?;
        cursor.align(4);
        let desc = cursor.take(desc_size).ok()?;
        cursor.align(4);
        let name = name.strip_suffix(&[0]).unwrap_or(name);
        if kind == NOTE_GNU_BUILD_ID && name == &b"GNU"[..] {
            return Some(desc.to_vec());
        }
        if name_size == 0 && desc_size == 0 {
            // No progress possible; stop rather than loop forever.
            break;
        }
    }
    None
}

/// Whether `symbol`'s declared range covers `address`.
fn covers(symbol: &Symbol, address: u64) -> bool {
    symbol.size > 0 && address - symbol.address < symbol.size
}

/// Tie-break weight: code beats data, static beats dynamic.
fn preference(symbol: &Symbol) -> u8 {
    let kind = if symbol.kind.is_code() {
        2
    } else if symbol.kind == SymbolKind::Object {
        1
    } else {
        0
    };
    let source = if symbol.source == SymbolSource::Static {
        1
    } else {
        0
    };
    kind * 2 + source
}

/// Whether `candidate` is a better answer than `current` for `address`.
fn beats(candidate: &Symbol, current: &Symbol, address: u64) -> bool {
    match (covers(candidate, address), covers(current, address)) {
        (true, false) => true,
        (false, true) => false,
        (true, true) => {
            candidate.size < current.size
                || (candidate.size == current.size
                    && preference(candidate) > preference(current))
        }
        (false, false) => {
            candidate.address > current.address
                || (candidate.address == current.address
                    && preference(candidate) > preference(current))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ------------------------------------------------------- byte helpers

    fn w16(buf: &mut [u8], offset: usize, value: u16) {
        buf[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn w32(buf: &mut [u8], offset: usize, value: u32) {
        buf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn w64(buf: &mut [u8], offset: usize, value: u64) {
        buf[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn w16be(buf: &mut [u8], offset: usize, value: u16) {
        buf[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
    }

    /// One ELF64 symbol entry.
    fn sym64(buf: &mut [u8], offset: usize, name: u32, info: u8, shndx: u16, value: u64, size: u64) {
        w32(buf, offset, name);
        buf[offset + 4] = info;
        w16(buf, offset + 6, shndx);
        w64(buf, offset + 8, value);
        w64(buf, offset + 16, size);
    }

    /// One ELF64 section header.
    fn sh64(buf: &mut [u8], offset: usize, kind: u32, file_offset: u64, size: u64, link: u32, entsize: u64) {
        w32(buf, offset + 4, kind);
        w64(buf, offset + 24, file_offset);
        w64(buf, offset + 32, size);
        w32(buf, offset + 40, link);
        w64(buf, offset + 56, entsize);
    }

    /// A 64-bit little-endian library with two symbol tables, one PT_LOAD,
    /// one PT_NOTE (build id) and a nested pair of functions at 0x1000.
    fn sample64() -> Vec<u8> {
        let mut b = vec![0u8; 0x740];
        b[0..4].copy_from_slice(b"\x7fELF");
        b[4] = 2; // ELFCLASS64
        b[5] = 1; // little-endian
        b[6] = 1; // EV_CURRENT
        w16(&mut b, 16, 3); // ET_DYN
        w16(&mut b, 18, 183); // EM_AARCH64
        w32(&mut b, 20, 1);
        w64(&mut b, 32, 64); // e_phoff
        w64(&mut b, 40, 0x600); // e_shoff
        w16(&mut b, 52, 64); // e_ehsize
        w16(&mut b, 54, 56); // e_phentsize
        w16(&mut b, 56, 2); // e_phnum
        w16(&mut b, 58, 64); // e_shentsize
        w16(&mut b, 60, 5); // e_shnum

        // PT_LOAD: file 0x0..0x800 maps to 0x1000..0x1800.
        let p = 64;
        w32(&mut b, p, PT_LOAD);
        w32(&mut b, p + 4, 5); // R+X
        w64(&mut b, p + 8, 0);
        w64(&mut b, p + 16, 0x1000);
        w64(&mut b, p + 24, 0x1000);
        w64(&mut b, p + 32, 0x800);
        w64(&mut b, p + 40, 0x800);
        w64(&mut b, p + 48, 0x1000);

        // PT_NOTE: the build id at file offset 0x500.
        let p = 120;
        w32(&mut b, p, PT_NOTE);
        w32(&mut b, p + 4, 4);
        w64(&mut b, p + 8, 0x500);
        w64(&mut b, p + 16, 0x1500);
        w64(&mut b, p + 24, 0x1500);
        w64(&mut b, p + 32, 24);
        w64(&mut b, p + 40, 24);
        w64(&mut b, p + 48, 4);

        // .symtab at 0x200: null, outer, inner, data, ext (undefined), weak_fn.
        sym64(&mut b, 0x218, 1, 0x12, 1, 0x1000, 0x100); // outer: global func
        sym64(&mut b, 0x230, 7, 0x02, 1, 0x1010, 0x20); // inner: local func
        sym64(&mut b, 0x248, 13, 0x11, 1, 0x2000, 8); // data: global object
        sym64(&mut b, 0x260, 18, 0x12, 0, 0, 0); // ext: undefined
        sym64(&mut b, 0x278, 22, 0x22, 1, 0x1008, 0); // weak_fn: weak func
        let strings = b"\0outer\0inner\0data\0ext\0weak_fn\0";
        b[0x300..0x300 + strings.len()].copy_from_slice(strings);

        // .dynsym at 0x400: null, dyn_fn, dyn_data.
        sym64(&mut b, 0x418, 1, 0x12, 1, 0x1000, 0x100);
        sym64(&mut b, 0x430, 8, 0x21, 1, 0x2008, 0x40);
        let dyn_strings = b"\0dyn_fn\0dyn_data\0";
        b[0x480..0x480 + dyn_strings.len()].copy_from_slice(dyn_strings);

        // Build-id note: namesz 4, descsz 8, type 3, "GNU\0", 8 bytes.
        w32(&mut b, 0x500, 4);
        w32(&mut b, 0x504, 8);
        w32(&mut b, 0x508, 3);
        b[0x50c..0x510].copy_from_slice(b"GNU\0");
        b[0x510..0x518].copy_from_slice(&[0xde, 0xad, 0xbe, 0xef, 0x01, 0x02, 0x03, 0x04]);

        // Section headers at 0x600: null, .symtab, .strtab, .dynsym, .dynstr.
        sh64(&mut b, 0x640, SHT_SYMTAB, 0x200, 144, 2, 24);
        sh64(&mut b, 0x680, SHT_STRTAB, 0x300, strings.len() as u64, 0, 0);
        sh64(&mut b, 0x6c0, SHT_DYNSYM, 0x400, 72, 4, 24);
        sh64(&mut b, 0x700, SHT_STRTAB, 0x480, dyn_strings.len() as u64, 0, 0);
        b
    }

    /// A 32-bit little-endian library with one PT_LOAD and a two-entry
    /// symbol table: `foo` (sized) and `bar` (zero-sized).
    fn sample32() -> Vec<u8> {
        let mut b = vec![0u8; 0x200];
        b[0..4].copy_from_slice(b"\x7fELF");
        b[4] = 1; // ELFCLASS32
        b[5] = 1;
        b[6] = 1;
        w16(&mut b, 16, 3);
        w16(&mut b, 18, 40); // EM_ARM
        w32(&mut b, 20, 1);
        w32(&mut b, 28, 52); // e_phoff
        w32(&mut b, 32, 0x180); // e_shoff
        w16(&mut b, 40, 52);
        w16(&mut b, 42, 32); // e_phentsize
        w16(&mut b, 44, 1); // e_phnum
        w16(&mut b, 46, 40); // e_shentsize
        w16(&mut b, 48, 3); // e_shnum

        // PT_LOAD: file 0x100..0x200 maps to 0x100..0x200.
        let p = 52;
        w32(&mut b, p, PT_LOAD);
        w32(&mut b, p + 4, 0x100);
        w32(&mut b, p + 8, 0x100);
        w32(&mut b, p + 12, 0x100);
        w32(&mut b, p + 16, 0x100);
        w32(&mut b, p + 20, 0x100);
        w32(&mut b, p + 24, 5);
        w32(&mut b, p + 28, 4);

        // .symtab at 0x100: null, foo, bar.
        w32(&mut b, 0x110, 1); // st_name
        w32(&mut b, 0x114, 0x10); // st_value
        w32(&mut b, 0x118, 8); // st_size
        b[0x11c] = 0x12;
        w16(&mut b, 0x11e, 1);
        w32(&mut b, 0x120, 5);
        w32(&mut b, 0x124, 0x20);
        w32(&mut b, 0x128, 0);
        b[0x12c] = 0x02;
        w16(&mut b, 0x12e, 1);
        let strings = b"\0foo\0bar\0";
        b[0x140..0x140 + strings.len()].copy_from_slice(strings);

        // Section headers at 0x180: null, .symtab, .strtab.
        let sh = 0x180 + 40;
        w32(&mut b, sh + 4, SHT_SYMTAB);
        w32(&mut b, sh + 16, 0x100);
        w32(&mut b, sh + 20, 48);
        w32(&mut b, sh + 24, 2);
        w32(&mut b, sh + 36, 16);
        let sh = 0x180 + 80;
        w32(&mut b, sh + 4, SHT_STRTAB);
        w32(&mut b, sh + 16, 0x140);
        w32(&mut b, sh + 20, 9);
        b
    }

    /// A 64-bit big-endian header with no tables.
    fn header_be() -> Vec<u8> {
        let mut b = vec![0u8; 64];
        b[0..4].copy_from_slice(b"\x7fELF");
        b[4] = 2;
        b[5] = 2; // big-endian
        b[6] = 1;
        w16be(&mut b, 16, 3);
        w16be(&mut b, 18, 183);
        let word = 1u32.to_be_bytes();
        b[20..24].copy_from_slice(&word);
        w16be(&mut b, 52, 64);
        w16be(&mut b, 58, 64);
        b
    }

    // -------------------------------------------------------------- parsing

    #[test]
    fn parses_elf64_symbol_tables() {
        let elf = ElfSymbols::parse(&sample64()).unwrap();
        assert_eq!(elf.class(), ElfClass::Elf64);
        assert_eq!(elf.machine(), 183);
        assert!(!elf.is_big_endian());
        // outer, inner, data, weak_fn from .symtab; dyn_fn, dyn_data from .dynsym.
        assert_eq!(elf.symbols().len(), 6);
        let names: Vec<&str> = elf.symbols().iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"outer"));
        assert!(names.contains(&"dyn_data"));
        // Undefined references are not addressable symbols.
        assert!(!names.contains(&"ext"));
    }

    #[test]
    fn decodes_symbol_kind_binding_and_size() {
        let elf = ElfSymbols::parse(&sample64()).unwrap();
        let outer = elf.find_symbol("outer").unwrap();
        assert_eq!(outer.kind, SymbolKind::Function);
        assert!(outer.kind.is_code());
        assert_eq!(outer.binding, SymbolBinding::Global);
        assert_eq!(outer.size, 0x100);
        assert_eq!(outer.source, SymbolSource::Static);

        let inner = elf.find_symbol("inner").unwrap();
        assert_eq!(inner.binding, SymbolBinding::Local);

        let data = elf.find_symbol("data").unwrap();
        assert_eq!(data.kind, SymbolKind::Object);
        assert_eq!(data.binding, SymbolBinding::Global);

        let weak = elf.find_symbol("weak_fn").unwrap();
        assert_eq!(weak.binding, SymbolBinding::Weak);
        assert_eq!(weak.size, 0);

        let dynamic = elf.find_symbol("dyn_data").unwrap();
        assert_eq!(dynamic.source, SymbolSource::Dynamic);
    }

    #[test]
    fn parses_elf32_symbol_table() {
        let elf = ElfSymbols::parse(&sample32()).unwrap();
        assert_eq!(elf.class(), ElfClass::Elf32);
        assert_eq!(elf.machine(), 40);
        assert_eq!(elf.symbols().len(), 2);
        let foo = elf.find_symbol("foo").unwrap();
        assert_eq!(foo.address, 0x10);
        assert_eq!(foo.size, 8);
    }

    #[test]
    fn parses_big_endian_header() {
        let elf = ElfSymbols::parse(&header_be()).unwrap();
        assert_eq!(elf.class(), ElfClass::Elf64);
        assert!(elf.is_big_endian());
        assert_eq!(elf.machine(), 183);
        assert!(elf.symbols().is_empty());
        assert!(elf.segments().is_empty());
        assert!(elf.build_id().is_none());
    }

    // ----------------------------------------------------------- resolution

    #[test]
    fn resolves_exact_symbol_start() {
        let elf = ElfSymbols::parse(&sample64()).unwrap();
        assert_eq!(elf.resolve(0x1000).unwrap().name, "outer");
        assert_eq!(elf.resolve(0x1010).unwrap().name, "inner");
    }

    #[test]
    fn resolves_inside_a_function_with_offset() {
        let elf = ElfSymbols::parse(&sample64()).unwrap();
        let resolved = elf.resolve_runtime(0x2014, 0x1000).unwrap();
        assert_eq!(resolved.symbol.name, "inner");
        assert_eq!(resolved.address, 0x1014);
        assert_eq!(resolved.offset, 4);
        assert_eq!(elf.symbolicate(0x2014, 0x1000).as_deref(), Some("inner+0x4"));
    }

    #[test]
    fn symbolicate_omits_zero_offset() {
        let elf = ElfSymbols::parse(&sample64()).unwrap();
        assert_eq!(elf.symbolicate(0x2010, 0x1000).as_deref(), Some("inner"));
    }

    #[test]
    fn smallest_covering_range_wins() {
        let elf = ElfSymbols::parse(&sample64()).unwrap();
        // outer spans 0x1000..0x1100, inner spans 0x1010..0x1030.
        assert_eq!(elf.resolve(0x1018).unwrap().name, "inner");
        assert_eq!(elf.resolve(0x1040).unwrap().name, "outer");
    }

    #[test]
    fn static_symbol_wins_over_dynamic_at_the_same_address() {
        let elf = ElfSymbols::parse(&sample64()).unwrap();
        // outer and dyn_fn both start at 0x1000 with size 0x100.
        assert_eq!(elf.resolve(0x1050).unwrap().name, "outer");
    }

    #[test]
    fn falls_back_to_nearest_preceding_symbol() {
        let elf = ElfSymbols::parse(&sample64()).unwrap();
        // Past inner's range; no covering symbol until data at 0x2000.
        assert_eq!(elf.resolve(0x1100).unwrap().name, "inner");
    }

    #[test]
    fn zero_sized_symbol_resolves_by_nearest_preceding() {
        let elf = ElfSymbols::parse(&sample32()).unwrap();
        let resolved = elf.resolve(0x30).unwrap();
        assert_eq!(resolved.name, "bar");
        assert_eq!(resolved.address, 0x20);
    }

    #[test]
    fn address_before_every_symbol_is_none() {
        let elf = ElfSymbols::parse(&sample32()).unwrap();
        assert_eq!(elf.resolve(0x0f), None);
        assert_eq!(elf.resolve_runtime(0x5, 0x100), None);
    }

    #[test]
    fn runtime_address_below_load_bias_is_none() {
        let elf = ElfSymbols::parse(&sample64()).unwrap();
        assert_eq!(elf.resolve_runtime(0x500, 0x1000), None);
    }

    // --------------------------------------------------------- build id and

    #[test]
    fn reads_build_id_note() {
        let elf = ElfSymbols::parse(&sample64()).unwrap();
        assert_eq!(
            elf.build_id(),
            Some(&[0xde, 0xad, 0xbe, 0xef, 0x01, 0x02, 0x03, 0x04][..])
        );
        assert_eq!(elf.build_id_hex().as_deref(), Some("deadbeef01020304"));
    }

    #[test]
    fn malformed_note_is_ignored() {
        let mut sample = sample64();
        w32(&mut sample, 0x500, 0xffff); // absurd namesz
        let elf = ElfSymbols::parse(&sample).unwrap();
        assert!(elf.build_id().is_none());
    }

    #[test]
    fn maps_file_offsets_through_load_segments() {
        let elf = ElfSymbols::parse(&sample64()).unwrap();
        assert_eq!(elf.segments().len(), 1);
        assert!(elf.segments()[0].executable);
        assert_eq!(elf.offset_to_address(0x200), Some(0x1200));
        assert_eq!(elf.offset_to_address(0x7ff), Some(0x17ff));
        assert_eq!(elf.offset_to_address(0x800), None);
    }

    #[test]
    fn segment_containment_uses_half_open_ranges() {
        let elf = ElfSymbols::parse(&sample64()).unwrap();
        let segment = elf.segments()[0];
        assert!(segment.contains_address(0x1000));
        assert!(segment.contains_address(0x17ff));
        assert!(!segment.contains_address(0x1800));
        assert!(segment.contains_offset(0));
        assert!(!segment.contains_offset(0x800));
    }

    // ------------------------------------------------------------- failures

    #[test]
    fn rejects_non_elf_input() {
        assert_eq!(ElfSymbols::parse(b""), Err(ElfError::NotElf));
        assert_eq!(ElfSymbols::parse(b"\x7fELF"), Err(ElfError::NotElf));
        assert_eq!(ElfSymbols::parse(b"MZ\x90\x00\x00\x00\x00\x00"), Err(ElfError::NotElf));
    }

    #[test]
    fn rejects_unknown_ident_bytes() {
        let mut sample = sample64();
        sample[4] = 9;
        assert_eq!(ElfSymbols::parse(&sample), Err(ElfError::UnsupportedClass(9)));

        let mut sample = sample64();
        sample[5] = 9;
        assert_eq!(
            ElfSymbols::parse(&sample),
            Err(ElfError::UnsupportedEndianness(9))
        );

        let mut sample = sample64();
        sample[6] = 2;
        assert_eq!(
            ElfSymbols::parse(&sample),
            Err(ElfError::UnsupportedVersion(2))
        );
    }

    #[test]
    fn rejects_tables_outside_the_file() {
        let mut sample = sample64();
        w64(&mut sample, 40, 0xffff_ffff); // e_shoff
        assert!(matches!(ElfSymbols::parse(&sample), Err(ElfError::Truncated(_))));

        let mut sample = sample64();
        w64(&mut sample, 32, 0xffff_ffff); // e_phoff
        assert!(matches!(ElfSymbols::parse(&sample), Err(ElfError::Truncated(_))));
    }

    #[test]
    fn rejects_symbol_table_with_missing_string_table() {
        let mut sample = sample64();
        w32(&mut sample, 0x640 + 40, 99); // .symtab sh_link
        assert_eq!(
            ElfSymbols::parse(&sample),
            Err(ElfError::BadSymbolTable(
                "symbol table links to a missing string table"
            ))
        );
    }

    #[test]
    fn rejects_symbol_table_linked_to_non_string_section() {
        let mut sample = sample64();
        w32(&mut sample, 0x640 + 40, 1); // link to .symtab itself
        assert_eq!(
            ElfSymbols::parse(&sample),
            Err(ElfError::BadSymbolTable(
                "symbol table does not link to a string table"
            ))
        );
    }

    #[test]
    fn skips_symbols_with_out_of_range_names() {
        let mut sample = sample64();
        w32(&mut sample, 0x218, 0xffff); // outer's st_name
        let elf = ElfSymbols::parse(&sample).unwrap();
        assert_eq!(elf.symbols().len(), 5);
        assert!(elf.find_symbol("outer").is_none());
        assert!(elf.find_symbol("inner").is_some());
    }

    // ------------------------------------------------------------ robustness

    #[test]
    fn every_truncation_is_handled() {
        let sample = sample64();
        for cut in 0..sample.len() {
            let _ = ElfSymbols::parse(&sample[..cut]);
        }
    }

    #[test]
    fn every_single_byte_corruption_is_handled() {
        let sample = sample64();
        for index in 0..0x600 {
            let mut copy = sample.clone();
            copy[index] ^= 0xff;
            let _ = ElfSymbols::parse(&copy);
        }
    }

    #[test]
    fn errors_have_messages() {
        assert_eq!(ElfError::NotElf.to_string(), "not an ELF file");
        assert_eq!(
            ElfError::UnsupportedClass(7).to_string(),
            "unsupported ELF class 7"
        );
        assert_eq!(
            ElfError::BadSymbolTable("broken").to_string(),
            "invalid symbol table: broken"
        );
    }
}
