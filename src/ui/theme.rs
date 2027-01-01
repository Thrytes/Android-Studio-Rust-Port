//! Design tokens for Rust Studio's Android Studio / IntelliJ New UI shell.
//! Two first-class cohesive palettes: **Islands Dark** and **Clean Light**.

use eframe::egui::Color32;

pub const RADIUS_SM: u8 = 5;
pub const RADIUS_MD: u8 = 6;
pub const RADIUS_ISLAND: u8 = 10;
pub const RADIUS_MODAL: u8 = 12;

pub const RAIL_WIDTH: f32 = 44.0;
pub const TOOLBAR_HEIGHT: f32 = 42.0;
pub const STATUS_HEIGHT: f32 = 26.0;

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub canvas: Color32,
    pub island: Color32,
    pub elevated: Color32,
    pub toolbar: Color32,
    pub border: Color32,
    pub border_subtle: Color32,
    pub field: Color32,
    pub hover: Color32,
    pub selected: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub run_green: Color32,
    pub warning: Color32,
    pub error: Color32,
    pub text: Color32,
    pub text_bright: Color32,
    pub text_muted: Color32,
}

/// Rich obsidian dark palette matching Rust Studio's target desktop layout.
pub const ISLANDS_DARK: Palette = Palette {
    canvas: Color32::from_rgb(0x16, 0x17, 0x1B),
    island: Color32::from_rgb(0x1A, 0x1B, 0x20),
    elevated: Color32::from_rgb(0x22, 0x23, 0x29),
    toolbar: Color32::from_rgb(0x1E, 0x1F, 0x24),
    border: Color32::from_rgb(0x2E, 0x30, 0x38),
    border_subtle: Color32::from_rgb(0x25, 0x27, 0x2E),
    field: Color32::from_rgb(0x17, 0x18, 0x1D),
    hover: Color32::from_rgb(0x2A, 0x2C, 0x34),
    selected: Color32::from_rgb(0x2B, 0x39, 0x54),
    accent: Color32::from_rgb(0x3E, 0x6F, 0xF4),
    accent_soft: Color32::from_rgb(0x1F, 0x2D, 0x4D),
    run_green: Color32::from_rgb(0x3F, 0xB9, 0x71),
    warning: Color32::from_rgb(0xD9, 0xAB, 0x45),
    error: Color32::from_rgb(0xF0, 0x58, 0x68),
    text: Color32::from_rgb(0xC8, 0xCA, 0xD0),
    text_bright: Color32::from_rgb(0xEC, 0xEE, 0xF2),
    text_muted: Color32::from_rgb(0x7E, 0x82, 0x8C),
};

/// IntelliJ / Android Studio New UI — Clean Light.
pub const CLEAN_LIGHT: Palette = Palette {
    canvas: Color32::from_rgb(0xEB, 0xED, 0xF0),
    island: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    elevated: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    toolbar: Color32::from_rgb(0xF7, 0xF8, 0xFA),
    border: Color32::from_rgb(0xD5, 0xDA, 0xE2),
    border_subtle: Color32::from_rgb(0xE5, 0xE8, 0xEE),
    field: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    hover: Color32::from_rgb(0xEC, 0xEF, 0xF4),
    selected: Color32::from_rgb(0xD4, 0xE2, 0xFF),
    accent: Color32::from_rgb(0x35, 0x74, 0xF0),
    accent_soft: Color32::from_rgb(0xE6, 0xEE, 0xFE),
    run_green: Color32::from_rgb(0x2E, 0x8B, 0x57),
    warning: Color32::from_rgb(0xB5, 0x7C, 0x00),
    error: Color32::from_rgb(0xCF, 0x22, 0x2E),
    text: Color32::from_rgb(0x24, 0x29, 0x2F),
    text_bright: Color32::from_rgb(0x11, 0x18, 0x27),
    text_muted: Color32::from_rgb(0x5D, 0x66, 0x73),
};

#[inline]
pub fn palette(light: bool) -> Palette {
    if light { CLEAN_LIGHT } else { ISLANDS_DARK }
}
