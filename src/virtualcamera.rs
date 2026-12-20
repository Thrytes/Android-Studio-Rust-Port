//! Virtual scene camera navigation for an emulator-style camera preview.
//!
//! The world uses Y up: yaw turns around Y and pitch tilts the view up or
//! down. Angles are degrees at the API boundary so UI controls can pass values
//! straight through, while trigonometry converts to radians locally. This
//! module is std-only so it also compiles as its own crate root in fixture
//! tests.

/// A virtual camera pose in world space. Angles are in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub yaw: f32,
    pub pitch: f32,
}

/// Keep the view from flipping over at the poles.
const PITCH_LIMIT: f32 = 89.0;

/// A fresh camera at the origin, facing positive Z.
pub fn reset() -> Camera {
    Camera {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        yaw: 0.0,
        pitch: 0.0,
    }
}

/// Apply one navigation input to a copy of the camera.
///
/// `w`/`s` move along the view direction, `a`/`d` strafe sideways, `q`/`e`
/// move vertically, and the named arrows rotate the view by five degrees.
/// Unknown inputs leave the pose untouched, which lets a caller feed raw key
/// names without filtering them first.
pub fn apply_move(camera: &Camera, input: &str) -> Camera {
    let mut next = *camera;
    match input {
        "w" => {
            let (dx, dy, dz) = forward(camera, 1.0);
            next.x += dx;
            next.y += dy;
            next.z += dz;
        }
        "s" => {
            let (dx, dy, dz) = forward(camera, -1.0);
            next.x += dx;
            next.y += dy;
            next.z += dz;
        }
        "a" => {
            let (dx, dz) = right(camera);
            next.x -= dx;
            next.z -= dz;
        }
        "d" => {
            let (dx, dz) = right(camera);
            next.x += dx;
            next.z += dz;
        }
        "q" => next.y += 1.0,
        "e" => next.y -= 1.0,
        "left" => next.yaw -= 5.0,
        "right" => next.yaw += 5.0,
        "up" => next.pitch = clamp_pitch(next.pitch + 5.0),
        "down" => next.pitch = clamp_pitch(next.pitch - 5.0),
        _ => {}
    }
    next
}

/// Position delta after moving `distance` along the current view direction.
///
/// Pitch shrinks the horizontal part of the vector, so a steep view trades
/// forward travel for vertical travel while the total length stays `distance`.
pub fn forward(camera: &Camera, distance: f32) -> (f32, f32, f32) {
    let yaw = camera.yaw.to_radians();
    let pitch = camera.pitch.to_radians();
    let horizontal = distance * pitch.cos();
    (
        horizontal * yaw.sin(),
        distance * pitch.sin(),
        horizontal * yaw.cos(),
    )
}

/// Yaw and pitch that would point the camera at `target`.
///
/// Yaw comes from the horizontal offset, while pitch uses the horizontal
/// distance so it is independent of how far away the target is. The result is
/// clamped because a camera cannot look exactly through its own up axis.
pub fn look_at(camera: &Camera, target: (f32, f32, f32)) -> (f32, f32) {
    let dx = target.0 - camera.x;
    let dy = target.1 - camera.y;
    let dz = target.2 - camera.z;
    let horizontal = (dx * dx + dz * dz).sqrt();
    let yaw = dx.atan2(dz).to_degrees();
    let pitch = dy.atan2(horizontal).to_degrees();
    (yaw, clamp_pitch(pitch))
}

/// Project a world point into normalized screen coordinates.
///
/// The result is in the usual normalized-device range with Y pointing up:
/// the center is `(0, 0)` and the edge of the vertical field of view is at
/// `±1`. Points at or behind the camera plane have no perspective image and
/// return `None`; invalid fields of view do the same instead of dividing by
/// zero.
pub fn project(camera: &Camera, point: (f32, f32, f32), fov: f32) -> Option<(f32, f32)> {
    if !fov.is_finite() || fov <= 0.0 || fov >= 180.0 {
        return None;
    }

    let yaw = camera.yaw.to_radians();
    let pitch = camera.pitch.to_radians();
    let (sin_yaw, cos_yaw) = yaw.sin_cos();
    let (sin_pitch, cos_pitch) = pitch.sin_cos();

    // Camera basis: forward follows the view, right stays horizontal, and up
    // is forward crossed with right so the three axes stay perpendicular.
    let forward = (
        cos_pitch * sin_yaw,
        sin_pitch,
        cos_pitch * cos_yaw,
    );
    let right = (cos_yaw, 0.0, -sin_yaw);
    let up = (
        -sin_pitch * sin_yaw,
        cos_pitch,
        -sin_pitch * cos_yaw,
    );

    let dx = point.0 - camera.x;
    let dy = point.1 - camera.y;
    let dz = point.2 - camera.z;

    let depth = dx * forward.0 + dy * forward.1 + dz * forward.2;
    if depth <= 0.0 {
        return None;
    }

    let scale = depth * (fov.to_radians() * 0.5).tan();
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }

    let screen_x = (dx * right.0 + dz * right.2) / scale;
    let screen_y = (dx * up.0 + dy * up.1 + dz * up.2) / scale;
    Some((screen_x, screen_y))
}

/// Apply a sequence of navigation inputs in order.
///
/// Unknown inputs are ignored by [`apply_move`], so a raw key stream can be
/// passed without filtering.
pub fn apply_all(camera: &Camera, inputs: &[&str]) -> Camera {
    inputs
        .iter()
        .fold(*camera, |current, input| apply_move(&current, input))
}

/// Whether `point` is in front of the camera and inside the view.
///
/// `margin` is in normalized coordinates: 1.0 is the field-of-view edge, a
/// smaller value keeps only the center. A point behind the camera or an
/// invalid field of view is never visible.
pub fn visible(camera: &Camera, point: (f32, f32, f32), fov: f32, margin: f32) -> bool {
    match project(camera, point, fov) {
        Some((x, y)) => x.abs() <= margin && y.abs() <= margin,
        None => false,
    }
}

/// One-line pose description for a preview header or test assertion.
pub fn summary(camera: &Camera) -> String {
    format!(
        "camera ({:.1}, {:.1}, {:.1}) yaw {:.0} pitch {:.0}",
        camera.x, camera.y, camera.z, camera.yaw, camera.pitch
    )
}

/// Horizontal right vector, derived by turning forward ninety degrees.
fn right(camera: &Camera) -> (f32, f32) {
    let yaw = camera.yaw.to_radians();
    (yaw.cos(), -yaw.sin())
}

/// Clamp pitch to the range the camera can actually represent.
fn clamp_pitch(pitch: f32) -> f32 {
    pitch.clamp(-PITCH_LIMIT, PITCH_LIMIT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-4,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn reset_starts_at_origin() {
        let camera = reset();
        assert_eq!(camera.x, 0.0);
        assert_eq!(camera.y, 0.0);
        assert_eq!(camera.z, 0.0);
        assert_eq!(camera.yaw, 0.0);
        assert_eq!(camera.pitch, 0.0);
    }

    #[test]
    fn moving_forward_changes_z_and_y_by_direction() {
        let flat = apply_move(&reset(), "w");
        assert_close(flat.z, 1.0);
        assert_close(flat.y, 0.0);

        // With pitch the same input must also climb, not just advance in Z.
        let tilted = Camera {
            pitch: 45.0,
            ..reset()
        };
        let moved = apply_move(&tilted, "w");
        assert!(moved.z > 0.0);
        assert!(moved.y > 0.0);
        assert_close(moved.z, moved.y);

        // Backing up is the exact inverse at the same orientation.
        let back = apply_move(&moved, "s");
        assert_close(back.x, tilted.x);
        assert_close(back.y, tilted.y);
        assert_close(back.z, tilted.z);
    }

    #[test]
    fn strafing_moves_sideways() {
        let right = apply_move(&reset(), "d");
        assert_close(right.x, 1.0);
        assert_close(right.z, 0.0);

        let left = apply_move(&reset(), "a");
        assert_close(left.x, -1.0);
        assert_close(left.z, 0.0);

        // At a right angle the same strafe follows the rotated right vector.
        let turned = Camera {
            yaw: 90.0,
            ..reset()
        };
        let strafed = apply_move(&turned, "d");
        assert_close(strafed.x, 0.0);
        assert_close(strafed.z, -1.0);
    }

    #[test]
    fn yaw_inputs_turn_five_degrees() {
        assert_close(apply_move(&reset(), "left").yaw, -5.0);
        assert_close(apply_move(&reset(), "right").yaw, 5.0);
    }

    #[test]
    fn pitch_is_clamped_at_both_ends() {
        let mut camera = reset();
        for _ in 0..40 {
            camera = apply_move(&camera, "up");
        }
        assert_eq!(camera.pitch, 89.0);

        for _ in 0..40 {
            camera = apply_move(&camera, "down");
        }
        assert_eq!(camera.pitch, -89.0);
    }

    #[test]
    fn unknown_input_leaves_camera_unchanged() {
        let camera = Camera {
            x: 1.0,
            y: 2.0,
            z: 3.0,
            yaw: 4.0,
            pitch: 5.0,
        };
        assert_eq!(apply_move(&camera, "space"), camera);
        assert_eq!(apply_move(&camera, ""), camera);
    }

    #[test]
    fn forward_delta_keeps_distance() {
        let camera = Camera {
            yaw: 37.0,
            pitch: 22.0,
            ..reset()
        };
        let (dx, dy, dz) = forward(&camera, 3.0);
        assert_close((dx * dx + dy * dy + dz * dz).sqrt(), 3.0);
        assert_close(dz, 3.0 * 22.0f32.to_radians().cos() * 37.0f32.to_radians().cos());
    }

    #[test]
    fn look_at_points_toward_target() {
        let (yaw, pitch) = look_at(&reset(), (10.0, 0.0, 10.0));
        assert_close(yaw, 45.0);
        assert_close(pitch, 0.0);

        let (yaw, pitch) = look_at(&reset(), (10.0, 5.0, 0.0));
        assert_close(yaw, 90.0);
        assert!(pitch > 0.0);

        // A target straight overhead would need a 90-degree tilt.
        let (_, pitch) = look_at(&reset(), (0.0, 10.0, 0.0));
        assert_eq!(pitch, 89.0);
    }

    #[test]
    fn project_in_front_and_reject_behind() {
        let camera = reset();
        let center = project(&camera, (0.0, 0.0, 10.0), 90.0).expect("point is visible");
        assert_close(center.0, 0.0);
        assert_close(center.1, 0.0);

        let offset = project(&camera, (1.0, 1.0, 10.0), 90.0).expect("point is visible");
        assert_close(offset.0, 0.1);
        assert_close(offset.1, 0.1);

        assert_eq!(project(&camera, (0.0, 0.0, -1.0), 90.0), None);
        assert_eq!(project(&camera, (0.0, 0.0, 0.0), 90.0), None);
    }

    #[test]
    fn summary_formats_pose() {
        assert_eq!(summary(&reset()), "camera (0.0, 0.0, 0.0) yaw 0 pitch 0");
    }

    #[test]
    fn empty_input_is_a_no_op() {
        let camera = reset();
        assert_eq!(apply_move(&camera, ""), camera);
        assert_eq!(apply_all(&camera, &[]), camera);
        assert_eq!(apply_all(&camera, &["", "bogus"]), camera);
    }

    #[test]
    fn apply_all_chains_the_moves() {
        let camera = reset();
        let once = apply_all(&camera, &["w", "right", "w"]);
        let twice = apply_move(&apply_move(&apply_move(&camera, "w"), "right"), "w");
        assert_eq!(once, twice);
        assert_eq!(once.yaw, 5.0);
    }

    #[test]
    fn visible_checks_the_view_cone() {
        let camera = reset();
        // Straight ahead and inside a 90 degree view.
        assert!(visible(&camera, (0.0, 0.0, 1.0), 90.0, 1.0));
        // Behind the camera, or the camera's own position, is never visible.
        assert!(!visible(&camera, (0.0, 0.0, -1.0), 90.0, 1.0));
        assert!(!visible(&camera, (0.0, 0.0, 0.0), 90.0, 1.0));
        // A point off to the side is outside a narrow margin.
        assert!(!visible(&camera, (1.0, 0.0, 1.0), 90.0, 0.5));
        assert!(visible(&camera, (1.0, 0.0, 1.0), 90.0, 1.5));
        // Invalid fields of view project nothing.
        assert!(!visible(&camera, (0.0, 0.0, 1.0), 0.0, 1.0));
    }
}
