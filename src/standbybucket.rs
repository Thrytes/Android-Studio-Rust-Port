//! App standby buckets: place a package in a bucket and read the value back.
//!
//! Android exposes standby buckets through `am set-standby-bucket` and
//! `am get-standby-bucket`. The device may clamp or ignore a requested bucket,
//! so the helpers here keep the requested and observed values separate.

/// Bucket name/value pairs, lowest priority first.
///
/// One table feeds both `bucket_name` and the `bucket=<name>` parser so the
/// two directions cannot drift apart.
static NAMED_BUCKETS: [(&str, u32); 6] = [
    ("active", 10),
    ("working_set", 20),
    ("frequent", 30),
    ("rare", 40),
    ("restricted", 45),
    ("never", 50),
];

/// First bucket line in `text`, as `(package, bucket value)`.
///
/// Accepts the numeric `10:com.app` form printed by `dumpsys` and the named
/// `bucket=active com.app` form. The first matching line wins because later
/// lines usually repeat the same package.
pub fn parse(text: &str) -> Option<(String, u32)> {
    for line in text.lines() {
        let line = line.trim();
        if let Some(found) = parse_numeric(line) {
            return Some(found);
        }
        if let Some(found) = parse_named(line) {
            return Some(found);
        }
    }
    None
}

/// `10:com.app` form.
fn parse_numeric(line: &str) -> Option<(String, u32)> {
    let (value, package) = line.split_once(':')?;
    let bucket = value.trim().parse::<u32>().ok()?;
    let package = package.trim();
    // An empty package would be useless to the adb commands downstream.
    if package.is_empty() {
        return None;
    }
    Some((package.to_string(), bucket))
}

/// `bucket=active com.app` form.
fn parse_named(line: &str) -> Option<(String, u32)> {
    let rest = line.strip_prefix("bucket=")?;
    let (name, package) = rest.split_once(char::is_whitespace)?;
    let bucket = bucket_value(name)?;
    let package = package.trim();
    if package.is_empty() {
        return None;
    }
    Some((package.to_string(), bucket))
}

/// Human-readable name for a bucket value; `"unknown"` for unmapped values.
pub fn bucket_name(value: u32) -> &'static str {
    NAMED_BUCKETS
        .iter()
        .find(|(_, bucket)| *bucket == value)
        .map(|(name, _)| *name)
        .unwrap_or("unknown")
}

/// Inverse of `bucket_name`, used when parsing the named output form.
fn bucket_value(name: &str) -> Option<u32> {
    NAMED_BUCKETS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, bucket)| *bucket)
}

/// adb command that requests `bucket` for `package` on `serial`.
pub fn set_command(serial: &str, package: &str, bucket: u32) -> String {
    format!("adb -s {serial} shell am set-standby-bucket {package} {bucket}")
}

/// adb command that prints the current bucket for `package` on `serial`.
pub fn get_command(serial: &str, package: &str) -> String {
    format!("adb -s {serial} shell am get-standby-bucket {package}")
}

/// Whether the device read back the bucket that was requested.
///
/// A mismatch means the platform clamped or ignored the request, so callers
/// should report the observed value instead of assuming the write succeeded.
pub fn observed(requested: u32, read_back: u32) -> bool {
    requested == read_back
}

/// Every named bucket, lowest priority first, for a picker.
pub fn bucket_choices() -> Vec<(&'static str, u32)> {
    NAMED_BUCKETS.to_vec()
}

/// Commands that request `bucket` and then read it back.
///
/// The read-back is part of the same plan because the platform may clamp the
/// request; the caller must compare instead of trusting the write.
pub fn apply_commands(serial: &str, package: &str, bucket: u32) -> Vec<String> {
    vec![
        set_command(serial, package, bucket),
        get_command(serial, package),
    ]
}

/// Outcome of a read-back, naming both values when they differ.
pub fn outcome(requested: u32, read_back_text: &str) -> String {
    match parse(read_back_text) {
        Some((package, observed)) if observed == requested => {
            format!("{package}: {}", summary(observed))
        }
        Some((package, observed)) => format!(
            "{package}: requested {}, observed {}",
            summary(requested),
            summary(observed)
        ),
        None => "No bucket line in the device output.".to_string(),
    }
}

/// One-line report such as `bucket 20 (working_set)`.
pub fn summary(bucket: u32) -> String {
    format!("bucket {bucket} ({})", bucket_name(bucket))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_numeric_form() {
        assert_eq!(parse("10:com.app"), Some(("com.app".to_string(), 10)));
    }

    #[test]
    fn parses_named_form() {
        assert_eq!(
            parse("bucket=active com.app"),
            Some(("com.app".to_string(), 10))
        );
    }

    #[test]
    fn parse_takes_first_match() {
        assert_eq!(
            parse("bucket=rare com.first\n10:com.second"),
            Some(("com.first".to_string(), 40))
        );
    }

    #[test]
    fn parse_returns_none_without_bucket_line() {
        assert_eq!(parse("Package com.app\nnothing here"), None);
    }

    #[test]
    fn parse_empty_text_is_none() {
        assert_eq!(parse(""), None);
    }

    #[test]
    fn names_each_bucket() {
        assert_eq!(bucket_name(10), "active");
        assert_eq!(bucket_name(20), "working_set");
        assert_eq!(bucket_name(30), "frequent");
        assert_eq!(bucket_name(40), "rare");
        assert_eq!(bucket_name(45), "restricted");
        assert_eq!(bucket_name(50), "never");
        assert_eq!(bucket_name(99), "unknown");
    }

    #[test]
    fn builds_set_command() {
        assert_eq!(
            set_command("emulator-5554", "com.app", 20),
            "adb -s emulator-5554 shell am set-standby-bucket com.app 20"
        );
    }

    #[test]
    fn builds_get_command() {
        assert_eq!(
            get_command("emulator-5554", "com.app"),
            "adb -s emulator-5554 shell am get-standby-bucket com.app"
        );
    }

    #[test]
    fn observed_compares_requested_and_read_back() {
        assert!(observed(20, 20));
        assert!(!observed(20, 30));
    }

    #[test]
    fn summary_lists_value_and_name() {
        assert_eq!(summary(20), "bucket 20 (working_set)");
        assert_eq!(summary(99), "bucket 99 (unknown)");
    }

    #[test]
    fn bucket_choices_are_the_named_table() {
        let choices = bucket_choices();
        assert_eq!(choices.len(), 6);
        assert_eq!(choices[0], ("active", 10));
        assert_eq!(choices[5], ("never", 50));
    }

    #[test]
    fn apply_commands_set_then_get() {
        assert_eq!(
            apply_commands("emulator-5554", "com.app", 20),
            vec![
                "adb -s emulator-5554 shell am set-standby-bucket com.app 20",
                "adb -s emulator-5554 shell am get-standby-bucket com.app",
            ]
        );
    }

    #[test]
    fn outcome_reports_match_and_mismatch() {
        assert_eq!(
            outcome(20, "20:com.app"),
            "com.app: bucket 20 (working_set)"
        );
        assert_eq!(
            outcome(20, "30:com.app"),
            "com.app: requested bucket 20 (working_set), observed bucket 30 (frequent)"
        );
        assert_eq!(
            outcome(20, "nothing"),
            "No bucket line in the device output."
        );
    }
}
