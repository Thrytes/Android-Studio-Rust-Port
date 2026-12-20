//! Virtual sensor pose control for the emulator device controls (RS-564).
//!
//! Tilting the emulated device is a pose pair, pitch and roll in degrees, that
//! the Device Manager's virtual sensor panel shows and the arrow keys nudge.
//! The guest does not see angles: it sees the gravity vector expressed in
//! device coordinates, so this module derives that vector, the adb command
//! that injects it as an accelerometer sample, and the small bookkeeping
//! around a pose change.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Standard gravity in m/s^2, as the emulator's accelerometer reports it.
const G: f64 = 9.81;

/// Degrees one arrow-key press moves the pose.
const STEP: f32 = 5.0;

/// Pitch is physically limited to straight up or straight down.
const MAX_PITCH: f32 = 90.0;

/// Roll can go all the way over, but not past upside down.
const MAX_ROLL: f32 = 180.0;

/// Round to the three decimals the emulator's sensor line prints.
fn round3(value: f64) -> f64 {
    let rounded = (value * 1000.0).round() / 1000.0;
    // Collapse -0.0 so a flat pose prints `0` instead of `-0`.
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

/// Limit pitch to the range a real pose can take.
fn clamp_pitch(pitch: f32) -> f32 {
    pitch.clamp(-MAX_PITCH, MAX_PITCH)
}

/// Gravity vector `(x, y, z)` in device coordinates while tilted.
///
/// Angles are degrees. `pitch` rotates the top edge up or down around the
/// device's x axis and is clamped to `-90..=90`; `roll` rotates around the y
/// axis, with positive values tipping the right edge down. The vector is world
/// gravity rotated into the device frame, so a flat device reads
/// `(0, 0, 9.81)`, exactly what the guest's accelerometer reports.
pub fn gravity(pitch: f32, roll: f32) -> (f64, f64, f64) {
    let pitch = f64::from(clamp_pitch(pitch).to_radians());
    let roll = f64::from(roll.to_radians());
    let (sin_pitch, cos_pitch) = pitch.sin_cos();
    let (sin_roll, cos_roll) = roll.sin_cos();
    (
        round3(-G * sin_roll),
        round3(G * sin_pitch * cos_roll),
        round3(G * cos_pitch * cos_roll),
    )
}

/// Move the pose one arrow-key step.
///
/// `up`/`down` change pitch by five degrees, `left`/`right` change roll by
/// five, both stopping at the physical limits instead of wrapping. Anything
/// else leaves the pose alone so a stray key cannot move the device.
pub fn rotate(pitch: f32, roll: f32, delta: &str) -> (f32, f32) {
    match delta {
        "up" => ((pitch + STEP).clamp(-MAX_PITCH, MAX_PITCH), roll),
        "down" => ((pitch - STEP).clamp(-MAX_PITCH, MAX_PITCH), roll),
        "left" => (pitch, (roll - STEP).clamp(-MAX_ROLL, MAX_ROLL)),
        "right" => (pitch, (roll + STEP).clamp(-MAX_ROLL, MAX_ROLL)),
        _ => (pitch, roll),
    }
}

/// Length of a gravity vector, rounded like the components.
pub fn magnitude(vector: (f64, f64, f64)) -> f64 {
    let (x, y, z) = vector;
    round3((x * x + y * y + z * z).sqrt())
}

/// Read a `pitch=10 roll=5` pose line.
///
/// Tokens may appear in either order and a trailing comma is tolerated
/// because the text often comes from a log line or a pasted summary. A missing
/// or malformed field falls back to zero, which is the flat pose.
pub fn parse(text: &str) -> (f32, f32) {
    let mut pitch = 0.0;
    let mut roll = 0.0;
    for token in text.split_whitespace() {
        let token = token.trim_end_matches(',');
        if let Some(value) = token.strip_prefix("pitch=") {
            pitch = value.parse().unwrap_or(0.0);
        } else if let Some(value) = token.strip_prefix("roll=") {
            roll = value.parse().unwrap_or(0.0);
        }
    }
    (pitch, roll)
}

/// adb command that injects the pose as a virtual accelerometer sample.
///
/// The emulator sensor console takes the three components separated by
/// colons; they come from [`gravity`] so the guest sees the same vector the
/// pose preview draws.
pub fn command(serial: &str, pitch: f32, roll: f32) -> String {
    let (x, y, z) = gravity(pitch, roll);
    format!("adb -s {serial} emu sensor set acceleration {x:.3}:{y:.3}:{z:.3}")
}

/// Whether the pose moved enough to justify re-sending the sensor sample.
///
/// Poses are quantized (arrow steps or parsed decimals), so an exact compare
/// is right: any difference means the guest would compute a different vector.
pub fn tilt_changed(before: (f32, f32), after: (f32, f32)) -> bool {
    before != after
}

/// One tilting session: the pose and the sample it produces.
#[derive(Debug, Clone, PartialEq)]
pub struct Pose {
    pub pitch: f32,
    pub roll: f32,
}

impl Pose {
    /// A pose at the given angles (the vector clamps pitch when used).
    pub fn new(pitch: f32, roll: f32) -> Self {
        Self { pitch, roll }
    }

    /// Apply one arrow step. Returns whether the pose actually moved, i.e.
    /// whether the guest needs a new sensor sample.
    pub fn rotate(&mut self, delta: &str) -> bool {
        let (pitch, roll) = rotate(self.pitch, self.roll, delta);
        let changed = tilt_changed((self.pitch, self.roll), (pitch, roll));
        self.pitch = pitch;
        self.roll = roll;
        changed
    }

    pub fn gravity(&self) -> (f64, f64, f64) {
        gravity(self.pitch, self.roll)
    }

    pub fn command(&self, serial: &str) -> String {
        command(serial, self.pitch, self.roll)
    }

    pub fn summary(&self) -> String {
        summary(self.pitch, self.roll)
    }
}

/// One-line pose description such as `pitch 10, roll 5, |g| 9.81`.
pub fn summary(pitch: f32, roll: f32) -> String {
    format!(
        "pitch {pitch}, roll {roll}, |g| {:.2}",
        magnitude(gravity(pitch, roll))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_device_reads_gravity_on_z() {
        assert_eq!(gravity(0.0, 0.0), (0.0, 0.0, 9.81));
    }

    #[test]
    fn pitched_device_moves_gravity_to_y() {
        assert_eq!(gravity(90.0, 0.0), (0.0, 9.81, 0.0));

        // A half tilt splits the vector evenly between y and z.
        let (x, y, z) = gravity(45.0, 0.0);
        assert_eq!(x, 0.0);
        assert!((y - 6.937).abs() < 0.001, "y was {y}");
        assert!((z - 6.937).abs() < 0.001, "z was {z}");
    }

    #[test]
    fn pitch_is_clamped_to_a_real_pose() {
        assert_eq!(gravity(120.0, 0.0), gravity(90.0, 0.0));
        assert_eq!(gravity(-120.0, 0.0), gravity(-90.0, 0.0));
    }

    #[test]
    fn rotate_steps_each_direction_and_clamps() {
        assert_eq!(rotate(0.0, 0.0, "up"), (5.0, 0.0));
        assert_eq!(rotate(0.0, 0.0, "down"), (-5.0, 0.0));
        assert_eq!(rotate(0.0, 0.0, "left"), (0.0, -5.0));
        assert_eq!(rotate(0.0, 0.0, "right"), (0.0, 5.0));

        assert_eq!(rotate(90.0, 0.0, "up"), (90.0, 0.0));
        assert_eq!(rotate(-90.0, 0.0, "down"), (-90.0, 0.0));
        assert_eq!(rotate(0.0, 180.0, "right"), (0.0, 180.0));
        assert_eq!(rotate(0.0, -180.0, "left"), (0.0, -180.0));
    }

    #[test]
    fn rotate_ignores_unknown_keys() {
        assert_eq!(rotate(10.0, 20.0, "center"), (10.0, 20.0));
        assert_eq!(rotate(10.0, 20.0, ""), (10.0, 20.0));
    }

    #[test]
    fn flat_vector_has_one_g_of_magnitude() {
        assert_eq!(magnitude(gravity(0.0, 0.0)), 9.81);
    }

    #[test]
    fn parse_reads_both_fields_in_any_order() {
        assert_eq!(parse("pitch=10 roll=5"), (10.0, 5.0));
        assert_eq!(parse("roll=-5 pitch=10,"), (10.0, -5.0));
        assert_eq!(parse(""), (0.0, 0.0));
        assert_eq!(parse("pitch=oops roll=5"), (0.0, 5.0));
    }

    #[test]
    fn tilt_changed_compares_poses() {
        assert!(tilt_changed((0.0, 0.0), (5.0, 0.0)));
        assert!(tilt_changed((0.0, 0.0), (0.0, 5.0)));
        assert!(!tilt_changed((10.0, 5.0), (10.0, 5.0)));
    }

    #[test]
    fn summary_names_the_pose_and_gravity() {
        assert_eq!(summary(10.0, 5.0), "pitch 10, roll 5, |g| 9.81");
    }

    #[test]
    fn command_targets_the_acceleration_sensor() {
        let command = command("emulator-5554", 90.0, 0.0);
        assert!(command.contains("acceleration"));
        assert_eq!(
            command,
            "adb -s emulator-5554 emu sensor set acceleration 0.000:9.810:0.000"
        );
    }

    #[test]
    fn pose_reports_whether_a_step_changed_it() {
        let mut pose = Pose::new(0.0, 0.0);
        assert!(pose.rotate("up"));
        assert_eq!((pose.pitch, pose.roll), (5.0, 0.0));
        assert!(!pose.rotate("nonsense"));

        // At the limit an arrow no longer changes anything.
        let mut edge = Pose::new(90.0, 180.0);
        assert!(!edge.rotate("up"));
        assert!(!edge.rotate("right"));
        assert_eq!((edge.pitch, edge.roll), (90.0, 180.0));
    }

    #[test]
    fn pose_exposes_the_same_vector_command_and_summary() {
        let pose = Pose::new(90.0, 0.0);
        assert_eq!(pose.gravity(), gravity(90.0, 0.0));
        assert_eq!(
            pose.command("emulator-5554"),
            command("emulator-5554", 90.0, 0.0)
        );
        assert_eq!(pose.summary(), summary(90.0, 0.0));
    }
}
