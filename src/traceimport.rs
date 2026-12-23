//! Import a saved capture without reconnecting the device.
//!
//! A capture pulled earlier is just bytes on disk, so this module decides
//! which viewer can open it and describes it for the import dialog. Content
//! wins: the file extension is only a hint, honoured when the bytes agree
//! with it. A renamed `.perfetto-trace` holding plain text is therefore
//! rejected instead of opening an empty trace.

/// One supported saved capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
    /// Where the capture came from, as the caller named it.
    pub path: String,
    /// Detected format: `perfetto`, `systrace`, `json` or `zip`.
    pub format: String,
    /// Size of the capture in bytes.
    pub size: u64,
}

/// Magic bytes shared by every zip container (local file header).
const ZIP_MAGIC: &[u8] = b"PK\x03\x04";

/// First byte of a Perfetto `Trace` message: field 1 (`packet`), wire type 2.
const PERFETTO_FIELD: u8 = 0x0a;

/// Marker the atrace/systrace writer embeds in text traces.
const SYSTRACE_MARKER: &str = "tracing_mark_write";

/// Header that opens a classic systrace text capture.
const SYSTRACE_HEADER: &str = "# tracer:";

/// Whether `bytes` starts like a Perfetto trace.
///
/// A Perfetto trace begins with `Trace.packet` (key `0x0a`) followed by the
/// packet length as a varint. A zero length would mean an empty packet, which
/// a real writer never emits first, so it is treated as implausible.
pub fn is_perfetto(bytes: &[u8]) -> bool {
    bytes.len() >= 2 && bytes[0] == PERFETTO_FIELD && bytes[1] != 0
}

/// Extension a caller would normally see for a detected `format`.
pub fn extension(format: &str) -> &'static str {
    match format {
        "perfetto" => "perfetto-trace",
        "systrace" => "systrace",
        "json" => "json",
        "zip" => "zip",
        // Only detect_format's outputs are expected here; unknown names have
        // no registered extension.
        _ => "",
    }
}

/// Format suggested by `name`'s extension, if any.
fn extension_hint(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".perfetto-trace")
        || lower.ends_with(".perfetto")
        || lower.ends_with(".pftrace")
    {
        Some("perfetto")
    } else if lower.ends_with(".systrace") {
        Some("systrace")
    } else if lower.ends_with(".json") {
        Some("json")
    } else if lower.ends_with(".zip") {
        Some("zip")
    } else {
        None
    }
}

/// Whether `bytes` is a systrace-style text capture.
fn looks_like_systrace(bytes: &[u8]) -> bool {
    // Systrace is text; refusing invalid UTF-8 avoids matching the marker
    // inside binary trace payloads by accident.
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    text.starts_with(SYSTRACE_HEADER) || text.contains(SYSTRACE_MARKER)
}

/// Whether `bytes` is a JSON trace export.
fn looks_like_json(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    // Chrome/Perfetto JSON exports wrap their events in a top-level object.
    text.trim_start().starts_with('{') && text.contains("traceEvents")
}

/// Detect the capture format from its name and content.
///
/// The extension is consulted first, but only when the content agrees with
/// it; otherwise the content signatures decide. This keeps a mislabelled
/// file from being opened by the wrong viewer while still letting the name
/// break ties (a Perfetto trace may embed the atrace marker as a string).
pub fn detect_format(name: &str, bytes: &[u8]) -> Option<&'static str> {
    let perfetto = is_perfetto(bytes);
    let systrace = looks_like_systrace(bytes);
    let json = looks_like_json(bytes);
    let zip = bytes.starts_with(ZIP_MAGIC);

    if let Some(hint) = extension_hint(name) {
        let agrees = match hint {
            "perfetto" => perfetto,
            "systrace" => systrace,
            "json" => json,
            "zip" => zip,
            _ => false,
        };
        if agrees {
            return Some(hint);
        }
    }

    if zip {
        Some("zip")
    } else if perfetto {
        Some("perfetto")
    } else if systrace {
        Some("systrace")
    } else if json {
        Some("json")
    } else {
        None
    }
}

/// Import a saved capture, describing it for the viewer.
pub fn import(name: &str, bytes: &[u8]) -> Result<Capture, String> {
    let format =
        detect_format(name, bytes).ok_or_else(|| "unsupported capture format".to_string())?;
    Ok(Capture {
        path: name.to_string(),
        format: format.to_string(),
        size: bytes.len() as u64,
    })
}

/// Human-readable size, decimal units, one decimal for anything above bytes.
fn human_size(size: u64) -> String {
    const KB: f64 = 1_000.0;
    const MB: f64 = 1_000_000.0;
    const GB: f64 = 1_000_000_000.0;

    let n = size as f64;
    if n < KB {
        format!("{size} B")
    } else if n < MB {
        format!("{:.1} KB", n / KB)
    } else if n < GB {
        format!("{:.1} MB", n / MB)
    } else {
        format!("{:.1} GB", n / GB)
    }
}

/// One-line description, e.g. `capture.perfetto-trace: perfetto, 1.2 MB`.
pub fn summary(capture: &Capture) -> String {
    format!(
        "{}: {}, {}",
        capture.path,
        capture.format,
        human_size(capture.size)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal Perfetto prefix: `Trace.packet` (field 1, 5 bytes) holding a
    /// timestamp field. Enough for the signature check.
    const PERFETTO: &[u8] = &[0x0a, 0x05, 0x08, 0x01, 0x12, 0x01, 0x00];

    #[test]
    fn detects_perfetto_by_bytes() {
        assert_eq!(detect_format("capture", PERFETTO), Some("perfetto"));
    }

    #[test]
    fn detects_perfetto_by_name_and_bytes() {
        assert_eq!(
            detect_format("capture.perfetto-trace", PERFETTO),
            Some("perfetto")
        );
    }

    #[test]
    fn detects_systrace_text() {
        let text = b"# tracer: nop\n           <idle>-0 [001] ... 1.000: sched_switch\n";
        assert_eq!(detect_format("capture.systrace", text), Some("systrace"));
    }

    #[test]
    fn detects_systrace_by_marker() {
        let text = b"B|123|tracing_mark_write|Hello\n";
        assert_eq!(detect_format("capture", text), Some("systrace"));
    }

    #[test]
    fn detects_json_trace() {
        let text = br#"{"traceEvents":[{"name":"slice"}]}"#;
        assert_eq!(detect_format("trace.json", text), Some("json"));
    }

    #[test]
    fn detects_zip() {
        assert_eq!(detect_format("capture.zip", b"PK\x03\x04rest"), Some("zip"));
    }

    #[test]
    fn extension_alone_is_not_enough() {
        // A Perfetto name over plain text must not open as a trace.
        assert_eq!(detect_format("capture.perfetto-trace", b"plain text"), None);
    }

    #[test]
    fn is_perfetto_accepts_trace_prefix() {
        assert!(is_perfetto(PERFETTO));
    }

    #[test]
    fn is_perfetto_rejects_other_bytes() {
        assert!(!is_perfetto(b"hello"));
        assert!(!is_perfetto(&[0x0a]));
        assert!(!is_perfetto(&[0x0a, 0x00]));
    }

    #[test]
    fn import_describes_capture() {
        let capture = import("capture.perfetto-trace", PERFETTO).unwrap();
        assert_eq!(
            capture,
            Capture {
                path: "capture.perfetto-trace".to_string(),
                format: "perfetto".to_string(),
                size: PERFETTO.len() as u64,
            }
        );
    }

    #[test]
    fn import_rejects_unsupported_capture() {
        assert_eq!(
            import("notes.txt", b"hello"),
            Err("unsupported capture format".to_string())
        );
    }

    #[test]
    fn extension_maps_formats() {
        assert_eq!(extension("perfetto"), "perfetto-trace");
        assert_eq!(extension("systrace"), "systrace");
        assert_eq!(extension("json"), "json");
        assert_eq!(extension("zip"), "zip");
    }

    #[test]
    fn summary_is_one_line() {
        let capture = Capture {
            path: "capture.perfetto-trace".to_string(),
            format: "perfetto".to_string(),
            size: 1_200_000,
        };
        assert_eq!(
            summary(&capture),
            "capture.perfetto-trace: perfetto, 1.2 MB"
        );
    }
}
