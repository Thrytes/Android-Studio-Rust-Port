//! Animation controllers, easing curves, and value interpolation (`Tween`).
//!
//! Pure-Rust time-stepped animation primitives decoupled from any host event
//! loop. Call `AnimationController::tick(dt_secs)` each frame to advance state.

use crate::color::Color;

/// Playback state of an `AnimationController`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnimationStatus {
    /// Stopped at the beginning (`value == 0.0`).
    #[default]
    Dismissed,
    /// Advancing toward `1.0`.
    Forward,
    /// Moving backward toward `0.0`.
    Reverse,
    /// Stopped at the end (`value == 1.0`).
    Completed,
}

/// Parametric easing curve mapping normalized progress `t ∈ [0.0, 1.0]` to an
/// eased output in `[0.0, 1.0]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Curve {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
}

impl Curve {
    /// Evaluates the curve at normalized time `t` (clamped to `[0.0, 1.0]`).
    #[inline]
    pub fn transform(&self, t: f32) -> f32 {
        let t = sanitize_unit(t);
        match self {
            Curve::Linear => t,
            Curve::EaseIn => t * t * t,
            Curve::EaseOut => {
                let inv = 1.0 - t;
                1.0 - inv * inv * inv
            }
            Curve::EaseInOut => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    let f = -2.0 * t + 2.0;
                    1.0 - (f * f * f) * 0.5
                }
            }
        }
    }
}

/// Linearly interpolates between `begin` and `end` at `t` (clamped to `[0.0, 1.0]`).
#[inline]
pub fn lerp_f32(begin: f32, end: f32, t: f32) -> f32 {
    let t = sanitize_unit(t);
    begin + (end - begin) * t
}

/// Linearly interpolates between two `Color` values at `t` (clamped to `[0.0, 1.0]`).
#[inline]
pub fn lerp_color(begin: Color, end: Color, t: f32) -> Color {
    begin.lerp(end, sanitize_unit(t))
}

/// Generic interpolation range mapping `[0.0, 1.0]` onto `[begin, end]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tween<T> {
    pub begin: T,
    pub end: T,
}

impl<T> Tween<T> {
    pub const fn new(begin: T, end: T) -> Self {
        Self { begin, end }
    }
}

impl Tween<f32> {
    /// Interpolates between `begin` and `end` at normalized `t ∈ [0.0, 1.0]`.
    #[inline]
    pub fn lerp(&self, t: f32) -> f32 {
        lerp_f32(self.begin, self.end, t)
    }

    /// Evaluates this tween using a controller's curved value.
    #[inline]
    pub fn evaluate(&self, controller: &AnimationController) -> f32 {
        self.lerp(controller.curved_value())
    }
}

impl Tween<Color> {
    /// Interpolates between `begin` and `end` colors at normalized `t ∈ [0.0, 1.0]`.
    #[inline]
    pub fn lerp(&self, t: f32) -> Color {
        lerp_color(self.begin, self.end, t)
    }

    /// Evaluates this color tween using a controller's curved value.
    #[inline]
    pub fn evaluate(&self, controller: &AnimationController) -> Color {
        self.lerp(controller.curved_value())
    }
}

/// Time-stepped animation driver producing normalized progress in `[0.0, 1.0]`.
#[derive(Debug, Clone, PartialEq)]
pub struct AnimationController {
    pub duration_secs: f32,
    pub value: f32,
    pub status: AnimationStatus,
    pub curve: Curve,
    repeating: bool,
    reverse_on_repeat: bool,
}

impl AnimationController {
    /// Creates a dismissed controller with the given duration in seconds.
    pub fn new(duration_secs: f32) -> Self {
        let dur = if duration_secs.is_nan() || duration_secs < 0.0 {
            0.0
        } else {
            duration_secs
        };
        Self {
            duration_secs: dur,
            value: 0.0,
            status: AnimationStatus::Dismissed,
            curve: Curve::Linear,
            repeating: false,
            reverse_on_repeat: false,
        }
    }

    pub fn with_curve(mut self, curve: Curve) -> Self {
        self.curve = curve;
        self
    }

    pub fn with_value(mut self, value: f32) -> Self {
        self.value = sanitize_unit(value);
        self
    }

    #[inline]
    pub fn value(&self) -> f32 {
        self.value
    }

    /// Returns `self.value` transformed by `self.curve`.
    #[inline]
    pub fn curved_value(&self) -> f32 {
        self.curve.transform(self.value)
    }

    #[inline]
    pub fn status(&self) -> AnimationStatus {
        self.status
    }

    #[inline]
    pub fn is_animating(&self) -> bool {
        matches!(self.status, AnimationStatus::Forward | AnimationStatus::Reverse)
    }

    #[inline]
    pub fn is_repeating(&self) -> bool {
        self.repeating
    }

    /// Starts playing forward toward `1.0`.
    pub fn forward(&mut self) {
        self.repeating = false;
        self.reverse_on_repeat = false;
        if self.value >= 1.0 {
            self.status = AnimationStatus::Completed;
        } else {
            self.status = AnimationStatus::Forward;
        }
    }

    /// Starts playing backward toward `0.0`.
    pub fn reverse(&mut self) {
        self.repeating = false;
        self.reverse_on_repeat = false;
        if self.value <= 0.0 {
            self.status = AnimationStatus::Dismissed;
        } else {
            self.status = AnimationStatus::Reverse;
        }
    }

    /// Loops continuously from `0.0` to `1.0`.
    pub fn repeat(&mut self) {
        self.repeating = true;
        self.reverse_on_repeat = false;
        self.status = AnimationStatus::Forward;
    }

    /// Loops continuously back and forth between `0.0` and `1.0` (ping-pong).
    pub fn repeat_reverse(&mut self) {
        self.repeating = true;
        self.reverse_on_repeat = true;
        if !self.is_animating() {
            self.status = if self.value >= 1.0 {
                AnimationStatus::Reverse
            } else {
                AnimationStatus::Forward
            };
        }
    }

    /// Stops playback at the current `value`.
    pub fn stop(&mut self) {
        self.repeating = false;
        self.reverse_on_repeat = false;
        self.status = if self.value >= 1.0 {
            AnimationStatus::Completed
        } else {
            AnimationStatus::Dismissed
        };
    }

    /// Resets `value` to `0.0` and stops playback.
    pub fn reset(&mut self) {
        self.value = 0.0;
        self.repeating = false;
        self.reverse_on_repeat = false;
        self.status = AnimationStatus::Dismissed;
    }

    /// Advances the animation by `dt_secs`. Returns `true` if `value` changed.
    pub fn tick(&mut self, dt_secs: f32) -> bool {
        if !self.is_animating() || dt_secs.is_nan() || dt_secs <= 0.0 {
            return false;
        }

        let prev = self.value;
        if self.duration_secs <= f32::EPSILON {
            match self.status {
                AnimationStatus::Forward => {
                    self.value = 1.0;
                    if !self.repeating {
                        self.status = AnimationStatus::Completed;
                    }
                }
                AnimationStatus::Reverse => {
                    self.value = 0.0;
                    if !self.repeating {
                        self.status = AnimationStatus::Dismissed;
                    }
                }
                _ => {}
            }
            return (self.value - prev).abs() > f32::EPSILON;
        }

        let delta = dt_secs / self.duration_secs;
        match self.status {
            AnimationStatus::Forward => {
                let next = self.value + delta;
                if next >= 1.0 {
                    if self.repeating {
                        if self.reverse_on_repeat {
                            let overshoot = (next - 1.0).rem_euclid(2.0);
                            if overshoot <= 1.0 {
                                self.value = 1.0 - overshoot;
                                self.status = AnimationStatus::Reverse;
                            } else {
                                self.value = overshoot - 1.0;
                                self.status = AnimationStatus::Forward;
                            }
                        } else {
                            self.value = next.rem_euclid(1.0);
                        }
                    } else {
                        self.value = 1.0;
                        self.status = AnimationStatus::Completed;
                    }
                } else {
                    self.value = next;
                }
            }
            AnimationStatus::Reverse => {
                let next = self.value - delta;
                if next <= 0.0 {
                    if self.repeating {
                        if self.reverse_on_repeat {
                            let overshoot = (-next).rem_euclid(2.0);
                            if overshoot <= 1.0 {
                                self.value = overshoot;
                                self.status = AnimationStatus::Forward;
                            } else {
                                self.value = 2.0 - overshoot;
                                self.status = AnimationStatus::Reverse;
                            }
                        } else {
                            self.value = next.rem_euclid(1.0);
                        }
                    } else {
                        self.value = 0.0;
                        self.status = AnimationStatus::Dismissed;
                    }
                } else {
                    self.value = next;
                }
            }
            AnimationStatus::Dismissed | AnimationStatus::Completed => return false,
        }

        (self.value - prev).abs() > f32::EPSILON || self.repeating
    }
}

#[inline]
fn sanitize_unit(t: f32) -> f32 {
    if t.is_nan() {
        0.0
    } else {
        t.clamp(0.0, 1.0)
    }
}
