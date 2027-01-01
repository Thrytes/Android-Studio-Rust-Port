//! Appearance palette, Windows dark/light detection, DWM frame integration,
//! and DPI-scaled Segoe UI font helpers for REMU's native Win32 windows.

use std::ffi::c_void;
use std::mem::size_of;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWINDOWATTRIBUTE, DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, DeleteObject, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, FF_DONTCARE, HFONT, OUT_DEFAULT_PRECIS,
};
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD,
};

/// `DWMWA_BORDER_COLOR` (Windows 11 build 22000+).
const DWMWA_BORDER_COLOR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(34);
/// `DWMWA_CAPTION_COLOR` (Windows 11 build 22000+).
const DWMWA_CAPTION_COLOR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(35);
/// `DWMWA_TEXT_COLOR` (Windows 11 build 22000+).
const DWMWA_TEXT_COLOR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(36);
/// `DWMWA_WINDOW_CORNER_PREFERENCE` (Windows 11 build 22000+).
const DWMWA_WINDOW_CORNER_PREFERENCE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(33);
const DWMWCP_ROUND: u32 = 2;

/// User-selectable appearance mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemeMode {
    pub(crate) fn is_dark(self) -> bool {
        match self {
            Self::System => system_prefers_dark(),
            Self::Dark => true,
            Self::Light => false,
        }
    }

    pub(crate) fn palette(self) -> ThemePalette {
        if self.is_dark() {
            ThemePalette::dark()
        } else {
            ThemePalette::light()
        }
    }
}

/// RGB triple converted cleanly to Win32 `COLORREF` (`0x00BBGGRR`) or DIB pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub(crate) const fn hex(v: u32) -> Self {
        Self {
            r: ((v >> 16) & 0xFF) as u8,
            g: ((v >> 8) & 0xFF) as u8,
            b: (v & 0xFF) as u8,
        }
    }

    pub(crate) const fn colorref(self) -> COLORREF {
        COLORREF((self.r as u32) | ((self.g as u32) << 8) | ((self.b as u32) << 16))
    }
}

/// Restrained modern color tokens for both dark and light appearances.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ThemePalette {
    pub is_dark: bool,
    /// Display canvas letterbox/pillarbox margin surface.
    pub canvas_bg: Rgb,
    /// Subtle 1px frame around the live Android screen.
    pub screen_frame: Rgb,
    /// Vertical toolbar rail surface.
    pub toolbar_bg: Rgb,
    /// Hairline border between display canvas and toolbar / dividers.
    pub border: Rgb,
    /// Subtle group separator inside toolbar and panel.
    pub separator: Rgb,
    /// Toolbar button hover fill.
    pub btn_hover: Rgb,
    /// Toolbar button pressed fill.
    pub btn_pressed: Rgb,
    /// Toolbar button active/toggled fill.
    pub btn_active_bg: Rgb,
    /// Primary brand/selection accent.
    pub accent: Rgb,
    /// Primary icon & heading text ink.
    pub text_primary: Rgb,
    /// Secondary label / hint text ink.
    pub text_secondary: Rgb,
    /// Disabled icon & text ink.
    pub text_disabled: Rgb,
    /// Panel window background.
    pub panel_bg: Rgb,
    /// Elevated card surface inside Settings panel.
    pub card_bg: Rgb,
    /// Input control (EDIT/LISTBOX) background.
    pub input_bg: Rgb,
    /// Toast / startup pill background.
    pub pill_bg: Rgb,
    /// Toast / startup pill border.
    pub pill_border: Rgb,
}

impl ThemePalette {
    pub(crate) const fn dark() -> Self {
        Self {
            is_dark: true,
            canvas_bg: Rgb::hex(0x0E1014),
            screen_frame: Rgb::hex(0x232730),
            toolbar_bg: Rgb::hex(0x16191F),
            border: Rgb::hex(0x303643),
            separator: Rgb::hex(0x282D38),
            btn_hover: Rgb::hex(0x252B36),
            btn_pressed: Rgb::hex(0x303848),
            btn_active_bg: Rgb::hex(0x1B3352),
            accent: Rgb::hex(0x5EA8FF),
            text_primary: Rgb::hex(0xE6E9EF),
            text_secondary: Rgb::hex(0x9BA4B5),
            text_disabled: Rgb::hex(0x565F70),
            panel_bg: Rgb::hex(0x14171C),
            card_bg: Rgb::hex(0x1B1F27),
            input_bg: Rgb::hex(0x101318),
            pill_bg: Rgb::hex(0x232936),
            pill_border: Rgb::hex(0x414B5F),
        }
    }

    pub(crate) const fn light() -> Self {
        Self {
            is_dark: false,
            canvas_bg: Rgb::hex(0xE9ECEF),
            screen_frame: Rgb::hex(0xC6CDD8),
            toolbar_bg: Rgb::hex(0xF3F4F7),
            border: Rgb::hex(0xD3D9E3),
            separator: Rgb::hex(0xDAE0E9),
            btn_hover: Rgb::hex(0xE5E9F0),
            btn_pressed: Rgb::hex(0xD7DEE8),
            btn_active_bg: Rgb::hex(0xDCEBFF),
            accent: Rgb::hex(0x1A6DD8),
            text_primary: Rgb::hex(0x1F2430),
            text_secondary: Rgb::hex(0x556070),
            text_disabled: Rgb::hex(0xA0A8B5),
            panel_bg: Rgb::hex(0xF4F6F9),
            card_bg: Rgb::hex(0xFFFFFF),
            input_bg: Rgb::hex(0xFFFFFF),
            pill_bg: Rgb::hex(0x1D222B),
            pill_border: Rgb::hex(0x3B4354),
        }
    }
}

/// Reads Windows' app theme preference (`AppsUseLightTheme`).
/// Defaults to dark mode if the key cannot be read (consistent with dev IDEs).
pub(crate) fn system_prefers_dark() -> bool {
    let subkey = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let value = to_wide("AppsUseLightTheme");
    let mut data: u32 = 0;
    let mut size: u32 = size_of::<u32>() as u32;
    // SAFETY: reading a single DWORD from HKCU into stack-local storage.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut data as *mut u32).cast::<c_void>()),
            Some(&mut size),
        )
    };
    if status.is_err() {
        true
    } else {
        data == 0
    }
}

/// Applies immersive dark/light title bar and Windows 11 caption/border styling.
/// Safely no-ops on older Windows builds that do not support a given attribute.
pub(crate) fn apply_window_chrome(hwnd: HWND, palette: ThemePalette) {
    let dark: i32 = if palette.is_dark { 1 } else { 0 };
    // SAFETY: passing a pointer to a stack-local i32 with matching byte size.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const i32).cast::<c_void>(),
            size_of::<i32>() as u32,
        );
        let caption = palette.toolbar_bg.colorref().0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&caption as *const u32).cast::<c_void>(),
            size_of::<u32>() as u32,
        );
        let text = palette.text_primary.colorref().0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            (&text as *const u32).cast::<c_void>(),
            size_of::<u32>() as u32,
        );
        let border = palette.border.colorref().0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&border as *const u32).cast::<c_void>(),
            size_of::<u32>() as u32,
        );
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&round as *const u32).cast::<c_void>(),
            size_of::<u32>() as u32,
        );
    }
}

/// DPI-scaled `Segoe UI` font bundle owned by a top-level window.
pub(crate) struct UiFonts {
    pub body: HFONT,
    pub body_semibold: HFONT,
    pub heading: HFONT,
    pub caption: HFONT,
    pub dpi: u32,
}

impl UiFonts {
    pub(crate) fn new(dpi: u32) -> Self {
        let dpi = if dpi == 0 { 96 } else { dpi };
        Self {
            body: create_ui_font(dpi, 13, 400),
            body_semibold: create_ui_font(dpi, 13, 600),
            heading: create_ui_font(dpi, 16, 600),
            caption: create_ui_font(dpi, 12, 400),
            dpi,
        }
    }

    pub(crate) fn rebuild_if_needed(&mut self, dpi: u32) {
        let dpi = if dpi == 0 { 96 } else { dpi };
        if self.dpi != dpi {
            *self = Self::new(dpi);
        }
    }
}

impl Drop for UiFonts {
    fn drop(&mut self) {
        for font in [self.body, self.body_semibold, self.heading, self.caption] {
            if !font.is_invalid() {
                // SAFETY: each font was created exclusively by `CreateFontW`.
                let _ = unsafe { DeleteObject(font.into()) };
            }
        }
    }
}

fn create_ui_font(dpi: u32, logical_px: i32, weight: i32) -> HFONT {
    let height = -((logical_px as f32 * dpi as f32 / 96.0).round() as i32).max(9);
    let face = to_wide("Segoe UI");
    // SAFETY: NUL-terminated font face name; caller owns the returned HFONT.
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            PCWSTR(face.as_ptr()),
        )
    }
}

pub(crate) fn scale_px(logical: i32, dpi: u32) -> i32 {
    let dpi = if dpi == 0 { 96 } else { dpi };
    ((logical as f32 * dpi as f32) / 96.0).round() as i32
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
