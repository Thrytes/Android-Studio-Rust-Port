//! Emulator location routes.
//!
//! Replays a stored GPX/KML track into a running emulator by sending
//! `adb emu geo fix` commands. Parsing is deliberately small and
//! dependency-free: tracks only need the point coordinates, not the full XML
//! document model.

/// A WGS84 coordinate in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GeoPoint {
    pub lat: f64,
    pub lon: f64,
}

/// Mean Earth radius in metres, used by [`haversine`].
const EARTH_RADIUS_M: f64 = 6371000.0;

/// Split an XML tag body into `name="value"` pairs.
///
/// Attribute order is preserved but callers look attributes up by name, so
/// `lat` may come before or after `lon`. Both quote styles are accepted.
fn attributes(tag: &str) -> Vec<(&str, &str)> {
    let bytes = tag.as_bytes();
    let mut attrs = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        // Skip whitespace, tag name leftovers and self-closing slashes.
        while i < bytes.len()
            && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/' || bytes[i] == b'<')
        {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'>'
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = &tag[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let value_start = i;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                if !name.is_empty() {
                    attrs.push((name, &tag[value_start..i]));
                }
                i += 1; // closing quote
            }
        } else if name.is_empty() {
            // Unexpected byte (for example a stray `=`): move on so the scan
            // cannot spin forever on malformed input.
            i += 1;
        }
    }
    attrs
}

fn attr_value<'a>(attrs: &[(&'a str, &'a str)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, value)| *value)
}

fn parse_coord(value: &str) -> Option<f64> {
    value.trim().parse::<f64>().ok()
}

/// Extract every `<trkpt lat="..." lon="...">` from a GPX document.
pub fn parse_gpx(text: &str) -> Vec<GeoPoint> {
    let mut points = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("<trkpt") {
        let after = &rest[start + "<trkpt".len()..];
        // The opening tag ends at the first `>`; attribute values never
        // contain one in a valid GPX track point.
        let Some(end) = after.find('>') else {
            break;
        };
        let attrs = attributes(&after[..end]);
        let lat = attr_value(&attrs, "lat").and_then(parse_coord);
        let lon = attr_value(&attrs, "lon").and_then(parse_coord);
        if let (Some(lat), Some(lon)) = (lat, lon) {
            points.push(GeoPoint { lat, lon });
        }
        rest = &after[end + 1..];
    }
    points
}

/// Extract every tuple from `<coordinates>` bodies in a KML document.
///
/// KML stores `lon,lat[,alt]`, so the first value is longitude and the second
/// is latitude; altitude is ignored because the emulator only fixes 2D.
pub fn parse_kml(text: &str) -> Vec<GeoPoint> {
    let mut points = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("<coordinates") {
        let after = &rest[start..];
        let Some(open_end) = after.find('>') else {
            break;
        };
        let body_start = open_end + 1;
        let Some(close) = after[body_start..].find("</coordinates>") else {
            break;
        };
        let body = &after[body_start..body_start + close];
        for tuple in body.split_whitespace() {
            let mut parts = tuple.split(',');
            let lon = parts.next().and_then(parse_coord);
            let lat = parts.next().and_then(parse_coord);
            if let (Some(lon), Some(lat)) = (lon, lat) {
                points.push(GeoPoint { lat, lon });
            }
        }
        rest = &after[body_start + close + "</coordinates>".len()..];
    }
    points
}

/// Great-circle distance between two points in metres.
pub fn haversine(a: &GeoPoint, b: &GeoPoint) -> f64 {
    let lat1 = a.lat.to_radians();
    let lat2 = b.lat.to_radians();
    let dlat = (b.lat - a.lat).to_radians();
    let dlon = (b.lon - a.lon).to_radians();
    let h = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    // Clamp before asin: rounding can push h a hair above 1 for antipodes.
    2.0 * EARTH_RADIUS_M * h.min(1.0).sqrt().asin()
}

/// Sum of the great-circle legs along a track.
pub fn total_distance(points: &[GeoPoint]) -> f64 {
    points
        .windows(2)
        .map(|pair| haversine(&pair[0], &pair[1]))
        .sum()
}

/// Insert `steps` evenly spaced points between each pair of track points.
///
/// `steps == 0` returns the track unchanged, which is what the replay uses
/// when the stored file already has enough points.
pub fn interpolate(points: &[GeoPoint], steps: usize) -> Vec<GeoPoint> {
    if steps == 0 || points.len() < 2 {
        return points.to_vec();
    }
    let mut out = Vec::with_capacity(points.len() + (points.len() - 1) * steps);
    out.push(points[0]);
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        for step in 1..=steps {
            let t = step as f64 / (steps + 1) as f64;
            out.push(GeoPoint {
                lat: a.lat + (b.lat - a.lat) * t,
                lon: a.lon + (b.lon - a.lon) * t,
            });
        }
        out.push(b);
    }
    out
}

/// Replay time in seconds at a constant speed.
///
/// A non-positive speed has no meaningful duration, so it reports zero
/// instead of infinity.
pub fn duration(points: &[GeoPoint], speed_mps: f64) -> f64 {
    if speed_mps <= 0.0 {
        return 0.0;
    }
    total_distance(points) / speed_mps
}

/// Build the `adb emu geo fix` command for one point.
///
/// The emulator console takes longitude first and latitude second, the
/// opposite of how coordinates are usually written, so the order here is
/// deliberate.
pub fn geo_fix_command(serial: &str, point: &GeoPoint) -> String {
    format!(
        "adb -s {} emu geo fix {:.6} {:.6}",
        serial, point.lon, point.lat
    )
}

/// Expand a track into fix commands, each followed by a wait comment.
///
/// The comment is a human-readable pause marker; a caller driving the
/// commands can sleep for `delay_ms` whenever it sees one.
pub fn replay_commands(serial: &str, points: &[GeoPoint], delay_ms: u64) -> Vec<String> {
    let mut commands = Vec::with_capacity(points.len() * 2);
    for point in points {
        commands.push(geo_fix_command(serial, point));
        commands.push(format!("# wait {}ms", delay_ms));
    }
    commands
}

/// Last known location in `adb shell dumpsys location` output.
///
/// Modern dumps print `Location[gps 37.4219983,-122.084 ...]` (provider,
/// then latitude,longitude); older ones prefix the line with
/// `last location=` or `mLastLocation=`. The last parsable entry wins because
/// the dump lists older records first. Malformed text is skipped, never
/// panicked on.
pub fn parse_guest_location(dumpsys: &str) -> Option<GeoPoint> {
    let mut found = None;
    let mut rest = dumpsys;
    while let Some(start) = rest.find("Location[") {
        let after = &rest[start + "Location[".len()..];
        let end = after.find(']').unwrap_or(after.len());
        let body = &after[..end];
        let mut fields = body.split_whitespace();
        let _provider = fields.next();
        if let Some(coords) = fields.next() {
            let mut parts = coords.split(',');
            if let (Some(lat), Some(lon)) = (
                parts.next().and_then(parse_coord),
                parts.next().and_then(parse_coord),
            ) {
                found = Some(GeoPoint { lat, lon });
            }
        }
        rest = &after[end.min(after.len())..];
    }
    found
}

/// One fix on a replay schedule.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScheduledFix {
    /// Milliseconds since the replay started.
    pub at_ms: u64,
    pub point: GeoPoint,
}

/// Schedule a track at `speed_mps`, never sending fixes closer than
/// `min_interval_ms` apart.
///
/// The first point is due immediately and each later one after its leg's
/// great-circle travel time, so the schedule matches [`duration`]. A
/// non-positive speed has no meaningful pace and falls back to one fix per
/// `min_interval_ms`; the interval also prevents flooding the emulator console
/// on very short legs.
pub fn schedule(points: &[GeoPoint], speed_mps: f64, min_interval_ms: u64) -> Vec<ScheduledFix> {
    let mut out = Vec::with_capacity(points.len());
    let Some(first) = points.first() else {
        return out;
    };
    out.push(ScheduledFix {
        at_ms: 0,
        point: *first,
    });
    let mut at = 0u64;
    for pair in points.windows(2) {
        let leg_ms = if speed_mps > 0.0 {
            (haversine(&pair[0], &pair[1]) / speed_mps * 1000.0).round() as u64
        } else {
            0
        };
        at = at.saturating_add(leg_ms.max(min_interval_ms));
        out.push(ScheduledFix {
            at_ms: at,
            point: pair[1],
        });
    }
    out
}

/// Verdict for the location the guest reports after a fix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixState {
    /// Guest is within tolerance of the expected fix.
    Applied,
    /// Guest still reports the previous fix: the update did not land.
    Unchanged,
    /// Guest reports some other location.
    Elsewhere,
}

/// Check a reported guest location against the fix just sent.
///
/// `previous` is the last confirmed point. Within `tolerance_m` counts as
/// applied; a report still at the previous point is `Unchanged`; anything
/// else is `Elsewhere`, which a caller should treat as a wrong emulator.
pub fn check_fix(
    expected: &GeoPoint,
    previous: &GeoPoint,
    reported: &GeoPoint,
    tolerance_m: f64,
) -> FixState {
    if haversine(expected, reported) <= tolerance_m {
        FixState::Applied
    } else if haversine(previous, reported) <= tolerance_m {
        FixState::Unchanged
    } else {
        FixState::Elsewhere
    }
}

/// Paces one stored track into the emulator and checks its confirmations.
///
/// A fix must be confirmed before the next command is handed out, so a stuck
/// guest is detected instead of silently racing ahead of the schedule.
#[derive(Debug, Clone)]
pub struct Replay {
    serial: String,
    fixes: Vec<ScheduledFix>,
    next: usize,
    pending: Option<GeoPoint>,
    /// Command that produced `pending`, kept for error messages.
    pending_command: Option<String>,
    last: GeoPoint,
    tolerance_m: f64,
    applied: usize,
}

impl Replay {
    /// Build a replay for an already prepared track.
    pub fn new(
        serial: &str,
        points: &[GeoPoint],
        speed_mps: f64,
        min_interval_ms: u64,
        tolerance_m: f64,
    ) -> Self {
        let last = points
            .first()
            .copied()
            .unwrap_or(GeoPoint { lat: 0.0, lon: 0.0 });
        Self {
            serial: serial.to_string(),
            fixes: schedule(points, speed_mps, min_interval_ms),
            next: 0,
            pending: None,
            pending_command: None,
            last,
            tolerance_m,
            applied: 0,
        }
    }

    /// The `adb emu geo fix` command due at `elapsed_ms`, if one is.
    ///
    /// `None` while the previous fix is still unconfirmed or before the next
    /// fix's time, so the caller can poll this every frame.
    pub fn next_command(&mut self, elapsed_ms: u64) -> Option<String> {
        if self.pending.is_some() {
            return None;
        }
        let fix = *self.fixes.get(self.next)?;
        if elapsed_ms < fix.at_ms {
            return None;
        }
        self.next += 1;
        self.pending = Some(fix.point);
        let command = geo_fix_command(&self.serial, &fix.point);
        self.pending_command = Some(command.clone());
        Some(command)
    }

    /// The fix sent and not yet confirmed.
    pub fn pending(&self) -> Option<GeoPoint> {
        self.pending
    }

    /// The command that produced the pending fix.
    pub fn pending_command(&self) -> Option<&str> {
        self.pending_command.as_deref()
    }

    /// Time of the next unsent fix, relative to the replay start.
    pub fn next_at_ms(&self) -> Option<u64> {
        self.fixes.get(self.next).map(|fix| fix.at_ms)
    }

    /// Check the location the guest reports against the pending fix.
    ///
    /// `Applied` confirms it and advances the baseline; `Unchanged` and
    /// `Elsewhere` keep it pending so the caller can retry or stop. `None`
    /// when nothing is pending.
    pub fn check(&mut self, reported: &GeoPoint) -> Option<FixState> {
        let expected = self.pending?;
        let state = check_fix(&expected, &self.last, reported, self.tolerance_m);
        if state == FixState::Applied {
            self.pending = None;
            self.pending_command = None;
            self.last = expected;
            self.applied += 1;
        }
        Some(state)
    }

    /// Commands handed out so far.
    pub fn sent(&self) -> usize {
        self.next
    }

    /// Fixes confirmed by the guest.
    pub fn applied(&self) -> usize {
        self.applied
    }

    /// Fixes on the schedule.
    pub fn total(&self) -> usize {
        self.fixes.len()
    }

    /// True when every scheduled fix was sent and confirmed.
    pub fn is_done(&self) -> bool {
        self.pending.is_none() && self.next == self.fixes.len() && self.applied == self.fixes.len()
    }

    /// One-line progress, e.g. `2 of 3 fixes applied`.
    pub fn summary(&self) -> String {
        format!("{} of {} fixes applied", self.applied, self.fixes.len())
    }
}

/// Outcome of one [`step`] against a live emulator.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Nothing is due yet; `next_at_ms` is when the next fix wants sending.
    Waiting { next_at_ms: Option<u64> },
    /// The command ran; the guest still has to be observed on the next step.
    Sent { command: String, point: GeoPoint },
    /// The guest confirmed the pending fix.
    Applied { point: GeoPoint },
    /// The guest still reports the previous fix.
    Unchanged { point: GeoPoint },
    /// The guest reports a different location than the one sent.
    Elsewhere { point: GeoPoint, reported: GeoPoint },
    /// adb or the location dump failed; nothing was confirmed.
    Failed {
        command: Option<String>,
        message: String,
    },
    /// Every scheduled fix was confirmed.
    Done { applied: usize, total: usize },
}

/// Advance a replay by one frame: send a due command or confirm the pending one.
///
/// `run` executes one adb command (its output is ignored), `observe` returns
/// `adb shell dumpsys location` output. A pending fix is always confirmed or
/// classified before a new command is handed out, so the guest can never fall
/// silently behind the schedule. Both closures are injected so the whole loop
/// is testable without a device.
pub fn step(
    replay: &mut Replay,
    elapsed_ms: u64,
    run: &mut dyn FnMut(&str) -> Result<String, String>,
    observe: &mut dyn FnMut() -> Result<String, String>,
) -> Step {
    if replay.is_done() {
        return Step::Done {
            applied: replay.applied(),
            total: replay.total(),
        };
    }
    if let Some(point) = replay.pending() {
        let command = replay.pending_command().map(str::to_string);
        return match observe() {
            Ok(dump) => match parse_guest_location(&dump) {
                Some(reported) => match replay.check(&reported) {
                    Some(FixState::Applied) => Step::Applied { point },
                    Some(FixState::Unchanged) => Step::Unchanged { point },
                    Some(FixState::Elsewhere) => Step::Elsewhere { point, reported },
                    None => Step::Failed {
                        command,
                        message: "no pending fix".to_string(),
                    },
                },
                None => Step::Failed {
                    command,
                    message: "no location in dumpsys output".to_string(),
                },
            },
            Err(message) => Step::Failed { command, message },
        };
    }
    let Some(command) = replay.next_command(elapsed_ms) else {
        return Step::Waiting {
            next_at_ms: replay.next_at_ms(),
        };
    };
    let point = replay.pending().unwrap_or(GeoPoint { lat: 0.0, lon: 0.0 });
    match run(&command) {
        Ok(_) => Step::Sent { command, point },
        Err(message) => Step::Failed {
            command: Some(command),
            message,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(lat: f64, lon: f64) -> GeoPoint {
        GeoPoint { lat, lon }
    }

    #[test]
    fn gpx_two_points() {
        let gpx = r#"<?xml version="1.0"?>
            <gpx><trk><trkseg>
                <trkpt lat="-37.8000" lon="144.9000"><ele>10</ele></trkpt>
                <trkpt lat="-37.8100" lon="144.9100"></trkpt>
            </trkseg></trk></gpx>"#;
        assert_eq!(
            parse_gpx(gpx),
            vec![point(-37.8, 144.9), point(-37.81, 144.91)]
        );
    }

    #[test]
    fn gpx_attribute_order_and_quotes() {
        let gpx = "<trkpt lon='144.5' lat='-37.5'></trkpt>";
        assert_eq!(parse_gpx(gpx), vec![point(-37.5, 144.5)]);
    }

    #[test]
    fn kml_coordinates() {
        let kml = r#"<kml><Placemark><LineString><coordinates>
               144.90,-37.80,0 144.91,-37.81,12.5
            </coordinates></LineString></Placemark></kml>"#;
        assert_eq!(
            parse_kml(kml),
            vec![point(-37.8, 144.9), point(-37.81, 144.91)]
        );
    }

    #[test]
    fn haversine_one_degree() {
        // One degree of latitude is a fixed fraction of the meridian.
        let d = haversine(&point(0.0, 0.0), &point(1.0, 0.0));
        assert!((d - 111_194.93).abs() < 1.0, "distance was {d}");
    }

    #[test]
    fn total_distance_sums_legs() {
        let points = [point(0.0, 0.0), point(1.0, 0.0), point(2.0, 0.0)];
        let one_degree = haversine(&point(0.0, 0.0), &point(1.0, 0.0));
        let total = total_distance(&points);
        assert!((total - 2.0 * one_degree).abs() < 1.0, "total was {total}");
    }

    #[test]
    fn interpolate_counts() {
        let points = [point(0.0, 0.0), point(1.0, 1.0), point(2.0, 2.0)];
        // 3 original points plus 2 inserted between each of the 2 pairs.
        assert_eq!(interpolate(&points, 2).len(), 7);
        assert_eq!(interpolate(&points, 1).len(), 5);
    }

    #[test]
    fn interpolate_steps_zero_keeps_points() {
        let points = [point(0.0, 0.0), point(1.0, 1.0)];
        assert_eq!(interpolate(&points, 0), points.to_vec());
    }

    #[test]
    fn interpolate_midpoint() {
        let points = [point(0.0, 0.0), point(2.0, 4.0)];
        let mid = interpolate(&points, 1);
        assert_eq!(mid, vec![point(0.0, 0.0), point(1.0, 2.0), point(2.0, 4.0)]);
    }

    #[test]
    fn duration_at_speed() {
        let points = [point(0.0, 0.0), point(1.0, 0.0)];
        let expected = haversine(&points[0], &points[1]) / 10.0;
        assert!((duration(&points, 10.0) - expected).abs() < 1e-9);
        assert_eq!(duration(&points, 0.0), 0.0);
        assert_eq!(duration(&points, -5.0), 0.0);
    }

    #[test]
    fn geo_fix_puts_lon_first() {
        let command = geo_fix_command("emulator-5554", &point(-37.5, 144.25));
        assert_eq!(
            command,
            "adb -s emulator-5554 emu geo fix 144.250000 -37.500000"
        );
    }

    #[test]
    fn replay_has_wait_after_each_command() {
        let points = [point(1.0, 2.0), point(3.0, 4.0)];
        let commands = replay_commands("emulator-5554", &points, 500);
        assert_eq!(
            commands,
            vec![
                "adb -s emulator-5554 emu geo fix 2.000000 1.000000",
                "# wait 500ms",
                "adb -s emulator-5554 emu geo fix 4.000000 3.000000",
                "# wait 500ms",
            ]
        );
    }

    #[test]
    fn empty_inputs() {
        assert!(parse_gpx("").is_empty());
        assert!(parse_kml("").is_empty());
        assert_eq!(total_distance(&[]), 0.0);
        assert!(interpolate(&[], 3).is_empty());
        assert_eq!(duration(&[], 5.0), 0.0);
        assert!(replay_commands("serial", &[], 100).is_empty());
    }

    #[test]
    fn schedule_paces_by_distance_with_a_floor() {
        let track = [point(0.0, 0.0), point(0.0, 0.001)];
        let paced = schedule(&track, 100.0, 0);
        assert_eq!(paced.len(), 2);
        assert_eq!(paced[0].at_ms, 0);
        // ~111 m at 100 m/s is about 1.1 s.
        assert!((1100..=1120).contains(&paced[1].at_ms), "{:?}", paced[1]);

        // A floor keeps very short legs from flooding the console.
        let tiny = [point(0.0, 0.0), point(0.0, 0.000001)];
        assert_eq!(schedule(&tiny, 100.0, 500)[1].at_ms, 500);
        // Zero speed falls back to the floor for every leg.
        assert_eq!(schedule(&track, 0.0, 250)[1].at_ms, 250);
        assert!(schedule(&[], 10.0, 10).is_empty());
    }

    #[test]
    fn check_fix_classifies_reports() {
        let expected = point(1.0, 1.0);
        let previous = point(1.0, 0.0);
        assert_eq!(
            check_fix(&expected, &previous, &point(1.0, 1.000001), 5.0),
            FixState::Applied
        );
        assert_eq!(
            check_fix(&expected, &previous, &point(1.0, 0.0), 5.0),
            FixState::Unchanged
        );
        assert_eq!(
            check_fix(&expected, &previous, &point(5.0, 5.0), 5.0),
            FixState::Elsewhere
        );
    }

    #[test]
    fn replay_waits_for_confirmation_before_the_next_fix() {
        let track = [point(0.0, 0.0), point(0.0, 0.001), point(0.0, 0.002)];
        let mut replay = Replay::new("emulator-5554", &track, 100.0, 0, 1.0);
        assert_eq!(replay.total(), 3);

        assert_eq!(
            replay.next_command(0).expect("first fix"),
            "adb -s emulator-5554 emu geo fix 0.000000 0.000000"
        );
        assert_eq!(replay.pending(), Some(point(0.0, 0.0)));
        // Unconfirmed: no second command even long after its time.
        assert_eq!(replay.next_command(60_000), None);
        assert_eq!(replay.check(&point(0.0, 0.0)), Some(FixState::Applied));
        assert_eq!(replay.pending(), None);

        let second = replay.next_command(60_000).expect("second fix");
        assert!(second.ends_with("0.001000 0.000000"), "{second}");
        // Guest still at the old place: unchanged and still pending.
        assert_eq!(replay.check(&point(0.0, 0.0)), Some(FixState::Unchanged));
        assert_eq!(replay.pending(), Some(point(0.0, 0.001)));
        assert_eq!(replay.next_command(120_000), None);
        assert_eq!(replay.check(&point(0.0, 0.001)), Some(FixState::Applied));

        assert_eq!(replay.applied(), 2);
        assert_eq!(replay.sent(), 2);
        assert_eq!(replay.summary(), "2 of 3 fixes applied");
        assert!(!replay.is_done());

        replay.next_command(120_000).expect("third fix");
        assert_eq!(replay.check(&point(0.0, 0.002)), Some(FixState::Applied));
        assert!(replay.is_done());
        assert_eq!(replay.summary(), "3 of 3 fixes applied");
    }

    #[test]
    fn replay_without_points_is_done() {
        let mut replay = Replay::new("serial", &[], 10.0, 10, 1.0);
        assert_eq!(replay.total(), 0);
        assert_eq!(replay.next_command(0), None);
        assert!(replay.is_done());
        assert_eq!(replay.summary(), "0 of 0 fixes applied");
    }

    fn dump(point: GeoPoint) -> String {
        format!(
            "  last location=Location[gps {},{} hAcc=5 et=+1d]\n",
            point.lat, point.lon
        )
    }

    #[test]
    fn parse_guest_location_reads_the_last_record() {
        let text = "last location=Location[gps 1.0,2.0 hAcc=1]\n  Location[fused 3.0,4.0 hAcc=2]\n";
        assert_eq!(parse_guest_location(text), Some(point(3.0, 4.0)));
        assert_eq!(parse_guest_location("no location here"), None);
        assert_eq!(parse_guest_location("Location[gps bad]"), None);
        assert_eq!(parse_guest_location(""), None);
    }

    #[test]
    fn step_sends_waits_and_confirms() {
        let track = [point(0.0, 0.0), point(0.0, 0.001)];
        let mut replay = Replay::new("serial", &track, 100.0, 0, 1.0);
        let mut sent = Vec::new();
        // First confirmation, then the guest still at the old point, then the
        // new one.
        let mut reports = vec![track[0], track[0], track[1]];
        {
            let mut run = |command: &str| {
                sent.push(command.to_string());
                Ok(String::new())
            };
            let mut observe = || {
                let next = reports.remove(0);
                Ok(dump(next))
            };
            assert_eq!(
                step(&mut replay, 0, &mut run, &mut observe),
                Step::Sent {
                    command: geo_fix_command("serial", &track[0]),
                    point: track[0]
                }
            );
            assert_eq!(
                step(&mut replay, 0, &mut run, &mut observe),
                Step::Applied { point: track[0] }
            );
            // Second fix is not due yet at time zero.
            assert!(matches!(
                step(&mut replay, 0, &mut run, &mut observe),
                Step::Waiting {
                    next_at_ms: Some(_)
                }
            ));
            let sent_second = step(&mut replay, 2_000, &mut run, &mut observe);
            assert!(matches!(sent_second, Step::Sent { .. }), "{sent_second:?}");
            // Guest still reports the old point: unchanged, still pending.
            assert_eq!(
                step(&mut replay, 2_000, &mut run, &mut observe),
                Step::Unchanged { point: track[1] }
            );
            assert_eq!(
                step(&mut replay, 2_000, &mut run, &mut observe),
                Step::Applied { point: track[1] }
            );
            assert!(replay.is_done());
            assert_eq!(
                step(&mut replay, 2_000, &mut run, &mut observe),
                Step::Done {
                    applied: 2,
                    total: 2
                }
            );
        }
        // A pending fix is never resent, so exactly one command per point.
        assert_eq!(sent.len(), 2);
    }

    #[test]
    fn step_reports_a_wrong_guest_location() {
        let track = [point(10.0, 10.0)];
        let mut replay = Replay::new("serial", &track, 1.0, 0, 1.0);
        let mut run = |_: &str| Ok(String::new());
        let mut observe = || Ok(dump(point(50.0, 50.0)));
        assert!(matches!(
            step(&mut replay, 0, &mut run, &mut observe),
            Step::Sent { .. }
        ));
        assert_eq!(
            step(&mut replay, 0, &mut run, &mut observe),
            Step::Elsewhere {
                point: track[0],
                reported: point(50.0, 50.0)
            }
        );
    }

    #[test]
    fn step_surfaces_run_and_observe_failures() {
        let track = [point(1.0, 1.0)];
        let mut replay = Replay::new("serial", &track, 1.0, 0, 1.0);
        let mut run = |_: &str| Err("adb missing".to_string());
        let mut observe = || Err("no device".to_string());
        assert_eq!(
            step(&mut replay, 0, &mut run, &mut observe),
            Step::Failed {
                command: Some(geo_fix_command("serial", &track[0])),
                message: "adb missing".to_string()
            }
        );
        // The command is pending, so the next step asks the guest instead.
        assert_eq!(
            step(&mut replay, 0, &mut run, &mut observe),
            Step::Failed {
                command: Some(geo_fix_command("serial", &track[0])),
                message: "no device".to_string()
            }
        );
    }
}
