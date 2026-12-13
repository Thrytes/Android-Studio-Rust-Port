//! Automotive vehicle property simulation (RS-563).
//!
//! The emulator's car service exposes vehicle properties as numeric ids with
//! a symbolic name and a current value. The simulator parses that list,
//! changes one property, and reports which Car API callback fires for it.
//!
//! Everything is std only, so the file compiles as its own crate root.

/// One vehicle property with its id, symbolic name and current value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prop {
    pub id: u32,
    pub name: String,
    pub value: String,
}

/// Parse the property list printed by the car service.
///
/// One property per line: `0x11400400 HVAC_TEMPERATURE value=22`. Blank lines
/// and `#` comments are skipped; a line without a valid id or name is dropped
/// rather than producing a half property. `value=` may be omitted (empty
/// value) and may contain spaces.
pub fn parse(text: &str) -> Vec<Prop> {
    let mut props = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(split) = line.find(char::is_whitespace) else {
            continue;
        };
        let Some(id) = parse_id(&line[..split]) else {
            continue;
        };
        let rest = line[split..].trim();
        let (name, value) = match rest.find("value=") {
            Some(at) => (rest[..at].trim(), rest[at + "value=".len()..].trim()),
            None => match rest.split_once('=') {
                Some((name, value)) => (name.trim(), value.trim()),
                None => (rest, ""),
            },
        };
        if name.is_empty() {
            continue;
        }
        props.push(Prop {
            id,
            name: name.to_string(),
            value: value.to_string(),
        });
    }
    props
}

/// Change the value of every property with `id`, preserving order.
///
/// The input slice is left untouched; an id that is not present returns the
/// list unchanged, which is what the simulator shows for an unsupported
/// property instead of inventing a name for it.
pub fn set(props: &[Prop], id: u32, value: &str) -> Vec<Prop> {
    props
        .iter()
        .map(|prop| {
            if prop.id == id {
                Prop {
                    value: value.to_string(),
                    ..prop.clone()
                }
            } else {
                prop.clone()
            }
        })
        .collect()
}

/// The Car API callback that receives a change for `name`.
///
/// The car service funnels every property update through the single
/// `onPropertyEventChange` callback, so supported properties share it. An
/// unknown name has no callback and returns an empty string.
pub fn callback(name: &str) -> String {
    if supported(name) {
        "onPropertyEventChange".to_string()
    } else {
        String::new()
    }
}

/// One-line list of the current property values.
pub fn summary(props: &[Prop]) -> String {
    if props.is_empty() {
        return "no vehicle properties".to_string();
    }
    let values: Vec<String> = props
        .iter()
        .map(|prop| format!("{}={}", prop.name, prop.value))
        .collect();
    let plural = if props.len() == 1 { "y" } else { "ies" };
    format!("{} propert{plural}: {}", props.len(), values.join(", "))
}

/// Whether the simulator knows how to inject this property.
fn supported(name: &str) -> bool {
    matches!(
        name,
        "HVAC_TEMPERATURE"
            | "HVAC_FAN_SPEED"
            | "GEAR_SELECTION"
            | "PERF_VEHICLE_SPEED"
            | "FUEL_LEVEL"
            | "EV_BATTERY_LEVEL"
    )
}

/// Parse a decimal id or a `0x`-prefixed hex id.
fn parse_id(text: &str) -> Option<u32> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).ok()
    } else if !text.is_empty() && text.chars().all(|character| character.is_ascii_digit()) {
        text.parse().ok()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_reads_id_name_and_value() {
        let props = parse(
            "# car service\n\
             0x11400400 HVAC_TEMPERATURE value=22\n\
             0x11400401 HVAC_FAN_SPEED value=3\n\
             \n\
             0x11400404 GEAR_SELECTION value=P\n",
        );
        assert_eq!(props.len(), 3);
        assert_eq!(
            props[0],
            Prop {
                id: 0x1140_0400,
                name: "HVAC_TEMPERATURE".to_string(),
                value: "22".to_string(),
            }
        );
        assert_eq!(props[2].name, "GEAR_SELECTION");
        assert_eq!(props[2].value, "P");
    }

    #[test]
    fn parse_accepts_spaces_in_values_and_plain_equals() {
        let props = parse("0x1 PERF_VEHICLE_SPEED value=12 km/h\n0x2 FUEL_LEVEL=42\n");
        assert_eq!(props[0].value, "12 km/h");
        assert_eq!(props[1].name, "FUEL_LEVEL");
        assert_eq!(props[1].value, "42");
    }

    #[test]
    fn parse_accepts_decimal_ids() {
        let props = parse("305419896 SPEED value=1\n");
        assert_eq!(props[0].id, 305_419_896);
    }

    #[test]
    fn parse_skips_broken_lines() {
        let props = parse(
            "not-an-id HVAC_TEMPERATURE value=1\n\
             0x3\n\
             0x4 value=2\n\
             0x5 HVAC_TEMPERATURE\n",
        );
        assert_eq!(props.len(), 1);
        assert_eq!(props[0].name, "HVAC_TEMPERATURE");
        assert_eq!(props[0].value, "");
    }

    #[test]
    fn set_changes_only_the_matching_property() {
        let props = parse("0x1 A value=1\n0x2 B value=2\n");
        let changed = set(&props, 0x1, "9");
        assert_eq!(changed[0].value, "9");
        assert_eq!(changed[1].value, "2");
        // The input is not mutated.
        assert_eq!(props[0].value, "1");
    }

    #[test]
    fn set_of_an_unknown_id_is_a_no_op() {
        let props = parse("0x1 A value=1\n");
        assert_eq!(set(&props, 0x99, "9"), props);
    }

    #[test]
    fn callback_matches_supported_properties_only() {
        assert_eq!(callback("HVAC_TEMPERATURE"), "onPropertyEventChange");
        assert_eq!(callback("GEAR_SELECTION"), "onPropertyEventChange");
        assert!(callback("NOT_A_PROPERTY").is_empty());
    }

    #[test]
    fn summary_lists_values_with_correct_plural() {
        assert_eq!(summary(&[]), "no vehicle properties");
        assert_eq!(
            summary(&parse("0x1 HVAC_TEMPERATURE value=22\n")),
            "1 property: HVAC_TEMPERATURE=22"
        );
        assert_eq!(
            summary(&parse("0x1 A value=1\n0x2 B value=2\n")),
            "2 properties: A=1, B=2"
        );
    }

    #[test]
    fn change_then_callback_observes_the_new_value() {
        let props = parse("0x11400400 HVAC_TEMPERATURE value=22\n");
        let changed = set(&props, 0x1140_0400, "26");
        assert_eq!(changed[0].value, "26");
        assert_eq!(callback(&changed[0].name), "onPropertyEventChange");
    }
}
