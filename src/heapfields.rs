//! Heap instance field inspection.
//!
//! An offline heap dump lists live objects as `id class field=value ...`, e.g.
//! `123 com.app.Foo count=42 name="hi"`. Reading a known primitive field out of
//! that text answers the common "what is this object's value?" question without
//! attaching a debugger to a running process.
//!
//! It is deliberately standalone: only `std` is used, so the file also compiles
//! as its own crate root, and nothing here may panic on user input - malformed
//! lines and tokens are skipped rather than guessed at.

/// One heap instance: stable id, class name and its fields as raw text pairs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    pub id: u64,
    pub class: String,
    pub fields: Vec<(String, String)>,
}

/// Parse `id class field=value ...` lines, instances sorted by id.
///
/// Fields are sorted by name and values keep their original quoting, so callers
/// can tell `name="hi"` from `name=hi` and decide how to interpret either.
/// Lines whose first token is not an id or that have no class are ignored.
pub fn parse(text: &str) -> Vec<Instance> {
    let mut instances = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = tokens(line).into_iter();
        let Some(id) = parts.next().and_then(|token| token.parse::<u64>().ok()) else {
            continue;
        };
        let Some(class) = parts.next() else {
            continue;
        };
        let mut fields = Vec::new();
        for part in parts {
            // A token without `=` is not a field; dropping it keeps the rest of
            // the line readable instead of failing the whole instance.
            let Some((name, value)) = part.split_once('=') else {
                continue;
            };
            if !name.is_empty() {
                fields.push((name.to_string(), value.to_string()));
            }
        }
        // Sorted here so field lookup and later views never re-sort, and so the
        // order in the dump does not leak into output.
        fields.sort_by(|left, right| left.0.cmp(&right.0));
        instances.push(Instance {
            id,
            class,
            fields,
        });
    }
    // Ids are the primary key used for every lookup below.
    instances.sort_by_key(|instance| instance.id);
    instances
}

/// Value of field `name` on instance `id`, if both exist.
pub fn field<'a>(instances: &'a [Instance], id: u64, name: &str) -> Option<&'a str> {
    let instance = instances.iter().find(|instance| instance.id == id)?;
    instance
        .fields
        .iter()
        .find(|(field, _)| field == name)
        .map(|(_, value)| value.as_str())
}

/// Parse a field value as an integer, accepting decimal or `0x` hex.
///
/// Surrounding quotes are trimmed first because heap dumps keep String values
/// quoted; `"42"` and `42` mean the same primitive.
pub fn as_int(value: &str) -> Option<i64> {
    let value = value.trim().trim_matches('"');
    match value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        Some(hex) => i64::from_str_radix(hex, 16).ok(),
        None => value.parse().ok(),
    }
}

/// Class name of instance `id`, if it was dumped.
pub fn class_of<'a>(instances: &'a [Instance], id: u64) -> Option<&'a str> {
    instances
        .iter()
        .find(|instance| instance.id == id)
        .map(|instance| instance.class.as_str())
}

/// One-line count for the heap list, e.g. `3 instance(s), 7 field(s)`.
pub fn summary(instances: &[Instance]) -> String {
    let fields: usize = instances.iter().map(|instance| instance.fields.len()).sum();
    format!("{} instance(s), {} field(s)", instances.len(), fields)
}

/// Split a line on whitespace while keeping quoted sections together.
///
/// Quotes are retained in the token: only `as_int` decides to strip them, and a
/// value such as `"hello world"` must stay one field instead of two.
fn tokens(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for ch in line.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                current.push(ch);
            }
            ch if ch.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            ch => current.push(ch),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Instance> {
        parse(
            "123 com.app.Foo count=42 name=\"hi\"\n\
             7 com.app.Bar size=0x1f\n",
        )
    }

    #[test]
    fn parse_two_sorted() {
        let instances = parse("123 com.app.Foo count=42\n7 com.app.Bar size=8\n");
        let ids: Vec<u64> = instances.iter().map(|instance| instance.id).collect();
        assert_eq!(ids, vec![7, 123]);
        assert_eq!(instances[0].class, "com.app.Bar");
        assert_eq!(instances[1].class, "com.app.Foo");
    }

    #[test]
    fn fields_sorted() {
        let instances = parse("1 com.app.Foo z=1 a=2 m=3");
        let names: Vec<&str> = instances[0]
            .fields
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(names, vec!["a", "m", "z"]);
    }

    #[test]
    fn quoted_value_with_space_stays_one_field() {
        let instances = parse("1 com.app.Foo msg=\"hello world\" count=2");
        assert_eq!(field(&instances, 1, "msg"), Some("\"hello world\""));
        assert_eq!(field(&instances, 1, "count"), Some("2"));
    }

    #[test]
    fn field_found_and_missing() {
        let instances = sample();
        assert_eq!(field(&instances, 123, "count"), Some("42"));
        assert_eq!(field(&instances, 123, "missing"), None);
        assert_eq!(field(&instances, 999, "count"), None);
    }

    #[test]
    fn as_int_decimal_and_hex() {
        assert_eq!(as_int("42"), Some(42));
        assert_eq!(as_int("\"42\""), Some(42));
        assert_eq!(as_int("-7"), Some(-7));
        assert_eq!(as_int("0x1f"), Some(31));
        assert_eq!(as_int("0X1F"), Some(31));
    }

    #[test]
    fn as_int_bad() {
        assert_eq!(as_int("hi"), None);
        assert_eq!(as_int("0xzz"), None);
        assert_eq!(as_int(""), None);
    }

    #[test]
    fn class_of_lookup() {
        let instances = sample();
        assert_eq!(class_of(&instances, 7), Some("com.app.Bar"));
        assert_eq!(class_of(&instances, 123), Some("com.app.Foo"));
        assert_eq!(class_of(&instances, 999), None);
    }

    #[test]
    fn summary_counts() {
        assert_eq!(summary(&sample()), "2 instance(s), 3 field(s)");
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert_eq!(field(&[], 1, "x"), None);
        assert_eq!(class_of(&[], 1), None);
        assert_eq!(summary(&[]), "0 instance(s), 0 field(s)");
    }

    #[test]
    fn malformed_lines_skipped() {
        // No id, no class, and a stray token: only the valid instance survives.
        let instances = parse("not-an-id com.app.Foo x=1\n5\n5 com.app.Bar x=1 stray y=2");
        assert_eq!(instances.len(), 1);
        assert_eq!(instances[0].id, 5);
        assert_eq!(instances[0].class, "com.app.Bar");
        assert_eq!(instances[0].fields.len(), 2);
    }
}
