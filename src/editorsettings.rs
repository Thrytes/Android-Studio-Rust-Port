//! Editor preferences for the Settings dialog.
//!
//! The dialog's fields are user-typed, so values arrive out of range or not
//! even numeric (a failed `f32` parse yields NaN). Clamping at this boundary
//! keeps every consumer - text layout, tab rendering, wrapping - free of range
//! checks and cannot be poisoned by a NaN font size.

/// Smallest font size the editor renders legibly.
const MIN_FONT_SIZE: f32 = 8.0;
/// Largest font size that still leaves room for a useful viewport.
const MAX_FONT_SIZE: f32 = 28.0;
/// Font size used when nothing valid was entered.
const DEFAULT_FONT_SIZE: f32 = 13.0;
/// A tab must occupy at least one column.
const MIN_TAB_SIZE: usize = 1;
/// Wider tabs push code off-screen on typical panels.
const MAX_TAB_SIZE: usize = 8;
/// Conventional tab width matching Android/Kotlin sources.
const DEFAULT_TAB_SIZE: usize = 4;

/// Editor preferences edited in the Settings dialog.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EditorSettings {
    /// Font size in points.
    pub font_size: f32,
    /// Tab width in columns.
    pub tab_size: usize,
    /// Whether long lines wrap at the viewport edge.
    pub soft_wrap: bool,
    /// Run the formatter before writing a file.
    pub format_on_save: bool,
    /// Draw the line-number gutter in the editor.
    pub show_line_numbers: bool,
    /// Tint the line that holds the caret.
    pub highlight_current_line: bool,
    /// Draw a ruler above each method after the first in a class body.
    pub show_method_separators: bool,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            font_size: DEFAULT_FONT_SIZE,
            tab_size: DEFAULT_TAB_SIZE,
            soft_wrap: false,
            format_on_save: false,
            show_line_numbers: true,
            highlight_current_line: false,
            show_method_separators: true,
        }
    }
}

impl EditorSettings {
    /// Return these preferences with each numeric field forced into range.
    ///
    /// Wrapping is a plain toggle, so it passes through untouched.
    pub fn clamped(self) -> Self {
        // `f32::clamp` propagates NaN because every comparison against NaN is
        // false; a NaN font size would break text layout downstream, so it
        // falls back to the default instead.
        let font_size = if self.font_size.is_nan() {
            DEFAULT_FONT_SIZE
        } else {
            self.font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
        };
        Self {
            font_size,
            tab_size: self.tab_size.clamp(MIN_TAB_SIZE, MAX_TAB_SIZE),
            soft_wrap: self.soft_wrap,
            format_on_save: self.format_on_save,
            show_line_numbers: self.show_line_numbers,
            highlight_current_line: self.highlight_current_line,
            show_method_separators: self.show_method_separators,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_editorial_normal() {
        let settings = EditorSettings::default();
        assert_eq!(settings.font_size, 13.0);
        assert_eq!(settings.tab_size, 4);
        assert!(!settings.soft_wrap);
        assert!(!settings.format_on_save);
        assert!(settings.show_line_numbers);
        assert!(!settings.highlight_current_line);
        assert!(settings.show_method_separators);
    }

    #[test]
    fn clamps_font_below_and_above_range() {
        let low = EditorSettings {
            font_size: 1.0,
            ..EditorSettings::default()
        };
        assert_eq!(low.clamped().font_size, 8.0);

        let high = EditorSettings {
            font_size: 100.0,
            ..EditorSettings::default()
        };
        assert_eq!(high.clamped().font_size, 28.0);

        // Values already inside the range are kept exactly.
        let inside = EditorSettings {
            font_size: 20.0,
            ..EditorSettings::default()
        };
        assert_eq!(inside.clamped().font_size, 20.0);
    }

    #[test]
    fn nan_font_falls_back_to_default() {
        let settings = EditorSettings {
            font_size: f32::NAN,
            ..EditorSettings::default()
        };
        assert_eq!(settings.clamped().font_size, 13.0);
    }

    #[test]
    fn clamps_tab_size_below_and_above_range() {
        let zero = EditorSettings {
            tab_size: 0,
            ..EditorSettings::default()
        };
        assert_eq!(zero.clamped().tab_size, 1);

        let huge = EditorSettings {
            tab_size: 99,
            ..EditorSettings::default()
        };
        assert_eq!(huge.clamped().tab_size, 8);
    }

    #[test]
    fn soft_wrap_is_untouched() {
        let wrapped = EditorSettings {
            soft_wrap: true,
            ..EditorSettings::default()
        };
        assert!(wrapped.clamped().soft_wrap);

        let unwrapped = EditorSettings {
            soft_wrap: false,
            ..EditorSettings::default()
        };
        assert!(!unwrapped.clamped().soft_wrap);
    }
}
