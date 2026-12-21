//! Pointer-to-touch mapping for the device mirror, plus `adb shell input`
//! command builders.
//!
//! The mirrored device screen is drawn inside a widget that rarely shares the
//! screen's aspect ratio, so the video is letterboxed: aspect preserved and
//! centered, with bars on two sides. A pointer in a bar must not become a tap
//! on the device, which is why [`map_pointer`] returns an `Option`.
//!
//! The frame delivered by the mirror may also be rotated relative to the
//! device's logical screen. [`map_pointer`] applies that rotation after
//! mapping into frame pixels, so callers always receive coordinates that
//! match what the device considers its current screen.
//!
//! The command builders are pure string construction: callers can log or
//! inspect a command before sending it over adb.

/// Clockwise rotation applied to the video frame to obtain the device's
/// logical screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation {
    R0,
    R90,
    R180,
    R270,
}

/// A touch position in device-screen pixels, in logical orientation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TouchPoint {
    pub x: u32,
    pub y: u32,
}

/// Map a pointer position in the widget to a device touch point.
///
/// `frame` is the video size, `area` the widget size and `pointer` the pointer
/// position inside the widget, all in the same top-left origin space. The
/// video is fitted into the widget with its aspect ratio preserved and
/// centered; a pointer outside the drawn video returns `None`, so a click in
/// the letterbox bars can never become an unintended tap.
///
/// Coordinates inside the video are mapped to frame pixels and then rotated
/// by `rotation`, so the result matches the device's logical screen (which
/// swaps width and height for quarter turns).
///
/// Degenerate sizes (zero frame or area, non-finite numbers) also return
/// `None` instead of dividing by zero.
pub fn map_pointer(
    frame: (u32, u32),
    area: (f32, f32),
    pointer: (f32, f32),
    rotation: Rotation,
) -> Option<TouchPoint> {
    let (frame_w, frame_h) = frame;
    let (area_w, area_h) = area;
    let (pointer_x, pointer_y) = pointer;

    // A zero-sized frame has no pixels to tap and a zero-sized area has no
    // space to draw it in; non-finite floats would poison every comparison.
    if frame_w == 0
        || frame_h == 0
        || !area_w.is_finite()
        || !area_h.is_finite()
        || area_w <= 0.0
        || area_h <= 0.0
        || !pointer_x.is_finite()
        || !pointer_y.is_finite()
    {
        return None;
    }

    let (draw_w, draw_h) = fit_video(
        f64::from(frame_w),
        f64::from(frame_h),
        f64::from(area_w),
        f64::from(area_h),
    );
    // Written with explicit NaN checks so a NaN result is rejected too.
    if draw_w <= 0.0 || draw_h <= 0.0 || draw_w.is_nan() || draw_h.is_nan() {
        return None;
    }

    let offset_x = (f64::from(area_w) - draw_w) / 2.0;
    let offset_y = (f64::from(area_h) - draw_h) / 2.0;
    let pointer_x = f64::from(pointer_x);
    let pointer_y = f64::from(pointer_y);

    // Inclusive bounds: a pointer exactly on the edge still belongs to the
    // last video pixel. Anything beyond it is letterbox.
    if pointer_x < offset_x
        || pointer_x > offset_x + draw_w
        || pointer_y < offset_y
        || pointer_y > offset_y + draw_h
    {
        return None;
    }

    // Normalize inside the video, then pick the pixel under the pointer.
    let u = ((pointer_x - offset_x) / draw_w).clamp(0.0, 1.0);
    let v = ((pointer_y - offset_y) / draw_h).clamp(0.0, 1.0);
    let frame_x = (u * f64::from(frame_w))
        .floor()
        .clamp(0.0, f64::from(frame_w.saturating_sub(1))) as u32;
    let frame_y = (v * f64::from(frame_h))
        .floor()
        .clamp(0.0, f64::from(frame_h.saturating_sub(1))) as u32;

    let (x, y) = rotate(rotation, frame_x, frame_y, frame_w, frame_h);
    Some(TouchPoint { x, y })
}

/// Size of the video when fitted into the area with its aspect preserved.
fn fit_video(frame_w: f64, frame_h: f64, area_w: f64, area_h: f64) -> (f64, f64) {
    let frame_aspect = frame_w / frame_h;
    let area_aspect = area_w / area_h;

    // The limiting dimension is the one where the video is relatively
    // larger: fill it, derive the other, and clamp against rounding drift.
    if frame_aspect > area_aspect {
        (area_w, (area_w / frame_aspect).min(area_h))
    } else {
        ((area_h * frame_aspect).min(area_w), area_h)
    }
}

/// Rotate a frame pixel clockwise into logical-screen coordinates.
fn rotate(rotation: Rotation, x: u32, y: u32, width: u32, height: u32) -> (u32, u32) {
    // Saturating subtraction keeps a hypothetical out-of-range pixel from
    // wrapping; map_pointer already guarantees x < width and y < height.
    match rotation {
        Rotation::R0 => (x, y),
        // 90 degrees clockwise: the frame's top-left becomes top-right.
        Rotation::R90 => (height.saturating_sub(1).saturating_sub(y), x),
        Rotation::R180 => (
            width.saturating_sub(1).saturating_sub(x),
            height.saturating_sub(1).saturating_sub(y),
        ),
        // 270 degrees clockwise is 90 degrees counter-clockwise.
        Rotation::R270 => (y, width.saturating_sub(1).saturating_sub(x)),
    }
}

/// Build `input tap x y`.
pub fn tap(point: TouchPoint) -> String {
    format!("input tap {} {}", point.x, point.y)
}

/// Build `input swipe x1 y1 x2 y2 <ms>`.
///
/// The duration is clamped to `1..=60000`: the input tool rejects zero and a
/// minute is the longest gesture worth waiting for.
pub fn swipe(from: TouchPoint, to: TouchPoint, duration_ms: u32) -> String {
    let duration = duration_ms.clamp(1, 60_000);
    format!(
        "input swipe {} {} {} {} {}",
        from.x, from.y, to.x, to.y, duration
    )
}

/// Long-press by swiping to the same point for 600 ms.
pub fn long_press(point: TouchPoint) -> String {
    // The long-press timeout is about 500 ms; 600 ms is safely past it.
    swipe(point, point, 600)
}

/// Build the `input text` command for arbitrary text.
///
/// `input text` cannot type a newline, so each line is sent as its own
/// `input text` command and line breaks become `KEYCODE_ENTER`, with the
/// pieces joined by `; ` for the device shell.
pub fn key_text(text: &str) -> String {
    let mut commands: Vec<String> = Vec::new();
    let mut segment = String::new();
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '\n' | '\r' => {
                // Treat CRLF as a single line break.
                if ch == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                push_text(&mut commands, &mut segment);
                commands.push(keyevent("KEYCODE_ENTER"));
            }
            _ => segment.push(ch),
        }
    }
    push_text(&mut commands, &mut segment);

    if commands.is_empty() {
        // Empty input still yields a well-formed no-op command.
        return "input text".to_string();
    }
    commands.join("; ")
}

/// Flush the pending text segment as an `input text` command.
fn push_text(commands: &mut Vec<String>, segment: &mut String) {
    if segment.is_empty() {
        return;
    }
    commands.push(format!("input text {}", escape_text(segment)));
    segment.clear();
}

/// Escape text for the Android shell's `input text` command.
///
/// `input text` interprets `%s` as a space, and the shell interprets the
/// listed punctuation, so both layers are handled in one pass.
fn escape_text(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            ' ' => escaped.push_str("%s"),
            '\'' | '"' | '\\' | '&' | '<' | '>' | '|' | ';' | '(' | ')' | '$' | '`' | '!' | '#'
            | '~' | '*' | '?' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            _ => escaped.push(ch),
        }
    }
    escaped
}

/// Build `input keyevent <code>` (for example `KEYCODE_HOME` or `66`).
pub fn keyevent(code: &str) -> String {
    format!("input keyevent {}", code.trim())
}

/// Go to the home screen (`KEYCODE_HOME`).
pub fn home() -> String {
    keyevent("KEYCODE_HOME")
}

/// Press back (`KEYCODE_BACK`).
pub fn back() -> String {
    keyevent("KEYCODE_BACK")
}

/// Open the recent-apps overview (`KEYCODE_APP_SWITCH`).
pub fn recent_apps() -> String {
    keyevent("KEYCODE_APP_SWITCH")
}

/// Raise the media volume (`KEYCODE_VOLUME_UP`).
pub fn volume_up() -> String {
    keyevent("KEYCODE_VOLUME_UP")
}

/// Lower the media volume (`KEYCODE_VOLUME_DOWN`).
pub fn volume_down() -> String {
    keyevent("KEYCODE_VOLUME_DOWN")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_frame_is_letterboxed_vertically_in_a_square_area() {
        let frame = (1920, 1080);
        let area = (1000.0, 1000.0);

        // Centered 1000x562.5 video: 218.75 px bars above and below.
        assert_eq!(
            map_pointer(frame, area, (500.0, 500.0), Rotation::R0),
            Some(TouchPoint { x: 960, y: 540 })
        );
        // A point just inside the top of the video is still valid.
        assert_eq!(
            map_pointer(frame, area, (500.0, 218.75), Rotation::R0),
            Some(TouchPoint { x: 960, y: 0 })
        );
    }

    #[test]
    fn tall_frame_is_pillarboxed_horizontally_in_a_square_area() {
        let frame = (1080, 1920);
        let area = (1000.0, 1000.0);

        assert_eq!(
            map_pointer(frame, area, (500.0, 500.0), Rotation::R0),
            Some(TouchPoint { x: 540, y: 960 })
        );
        assert_eq!(
            map_pointer(frame, area, (218.75, 500.0), Rotation::R0),
            Some(TouchPoint { x: 0, y: 960 })
        );
    }

    #[test]
    fn square_frame_in_wide_area_is_centered() {
        let frame = (1000, 1000);
        let area = (2000.0, 1000.0);

        assert_eq!(
            map_pointer(frame, area, (500.0, 500.0), Rotation::R0),
            Some(TouchPoint { x: 0, y: 500 })
        );
        assert_eq!(
            map_pointer(frame, area, (1500.0, 500.0), Rotation::R0),
            Some(TouchPoint { x: 999, y: 500 })
        );
    }

    #[test]
    fn pointer_in_letterbox_returns_none() {
        let frame = (1920, 1080);
        let area = (1000.0, 1000.0);

        // Above, below and beside the drawn video.
        assert_eq!(map_pointer(frame, area, (500.0, 100.0), Rotation::R0), None);
        assert_eq!(map_pointer(frame, area, (500.0, 900.0), Rotation::R0), None);
        assert_eq!(map_pointer(frame, area, (-1.0, 500.0), Rotation::R0), None);

        let frame = (1080, 1920);
        assert_eq!(map_pointer(frame, area, (100.0, 500.0), Rotation::R0), None);
        assert_eq!(map_pointer(frame, area, (900.0, 500.0), Rotation::R0), None);
    }

    #[test]
    fn video_edges_map_to_frame_edges() {
        let frame = (1920, 1080);
        let area = (1000.0, 1000.0);

        assert_eq!(
            map_pointer(frame, area, (0.0, 218.75), Rotation::R0),
            Some(TouchPoint { x: 0, y: 0 })
        );
        assert_eq!(
            map_pointer(frame, area, (1000.0, 781.25), Rotation::R0),
            Some(TouchPoint { x: 1919, y: 1079 })
        );
        // Just past the right edge is letterbox again.
        assert_eq!(
            map_pointer(frame, area, (1000.5, 500.0), Rotation::R0),
            None
        );
    }

    #[test]
    fn degenerate_input_returns_none() {
        let point = (10.0, 10.0);
        assert_eq!(
            map_pointer((0, 1080), (100.0, 100.0), point, Rotation::R0),
            None
        );
        assert_eq!(
            map_pointer((1920, 0), (100.0, 100.0), point, Rotation::R0),
            None
        );
        assert_eq!(
            map_pointer((1920, 1080), (0.0, 100.0), point, Rotation::R0),
            None
        );
        assert_eq!(
            map_pointer((1920, 1080), (100.0, 100.0), (f32::NAN, 10.0), Rotation::R0),
            None
        );
        assert_eq!(
            map_pointer((1920, 1080), (f32::NAN, 100.0), point, Rotation::R0),
            None
        );
        assert_eq!(
            map_pointer(
                (1920, 1080),
                (100.0, 100.0),
                (f32::INFINITY, 10.0),
                Rotation::R0
            ),
            None
        );
    }

    #[test]
    fn rotations_follow_clockwise_convention() {
        // The frame fills the area exactly, so pointer == frame pixel.
        let frame = (100, 200);
        let area = (100.0, 200.0);

        let corner = |rotation| map_pointer(frame, area, (0.0, 0.0), rotation);
        assert_eq!(corner(Rotation::R0), Some(TouchPoint { x: 0, y: 0 }));
        // 90 degrees clockwise moves the frame's top-left to top-right.
        assert_eq!(corner(Rotation::R90), Some(TouchPoint { x: 199, y: 0 }));
        assert_eq!(corner(Rotation::R180), Some(TouchPoint { x: 99, y: 199 }));
        assert_eq!(corner(Rotation::R270), Some(TouchPoint { x: 0, y: 99 }));

        assert_eq!(
            map_pointer(frame, area, (10.0, 20.0), Rotation::R0),
            Some(TouchPoint { x: 10, y: 20 })
        );
        assert_eq!(
            map_pointer(frame, area, (10.0, 20.0), Rotation::R180),
            Some(TouchPoint { x: 89, y: 179 })
        );

        // Quarter turns swap the logical screen dimensions.
        let point = map_pointer(frame, area, (10.0, 20.0), Rotation::R90).unwrap();
        assert_eq!(point, TouchPoint { x: 179, y: 10 });
        assert!(point.x < 200 && point.y < 100);

        let point = map_pointer(frame, area, (10.0, 20.0), Rotation::R270).unwrap();
        assert_eq!(point, TouchPoint { x: 20, y: 89 });
        assert!(point.x < 200 && point.y < 100);
    }

    #[test]
    fn tap_swipe_and_long_press_commands() {
        let point = TouchPoint { x: 100, y: 200 };
        assert_eq!(tap(point), "input tap 100 200");

        let from = TouchPoint { x: 1, y: 2 };
        let to = TouchPoint { x: 3, y: 4 };
        assert_eq!(swipe(from, to, 500), "input swipe 1 2 3 4 500");
        assert_eq!(long_press(point), "input swipe 100 200 100 200 600");
    }

    #[test]
    fn swipe_duration_is_clamped() {
        let from = TouchPoint { x: 0, y: 0 };
        let to = TouchPoint { x: 10, y: 10 };

        assert_eq!(swipe(from, to, 0), "input swipe 0 0 10 10 1");
        assert_eq!(swipe(from, to, 100_000), "input swipe 0 0 10 10 60000");
        assert_eq!(swipe(from, to, 60_000), "input swipe 0 0 10 10 60000");
        assert_eq!(swipe(from, to, 1_234), "input swipe 0 0 10 10 1234");
    }

    #[test]
    fn text_escaping_handles_spaces_and_shell_characters() {
        assert_eq!(key_text("hello world"), "input text hello%sworld");
        assert_eq!(key_text("it's"), "input text it\\'s");
        assert_eq!(key_text("\"quoted\""), "input text \\\"quoted\\\"");
        assert_eq!(key_text("a\\b"), "input text a\\\\b");
        assert_eq!(key_text("a&b|c;d"), "input text a\\&b\\|c\\;d");
        assert_eq!(key_text("f(x)"), "input text f\\(x\\)");
        assert_eq!(key_text("$HOME"), "input text \\$HOME");
        assert_eq!(key_text("`cmd`"), "input text \\`cmd\\`");
        assert_eq!(key_text("! #~*?"), "input text \\!%s\\#\\~\\*\\?");
        assert_eq!(key_text("a<b>c"), "input text a\\<b\\>c");
    }

    #[test]
    fn newlines_become_enter_keyevents() {
        assert_eq!(
            key_text("a\nb"),
            "input text a; input keyevent KEYCODE_ENTER; input text b"
        );
        assert_eq!(
            key_text("line\n"),
            "input text line; input keyevent KEYCODE_ENTER"
        );
        assert_eq!(key_text("\n"), "input keyevent KEYCODE_ENTER");
        // CRLF is a single line break.
        assert_eq!(
            key_text("a\r\nb"),
            "input text a; input keyevent KEYCODE_ENTER; input text b"
        );
        // Blank lines produce consecutive Enter presses.
        assert_eq!(
            key_text("a\n\nb"),
            "input text a; input keyevent KEYCODE_ENTER; input keyevent KEYCODE_ENTER; input text b"
        );
        // Nothing typeable still yields a well-formed no-op.
        assert_eq!(key_text(""), "input text");
    }

    #[test]
    fn keyevent_helpers_use_android_keycodes() {
        assert_eq!(keyevent("66"), "input keyevent 66");
        assert_eq!(home(), "input keyevent KEYCODE_HOME");
        assert_eq!(back(), "input keyevent KEYCODE_BACK");
        assert_eq!(recent_apps(), "input keyevent KEYCODE_APP_SWITCH");
        assert_eq!(volume_up(), "input keyevent KEYCODE_VOLUME_UP");
        assert_eq!(volume_down(), "input keyevent KEYCODE_VOLUME_DOWN");
    }
}
