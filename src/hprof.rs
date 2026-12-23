//! Read-only HPROF (Java heap dump) parser.
//!
//! Android heap dumps (`am dumpheap`, the Memory Profiler's "Dump Java heap")
//! are standard HPROF files: `JAVA PROFILE 1.0.x`, big-endian, with 4- or
//! 8-byte object IDs. This module walks the records once, keeps the string and
//! class tables, and aggregates a shallow-size histogram per class. It is
//! std-only and read-only; record bodies are borrowed slices of the input, so a
//! bogus declared length can never make the parser allocate.

use std::collections::HashMap;

const MAGIC: &[u8] = b"JAVA PROFILE 1.0.";

// Top-level record tags.
const TAG_UTF8: u8 = 0x01;
const TAG_LOAD_CLASS: u8 = 0x02;
const TAG_HEAP_DUMP: u8 = 0x0C;
const TAG_HEAP_DUMP_SEGMENT: u8 = 0x1C;

// Heap-dump sub-records. They carry no length of their own: the field layout
// defines where each one ends.
const SUB_ROOT_JNI_GLOBAL: u8 = 0x01;
const SUB_ROOT_JNI_LOCAL: u8 = 0x02;
const SUB_ROOT_JAVA_FRAME: u8 = 0x03;
const SUB_ROOT_NATIVE_STACK: u8 = 0x04;
const SUB_ROOT_STICKY_CLASS: u8 = 0x05;
const SUB_ROOT_THREAD_BLOCK: u8 = 0x06;
const SUB_ROOT_MONITOR_USED: u8 = 0x07;
const SUB_ROOT_THREAD_OBJECT: u8 = 0x08;
const SUB_CLASS_DUMP: u8 = 0x20;
const SUB_INSTANCE_DUMP: u8 = 0x21;
const SUB_OBJECT_ARRAY_DUMP: u8 = 0x22;
const SUB_PRIMITIVE_ARRAY_DUMP: u8 = 0x23;
const SUB_ROOT_INTERNED_STRING: u8 = 0x89;
const SUB_ROOT_FINALIZING: u8 = 0x8A;
const SUB_ROOT_DEBUGGER: u8 = 0x8B;
const SUB_ROOT_REFERENCE_CLEANUP: u8 = 0x8C;
const SUB_ROOT_VM_INTERNAL: u8 = 0x8D;
const SUB_ROOT_JNI_MONITOR: u8 = 0x8E;
const SUB_UNREACHABLE: u8 = 0x90;
const SUB_PRIMITIVE_ARRAY_NODATA: u8 = 0x91;
const SUB_HEAP_DUMP_INFO: u8 = 0xC3;
const SUB_ROOT_UNKNOWN: u8 = 0xFF;

/// One row of the per-class histogram.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassHistogramEntry {
    pub class_name: String,
    pub instances: usize,
    pub shallow_bytes: u64,
}

/// Everything the parser keeps from one heap dump.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeapSummary {
    pub id_size: usize,
    pub total_instances: usize,
    pub total_shallow_bytes: u64,
    /// Sorted by `shallow_bytes` descending, then by class name.
    pub classes: Vec<ClassHistogramEntry>,
}

/// (instances, shallow bytes)
type Totals = (usize, u64);

/// Parse a complete HPROF image into a shallow-size histogram.
///
/// Every read is bounds-checked, so truncated or malformed input returns an
/// error instead of panicking. Unknown top-level records are skipped using
/// their declared length; an unknown heap sub-record (which has no length)
/// ends that segment but keeps what was aggregated so far.
pub fn parse(bytes: &[u8]) -> Result<HeapSummary, String> {
    let mut reader = Reader::new(bytes);

    let magic = reader.take(MAGIC.len())?;
    if magic != MAGIC {
        return Err("not an HPROF file: bad magic".to_string());
    }
    let version = reader.u1()?;
    if !version.is_ascii_digit() {
        return Err(format!("unsupported HPROF version byte 0x{version:02X}"));
    }
    if reader.u1()? != 0 {
        return Err("HPROF header: version is not NUL-terminated".to_string());
    }
    let id_size = reader.u4()? as usize;
    if id_size != 4 && id_size != 8 {
        return Err(format!("unsupported HPROF ID size {id_size}"));
    }
    let _timestamp = reader.u8()?;

    let mut strings: HashMap<u64, String> = HashMap::new();
    // LOAD_CLASS may precede the UTF8 record that names it, so resolve later.
    let mut class_name_ids: Vec<(u64, u64)> = Vec::new();
    let mut tally = Tally::default();

    // Each iteration consumes a 9-byte record header plus the declared body,
    // so the loop always advances and is bounded by the input length.
    while reader.remaining() > 0 {
        let tag = reader.u1()?;
        let _time = reader.u4()?;
        let length = reader.u4()? as usize;
        let body = reader.take(length)?;
        match tag {
            TAG_UTF8 => {
                let mut body = Reader::new(body);
                let id = body.id(id_size)?;
                let remaining = body.remaining();
                let text = body.take(remaining)?;
                strings.insert(id, String::from_utf8_lossy(text).into_owned());
            }
            TAG_LOAD_CLASS => {
                let mut body = Reader::new(body);
                let _serial = body.u4()?;
                let class_id = body.id(id_size)?;
                let _stack_trace = body.u4()?;
                let name_id = body.id(id_size)?;
                class_name_ids.push((class_id, name_id));
            }
            TAG_HEAP_DUMP | TAG_HEAP_DUMP_SEGMENT => {
                parse_heap(body, id_size, &mut tally)?;
            }
            // Every other record (stack traces, threads, CPU samples, ...) is
            // skipped by its declared length.
            _ => {}
        }
    }

    let mut class_names: HashMap<u64, String> = HashMap::new();
    for (class_id, name_id) in class_name_ids {
        if let Some(name) = strings.get(&name_id) {
            class_names.insert(class_id, name.clone());
        }
    }

    let mut histogram = tally.by_name;
    for (class_id, (instances, bytes)) in tally.instances_by_class {
        let name = class_names
            .get(&class_id)
            .cloned()
            .unwrap_or_else(|| "unknown".to_string());
        merge(&mut histogram, name, instances, bytes);
    }
    for (class_id, (instances, bytes)) in tally.arrays_by_class {
        let name = class_names
            .get(&class_id)
            .cloned()
            .unwrap_or_else(|| "java.lang.Object[]".to_string());
        merge(&mut histogram, name, instances, bytes);
    }

    let mut classes: Vec<ClassHistogramEntry> = histogram
        .into_iter()
        .map(
            |(class_name, (instances, shallow_bytes))| ClassHistogramEntry {
                class_name,
                instances,
                shallow_bytes,
            },
        )
        .collect();
    classes.sort_by(|a, b| {
        b.shallow_bytes
            .cmp(&a.shallow_bytes)
            .then_with(|| a.class_name.cmp(&b.class_name))
    });

    let total_instances = classes
        .iter()
        .fold(0usize, |sum, entry| sum.saturating_add(entry.instances));
    let total_shallow_bytes = classes
        .iter()
        .fold(0u64, |sum, entry| sum.saturating_add(entry.shallow_bytes));

    Ok(HeapSummary {
        id_size,
        total_instances,
        total_shallow_bytes,
        classes,
    })
}

/// Aggregates by class while walking heap records.
#[derive(Default)]
struct Tally {
    instances_by_class: HashMap<u64, Totals>,
    arrays_by_class: HashMap<u64, Totals>,
    by_name: HashMap<String, Totals>,
}

fn parse_heap(body: &[u8], id_size: usize, tally: &mut Tally) -> Result<(), String> {
    let header = object_header(id_size);
    let mut reader = Reader::new(body);
    while reader.remaining() > 0 {
        let tag = reader.u1()?;
        match tag {
            SUB_ROOT_UNKNOWN
            | SUB_ROOT_STICKY_CLASS
            | SUB_ROOT_MONITOR_USED
            | SUB_ROOT_INTERNED_STRING
            | SUB_ROOT_FINALIZING
            | SUB_ROOT_DEBUGGER
            | SUB_ROOT_REFERENCE_CLEANUP
            | SUB_ROOT_VM_INTERNAL
            | SUB_UNREACHABLE => {
                reader.id(id_size)?;
            }
            SUB_ROOT_JNI_GLOBAL => {
                reader.id(id_size)?;
                reader.id(id_size)?;
            }
            SUB_ROOT_JNI_LOCAL
            | SUB_ROOT_JAVA_FRAME
            | SUB_ROOT_THREAD_OBJECT
            | SUB_ROOT_JNI_MONITOR => {
                reader.id(id_size)?;
                reader.u4()?;
                reader.u4()?;
            }
            SUB_ROOT_NATIVE_STACK | SUB_ROOT_THREAD_BLOCK => {
                reader.id(id_size)?;
                reader.u4()?;
            }
            SUB_CLASS_DUMP => parse_class_dump(&mut reader, id_size)?,
            SUB_INSTANCE_DUMP => {
                let _object_id = reader.id(id_size)?;
                let _stack_trace = reader.u4()?;
                let class_id = reader.id(id_size)?;
                let field_bytes = u64::from(reader.u4()?);
                reader.skip(to_usize(field_bytes)?)?;
                accumulate(
                    &mut tally.instances_by_class,
                    class_id,
                    field_bytes.saturating_add(header),
                );
            }
            SUB_OBJECT_ARRAY_DUMP => {
                let _array_id = reader.id(id_size)?;
                let _stack_trace = reader.u4()?;
                let element_count = u64::from(reader.u4()?);
                let class_id = reader.id(id_size)?;
                let element_bytes = element_count.saturating_mul(id_size as u64);
                reader.skip(to_usize(element_bytes)?)?;
                accumulate(
                    &mut tally.arrays_by_class,
                    class_id,
                    element_bytes.saturating_add(header),
                );
            }
            SUB_PRIMITIVE_ARRAY_DUMP => {
                let _array_id = reader.id(id_size)?;
                let _stack_trace = reader.u4()?;
                let element_count = u64::from(reader.u4()?);
                let element_type = reader.u1()?;
                let element_size = primitive_element_size(element_type).ok_or_else(|| {
                    format!("unknown primitive array element type {element_type}")
                })?;
                let data_bytes = element_count.saturating_mul(element_size as u64);
                reader.skip(to_usize(data_bytes)?)?;
                accumulate(
                    &mut tally.by_name,
                    primitive_class_name(element_type).to_string(),
                    data_bytes,
                );
            }
            SUB_HEAP_DUMP_INFO => {
                let _heap_id = reader.u4()?;
                let _heap_name = reader.id(id_size)?;
            }
            SUB_PRIMITIVE_ARRAY_NODATA => {
                let _array_id = reader.id(id_size)?;
                let _stack_trace = reader.u4()?;
                let _element_count = reader.u4()?;
                let _element_type = reader.u1()?;
            }
            _ => {
                // A sub-record has no declared length, so an unknown tag
                // cannot be skipped safely: keep what we have and stop here.
                return Ok(());
            }
        }
    }
    Ok(())
}

fn parse_class_dump(reader: &mut Reader<'_>, id_size: usize) -> Result<(), String> {
    let _class_id = reader.id(id_size)?;
    let _stack_trace = reader.u4()?;
    let _superclass_id = reader.id(id_size)?;
    let _loader_id = reader.id(id_size)?;
    let _signers_id = reader.id(id_size)?;
    let _protection_domain_id = reader.id(id_size)?;
    let _reserved = reader.id(id_size)?;
    let _reserved = reader.id(id_size)?;
    let _instance_size = reader.u4()?;

    let constant_pool = reader.u2()?;
    for _ in 0..constant_pool {
        let _index = reader.u2()?;
        let type_code = reader.u1()?;
        skip_value(reader, type_code, id_size)?;
    }

    let static_fields = reader.u2()?;
    for _ in 0..static_fields {
        let _name_id = reader.id(id_size)?;
        let type_code = reader.u1()?;
        skip_value(reader, type_code, id_size)?;
    }

    let instance_fields = reader.u2()?;
    for _ in 0..instance_fields {
        let _name_id = reader.id(id_size)?;
        let _type_code = reader.u1()?;
    }
    Ok(())
}

/// Skip one HPROF basic-type value (object IDs take `id_size` bytes).
fn skip_value(reader: &mut Reader<'_>, type_code: u8, id_size: usize) -> Result<(), String> {
    let size = match type_code {
        2 => id_size, // object
        4 | 8 => 1,   // boolean, byte
        5 | 9 => 2,   // char, short
        6 | 10 => 4,  // float, int
        7 | 11 => 8,  // double, long
        other => return Err(format!("unknown HPROF value type {other}")),
    };
    reader.skip(size)
}

fn primitive_element_size(type_code: u8) -> Option<usize> {
    match type_code {
        4 | 8 => Some(1),  // boolean, byte
        5 | 9 => Some(2),  // char, short
        6 | 10 => Some(4), // float, int
        7 | 11 => Some(8), // double, long
        _ => None,
    }
}

fn primitive_class_name(type_code: u8) -> &'static str {
    match type_code {
        4 => "boolean[]",
        5 => "char[]",
        6 => "float[]",
        7 => "double[]",
        8 => "byte[]",
        9 => "short[]",
        10 => "int[]",
        11 => "long[]",
        _ => "unknown[]",
    }
}

/// Approximate per-object header: a mark word plus a class pointer, each one
/// object ID wide. Real VMs compress and pad these differently, so this is a
/// documented approximation, not an exact ART/JVM number.
fn object_header(id_size: usize) -> u64 {
    (id_size as u64).saturating_mul(2)
}

fn accumulate<K: std::hash::Hash + Eq>(map: &mut HashMap<K, Totals>, key: K, bytes: u64) {
    let totals = map.entry(key).or_insert((0, 0));
    totals.0 = totals.0.saturating_add(1);
    totals.1 = totals.1.saturating_add(bytes);
}

fn merge(histogram: &mut HashMap<String, Totals>, name: String, instances: usize, bytes: u64) {
    let totals = histogram.entry(name).or_insert((0, 0));
    totals.0 = totals.0.saturating_add(instances);
    totals.1 = totals.1.saturating_add(bytes);
}

fn to_usize(value: u64) -> Result<usize, String> {
    usize::try_from(value).map_err(|_| format!("HPROF size {value} does not fit this platform"))
}

/// Bounds-checked big-endian reader over a byte slice.
struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn remaining(&self) -> usize {
        self.bytes.len() - self.position
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        let end = self
            .position
            .checked_add(count)
            .ok_or_else(|| "HPROF offset overflow".to_string())?;
        if end > self.bytes.len() {
            return Err(format!(
                "truncated HPROF data: need {count} bytes, have {}",
                self.remaining()
            ));
        }
        let slice = &self.bytes[self.position..end];
        self.position = end;
        Ok(slice)
    }

    fn skip(&mut self, count: usize) -> Result<(), String> {
        self.take(count).map(|_| ())
    }

    fn u1(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u2(&mut self) -> Result<u16, String> {
        let slice = self.take(2)?;
        Ok(u16::from_be_bytes([slice[0], slice[1]]))
    }

    fn u4(&mut self) -> Result<u32, String> {
        let slice = self.take(4)?;
        Ok(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    fn u8(&mut self) -> Result<u64, String> {
        let slice = self.take(8)?;
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(slice);
        Ok(u64::from_be_bytes(bytes))
    }

    fn id(&mut self, size: usize) -> Result<u64, String> {
        match size {
            4 => Ok(u64::from(self.u4()?)),
            8 => self.u8(),
            other => Err(format!("unsupported HPROF ID size {other}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal HPROF writer so tests can build exact byte buffers.
    struct Dump {
        id_size: usize,
        bytes: Vec<u8>,
    }

    impl Dump {
        fn new(id_size: usize) -> Self {
            let mut bytes = MAGIC.to_vec();
            bytes.push(b'3');
            bytes.push(0);
            bytes.extend_from_slice(&(id_size as u32).to_be_bytes());
            bytes.extend_from_slice(&0u64.to_be_bytes());
            Self { id_size, bytes }
        }

        fn record(&mut self, tag: u8, body: &[u8]) {
            self.bytes.push(tag);
            self.bytes.extend_from_slice(&0u32.to_be_bytes());
            self.bytes
                .extend_from_slice(&(body.len() as u32).to_be_bytes());
            self.bytes.extend_from_slice(body);
        }

        fn utf8(&mut self, id: u64, text: &str) {
            let mut body = id_bytes(id, self.id_size);
            body.extend_from_slice(text.as_bytes());
            self.record(TAG_UTF8, &body);
        }

        fn load_class(&mut self, class_id: u64, name_id: u64) {
            let mut body = Vec::new();
            body.extend_from_slice(&1u32.to_be_bytes());
            body.extend_from_slice(&id_bytes(class_id, self.id_size));
            body.extend_from_slice(&0u32.to_be_bytes());
            body.extend_from_slice(&id_bytes(name_id, self.id_size));
            self.record(TAG_LOAD_CLASS, &body);
        }

        fn heap_segment(&mut self, tag: u8, subrecords: &[Vec<u8>]) {
            let mut body = Vec::new();
            for subrecord in subrecords {
                body.extend_from_slice(subrecord);
            }
            self.record(tag, &body);
        }
    }

    fn id_bytes(value: u64, id_size: usize) -> Vec<u8> {
        if id_size == 4 {
            (value as u32).to_be_bytes().to_vec()
        } else {
            value.to_be_bytes().to_vec()
        }
    }

    fn class_dump(id_size: usize, class_id: u64, super_id: u64) -> Vec<u8> {
        let mut out = vec![SUB_CLASS_DUMP];
        out.extend_from_slice(&id_bytes(class_id, id_size));
        out.extend_from_slice(&0u32.to_be_bytes()); // stack trace
        out.extend_from_slice(&id_bytes(super_id, id_size));
        out.extend_from_slice(&id_bytes(0, id_size)); // loader
        out.extend_from_slice(&id_bytes(0, id_size)); // signers
        out.extend_from_slice(&id_bytes(0, id_size)); // protection domain
        out.extend_from_slice(&id_bytes(0, id_size)); // reserved
        out.extend_from_slice(&id_bytes(0, id_size)); // reserved
        out.extend_from_slice(&12u32.to_be_bytes()); // instance size
        out.extend_from_slice(&1u16.to_be_bytes()); // constant pool count
        out.extend_from_slice(&0u16.to_be_bytes()); // index
        out.push(10); // int constant
        out.extend_from_slice(&4u32.to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes()); // static field count
        out.extend_from_slice(&id_bytes(5, id_size)); // name id
        out.push(2); // object static
        out.extend_from_slice(&id_bytes(0, id_size));
        out.extend_from_slice(&1u16.to_be_bytes()); // instance field count
        out.extend_from_slice(&id_bytes(9, id_size)); // name id
        out.push(10); // int field
        out
    }

    fn instance_dump(id_size: usize, object_id: u64, class_id: u64, fields: &[u8]) -> Vec<u8> {
        let mut out = vec![SUB_INSTANCE_DUMP];
        out.extend_from_slice(&id_bytes(object_id, id_size));
        out.extend_from_slice(&0u32.to_be_bytes()); // stack trace
        out.extend_from_slice(&id_bytes(class_id, id_size));
        out.extend_from_slice(&(fields.len() as u32).to_be_bytes());
        out.extend_from_slice(fields);
        out
    }

    fn object_array_dump(id_size: usize, array_id: u64, class_id: u64, elements: u32) -> Vec<u8> {
        let mut out = vec![SUB_OBJECT_ARRAY_DUMP];
        out.extend_from_slice(&id_bytes(array_id, id_size));
        out.extend_from_slice(&0u32.to_be_bytes()); // stack trace
        out.extend_from_slice(&elements.to_be_bytes());
        out.extend_from_slice(&id_bytes(class_id, id_size));
        for index in 0..elements {
            out.extend_from_slice(&id_bytes(u64::from(index) + 1, id_size));
        }
        out
    }

    fn primitive_array_dump(
        id_size: usize,
        array_id: u64,
        element_type: u8,
        count: u32,
    ) -> Vec<u8> {
        let mut out = vec![SUB_PRIMITIVE_ARRAY_DUMP];
        out.extend_from_slice(&id_bytes(array_id, id_size));
        out.extend_from_slice(&0u32.to_be_bytes()); // stack trace
        out.extend_from_slice(&count.to_be_bytes());
        out.push(element_type);
        let size = primitive_element_size(element_type).unwrap();
        out.extend(std::iter::repeat_n(0u8, count as usize * size));
        out
    }

    #[test]
    fn parses_heap_dump_with_four_byte_ids() {
        let mut dump = Dump::new(4);
        dump.utf8(1, "com.example.Foo");
        dump.utf8(2, "java.lang.Object");
        dump.load_class(100, 1);
        dump.load_class(200, 2);
        dump.heap_segment(
            TAG_HEAP_DUMP_SEGMENT,
            &[
                class_dump(4, 100, 200),
                instance_dump(4, 1000, 100, &[0u8; 12]),
                instance_dump(4, 1001, 200, &[0u8; 4]),
                object_array_dump(4, 1002, 200, 3),
                primitive_array_dump(4, 1003, 8, 5),
            ],
        );

        let summary = parse(&dump.bytes).unwrap();
        assert_eq!(summary.id_size, 4);
        assert_eq!(summary.total_instances, 4);
        // Object: 4 + 8 (instance) + 3 * 4 + 8 (array) = 32,
        // Foo: 12 + 8 = 20, byte[]: 5.
        assert_eq!(summary.total_shallow_bytes, 57);
        assert_eq!(
            summary.classes,
            vec![
                ClassHistogramEntry {
                    class_name: "java.lang.Object".to_string(),
                    instances: 2,
                    shallow_bytes: 32,
                },
                ClassHistogramEntry {
                    class_name: "com.example.Foo".to_string(),
                    instances: 1,
                    shallow_bytes: 20,
                },
                ClassHistogramEntry {
                    class_name: "byte[]".to_string(),
                    instances: 1,
                    shallow_bytes: 5,
                },
            ]
        );
    }

    #[test]
    fn parses_heap_dump_with_eight_byte_ids() {
        let mut dump = Dump::new(8);
        dump.utf8(1, "com.example.Eight");
        dump.load_class(10, 1);
        dump.heap_segment(
            TAG_HEAP_DUMP_SEGMENT,
            &[
                class_dump(8, 10, 0),
                instance_dump(8, 20, 10, &[0u8; 24]),
                object_array_dump(8, 21, 10, 2),
            ],
        );

        let summary = parse(&dump.bytes).unwrap();
        assert_eq!(summary.id_size, 8);
        assert_eq!(summary.total_instances, 2);
        // Header 16: instance 24 + 16 = 40, array 2 * 8 + 16 = 32.
        assert_eq!(summary.total_shallow_bytes, 72);
        assert_eq!(summary.classes.len(), 1);
        assert_eq!(summary.classes[0].class_name, "com.example.Eight");
        assert_eq!(summary.classes[0].instances, 2);
        assert_eq!(summary.classes[0].shallow_bytes, 72);
    }

    #[test]
    fn accepts_plain_heap_dump_records() {
        let mut dump = Dump::new(4);
        dump.heap_segment(TAG_HEAP_DUMP, &[primitive_array_dump(4, 1, 10, 3)]);

        let summary = parse(&dump.bytes).unwrap();
        assert_eq!(summary.total_instances, 1);
        assert_eq!(summary.total_shallow_bytes, 12);
        assert_eq!(summary.classes[0].class_name, "int[]");
    }

    #[test]
    fn empty_input_is_an_error() {
        assert!(parse(&[]).is_err());
    }

    #[test]
    fn bad_magic_is_an_error() {
        let mut dump = Dump::new(4);
        dump.bytes[0] = b'X';
        assert!(parse(&dump.bytes).is_err());
    }

    #[test]
    fn truncated_header_is_an_error() {
        assert!(parse(MAGIC).is_err());
        let dump = Dump::new(4);
        assert!(parse(&dump.bytes[..dump.bytes.len() - 1]).is_err());
    }

    #[test]
    fn unsupported_id_size_is_an_error() {
        let mut dump = Dump::new(4);
        let offset = MAGIC.len() + 2;
        dump.bytes[offset..offset + 4].copy_from_slice(&2u32.to_be_bytes());
        assert!(parse(&dump.bytes).is_err());
    }

    #[test]
    fn truncated_record_is_an_error() {
        let mut dump = Dump::new(4);
        dump.bytes.push(TAG_UTF8);
        dump.bytes.extend_from_slice(&0u32.to_be_bytes());
        dump.bytes.extend_from_slice(&10u32.to_be_bytes());
        dump.bytes.extend_from_slice(&[1, 2, 3]);
        assert!(parse(&dump.bytes).is_err());
    }

    #[test]
    fn huge_declared_length_is_an_error() {
        let mut dump = Dump::new(4);
        dump.bytes.push(TAG_HEAP_DUMP_SEGMENT);
        dump.bytes.extend_from_slice(&0u32.to_be_bytes());
        dump.bytes.extend_from_slice(&u32::MAX.to_be_bytes());
        assert!(parse(&dump.bytes).is_err());
    }

    #[test]
    fn unknown_record_is_skipped() {
        let mut dump = Dump::new(4);
        dump.record(0xEE, &[9, 8, 7]);
        dump.utf8(1, "Kept");
        dump.load_class(7, 1);
        dump.heap_segment(TAG_HEAP_DUMP_SEGMENT, &[instance_dump(4, 50, 7, &[0u8; 4])]);

        let summary = parse(&dump.bytes).unwrap();
        assert_eq!(summary.total_instances, 1);
        assert_eq!(summary.classes[0].class_name, "Kept");
        assert_eq!(summary.classes[0].shallow_bytes, 12);
    }

    #[test]
    fn unknown_heap_subrecord_stops_that_segment() {
        let mut dump = Dump::new(4);
        dump.utf8(1, "Before");
        dump.load_class(7, 1);
        dump.heap_segment(
            TAG_HEAP_DUMP_SEGMENT,
            &[instance_dump(4, 50, 7, &[0u8; 4]), vec![0xEE, 1, 2, 3]],
        );

        let summary = parse(&dump.bytes).unwrap();
        assert_eq!(summary.total_instances, 1);
    }

    #[test]
    fn truncated_heap_subrecord_is_an_error() {
        let mut dump = Dump::new(4);
        let mut subrecord = instance_dump(4, 50, 7, &[0u8; 4]);
        subrecord.truncate(subrecord.len() - 2);
        dump.heap_segment(TAG_HEAP_DUMP_SEGMENT, &[subrecord]);
        assert!(parse(&dump.bytes).is_err());
    }

    #[test]
    fn cyclic_superclass_does_not_hang() {
        let mut dump = Dump::new(4);
        dump.heap_segment(TAG_HEAP_DUMP_SEGMENT, &[class_dump(4, 100, 100)]);

        let summary = parse(&dump.bytes).unwrap();
        assert_eq!(summary.total_instances, 0);
    }

    /// One well-formed heap root sub-record of the given tag.
    fn root_subrecord(tag: u8, id_size: usize) -> Vec<u8> {
        let mut out = vec![tag];
        let id_count = if tag == SUB_ROOT_JNI_GLOBAL { 2 } else { 1 };
        for index in 0..id_count {
            out.extend_from_slice(&id_bytes(index + 1, id_size));
        }
        match tag {
            SUB_ROOT_JNI_LOCAL
            | SUB_ROOT_JAVA_FRAME
            | SUB_ROOT_THREAD_OBJECT
            | SUB_ROOT_JNI_MONITOR => {
                out.extend_from_slice(&0u32.to_be_bytes());
                out.extend_from_slice(&0u32.to_be_bytes());
            }
            SUB_ROOT_NATIVE_STACK | SUB_ROOT_THREAD_BLOCK => {
                out.extend_from_slice(&0u32.to_be_bytes());
            }
            _ => {}
        }
        out
    }

    /// Every root sub-record must consume exactly its own bytes: an instance
    /// record placed right after it is still read. A wrong field size shows up
    /// as a parse error or a missing instance, not as a panic.
    #[test]
    fn every_root_subrecord_is_consumed_exactly() {
        let tags = [
            SUB_ROOT_UNKNOWN,
            SUB_ROOT_STICKY_CLASS,
            SUB_ROOT_MONITOR_USED,
            SUB_ROOT_INTERNED_STRING,
            SUB_ROOT_FINALIZING,
            SUB_ROOT_DEBUGGER,
            SUB_ROOT_REFERENCE_CLEANUP,
            SUB_ROOT_VM_INTERNAL,
            SUB_UNREACHABLE,
            SUB_ROOT_JNI_GLOBAL,
            SUB_ROOT_JNI_LOCAL,
            SUB_ROOT_JAVA_FRAME,
            SUB_ROOT_THREAD_OBJECT,
            SUB_ROOT_JNI_MONITOR,
            SUB_ROOT_NATIVE_STACK,
            SUB_ROOT_THREAD_BLOCK,
        ];
        for id_size in [4usize, 8] {
            for tag in tags {
                let mut dump = Dump::new(id_size);
                dump.heap_segment(
                    TAG_HEAP_DUMP_SEGMENT,
                    &[
                        root_subrecord(tag, id_size),
                        instance_dump(id_size, 1, 2, &[0u8; 4]),
                    ],
                );
                let summary = parse(&dump.bytes).unwrap_or_else(|error| {
                    panic!("root tag {tag:#04x} with {id_size}-byte ids: {error}")
                });
                assert_eq!(
                    summary.total_instances, 1,
                    "root tag {tag:#04x} with {id_size}-byte ids is mis-sized"
                );
            }
        }
    }

    #[test]
    fn heap_dump_info_has_the_spec_size() {
        let mut dump = Dump::new(8);
        let mut info = vec![SUB_HEAP_DUMP_INFO];
        info.extend_from_slice(&7u32.to_be_bytes());
        info.extend_from_slice(&id_bytes(9, 8));
        dump.heap_segment(
            TAG_HEAP_DUMP_SEGMENT,
            &[info, instance_dump(8, 1, 2, &[0u8; 8])],
        );
        let summary = parse(&dump.bytes).unwrap();
        assert_eq!(summary.total_instances, 1);
    }

    #[test]
    fn empty_heap_segment_and_empty_unknown_record_are_fine() {
        let mut dump = Dump::new(4);
        dump.heap_segment(TAG_HEAP_DUMP_SEGMENT, &[]);
        dump.record(0xEE, &[]);
        let summary = parse(&dump.bytes).unwrap();
        assert_eq!(summary.total_instances, 0);
        assert_eq!(summary.total_shallow_bytes, 0);
    }

    #[test]
    fn invalid_utf8_in_the_string_table_is_lossy_not_fatal() {
        let mut dump = Dump::new(4);
        dump.record(TAG_UTF8, &[0, 0, 0, 1, 0xFF, 0xFE]);
        dump.load_class(7, 1);
        dump.heap_segment(TAG_HEAP_DUMP_SEGMENT, &[instance_dump(4, 50, 7, &[0u8; 4])]);
        let summary = parse(&dump.bytes).unwrap();
        assert_eq!(summary.total_instances, 1);
        assert_eq!(summary.classes.len(), 1);
        assert!(summary.classes[0].class_name.contains('\u{FFFD}'));
    }

    #[test]
    fn absurd_counts_and_lengths_are_errors_not_panics() {
        // Object array claiming u32::MAX elements: the skip must fail cleanly.
        let mut dump = Dump::new(8);
        let mut subrecord = vec![SUB_OBJECT_ARRAY_DUMP];
        subrecord.extend_from_slice(&id_bytes(1, 8));
        subrecord.extend_from_slice(&0u32.to_be_bytes());
        subrecord.extend_from_slice(&u32::MAX.to_be_bytes());
        subrecord.extend_from_slice(&id_bytes(2, 8));
        dump.heap_segment(TAG_HEAP_DUMP_SEGMENT, &[subrecord]);
        assert!(parse(&dump.bytes).is_err());

        // Primitive array claiming u32::MAX longs.
        let mut dump = Dump::new(4);
        let mut subrecord = vec![SUB_PRIMITIVE_ARRAY_DUMP];
        subrecord.extend_from_slice(&id_bytes(1, 4));
        subrecord.extend_from_slice(&0u32.to_be_bytes());
        subrecord.extend_from_slice(&u32::MAX.to_be_bytes());
        subrecord.push(11); // long
        dump.heap_segment(TAG_HEAP_DUMP_SEGMENT, &[subrecord]);
        assert!(parse(&dump.bytes).is_err());

        // Instance dump claiming u32::MAX field bytes.
        let mut dump = Dump::new(4);
        let mut subrecord = vec![SUB_INSTANCE_DUMP];
        subrecord.extend_from_slice(&id_bytes(1, 4));
        subrecord.extend_from_slice(&0u32.to_be_bytes());
        subrecord.extend_from_slice(&id_bytes(2, 4));
        subrecord.extend_from_slice(&u32::MAX.to_be_bytes());
        dump.heap_segment(TAG_HEAP_DUMP_SEGMENT, &[subrecord]);
        assert!(parse(&dump.bytes).is_err());

        // Class dump claiming u16::MAX constant-pool, static and instance
        // fields with an empty body after the fixed fields.
        let mut dump = Dump::new(4);
        let mut subrecord = vec![SUB_CLASS_DUMP];
        subrecord.extend_from_slice(&id_bytes(1, 4));
        subrecord.extend_from_slice(&0u32.to_be_bytes());
        for _ in 0..6 {
            subrecord.extend_from_slice(&id_bytes(0, 4));
        }
        subrecord.extend_from_slice(&0u32.to_be_bytes()); // instance size
        subrecord.extend_from_slice(&u16::MAX.to_be_bytes()); // constant pool
        dump.heap_segment(TAG_HEAP_DUMP_SEGMENT, &[subrecord]);
        assert!(parse(&dump.bytes).is_err());
    }

    #[test]
    fn record_length_to_the_last_byte_is_accepted() {
        let mut dump = Dump::new(4);
        dump.record(0xEE, &[1, 2, 3, 4]);
        assert!(parse(&dump.bytes).is_ok());
        // One byte more declared than present must fail.
        let mut truncated = dump.bytes.clone();
        let length_offset = truncated.len() - 4 - 4; // header: tag, u4 time, u4 length
        truncated[length_offset..length_offset + 4].copy_from_slice(&5u32.to_be_bytes());
        assert!(parse(&truncated).is_err());
    }

    /// Every HPROF basic type must be skipped with its spec size. A class dump
    /// carrying one constant of each type is followed by an instance record:
    /// a wrong size misaligns the stream and loses the instance.
    #[test]
    fn every_value_type_has_the_spec_size() {
        for id_size in [4usize, 8] {
            let types: [(u8, usize); 9] = [
                (2, id_size), // object
                (4, 1),       // boolean
                (5, 2),       // char
                (6, 4),       // float
                (7, 8),       // double
                (8, 1),       // byte
                (9, 2),       // short
                (10, 4),      // int
                (11, 8),      // long
            ];
            let mut class = vec![SUB_CLASS_DUMP];
            class.extend_from_slice(&id_bytes(1, id_size));
            class.extend_from_slice(&0u32.to_be_bytes());
            for _ in 0..6 {
                class.extend_from_slice(&id_bytes(0, id_size));
            }
            class.extend_from_slice(&0u32.to_be_bytes()); // instance size
            class.extend_from_slice(&(types.len() as u16).to_be_bytes());
            for (index, (type_code, size)) in types.iter().enumerate() {
                class.extend_from_slice(&(index as u16).to_be_bytes());
                class.push(*type_code);
                class.extend(std::iter::repeat_n(0xABu8, *size));
            }
            class.extend_from_slice(&(types.len() as u16).to_be_bytes());
            for (index, (type_code, size)) in types.iter().enumerate() {
                class.extend_from_slice(&id_bytes(index as u64, id_size));
                class.push(*type_code);
                class.extend(std::iter::repeat_n(0xCDu8, *size));
            }
            class.extend_from_slice(&0u16.to_be_bytes()); // instance fields

            let mut dump = Dump::new(id_size);
            dump.heap_segment(
                TAG_HEAP_DUMP_SEGMENT,
                &[class, instance_dump(id_size, 9, 1, &[0u8; 4])],
            );
            let summary = parse(&dump.bytes)
                .unwrap_or_else(|error| panic!("value types with {id_size}-byte ids: {error}"));
            assert_eq!(summary.total_instances, 1, "{id_size}-byte ids");
        }
    }

    #[test]
    fn unknown_value_type_is_an_error() {
        let mut dump = Dump::new(4);
        let mut class = vec![SUB_CLASS_DUMP];
        class.extend_from_slice(&id_bytes(1, 4));
        class.extend_from_slice(&0u32.to_be_bytes());
        for _ in 0..6 {
            class.extend_from_slice(&id_bytes(0, 4));
        }
        class.extend_from_slice(&0u32.to_be_bytes());
        class.extend_from_slice(&1u16.to_be_bytes()); // one constant
        class.extend_from_slice(&0u16.to_be_bytes());
        class.push(3); // not a valid basic type
        dump.heap_segment(TAG_HEAP_DUMP_SEGMENT, &[class]);
        assert!(parse(&dump.bytes).is_err());
    }

    #[test]
    fn load_class_before_its_name_is_resolved_later() {
        let mut dump = Dump::new(4);
        dump.load_class(100, 1);
        dump.utf8(1, "Late.Name");
        dump.heap_segment(
            TAG_HEAP_DUMP_SEGMENT,
            &[instance_dump(4, 5, 100, &[0u8; 4])],
        );
        let summary = parse(&dump.bytes).unwrap();
        assert_eq!(summary.classes.len(), 1);
        assert_eq!(summary.classes[0].class_name, "Late.Name");
    }

    /// Deterministic linear congruential generator, so the fuzz test replays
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
    fn fuzz_mutated_heap_dumps_never_panic() {
        for id_size in [4usize, 8] {
            let mut sample = Dump::new(id_size);
            sample.utf8(1, "com.example.Fuzz");
            sample.utf8(2, "java.lang.Object");
            sample.load_class(100, 1);
            sample.load_class(200, 2);
            let mut info = vec![SUB_HEAP_DUMP_INFO];
            info.extend_from_slice(&1u32.to_be_bytes());
            info.extend_from_slice(&id_bytes(1, id_size));
            sample.heap_segment(
                TAG_HEAP_DUMP_SEGMENT,
                &[
                    class_dump(id_size, 100, 200),
                    instance_dump(id_size, 1000, 100, &[0u8; 12]),
                    object_array_dump(id_size, 1001, 200, 3),
                    primitive_array_dump(id_size, 1002, 10, 4),
                    info,
                    root_subrecord(SUB_ROOT_THREAD_OBJECT, id_size),
                ],
            );
            let mut rng = Lcg::new(0x00C0_FFEE ^ id_size as u64);
            for _ in 0..3000 {
                let rounds = 1 + rng.below(8);
                let mutated = mutate(&sample.bytes, &mut rng, rounds);
                // Any Err or partial summary is fine; a panic is the bug.
                let _ = parse(&mutated);
            }
        }
    }
}
