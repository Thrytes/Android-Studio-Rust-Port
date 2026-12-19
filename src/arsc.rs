//! Binary Android resource table (`resources.arsc`) decoding.
//!
//! An APK ships its compiled resources as `resources.arsc`, a chunked
//! little-endian container. Every chunk starts with the same eight-byte header:
//!
//! ```text
//! u16 type        chunk kind (RES_TABLE 0x0002, RES_STRING_POOL 0x0001, ...)
//! u16 headerSize  bytes from the chunk start to its first child/payload
//! u32 size        total chunk size in bytes, header included
//! ```
//!
//! The top-level `RES_TABLE` chunk (header size 12) adds a package count and
//! then holds one global string pool followed by one `RES_TABLE_PACKAGE`
//! chunk per package:
//!
//! ```text
//! RES_TABLE
//!   RES_STRING_POOL       global value strings
//!   RES_TABLE_PACKAGE     id 0x7f, name "com.example.app"
//!     RES_STRING_POOL     type names  ("string", "drawable", ...)
//!     RES_STRING_POOL     key names   ("app_name", "icon", ...)
//!     RES_TABLE_TYPE_SPEC per type: how many entries and their flags
//!     RES_TABLE_TYPE     per type and configuration: the entry values
//! ```
//!
//! A `RES_TABLE_TYPE` chunk carries a type id, a configuration, and an offset
//! array (`u32` per entry, `0xffff_ffff` meaning "absent"; `u16` offsets in
//! units of four bytes with flag 0x02; or `(u16 index, u16 offset)` sparse
//! pairs with flag 0x01). Each present offset points at a `ResTable_entry`
//! relative to `entriesStart`:
//!
//! ```text
//! u16 size       8 for a simple entry, 16 for a map entry
//! u16 flags      0x01 complex/map, 0x02 public, 0x04 weak, 0x08 compact
//! u32 key        index into the package key-name pool
//! -- simple entry follows with a Res_value:
//! u16 size (8), u8 res0, u8 dataType, u32 data
//! -- map entry instead continues:
//! u32 parent, u32 count, then count * (u32 name, Res_value value)
//! ```
//!
//! The full resource ID is `(package id << 24) | (type id << 16) | entry
//! index`, for example `0x7f0b0012`. Values are either scalar (`dataType`
//! says string, reference, color, dimension, ...) or a bag of name/value
//! pairs, and the same ID can repeat once per configuration (locale, density,
//! night mode, ...). The configuration is a variable-length struct whose
//! leading fields are decoded into [`Config`].
//!
//! [`parse`] is best-effort and total: a truncated file, a bogus chunk size or
//! an out-of-range offset is skipped, never a panic. [`ResourceTable`] offers
//! ID and name lookups plus [`ResourceTable::describe_entry`] for display.
//!
//! This module is std-only and self-contained so it can be compiled and
//! tested on its own (`rustc --test src/arsc.rs`). It complements
//! `restable.rs`, which parses the *text* dump aapt2 prints.

/// Top-level resource table chunk (`ResTable_header`).
pub const CHUNK_TABLE: u16 = 0x0002;
/// String pool chunk, used for value, type and key names.
pub const CHUNK_STRING_POOL: u16 = 0x0001;
/// Package chunk (`ResTable_package`).
pub const CHUNK_PACKAGE: u16 = 0x0200;
/// One type's values in one configuration (`ResTable_type`).
pub const CHUNK_TYPE: u16 = 0x0201;
/// One type's entry count and flags (`ResTable_typeSpec`).
pub const CHUNK_TYPE_SPEC: u16 = 0x0202;

/// String pool flag: strings are UTF-8 instead of UTF-16LE.
pub const STRING_POOL_UTF8: u32 = 0x0000_0100;

/// Type chunk flag: entries are `(u16 index, u16 offset)` pairs.
pub const TYPE_FLAG_SPARSE: u8 = 0x01;
/// Type chunk flag: entry offsets are `u16` in units of four bytes.
pub const TYPE_FLAG_OFFSET16: u8 = 0x02;

/// Entry flag: the entry is a bag of name/value pairs.
pub const ENTRY_FLAG_COMPLEX: u16 = 0x0001;
/// Entry flag: the resource is public.
pub const ENTRY_FLAG_PUBLIC: u16 = 0x0002;
/// Entry flag: the resource is weak and may be overridden.
pub const ENTRY_FLAG_WEAK: u16 = 0x0004;
/// Entry flag: the value is packed into the entry header itself.
pub const ENTRY_FLAG_COMPACT: u16 = 0x0008;

/// `Res_value` type: no value (`data` 0 is null, 1 is empty).
pub const TYPE_NULL: u8 = 0x00;
/// `Res_value` type: reference to another resource ID.
pub const TYPE_REFERENCE: u8 = 0x01;
/// `Res_value` type: reference to a theme attribute.
pub const TYPE_ATTRIBUTE: u8 = 0x02;
/// `Res_value` type: index into the global string pool.
pub const TYPE_STRING: u8 = 0x03;
/// `Res_value` type: IEEE-754 `f32` bit pattern.
pub const TYPE_FLOAT: u8 = 0x04;
/// `Res_value` type: complex dimension (dp, sp, px, ...).
pub const TYPE_DIMENSION: u8 = 0x05;
/// `Res_value` type: complex fraction (`%` or `%p`).
pub const TYPE_FRACTION: u8 = 0x06;
/// `Res_value` type: reference resolved at runtime.
pub const TYPE_DYNAMIC_REFERENCE: u8 = 0x07;
/// `Res_value` type: theme attribute resolved at runtime.
pub const TYPE_DYNAMIC_ATTRIBUTE: u8 = 0x08;
/// `Res_value` type: signed decimal integer.
pub const TYPE_INT_DEC: u8 = 0x10;
/// `Res_value` type: hexadecimal integer.
pub const TYPE_INT_HEX: u8 = 0x11;
/// `Res_value` type: boolean (`data` 0 is false).
pub const TYPE_INT_BOOLEAN: u8 = 0x12;
/// `Res_value` type: 8-bit-per-channel ARGB color.
pub const TYPE_INT_COLOR_ARGB8: u8 = 0x1c;
/// `Res_value` type: 8-bit-per-channel RGB color.
pub const TYPE_INT_COLOR_RGB8: u8 = 0x1d;
/// `Res_value` type: 4-bit-per-channel ARGB color.
pub const TYPE_INT_COLOR_ARGB4: u8 = 0x1e;
/// `Res_value` type: 4-bit-per-channel RGB color.
pub const TYPE_INT_COLOR_RGB4: u8 = 0x1f;

/// Offset array sentinel meaning "this entry has no value in this
/// configuration".
const NO_ENTRY: u32 = 0xffff_ffff;
/// `u16` offset sentinel for the same meaning.
const NO_ENTRY16: u16 = 0xffff;

/// One configuration qualifier set decoded from a `ResTable_config`.
///
/// Only the widely used prefix fields are captured; a configuration chunk may
/// be shorter or longer than the struct, so every field is read only when its
/// bytes are present. Missing fields keep their default (zero) value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    /// Mobile country code, 0 when unset.
    pub mcc: u16,
    /// Mobile network code, 0 when unset.
    pub mnc: u16,
    /// Language code, lower case ("de", "fil").
    pub language: String,
    /// Region code, upper case or digits ("US", "419").
    pub region: String,
    /// BCP-47 script ("Latn"), empty when unset.
    pub script: String,
    /// BCP-47 variant, empty when unset.
    pub variant: String,
    /// 1 portrait, 2 landscape, 3 square, 0 unspecified.
    pub orientation: u8,
    /// 1 no touch, 2 stylus, 3 finger, 0 unspecified.
    pub touchscreen: u8,
    /// Density in dpi; 0 default, 0xfffe any, 0xffff none.
    pub density: u16,
    /// 1 no keys, 2 qwerty, 3 12-key, 0 unspecified.
    pub keyboard: u8,
    /// 1 no navigation, 2 dpad, 3 trackball, 4 wheel, 0 unspecified.
    pub navigation: u8,
    /// Packed key/navigation visibility bits.
    pub input_flags: u8,
    /// Legacy screen width in pixels, 0 when unset.
    pub screen_width: u16,
    /// Legacy screen height in pixels, 0 when unset.
    pub screen_height: u16,
    /// Platform version qualifier (`v21`), 0 when unset.
    pub sdk_version: u16,
    /// Packed size, aspect and layout-direction bits.
    pub screen_layout: u8,
    /// Packed UI mode type and night bit.
    pub ui_mode: u8,
    /// Smallest width in dp, 0 when unset.
    pub smallest_width_dp: u16,
    /// Available width in dp, 0 when unset.
    pub width_dp: u16,
    /// Available height in dp, 0 when unset.
    pub height_dp: u16,
    /// Packed round-screen bits.
    pub screen_layout2: u8,
    /// Packed wide-gamut and HDR bits.
    pub color_mode: u8,
}

impl Config {
    /// Whether this is the unqualified ("default") configuration.
    pub fn is_default(&self) -> bool {
        *self == Config::default()
    }

    /// Android resource-folder qualifiers, in the canonical order, or
    /// `"default"` when no qualifier applies.
    ///
    /// ```text
    /// mcc310-mnc004-en-rUS-ldrtl-sw600dp-w720dp-h480dp-large-long-round
    ///   -widecg-highdr-land-car-night-xxhdpi-finger-keyshidden-qwerty
    ///   -navhidden-dpad-1080x1920-v33
    /// ```
    ///
    /// Script and variant are exposed as fields but not rendered here: the
    /// legacy folder syntax cannot express them without a `b+` locale tag.
    pub fn qualifiers(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.mcc != 0 {
            parts.push(format!("mcc{}", self.mcc));
        }
        if self.mnc != 0 {
            parts.push(format!("mnc{}", self.mnc));
        }
        if !self.language.is_empty() {
            parts.push(self.language.clone());
        }
        if !self.region.is_empty() {
            parts.push(format!("r{}", self.region));
        }
        match self.screen_layout & 0xc0 {
            0x40 => parts.push("ldltr".to_string()),
            0x80 => parts.push("ldrtl".to_string()),
            _ => {}
        }
        if self.smallest_width_dp != 0 {
            parts.push(format!("sw{}dp", self.smallest_width_dp));
        }
        if self.width_dp != 0 {
            parts.push(format!("w{}dp", self.width_dp));
        }
        if self.height_dp != 0 {
            parts.push(format!("h{}dp", self.height_dp));
        }
        match self.screen_layout & 0x0f {
            1 => parts.push("small".to_string()),
            3 => parts.push("large".to_string()),
            4 => parts.push("xlarge".to_string()),
            _ => {}
        }
        match self.screen_layout & 0x30 {
            0x10 => parts.push("notlong".to_string()),
            0x20 => parts.push("long".to_string()),
            _ => {}
        }
        match self.screen_layout2 & 0x03 {
            1 => parts.push("notround".to_string()),
            2 => parts.push("round".to_string()),
            _ => {}
        }
        match self.color_mode & 0x03 {
            1 => parts.push("widecg".to_string()),
            2 => parts.push("nowidecg".to_string()),
            _ => {}
        }
        match self.color_mode & 0x0c {
            0x04 | 0x08 => parts.push("highdr".to_string()),
            _ => {}
        }
        match self.orientation {
            1 => parts.push("port".to_string()),
            2 => parts.push("land".to_string()),
            3 => parts.push("square".to_string()),
            _ => {}
        }
        match self.ui_mode & 0x0f {
            1 => parts.push("desk".to_string()),
            2 => parts.push("car".to_string()),
            3 => parts.push("television".to_string()),
            4 => parts.push("appliance".to_string()),
            5 => parts.push("watch".to_string()),
            6 => parts.push("vrheadset".to_string()),
            _ => {}
        }
        if self.ui_mode & 0x30 == 0x20 {
            parts.push("night".to_string());
        }
        if self.density != 0 {
            parts.push(density_name(self.density));
        }
        match self.touchscreen {
            1 => parts.push("notouch".to_string()),
            2 => parts.push("stylus".to_string()),
            3 => parts.push("finger".to_string()),
            _ => {}
        }
        match self.input_flags & 0x03 {
            1 => parts.push("keysexposed".to_string()),
            2 => parts.push("keyshidden".to_string()),
            3 => parts.push("keyssoft".to_string()),
            _ => {}
        }
        match self.keyboard {
            1 => parts.push("nokeys".to_string()),
            2 => parts.push("qwerty".to_string()),
            3 => parts.push("12key".to_string()),
            _ => {}
        }
        match self.input_flags & 0x0c {
            0x04 => parts.push("navexposed".to_string()),
            0x08 => parts.push("navhidden".to_string()),
            _ => {}
        }
        match self.navigation {
            1 => parts.push("nonav".to_string()),
            2 => parts.push("dpad".to_string()),
            3 => parts.push("trackball".to_string()),
            4 => parts.push("wheel".to_string()),
            _ => {}
        }
        if self.screen_width != 0 || self.screen_height != 0 {
            parts.push(format!("{}x{}", self.screen_width, self.screen_height));
        }
        if self.sdk_version != 0 {
            parts.push(format!("v{}", self.sdk_version));
        }
        if parts.is_empty() {
            "default".to_string()
        } else {
            parts.join("-")
        }
    }
}

impl std::fmt::Display for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.qualifiers())
    }
}

/// Density qualifier for a dpi value.
fn density_name(density: u16) -> String {
    match density {
        120 => "ldpi".to_string(),
        160 => "mdpi".to_string(),
        213 => "tvdpi".to_string(),
        240 => "hdpi".to_string(),
        320 => "xhdpi".to_string(),
        480 => "xxhdpi".to_string(),
        640 => "xxxhdpi".to_string(),
        0xfffe => "anydpi".to_string(),
        0xffff => "nodpi".to_string(),
        other => format!("{other}dpi"),
    }
}

/// One `Res_value`: a type tag plus its 32-bit payload.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Value {
    /// One of the `TYPE_*` constants.
    pub data_type: u8,
    /// Raw payload; its meaning depends on `data_type`.
    pub data: u32,
}

impl Value {
    /// Human-readable form, resolving string indices against `strings`.
    ///
    /// References keep the resource ID (`@0x7f0b0012`), colors become
    /// `#rrggbb`, dimensions gain their unit, and unknown types fall back to
    /// `0x........`.
    pub fn describe(&self, strings: &[String]) -> String {
        match self.data_type {
            TYPE_NULL => {
                if self.data == 0 {
                    "null".to_string()
                } else {
                    "empty".to_string()
                }
            }
            TYPE_REFERENCE => format!("@0x{:08x}", self.data),
            TYPE_ATTRIBUTE => format!("?0x{:08x}", self.data),
            TYPE_STRING => strings
                .get(self.data as usize)
                .cloned()
                .unwrap_or_else(|| format!("string[0x{:08x}]", self.data)),
            TYPE_FLOAT => number(f32::from_bits(self.data)),
            TYPE_DIMENSION => {
                const UNITS: [&str; 6] = ["px", "dp", "sp", "pt", "in", "mm"];
                let unit = UNITS.get((self.data & 0x0f) as usize).unwrap_or(&"px");
                format!("{}{unit}", number(complex_to_float(self.data)))
            }
            TYPE_FRACTION => {
                let percent = complex_to_float(self.data) * 100.0;
                if self.data & 0x0f == 1 {
                    format!("{}%p", number(percent))
                } else {
                    format!("{}%", number(percent))
                }
            }
            TYPE_DYNAMIC_REFERENCE => format!("@dyn 0x{:08x}", self.data),
            TYPE_DYNAMIC_ATTRIBUTE => format!("?dyn 0x{:08x}", self.data),
            TYPE_INT_DEC => (self.data as i32).to_string(),
            TYPE_INT_HEX => format!("0x{:x}", self.data),
            TYPE_INT_BOOLEAN => {
                if self.data == 0 {
                    "false".to_string()
                } else {
                    "true".to_string()
                }
            }
            TYPE_INT_COLOR_ARGB8 => format!("#{:08x}", self.data),
            TYPE_INT_COLOR_RGB8 => format!("#{:06x}", self.data & 0x00ff_ffff),
            TYPE_INT_COLOR_ARGB4 => {
                let [a, r, g, b] = nibbles(self.data);
                format!("#{a}{r}{g}{b}")
            }
            TYPE_INT_COLOR_RGB4 => {
                let [_a, r, g, b] = nibbles(self.data);
                format!("#{r}{g}{b}")
            }
            _ => format!("0x{:08x}", self.data),
        }
    }
}

/// Expand a packed color's low nibbles into one hex digit each.
fn nibbles(data: u32) -> [char; 4] {
    let digits = [
        (data >> 12) & 0xf,
        (data >> 8) & 0xf,
        (data >> 4) & 0xf,
        data & 0xf,
    ];
    let mut out = ['0'; 4];
    for (slot, digit) in out.iter_mut().zip(digits) {
        *slot = std::char::from_digit(digit, 16).unwrap_or('0');
    }
    out
}

/// Decode a `COMPLEX_*` payload (dimension or fraction) to a float.
///
/// The value is a 24-bit mantissa scaled by a power-of-two radix:
/// `mantissa / 256 * radix_scale[(data >> 4) & 3]`.
fn complex_to_float(data: u32) -> f32 {
    const MANTISSA_MULT: f32 = 1.0 / (1 << 8) as f32;
    const RADIX_MULTS: [f32; 4] = [
        MANTISSA_MULT,
        MANTISSA_MULT / (1 << 7) as f32,
        MANTISSA_MULT / (1 << 15) as f32,
        MANTISSA_MULT / (1 << 23) as f32,
    ];
    let mantissa = ((data & 0xffff_ff00) >> 8) as f32;
    let radix = ((data >> 4) & 0x3) as usize;
    mantissa * RADIX_MULTS[radix]
}

/// Shortest decimal form of a float with at most six decimals, no trailing
/// zeros (`12.5`, `0`, `-3.25`).
fn number(value: f32) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.is_empty() || text == "-" {
        "0".to_string()
    } else {
        text.to_string()
    }
}

/// One resource value: a scalar [`Value`] or a bag of name/value pairs, in
/// one configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Full resource ID, `(package << 24) | (type << 16) | index`.
    pub id: u32,
    /// Type name from the package pool (`string`, `color`, `style`).
    pub type_name: String,
    /// Key name from the package pool (`app_name`).
    pub key_name: String,
    /// Configuration this value applies to.
    pub config: Config,
    /// Scalar value; `None` for a bag entry.
    pub value: Option<Value>,
    /// Bag items `(attribute ID, value)`; empty for a scalar entry.
    pub map: Vec<(u32, Value)>,
}

impl Entry {
    /// Whether this entry is a bag rather than a scalar value.
    pub fn is_complex(&self) -> bool {
        self.value.is_none()
    }

    /// `0x7f0b0012` spelling of the ID.
    pub fn id_hex(&self) -> String {
        format!("0x{:08x}", self.id)
    }

    /// `string/app_name` display name.
    pub fn name(&self) -> String {
        format!("{}/{}", self.type_name, self.key_name)
    }
}

/// One package from the resource table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Package {
    /// Package ID, normally `0x7f` for the application.
    pub id: u32,
    /// Package name (`com.example.studio`).
    pub name: String,
    /// Type names indexed by `type id - 1`.
    pub type_names: Vec<String>,
    /// Key names indexed by the entry's `key` field.
    pub key_names: Vec<String>,
    /// Every decoded entry, in file order (all configurations).
    pub entries: Vec<Entry>,
}

/// A decoded `resources.arsc`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResourceTable {
    /// Global value string pool, indexed by `TYPE_STRING` values.
    pub global_strings: Vec<String>,
    /// One package per `RES_TABLE_PACKAGE` chunk.
    pub packages: Vec<Package>,
}

impl ResourceTable {
    /// Every entry of every package, in file order.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.packages.iter().flat_map(|package| package.entries.iter())
    }

    /// Total number of decoded entries across all packages and configs.
    pub fn entry_count(&self) -> usize {
        self.packages.iter().map(|package| package.entries.len()).sum()
    }

    /// All configurations of `id`, in file order.
    pub fn find_all_by_id(&self, id: u32) -> Vec<&Entry> {
        self.entries().filter(|entry| entry.id == id).collect()
    }

    /// The entry for `id`, preferring its unqualified configuration.
    ///
    /// The default configuration is what an unqualified lookup shows; another
    /// configuration is returned only when no default exists.
    pub fn find_by_id(&self, id: u32) -> Option<&Entry> {
        let mut first = None;
        for entry in self.entries() {
            if entry.id != id {
                continue;
            }
            if entry.config.is_default() {
                return Some(entry);
            }
            if first.is_none() {
                first = Some(entry);
            }
        }
        first
    }

    /// All configurations of `type_name/key_name`, default first.
    pub fn find_by_name(&self, type_name: &str, key_name: &str) -> Vec<&Entry> {
        let mut out: Vec<&Entry> = self
            .entries()
            .filter(|entry| entry.type_name == type_name && entry.key_name == key_name)
            .collect();
        out.sort_by_key(|entry| !entry.config.is_default());
        out
    }

    /// Resolve a reference value to the entry it points at, if any.
    pub fn resolve(&self, value: &Value) -> Option<&Entry> {
        match value.data_type {
            TYPE_REFERENCE | TYPE_DYNAMIC_REFERENCE => self.find_by_id(value.data),
            _ => None,
        }
    }

    /// Display text for an entry: the described value, with a reference
    /// annotated by its target's name, or a bag summary.
    pub fn describe_entry(&self, entry: &Entry) -> String {
        match &entry.value {
            Some(value) => {
                let text = value.describe(&self.global_strings);
                match self.resolve(value) {
                    Some(target) => format!("{text} ({})", target.name()),
                    None => text,
                }
            }
            None => format!("<bag with {} item(s)>", entry.map.len()),
        }
    }
}

/// Whether `bytes` looks like a binary resource table (a `RES_TABLE` chunk
/// header). Does not validate the rest of the file.
pub fn is_arsc(bytes: &[u8]) -> bool {
    read_u16(bytes, 0) == Some(CHUNK_TABLE)
        && read_u16(bytes, 2).is_some_and(|header| header >= 12)
        && read_u32(bytes, 4).is_some_and(|size| size >= 12)
}

/// Decode a binary resource table.
///
/// Best-effort: chunks that do not fit, offsets outside their chunk and
/// truncated string pools are skipped or returned empty. Every offset is
/// bounds-checked, so arbitrary input cannot panic.
pub fn parse(bytes: &[u8]) -> ResourceTable {
    let mut table = ResourceTable::default();
    let Some((kind, header, size)) = chunk_at(bytes, 0) else {
        return table;
    };
    if kind != CHUNK_TABLE {
        return table;
    }
    let end = size.min(bytes.len());
    let mut at = header.min(end);
    while let Some((kind, header, size)) = chunk_at(bytes, at) {
        if at.checked_add(size).is_none_or(|chunk_end| chunk_end > end) {
            break;
        }
        match kind {
            CHUNK_STRING_POOL => {
                table.global_strings = parse_string_pool(bytes, at, header, size);
            }
            CHUNK_PACKAGE => {
                if let Some(package) = parse_package(bytes, at, header, size) {
                    table.packages.push(package);
                }
            }
            _ => {}
        }
        at += size;
    }
    table
}

/// Decode one package chunk starting at `start`.
fn parse_package(bytes: &[u8], start: usize, header: usize, size: usize) -> Option<Package> {
    let end = start.checked_add(size)?.min(bytes.len());
    // id and the 128 UTF-16 name units live before the pool offsets.
    let id = read_u32(bytes, start + 8)?;
    let name = read_utf16_name(bytes, start + 12, 128);
    let mut package = Package {
        id,
        name,
        ..Package::default()
    };
    // The string-pool offsets exist only when the header is the standard size.
    if header >= 284 {
        let type_strings = read_u32(bytes, start + 268).unwrap_or(0) as usize;
        let key_strings = read_u32(bytes, start + 276).unwrap_or(0) as usize;
        if let Some((kind, header, size)) = chunk_at(bytes, start.saturating_add(type_strings)) {
            if kind == CHUNK_STRING_POOL {
                package.type_names =
                    parse_string_pool(bytes, start + type_strings, header, size);
            }
        }
        if let Some((kind, header, size)) = chunk_at(bytes, start.saturating_add(key_strings)) {
            if kind == CHUNK_STRING_POOL {
                package.key_names = parse_string_pool(bytes, start + key_strings, header, size);
            }
        }
    }
    let mut at = start.checked_add(header)?;
    while at < end {
        let Some((kind, header, size)) = chunk_at(bytes, at) else {
            break;
        };
        if at.checked_add(size).is_none_or(|chunk_end| chunk_end > end) {
            break;
        }
        if kind == CHUNK_TYPE {
            parse_type_chunk(
                bytes,
                at,
                header,
                size,
                id,
                &package.type_names,
                &package.key_names,
                &mut package.entries,
            );
        }
        at += size;
    }
    Some(package)
}

/// Decode one `RES_TABLE_TYPE` chunk into entries.
#[allow(clippy::too_many_arguments)]
fn parse_type_chunk(
    bytes: &[u8],
    start: usize,
    header: usize,
    size: usize,
    package_id: u32,
    type_names: &[String],
    key_names: &[String],
    out: &mut Vec<Entry>,
) {
    let Some(end) = start.checked_add(size) else {
        return;
    };
    let end = end.min(bytes.len());
    let Some(type_id) = bytes.get(start + 8).copied() else {
        return;
    };
    let flags = bytes.get(start + 9).copied().unwrap_or(0);
    let entry_count = read_u32(bytes, start + 12).unwrap_or(0) as usize;
    let entries_start = read_u32(bytes, start + 16).unwrap_or(0) as usize;
    let config_size = read_u32(bytes, start + 20).unwrap_or(0) as usize;
    let config = parse_config(bytes, start + 20, config_size);
    let type_name = type_names
        .get(type_id.saturating_sub(1) as usize)
        .cloned()
        .unwrap_or_default();
    let Some(entries_base) = start.checked_add(entries_start) else {
        return;
    };
    let offsets_at = start.saturating_add(header);
    let available = end.saturating_sub(offsets_at);
    let sparse = flags & TYPE_FLAG_SPARSE != 0;
    let offset16 = flags & TYPE_FLAG_OFFSET16 != 0;
    // Bound the declared count by the offsets that actually fit so a corrupt
    // count cannot make this loop run for billions of iterations.
    let stride = if offset16 { 2 } else { 4 };
    let entry_count = entry_count.min(available / stride);
    for slot in 0..entry_count {
        let (index, offset) = if sparse {
            let at = offsets_at + slot * 4;
            let Some(index) = read_u16(bytes, at) else {
                break;
            };
            let Some(offset) = read_u16(bytes, at + 2) else {
                break;
            };
            (index as usize, offset as u32 * 4)
        } else if offset16 {
            let at = offsets_at + slot * 2;
            let Some(offset) = read_u16(bytes, at) else {
                break;
            };
            if offset == NO_ENTRY16 {
                continue;
            }
            (slot, offset as u32 * 4)
        } else {
            let at = offsets_at + slot * 4;
            let Some(offset) = read_u32(bytes, at) else {
                break;
            };
            if offset == NO_ENTRY {
                continue;
            }
            (slot, offset)
        };
        let Some(entry_at) = entries_base.checked_add(offset as usize) else {
            continue;
        };
        let id = ((package_id & 0xff) << 24)
            | ((type_id as u32) << 16)
            | (index as u32 & 0xffff);
        if let Some(entry) = parse_entry(
            bytes, entry_at, end, id, &type_name, key_names, &config,
        ) {
            out.push(entry);
        }
    }
}

/// Decode one `ResTable_entry` (scalar or bag) at `at`.
fn parse_entry(
    bytes: &[u8],
    at: usize,
    end: usize,
    id: u32,
    type_name: &str,
    key_names: &[String],
    config: &Config,
) -> Option<Entry> {
    let size = read_u16(bytes, at)? as usize;
    let flags = read_u16(bytes, at + 2)?;
    let key = read_u32(bytes, at + 4)?;
    let key_name = key_names.get(key as usize).cloned().unwrap_or_default();
    let mut entry = Entry {
        id,
        type_name: type_name.to_string(),
        key_name,
        config: config.clone(),
        value: None,
        map: Vec::new(),
    };
    if flags & ENTRY_FLAG_COMPACT != 0 {
        // Compact entries pack the value into the header: the data type is the
        // high byte of `size` and the payload is the `key` field.
        entry.value = Some(Value {
            data_type: (size >> 8) as u8,
            data: key,
        });
        return Some(entry);
    }
    if flags & ENTRY_FLAG_COMPLEX != 0 {
        if size < 16 {
            return None;
        }
        let count = read_u32(bytes, at + 12)? as usize;
        let mut map_at = at.checked_add(16)?;
        // Each map item is a u32 name plus an 8-byte Res_value.
        let fits = end.saturating_sub(map_at) / 12;
        for _ in 0..count.min(fits) {
            let Some(name) = read_u32(bytes, map_at) else {
                break;
            };
            let Some(value) = parse_value(bytes, map_at + 4, end) else {
                break;
            };
            entry.map.push((name, value));
            map_at += 12;
        }
        Some(entry)
    } else {
        let value_at = at.checked_add(size)?;
        entry.value = Some(parse_value(bytes, value_at, end)?);
        Some(entry)
    }
}

/// Decode one `Res_value` at `at`, bounded by `end`.
fn parse_value(bytes: &[u8], at: usize, end: usize) -> Option<Value> {
    if at.checked_add(8)? > end {
        return None;
    }
    Some(Value {
        data_type: *bytes.get(at + 3)?,
        data: read_u32(bytes, at + 4)?,
    })
}

/// Decode a `ResTable_config` of `size` bytes at `at`.
fn parse_config(bytes: &[u8], at: usize, size: usize) -> Config {
    let end = at.saturating_add(size).min(bytes.len());
    let cfg = bytes.get(at..end).unwrap_or(&[]);
    let mut config = Config::default();
    config.mcc = cfg_u16(cfg, 4).unwrap_or(0);
    config.mnc = cfg_u16(cfg, 6).unwrap_or(0);
    if let Some(raw) = cfg_bytes(cfg, 8) {
        config.language = unpack_locale(raw, b'a');
    }
    if let Some(raw) = cfg_bytes(cfg, 10) {
        config.region = unpack_locale(raw, b'0');
    }
    config.orientation = cfg_byte(cfg, 12).unwrap_or(0);
    config.touchscreen = cfg_byte(cfg, 13).unwrap_or(0);
    config.density = cfg_u16(cfg, 14).unwrap_or(0);
    config.keyboard = cfg_byte(cfg, 16).unwrap_or(0);
    config.navigation = cfg_byte(cfg, 17).unwrap_or(0);
    config.input_flags = cfg_byte(cfg, 18).unwrap_or(0);
    config.screen_width = cfg_u16(cfg, 20).unwrap_or(0);
    config.screen_height = cfg_u16(cfg, 22).unwrap_or(0);
    config.sdk_version = cfg_u16(cfg, 24).unwrap_or(0);
    config.screen_layout = cfg_byte(cfg, 28).unwrap_or(0);
    config.ui_mode = cfg_byte(cfg, 29).unwrap_or(0);
    config.smallest_width_dp = cfg_u16(cfg, 30).unwrap_or(0);
    config.width_dp = cfg_u16(cfg, 32).unwrap_or(0);
    config.height_dp = cfg_u16(cfg, 34).unwrap_or(0);
    if let Some(raw) = cfg_slice(cfg, 36, 4) {
        config.script = trim_ascii(raw);
    }
    if let Some(raw) = cfg_slice(cfg, 40, 8) {
        config.variant = trim_ascii(raw);
    }
    config.screen_layout2 = cfg_byte(cfg, 48).unwrap_or(0);
    config.color_mode = cfg_byte(cfg, 49).unwrap_or(0);
    config
}

/// Unpack a two-byte language or region field.
///
/// Plain two-character codes are stored as ASCII. Three-character codes are
/// packed into 15 bits, base-31, with the high bit of the first byte set;
/// `base` is `b'a'` for languages and `b'0'` for numeric regions.
fn unpack_locale(raw: [u8; 2], base: u8) -> String {
    if raw[0] == 0 {
        return String::new();
    }
    if raw[0] & 0x80 == 0 {
        let text: Vec<u8> = raw.iter().copied().take_while(|byte| *byte != 0).collect();
        return String::from_utf8_lossy(&text).into_owned();
    }
    let first = raw[0] & 0x7f;
    let second = raw[1];
    let chars = [
        (first >> 2) + base,
        (((first & 0x03) << 3) | (second >> 5)) + base,
        (second & 0x1f) + base,
    ];
    String::from_utf8_lossy(&chars).into_owned()
}

/// Decode a `ResStringPool` chunk.
fn parse_string_pool(bytes: &[u8], start: usize, header: usize, size: usize) -> Vec<String> {
    let end = start.saturating_add(size).min(bytes.len());
    let count = read_u32(bytes, start + 8).unwrap_or(0) as usize;
    let flags = read_u32(bytes, start + 16).unwrap_or(0);
    let strings_start = read_u32(bytes, start + 20).unwrap_or(0) as usize;
    let offsets_at = start.saturating_add(header);
    // Keep the vector index-aligned with the pool, but never loop past the
    // offsets that fit in the chunk.
    let count = count.min(end.saturating_sub(offsets_at) / 4);
    let utf8 = flags & STRING_POOL_UTF8 != 0;
    let mut strings = Vec::new();
    for index in 0..count {
        let Some(offset) = read_u32(bytes, offsets_at + index * 4) else {
            break;
        };
        let at = start
            .saturating_add(strings_start)
            .saturating_add(offset as usize);
        if at >= end {
            // Keep the slot: pool indices are referenced from entries.
            strings.push(String::new());
            continue;
        }
        strings.push(if utf8 {
            decode_utf8(bytes, at, end)
        } else {
            decode_utf16(bytes, at, end)
        });
    }
    strings
}

/// Decode one UTF-16LE string with a 1- or 2-word length prefix.
fn decode_utf16(bytes: &[u8], at: usize, end: usize) -> String {
    let Some(first) = read_u16(bytes, at) else {
        return String::new();
    };
    let mut len = first as usize;
    let mut pos = at + 2;
    if first & 0x8000 != 0 {
        let Some(low) = read_u16(bytes, pos) else {
            return String::new();
        };
        len = ((len & 0x7fff) << 16) | low as usize;
        pos += 2;
    }
    let mut units = Vec::new();
    for _ in 0..len {
        if pos + 2 > end {
            break;
        }
        let Some(unit) = read_u16(bytes, pos) else {
            break;
        };
        units.push(unit);
        pos += 2;
    }
    String::from_utf16_lossy(&units)
}

/// Decode one UTF-8 string: character count, byte count, then bytes.
fn decode_utf8(bytes: &[u8], at: usize, end: usize) -> String {
    let mut pos = at;
    let Some(_chars) = read_len8(bytes, &mut pos, end) else {
        return String::new();
    };
    let Some(len) = read_len8(bytes, &mut pos, end) else {
        return String::new();
    };
    let stop = pos.saturating_add(len).min(end);
    let slice = bytes.get(pos..stop).unwrap_or(&[]);
    String::from_utf8_lossy(slice).into_owned()
}

/// Read a UTF-8 pool length (one byte, or two when the high bit is set).
fn read_len8(bytes: &[u8], pos: &mut usize, end: usize) -> Option<usize> {
    if *pos >= end {
        return None;
    }
    let first = *bytes.get(*pos)? as usize;
    *pos += 1;
    if first & 0x80 == 0 {
        return Some(first);
    }
    if *pos >= end {
        return None;
    }
    let second = *bytes.get(*pos)? as usize;
    *pos += 1;
    Some(((first & 0x7f) << 8) | second)
}

/// A validated chunk header at `at`: `(type, header size, total size)`.
///
/// Returns `None` when the header is unreadable, smaller than the eight-byte
/// minimum, or declares a size outside `bytes` - which also stops a walk over
/// a corrupt chunk list from looping forever.
fn chunk_at(bytes: &[u8], at: usize) -> Option<(u16, usize, usize)> {
    let kind = read_u16(bytes, at)?;
    let header = read_u16(bytes, at + 2)? as usize;
    let size = read_u32(bytes, at + 4)? as usize;
    if header < 8 || size < header {
        return None;
    }
    if at.checked_add(size)? > bytes.len() {
        return None;
    }
    Some((kind, header, size))
}

fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
    let slice = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let slice = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Read a fixed-width UTF-16LE name, stopping at the first NUL unit.
fn read_utf16_name(bytes: &[u8], at: usize, units: usize) -> String {
    let mut values = Vec::new();
    for index in 0..units {
        let Some(unit) = read_u16(bytes, at + index * 2) else {
            break;
        };
        if unit == 0 {
            break;
        }
        values.push(unit);
    }
    String::from_utf16_lossy(&values)
}

fn cfg_slice(cfg: &[u8], at: usize, len: usize) -> Option<&[u8]> {
    cfg.get(at..at.checked_add(len)?)
}

fn cfg_bytes(cfg: &[u8], at: usize) -> Option<[u8; 2]> {
    let slice = cfg_slice(cfg, at, 2)?;
    Some([slice[0], slice[1]])
}

fn cfg_byte(cfg: &[u8], at: usize) -> Option<u8> {
    cfg.get(at).copied()
}

fn cfg_u16(cfg: &[u8], at: usize) -> Option<u16> {
    let slice = cfg_slice(cfg, at, 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

/// NUL-trimmed ASCII text of a fixed field.
fn trim_ascii(raw: &[u8]) -> String {
    let text: Vec<u8> = raw.iter().copied().take_while(|byte| *byte != 0).collect();
    String::from_utf8_lossy(&text).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- builders for synthetic resource tables -------------------------

    fn put_u16(buf: &mut Vec<u8>, value: u16) {
        buf.extend_from_slice(&value.to_le_bytes());
    }

    fn put_u32(buf: &mut Vec<u8>, value: u32) {
        buf.extend_from_slice(&value.to_le_bytes());
    }

    fn pad4(buf: &mut Vec<u8>) {
        while buf.len() % 4 != 0 {
            buf.push(0);
        }
    }

    fn push_len8(buf: &mut Vec<u8>, len: usize) {
        if len > 0x7f {
            buf.push(((len >> 8) as u8) | 0x80);
        }
        buf.push((len & 0xff) as u8);
    }

    /// A `ResStringPool` chunk, UTF-8 or UTF-16LE.
    fn pool(strings: &[&str], utf8: bool) -> Vec<u8> {
        let mut data = Vec::new();
        let mut offsets = Vec::new();
        for text in strings {
            offsets.push(data.len() as u32);
            if utf8 {
                push_len8(&mut data, text.chars().count());
                push_len8(&mut data, text.len());
                data.extend_from_slice(text.as_bytes());
                data.push(0);
            } else {
                let units: Vec<u16> = text.encode_utf16().collect();
                put_u16(&mut data, units.len() as u16);
                for unit in units {
                    put_u16(&mut data, unit);
                }
                put_u16(&mut data, 0);
            }
        }
        pad4(&mut data);
        let header_size: u16 = 28;
        let strings_start = header_size as usize + offsets.len() * 4;
        let size = strings_start + data.len();
        let mut out = Vec::new();
        put_u16(&mut out, CHUNK_STRING_POOL);
        put_u16(&mut out, header_size);
        put_u32(&mut out, size as u32);
        put_u32(&mut out, strings.len() as u32);
        put_u32(&mut out, 0);
        put_u32(&mut out, if utf8 { STRING_POOL_UTF8 } else { 0 });
        put_u32(&mut out, strings_start as u32);
        put_u32(&mut out, 0);
        for offset in offsets {
            put_u32(&mut out, offset);
        }
        out.extend_from_slice(&data);
        out
    }

    /// A 64-byte `ResTable_config`.
    fn config(
        language: &[u8; 2],
        region: &[u8; 2],
        density: u16,
        night: bool,
        orientation: u8,
    ) -> Vec<u8> {
        let mut cfg = vec![0u8; 64];
        cfg[0..4].copy_from_slice(&64u32.to_le_bytes());
        cfg[8..10].copy_from_slice(language);
        cfg[10..12].copy_from_slice(region);
        cfg[12] = orientation;
        cfg[14..16].copy_from_slice(&density.to_le_bytes());
        if night {
            cfg[29] = 0x20;
        }
        cfg
    }

    fn default_config() -> Vec<u8> {
        config(&[0, 0], &[0, 0], 0, false, 0)
    }

    fn simple_entry(key: u32, data_type: u8, data: u32) -> Vec<u8> {
        let mut out = Vec::new();
        put_u16(&mut out, 8);
        put_u16(&mut out, 0);
        put_u32(&mut out, key);
        put_u16(&mut out, 8);
        out.push(0);
        out.push(data_type);
        put_u32(&mut out, data);
        out
    }

    fn map_entry(key: u32, parent: u32, items: &[(u32, u8, u32)]) -> Vec<u8> {
        let mut out = Vec::new();
        put_u16(&mut out, 16);
        put_u16(&mut out, ENTRY_FLAG_COMPLEX);
        put_u32(&mut out, key);
        put_u32(&mut out, parent);
        put_u32(&mut out, items.len() as u32);
        for (name, data_type, data) in items {
            put_u32(&mut out, *name);
            put_u16(&mut out, 8);
            out.push(0);
            out.push(*data_type);
            put_u32(&mut out, *data);
        }
        out
    }

    fn type_spec(type_id: u8, entry_count: usize) -> Vec<u8> {
        let mut out = Vec::new();
        put_u16(&mut out, CHUNK_TYPE_SPEC);
        put_u16(&mut out, 16);
        put_u32(&mut out, (16 + 4 * entry_count) as u32);
        out.push(type_id);
        out.push(0);
        put_u16(&mut out, 0);
        put_u32(&mut out, entry_count as u32);
        for _ in 0..entry_count {
            put_u32(&mut out, 0);
        }
        out
    }

    /// A type chunk with `u32` offsets.
    fn type_chunk(type_id: u8, config: &[u8], entries: &[Option<Vec<u8>>]) -> Vec<u8> {
        let header_size = 20 + config.len();
        let mut data = Vec::new();
        let mut offsets = Vec::new();
        for entry in entries {
            match entry {
                Some(bytes) => {
                    offsets.push(data.len() as u32);
                    data.extend_from_slice(bytes);
                }
                None => offsets.push(NO_ENTRY),
            }
        }
        let entries_start = header_size + entries.len() * 4;
        let mut out = Vec::new();
        put_u16(&mut out, CHUNK_TYPE);
        put_u16(&mut out, header_size as u16);
        put_u32(&mut out, (entries_start + data.len()) as u32);
        out.push(type_id);
        out.push(0);
        put_u16(&mut out, 0);
        put_u32(&mut out, entries.len() as u32);
        put_u32(&mut out, entries_start as u32);
        out.extend_from_slice(config);
        for offset in offsets {
            put_u32(&mut out, offset);
        }
        out.extend_from_slice(&data);
        out
    }

    /// A type chunk using the `u16` offset (FLAG_OFFSET16) encoding.
    fn type_chunk_offset16(type_id: u8, config: &[u8], entries: &[Option<Vec<u8>>]) -> Vec<u8> {
        let header_size = 20 + config.len();
        let mut data = Vec::new();
        let mut offsets = Vec::new();
        for entry in entries {
            match entry {
                Some(bytes) => {
                    assert_eq!(data.len() % 4, 0);
                    offsets.push((data.len() / 4) as u16);
                    data.extend_from_slice(bytes);
                }
                None => offsets.push(NO_ENTRY16),
            }
        }
        let entries_start = header_size + entries.len() * 2;
        let mut out = Vec::new();
        put_u16(&mut out, CHUNK_TYPE);
        put_u16(&mut out, header_size as u16);
        put_u32(&mut out, (entries_start + data.len()) as u32);
        out.push(type_id);
        out.push(TYPE_FLAG_OFFSET16);
        put_u16(&mut out, 0);
        put_u32(&mut out, entries.len() as u32);
        put_u32(&mut out, entries_start as u32);
        out.extend_from_slice(config);
        for offset in offsets {
            put_u16(&mut out, offset);
        }
        out.extend_from_slice(&data);
        out
    }

    /// A `RES_TABLE_PACKAGE` chunk around the given children.
    fn package(
        id: u32,
        name: &str,
        type_pool: Vec<u8>,
        key_pool: Vec<u8>,
        children: &[Vec<u8>],
    ) -> Vec<u8> {
        let header_size = 284usize;
        let type_strings = header_size;
        let key_strings = header_size + type_pool.len();
        let mut out = Vec::new();
        put_u16(&mut out, CHUNK_PACKAGE);
        put_u16(&mut out, header_size as u16);
        put_u32(&mut out, 0);
        put_u32(&mut out, id);
        let units: Vec<u16> = name.encode_utf16().collect();
        for index in 0..128 {
            put_u16(&mut out, units.get(index).copied().unwrap_or(0));
        }
        put_u32(&mut out, type_strings as u32);
        put_u32(&mut out, 0);
        put_u32(&mut out, key_strings as u32);
        put_u32(&mut out, 0);
        out.extend_from_slice(&type_pool);
        out.extend_from_slice(&key_pool);
        for child in children {
            out.extend_from_slice(child);
        }
        let size = out.len() as u32;
        out[4..8].copy_from_slice(&size.to_le_bytes());
        out
    }

    /// A top-level `RES_TABLE` chunk.
    fn table(packages: &[Vec<u8>], global_pool: Vec<u8>) -> Vec<u8> {
        let mut out = Vec::new();
        put_u16(&mut out, CHUNK_TABLE);
        put_u16(&mut out, 12);
        put_u32(&mut out, 0);
        put_u32(&mut out, packages.len() as u32);
        out.extend_from_slice(&global_pool);
        for package in packages {
            out.extend_from_slice(package);
        }
        let size = out.len() as u32;
        out[4..8].copy_from_slice(&size.to_le_bytes());
        out
    }

    /// A realistic APK table: strings (two locales), a color, and a style bag.
    fn sample_table() -> Vec<u8> {
        let global = pool(
            &["Rust Studio", "Studio Icon", "Rust Studio DE", "#112233"],
            true,
        );
        let type_pool = pool(&["string", "color", "style"], true);
        let key_pool = pool(&["app_name", "icon", "primary", "AppTheme"], true);
        let children = vec![
            type_spec(1, 2),
            type_chunk(
                1,
                &default_config(),
                &[
                    Some(simple_entry(0, TYPE_STRING, 0)),
                    Some(simple_entry(1, TYPE_STRING, 1)),
                ],
            ),
            type_chunk(
                1,
                &config(b"de", &[0, 0], 0, false, 0),
                &[Some(simple_entry(0, TYPE_STRING, 2))],
            ),
            type_spec(2, 1),
            type_chunk(
                2,
                &config(&[0, 0], &[0, 0], 320, false, 0),
                &[Some(simple_entry(2, TYPE_INT_COLOR_ARGB8, 0xff112233))],
            ),
            type_spec(3, 1),
            type_chunk(
                3,
                &config(&[0, 0], &[0, 0], 0, true, 2),
                &[Some(map_entry(
                    3,
                    0,
                    &[
                        (0x0101_0000, TYPE_REFERENCE, 0x7f0b0012),
                        (0x0101_0001, TYPE_INT_DEC, 42),
                    ],
                ))],
            ),
        ];
        let package = package(0x7f, "com.example.studio", type_pool, key_pool, &children);
        table(&[package], global)
    }

    // ---- detection and structure ----------------------------------------

    #[test]
    fn is_arsc_accepts_only_a_table_header() {
        assert!(is_arsc(&sample_table()));
        assert!(!is_arsc(b""));
        assert!(!is_arsc(b"<resources/>"));
        // Binary XML starts with 0x0003, not 0x0002.
        assert!(!is_arsc(&[0x03, 0x00, 0x08, 0x00, 0x40, 0x00, 0x00, 0x00]));
        // Header size below the 12-byte table minimum.
        assert!(!is_arsc(&[0x02, 0x00, 0x08, 0x00, 0x0c, 0x00, 0x00, 0x00]));
    }

    #[test]
    fn parse_reads_package_pools_and_name() {
        let table = parse(&sample_table());
        assert_eq!(table.packages.len(), 1);
        let package = &table.packages[0];
        assert_eq!(package.id, 0x7f);
        assert_eq!(package.name, "com.example.studio");
        assert_eq!(package.type_names, vec!["string", "color", "style"]);
        assert_eq!(
            package.key_names,
            vec!["app_name", "icon", "primary", "AppTheme"]
        );
        assert_eq!(table.global_strings[0], "Rust Studio");
        assert_eq!(table.entry_count(), 5);
    }

    #[test]
    fn entries_carry_ids_names_and_default_config() {
        let table = parse(&sample_table());
        let entry = table.find_by_id(0x7f01_0000).expect("app_name");
        assert_eq!(entry.type_name, "string");
        assert_eq!(entry.key_name, "app_name");
        assert_eq!(entry.id_hex(), "0x7f010000");
        assert_eq!(entry.name(), "string/app_name");
        assert_eq!(entry.config.qualifiers(), "default");
        assert!(entry.config.is_default());
        assert_eq!(table.describe_entry(entry), "Rust Studio");
    }

    #[test]
    fn one_id_keeps_every_configuration_and_prefers_default() {
        let table = parse(&sample_table());
        let all = table.find_all_by_id(0x7f01_0000);
        assert_eq!(all.len(), 2);
        // File order: the default type chunk was written before the German one.
        assert_eq!(all[0].config.qualifiers(), "default");
        assert_eq!(all[1].config.qualifiers(), "de");
        assert_eq!(
            table.find_by_id(0x7f01_0000).map(|e| e.config.qualifiers()),
            Some("default".to_string())
        );
        let by_name = table.find_by_name("string", "app_name");
        assert_eq!(by_name.len(), 2);
        assert!(by_name[0].config.is_default());
        assert!(table.find_by_name("string", "missing").is_empty());
    }

    #[test]
    fn color_values_keep_density_qualifier_and_hex_form() {
        let table = parse(&sample_table());
        let entry = table.find_by_id(0x7f02_0000).expect("color");
        assert_eq!(entry.key_name, "primary");
        assert_eq!(entry.config.qualifiers(), "xhdpi");
        assert_eq!(entry.value.map(|v| v.data), Some(0xff112233));
        assert_eq!(table.describe_entry(entry), "#ff112233");
    }

    #[test]
    fn map_entries_decode_name_value_pairs() {
        let table = parse(&sample_table());
        let entry = table.find_by_id(0x7f03_0000).expect("style");
        assert!(entry.is_complex());
        assert_eq!(entry.value, None);
        assert_eq!(entry.map.len(), 2);
        assert_eq!(entry.map[0].0, 0x0101_0000);
        assert_eq!(entry.map[0].1.data_type, TYPE_REFERENCE);
        assert_eq!(entry.map[0].1.data, 0x7f0b0012);
        assert_eq!(entry.map[1].1.data, 42);
        let qualifiers = entry.config.qualifiers();
        assert!(qualifiers.contains("night"));
        assert!(qualifiers.contains("land"));
        assert_eq!(table.describe_entry(entry), "<bag with 2 item(s)>");
    }

    #[test]
    fn reference_description_resolves_target_name() {
        let table = parse(&sample_table());
        let value = Value {
            data_type: TYPE_REFERENCE,
            data: 0x7f01_0000,
        };
        assert_eq!(table.resolve(&value).map(|e| e.name()), Some("string/app_name".to_string()));
        assert_eq!(value.describe(&table.global_strings), "@0x7f010000");
        let entry = Entry {
            id: 0,
            type_name: "style".to_string(),
            key_name: "x".to_string(),
            config: Config::default(),
            value: Some(value),
            map: Vec::new(),
        };
        assert_eq!(
            table.describe_entry(&entry),
            "@0x7f010000 (string/app_name)"
        );
        assert!(table.resolve(&Value { data_type: TYPE_STRING, data: 0 }).is_none());
    }

    // ---- configuration --------------------------------------------------

    #[test]
    fn qualifiers_render_in_canonical_order() {
        let mut config = Config::default();
        assert_eq!(config.qualifiers(), "default");
        assert!(config.is_default());
        config.language = "en".to_string();
        config.region = "US".to_string();
        config.orientation = 2;
        config.ui_mode = 0x20 | 1; // night + desk
        config.density = 480;
        config.sdk_version = 33;
        assert_eq!(
            config.qualifiers(),
            "en-rUS-land-desk-night-xxhdpi-v33"
        );
        assert_eq!(config.to_string(), config.qualifiers());
        assert!(!config.is_default());
    }

    #[test]
    fn qualifiers_cover_layout_and_input_flags() {
        let mut config = Config::default();
        config.screen_layout = 0x80 | 4 | 0x20; // rtl, xlarge, long
        config.screen_layout2 = 0x02; // round
        config.color_mode = 0x01 | 0x04; // wide gamut, hdr
        config.smallest_width_dp = 600;
        config.width_dp = 720;
        config.height_dp = 480;
        config.input_flags = 0x03 | 0x08; // keyssoft, navhidden
        config.keyboard = 2;
        config.navigation = 2;
        config.touchscreen = 3;
        config.screen_width = 1080;
        config.screen_height = 1920;
        assert_eq!(
            config.qualifiers(),
            "ldrtl-sw600dp-w720dp-h480dp-xlarge-long-round-widecg-highdr-finger-keyssoft-qwerty-navhidden-dpad-1080x1920"
        );
    }

    #[test]
    fn packed_three_letter_codes_are_unpacked() {
        // "fil" = f,i,l packed base-31 with the high bit set.
        assert_eq!(unpack_locale([0x95, 0x0b], b'a'), "fil");
        // "419" (Latin America region) packed base-31 from '0'.
        assert_eq!(unpack_locale([0x90, 0x29], b'0'), "419");
        // Plain two-character codes stay ASCII and NULs are trimmed.
        assert_eq!(unpack_locale([b'd', b'e'], b'a'), "de");
        assert_eq!(unpack_locale([b'U', b'S'], b'0'), "US");
        assert_eq!(unpack_locale([b'f', 0], b'a'), "f");
        assert_eq!(unpack_locale([0, 0], b'a'), "");
    }

    #[test]
    fn short_config_chunk_only_sets_present_fields() {
        // A 12-byte config carries mcc/mnc and language but no density.
        let mut cfg = vec![0u8; 12];
        cfg[0..4].copy_from_slice(&12u32.to_le_bytes());
        cfg[4..6].copy_from_slice(&310u16.to_le_bytes());
        cfg[8..10].copy_from_slice(b"fr");
        let parsed = parse_config(&cfg, 0, 12);
        assert_eq!(parsed.mcc, 310);
        assert_eq!(parsed.language, "fr");
        assert_eq!(parsed.density, 0);
        assert_eq!(parsed.qualifiers(), "mcc310-fr");
    }

    // ---- values ---------------------------------------------------------

    #[test]
    fn value_description_covers_scalar_types() {
        let strings = vec!["hello".to_string()];
        let describe = |data_type, data| Value { data_type, data }.describe(&strings);
        assert_eq!(describe(TYPE_STRING, 0), "hello");
        assert_eq!(describe(TYPE_STRING, 7), "string[0x00000007]");
        assert_eq!(describe(TYPE_INT_DEC, (-5i32) as u32), "-5");
        assert_eq!(describe(TYPE_INT_HEX, 0x2a), "0x2a");
        assert_eq!(describe(TYPE_INT_BOOLEAN, 1), "true");
        assert_eq!(describe(TYPE_INT_BOOLEAN, 0), "false");
        assert_eq!(describe(TYPE_REFERENCE, 0x7f0b0012), "@0x7f0b0012");
        assert_eq!(describe(TYPE_ATTRIBUTE, 0x01010000), "?0x01010000");
        assert_eq!(describe(TYPE_DYNAMIC_REFERENCE, 1), "@dyn 0x00000001");
        assert_eq!(describe(TYPE_NULL, 0), "null");
        assert_eq!(describe(TYPE_NULL, 1), "empty");
        assert_eq!(describe(TYPE_FLOAT, 1.5f32.to_bits()), "1.5");
        assert_eq!(describe(TYPE_INT_COLOR_RGB8, 0x112233), "#112233");
        assert_eq!(describe(TYPE_INT_COLOR_ARGB4, 0x1abc), "#1abc");
        assert_eq!(describe(TYPE_INT_COLOR_RGB4, 0x0abc), "#abc");
        assert_eq!(describe(0x99, 3), "0x00000003");
    }

    #[test]
    fn dimension_and_fraction_payloads_decode() {
        // 12.5 dp: mantissa 3200 (12.5 * 256), radix 0, unit dp.
        let dp = (3200u32 << 8) | 1;
        assert_eq!(
            Value { data_type: TYPE_DIMENSION, data: dp }.describe(&[]),
            "12.5dp"
        );
        // 50%: mantissa 128 (0.5 * 256), radix 0, unit %.
        let percent = 128u32 << 8;
        assert_eq!(
            Value { data_type: TYPE_FRACTION, data: percent }.describe(&[]),
            "50%"
        );
        // 50%p: same magnitude with the parent-relative unit.
        let parent = (128u32 << 8) | 1;
        assert_eq!(
            Value { data_type: TYPE_FRACTION, data: parent }.describe(&[]),
            "50%p"
        );
        // A radix other than 0 divides further down: 65536/256 * 1/128 = 2.
        let sp_radix1 = (65536u32 << 8) | (1 << 4) | 2;
        assert_eq!(
            Value { data_type: TYPE_DIMENSION, data: sp_radix1 }.describe(&[]),
            "2sp"
        );
    }

    // ---- encodings ------------------------------------------------------

    #[test]
    fn utf16_string_pool_decodes() {
        let global = pool(&["héllo", "世界"], false);
        let bytes = table(&[], global);
        let table = parse(&bytes);
        assert_eq!(table.global_strings, vec!["héllo", "世界"]);
    }

    #[test]
    fn offset16_type_chunk_decodes() {
        let global = pool(&["A", "B"], true);
        let type_pool = pool(&["string"], true);
        let key_pool = pool(&["a", "b"], true);
        let type_chunk = type_chunk_offset16(
            1,
            &default_config(),
            &[
                Some(simple_entry(0, TYPE_STRING, 0)),
                None,
                Some(simple_entry(1, TYPE_STRING, 1)),
            ],
        );
        let package = package(0x7f, "p", type_pool, key_pool, &[type_chunk]);
        let table = parse(&table(&[package], global));
        assert_eq!(table.entry_count(), 2);
        assert_eq!(
            table.find_by_id(0x7f01_0000).map(|e| e.key_name.clone()),
            Some("a".to_string())
        );
        assert_eq!(
            table.find_by_id(0x7f01_0002).map(|e| e.key_name.clone()),
            Some("b".to_string())
        );
        assert!(table.find_by_id(0x7f01_0001).is_none());
    }

    // ---- malformed input ------------------------------------------------

    #[test]
    fn malformed_input_never_panics_and_yields_nothing_bogus() {
        let cases: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"resources.arsc".to_vec(),
            // Truncated table header.
            vec![0x02, 0x00, 0x0c, 0x00, 0x20],
            // Valid header but the declared size runs past the buffer.
            vec![0x02, 0x00, 0x0c, 0x00, 0xff, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00],
            // A child chunk with size zero must not loop forever.
            {
                let mut bytes = vec![0x02, 0x00, 0x0c, 0x00, 12 + 8, 0, 0, 0, 0, 0, 0, 0];
                bytes.extend_from_slice(&[0x99, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00]);
                bytes
            },
            // A package header too short to hold the pool offsets.
            {
                let mut out = Vec::new();
                put_u16(&mut out, CHUNK_PACKAGE);
                put_u16(&mut out, 16);
                put_u32(&mut out, 16);
                put_u32(&mut out, 0x7f);
                put_u32(&mut out, 0);
                out
            },
        ];
        for bytes in cases {
            let table = parse(&bytes);
            // Whatever survives is bounded: no entries and no bogus strings.
            assert_eq!(table.entry_count(), 0);
            assert!(table.packages.len() <= 1);
            assert!(table.global_strings.is_empty());
        }
    }

    #[test]
    fn corrupt_counts_and_offsets_are_bounded() {
        // String pool: one offset that points far outside the chunk.
        let mut broken_pool = Vec::new();
        put_u16(&mut broken_pool, CHUNK_STRING_POOL);
        put_u16(&mut broken_pool, 28);
        put_u32(&mut broken_pool, 32);
        put_u32(&mut broken_pool, 1); // stringCount
        put_u32(&mut broken_pool, 0);
        put_u32(&mut broken_pool, STRING_POOL_UTF8);
        put_u32(&mut broken_pool, 32); // stringsStart
        put_u32(&mut broken_pool, 0);
        put_u32(&mut broken_pool, 0xffff_fff0); // offset
        let decoded = parse(&table(&[], broken_pool));
        assert_eq!(decoded.global_strings, vec![""]);

        // Type chunk: huge entry count, one offset pointing outside the chunk.
        let mut type_chunk = Vec::new();
        let config = default_config();
        let header_size = 20 + config.len();
        put_u16(&mut type_chunk, CHUNK_TYPE);
        put_u16(&mut type_chunk, header_size as u16);
        put_u32(&mut type_chunk, (header_size + 4) as u32);
        type_chunk.push(1);
        type_chunk.push(0);
        put_u16(&mut type_chunk, 0);
        put_u32(&mut type_chunk, 0xffff_ffff); // entryCount
        put_u32(&mut type_chunk, header_size as u32); // entriesStart
        type_chunk.extend_from_slice(&config);
        put_u32(&mut type_chunk, 0xffff_fff0); // offset past the chunk
        let type_pool = pool(&["string"], true);
        let key_pool = pool(&["a"], true);
        let package = package(0x7f, "p", type_pool, key_pool, &[type_chunk]);
        let decoded = parse(&table(&[package], pool(&["x"], true)));
        // entryCount is clamped to the single offset that fits; the bogus
        // offset is skipped, so there is nothing to decode.
        assert_eq!(decoded.entry_count(), 0);
    }

    #[test]
    fn truncated_string_data_stops_at_chunk_end() {
        // UTF-16 string claims 10 units but only one is present.
        let mut pool_chunk = Vec::new();
        let header_size = 28u16;
        let strings_start = header_size as usize + 4;
        let data = [10u8, 0, b'h', 0];
        put_u16(&mut pool_chunk, CHUNK_STRING_POOL);
        put_u16(&mut pool_chunk, header_size);
        put_u32(&mut pool_chunk, (strings_start + data.len()) as u32);
        put_u32(&mut pool_chunk, 1);
        put_u32(&mut pool_chunk, 0);
        put_u32(&mut pool_chunk, 0);
        put_u32(&mut pool_chunk, strings_start as u32);
        put_u32(&mut pool_chunk, 0);
        put_u32(&mut pool_chunk, 0);
        pool_chunk.extend_from_slice(&data);
        let table = parse(&table(&[], pool_chunk));
        assert_eq!(table.global_strings, vec!["h"]);
    }

    #[test]
    fn empty_table_has_no_entries() {
        let table = parse(&table(&[], pool(&[], true)));
        assert!(table.packages.is_empty());
        assert_eq!(table.entry_count(), 0);
        assert!(table.find_by_id(0x7f01_0000).is_none());
        assert!(table.find_by_name("string", "app_name").is_empty());
    }
}
