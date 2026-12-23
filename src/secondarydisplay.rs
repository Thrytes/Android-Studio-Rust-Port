//! Secondary display simulation for the emulator.
//!
//! A device can expose more than one logical display: a phone screen plus an
//! external monitor, or a foldable's inner and outer panels. `dumpsys display`
//! reports them as plain text, and an activity is launched on one with
//! `am start --display <id>`. This module keeps that model as plain data so the
//! UI can attach, detach and launch without re-parsing text every time.
//!
//! Display id 0 is the primary display and is always attached: the system
//! cannot run without it, so detaching it is ignored rather than an error.

/// One logical display known to the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Display {
    pub id: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub attached: bool,
}

/// Parse `dumpsys display`-style lines into displays sorted by id.
///
/// Expected shape: `Display 2: name=Secondary, 1080x2400, state ON`. Fields
/// are read independently, so extra fields, a different order or missing
/// pieces do not drop the whole line. Unrelated lines are skipped.
pub fn parse(text: &str) -> Vec<Display> {
    let mut displays: Vec<Display> = text.lines().filter_map(parse_line).collect();
    sort_by_id(&mut displays);
    displays
}

fn parse_line(line: &str) -> Option<Display> {
    let rest = line.trim().strip_prefix("Display ")?;
    let (id, fields) = rest.split_once(':')?;
    let id: u32 = id.trim().parse().ok()?;

    let mut name = String::new();
    let mut width = 0;
    let mut height = 0;
    let mut attached = false;

    for field in fields.split(',') {
        let field = field.trim();
        if let Some(value) = field.strip_prefix("name=") {
            name = value.trim().to_string();
        } else if let Some(value) = field.strip_prefix("state") {
            // Both `state ON` and `state=ON` appear across Android versions.
            let value = value.trim_start_matches([' ', '=']);
            attached = value.eq_ignore_ascii_case("ON");
        } else if let Some((left, right)) = field.split_once('x') {
            // A size is only accepted when both sides are numbers; anything
            // else is some other `key:value` field and is ignored.
            if let (Ok(w), Ok(h)) = (left.trim().parse(), right.trim().parse()) {
                width = w;
                height = h;
            }
        }
    }

    // The primary display is the one the system boots on; its reported state
    // can lag behind, so it is attached regardless of what the line says.
    attached = attached || id == 0;

    Some(Display {
        id,
        name,
        width,
        height,
        attached,
    })
}

/// Add an attached display using the next free id.
///
/// Id 0 is reserved for the primary display, so ids start at 1. The first gap
/// is used rather than `max + 1`, keeping ids small after a detach-and-remove.
pub fn attach(displays: &[Display], name: &str, width: u32, height: u32) -> Vec<Display> {
    let mut id = 1;
    while displays.iter().any(|display| display.id == id) {
        id += 1;
    }

    let mut result = displays.to_vec();
    result.push(Display {
        id,
        name: name.to_string(),
        width,
        height,
        attached: true,
    });
    sort_by_id(&mut result);
    result
}

/// Mark display `id` detached. Unknown ids are ignored, and id 0 stays attached.
pub fn detach(displays: &[Display], id: u32) -> Vec<Display> {
    let mut result = displays.to_vec();
    for display in &mut result {
        if display.id == id && id != 0 {
            display.attached = false;
        }
    }
    sort_by_id(&mut result);
    result
}

/// The adb command that launches `activity` on one display of `serial`.
pub fn launch_command(serial: &str, display: u32, activity: &str) -> String {
    format!("adb -s {serial} shell am start --display {display} -n {activity}")
}

/// Check the invariants the rest of the display code relies on.
pub fn validate(displays: &[Display]) -> Result<(), String> {
    if displays.is_empty() {
        return Err("no displays".to_string());
    }

    let mut seen: Vec<u32> = Vec::new();
    for display in displays {
        if seen.contains(&display.id) {
            return Err(format!("duplicate display id {}", display.id));
        }
        seen.push(display.id);
    }

    match displays.iter().find(|display| display.id == 0) {
        Some(primary) if primary.attached => Ok(()),
        Some(_) => Err("primary display (id 0) must be attached".to_string()),
        None => Err("no primary display (id 0)".to_string()),
    }
}

/// One line for the status bar, e.g. `3 display(s), 2 attached`.
pub fn summary(displays: &[Display]) -> String {
    let attached = displays.iter().filter(|display| display.attached).count();
    format!("{} display(s), {} attached", displays.len(), attached)
}

/// Displays currently attached, in id order.
pub fn attached(displays: &[Display]) -> Vec<&Display> {
    displays.iter().filter(|display| display.attached).collect()
}

/// Check that `id` exists and is attached before launching on it.
pub fn launch_target(displays: &[Display], id: u32) -> Result<&Display, String> {
    displays
        .iter()
        .find(|display| display.id == id)
        .filter(|display| display.attached)
        .ok_or_else(|| format!("display {id} is not attached"))
}

/// One attach-launch-detach cycle on a secondary display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cycle {
    /// Display list with the new display attached.
    pub attached: Vec<Display>,
    /// Launch command for the fixture activity on the new id.
    pub launch: String,
    /// Display list after detaching it again.
    pub detached: Vec<Display>,
}

/// Build the whole cycle: attach, validate, launch, detach, validate again.
///
/// Both ends are validated so a malformed starting list is refused and a
/// detach can never leave the primary display detached.
pub fn cycle(
    displays: &[Display],
    serial: &str,
    activity: &str,
    name: &str,
    width: u32,
    height: u32,
) -> Result<Cycle, String> {
    let attached = attach(displays, name, width, height);
    validate(&attached)?;
    let id = attached
        .iter()
        .find(|display| display.name == name && display.attached)
        .map(|display| display.id)
        .ok_or_else(|| format!("display {name} was not attached"))?;
    launch_target(&attached, id)?;
    let launch = launch_command(serial, id, activity);
    let detached = detach(&attached, id);
    validate(&detached)?;
    Ok(Cycle {
        attached,
        launch,
        detached,
    })
}

fn sort_by_id(displays: &mut [Display]) {
    // Text output and attach order are not guaranteed; every caller compares
    // and displays these lists, so id order is the stable contract.
    displays.sort_by_key(|display| display.id);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(id: u32, attached: bool) -> Display {
        Display {
            id,
            name: format!("Display {id}"),
            width: 1080,
            height: 2400,
            attached,
        }
    }

    #[test]
    fn parse_two_sorted_by_id() {
        let text = "Display 2: name=Secondary, 1080x2400, state ON\n\
            Display 0: name=Primary, 1080x2400, state ON\n";
        let displays = parse(text);
        assert_eq!(displays.len(), 2);
        assert_eq!(displays[0].id, 0);
        assert_eq!(displays[0].name, "Primary");
        assert_eq!(displays[1].id, 2);
        assert_eq!(displays[1].name, "Secondary");
        assert_eq!(displays[1].width, 1080);
        assert_eq!(displays[1].height, 2400);
        assert!(displays[1].attached);
    }

    #[test]
    fn parse_primary_is_always_attached() {
        let displays = parse("Display 0: name=Primary, 1080x2400, state OFF\n");
        assert_eq!(displays.len(), 1);
        assert!(displays[0].attached);
    }

    #[test]
    fn attach_picks_next_free_id() {
        let displays = vec![display(0, true), display(2, true)];
        let with_third = attach(&displays, "Third", 800, 1280);
        assert_eq!(with_third.len(), 3);
        // Sorted by id, the new display lands between 0 and 2.
        assert_eq!(with_third[1].id, 1);
        assert_eq!(with_third[1].name, "Third");
        assert_eq!(with_third[1].width, 800);
        assert_eq!(with_third[1].height, 1280);
        assert!(with_third[1].attached);
    }

    #[test]
    fn detach_marks_display_detached() {
        let displays = vec![display(0, true), display(2, true)];
        let after = detach(&displays, 2);
        assert_eq!(after.len(), 2);
        assert!(after[0].attached);
        assert!(!after[1].attached);
        // The input is untouched: callers may keep the previous list for undo.
        assert!(displays[1].attached);
    }

    #[test]
    fn detach_primary_keeps_it_attached() {
        let displays = vec![display(0, true)];
        let after = detach(&displays, 0);
        assert!(after[0].attached);
    }

    #[test]
    fn launch_command_targets_display() {
        assert_eq!(
            launch_command("emulator-5554", 2, "com.example/.MainActivity"),
            "adb -s emulator-5554 shell am start --display 2 -n com.example/.MainActivity"
        );
    }

    #[test]
    fn validate_ok() {
        let displays = vec![display(0, true), display(1, false)];
        assert_eq!(validate(&displays), Ok(()));
    }

    #[test]
    fn validate_duplicate_id_err() {
        let displays = vec![display(0, true), display(1, true), display(1, true)];
        assert!(validate(&displays).is_err());
    }

    #[test]
    fn validate_no_primary_err() {
        let displays = vec![display(1, true)];
        assert!(validate(&displays).is_err());
    }

    #[test]
    fn summary_counts_attached() {
        let displays = vec![display(0, true), display(1, true), display(2, false)];
        assert_eq!(summary(&displays), "3 display(s), 2 attached");
        assert_eq!(summary(&[]), "0 display(s), 0 attached");
    }

    #[test]
    fn validate_empty_err() {
        assert!(validate(&[]).is_err());
    }

    #[test]
    fn attached_filters_detached() {
        let displays = vec![display(0, true), display(1, false), display(2, true)];
        let ids: Vec<u32> = attached(&displays)
            .iter()
            .map(|display| display.id)
            .collect();
        assert_eq!(ids, vec![0, 2]);
        assert!(attached(&[]).is_empty());
    }

    #[test]
    fn launch_target_requires_an_attached_display() {
        let displays = vec![display(0, true), display(2, false)];
        assert_eq!(launch_target(&displays, 0).map(|d| d.id), Ok(0));
        assert!(launch_target(&displays, 2)
            .unwrap_err()
            .contains("not attached"));
        assert!(launch_target(&displays, 9).is_err());
    }

    #[test]
    fn cycle_attaches_launches_and_detaches() {
        let displays = vec![display(0, true)];
        let cycle = cycle(
            &displays,
            "emulator-5554",
            "com.example/.MainActivity",
            "Second",
            800,
            480,
        )
        .unwrap();
        assert_eq!(cycle.attached.len(), 2);
        let second = cycle
            .attached
            .iter()
            .find(|display| display.id == 1)
            .unwrap();
        assert!(second.attached);
        assert_eq!((second.width, second.height), (800, 480));
        assert!(cycle.launch.contains("--display 1"));
        assert!(cycle.launch.contains("com.example/.MainActivity"));
        assert!(
            !cycle
                .detached
                .iter()
                .find(|display| display.id == 1)
                .unwrap()
                .attached
        );
        assert!(
            cycle
                .detached
                .iter()
                .find(|display| display.id == 0)
                .unwrap()
                .attached
        );
    }

    #[test]
    fn cycle_refuses_a_list_without_primary() {
        let displays = vec![display(1, true)];
        assert!(cycle(&displays, "serial", "a/.B", "Second", 1, 1).is_err());
    }
}
