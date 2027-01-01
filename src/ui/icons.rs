//! Crisp anti-aliased vector icons drawn with `egui::Painter` at any DPI.
//! Replaces legacy ASCII letter buttons (`P`, `S`, `B`, `L`, `<`, `>`).

use eframe::egui::{self, pos2, Color32, Painter, Rect, Shape, Stroke};

fn stroke(color: Color32) -> Stroke {
    Stroke::new(1.5, color)
}

pub fn folder(p: &Painter, r: Rect, c: Color32) {
    let s = stroke(c);
    let r = r.shrink(r.width() * 0.22);
    let tab_y = r.min.y + r.height() * 0.26;
    let pts = vec![
        pos2(r.min.x, r.max.y),
        pos2(r.min.x, r.min.y),
        pos2(r.min.x + r.width() * 0.42, r.min.y),
        pos2(r.min.x + r.width() * 0.54, tab_y),
        pos2(r.max.x, tab_y),
        pos2(r.max.x, r.max.y),
    ];
    p.add(Shape::closed_line(pts, s));
}

pub fn structure(p: &Painter, r: Rect, c: Color32) {
    let s = stroke(c);
    let r = r.shrink(r.width() * 0.24);
    let x0 = r.min.x;
    let x1 = r.max.x;
    p.circle_stroke(pos2(x0 + 2.5, r.min.y + 2.5), 2.0, s);
    p.line_segment([pos2(x0 + 6.5, r.min.y + 2.5), pos2(x1, r.min.y + 2.5)], s);
    p.line_segment([pos2(x0 + 2.5, r.min.y + 5.0), pos2(x0 + 2.5, r.max.y - 2.0)], s);
    p.line_segment([pos2(x0 + 2.5, r.center().y), pos2(x0 + 6.5, r.center().y)], s);
    p.line_segment([pos2(x0 + 7.5, r.center().y), pos2(x1, r.center().y)], s);
    p.line_segment([pos2(x0 + 2.5, r.max.y - 2.0), pos2(x0 + 6.5, r.max.y - 2.0)], s);
    p.line_segment([pos2(x0 + 7.5, r.max.y - 2.0), pos2(x1 - 2.0, r.max.y - 2.0)], s);
}

pub fn build(p: &Painter, r: Rect, c: Color32) {
    let s = stroke(c);
    let r = r.shrink(r.width() * 0.23);
    // Hammer head + angled handle
    p.line_segment([pos2(r.min.x + 1.0, r.max.y - 1.0), pos2(r.center().x + 1.0, r.center().y - 1.0)], Stroke::new(1.8, c));
    p.line_segment([pos2(r.min.x + 3.0, r.min.y + 4.0), pos2(r.max.x - 1.0, r.min.y + 1.0)], Stroke::new(2.0, c));
    p.line_segment([pos2(r.center().x + 1.0, r.min.y + 2.5), pos2(r.max.x - 2.0, r.center().y)], s);
}

pub fn logcat(p: &Painter, r: Rect, c: Color32) {
    let s = stroke(c);
    let r = r.shrink(r.width() * 0.24);
    for (i, w) in [1.0f32, 0.72, 0.88, 0.6].iter().enumerate() {
        let y = r.min.y + (r.height() / 3.0) * i as f32;
        p.line_segment([pos2(r.min.x, y), pos2(r.min.x + r.width() * w, y)], s);
    }
}

pub fn terminal(p: &Painter, r: Rect, c: Color32) {
    let s = stroke(c);
    let r = r.shrink(r.width() * 0.24);
    let cy = r.center().y;
    p.line_segment([pos2(r.min.x, cy - 4.0), pos2(r.min.x + 4.5, cy)], s);
    p.line_segment([pos2(r.min.x + 4.5, cy), pos2(r.min.x, cy + 4.0)], s);
    p.line_segment([pos2(r.min.x + 6.5, cy + 4.0), pos2(r.max.x, cy + 4.0)], s);
}

pub fn debug(p: &Painter, r: Rect, c: Color32) {
    let s = stroke(c);
    let center = r.center();
    let rad = r.width() * 0.17;
    p.circle_stroke(center, rad, s);
    p.line_segment([pos2(center.x - rad - 3.0, center.y), pos2(center.x - rad, center.y)], s);
    p.line_segment([pos2(center.x + rad, center.y), pos2(center.x + rad + 3.0, center.y)], s);
    p.line_segment([pos2(center.x - rad - 2.0, center.y - 4.0), pos2(center.x - rad + 0.5, center.y - 2.0)], s);
    p.line_segment([pos2(center.x + rad + 2.0, center.y - 4.0), pos2(center.x + rad - 0.5, center.y - 2.0)], s);
    p.line_segment([pos2(center.x - rad - 2.0, center.y + 4.0), pos2(center.x - rad + 0.5, center.y + 2.0)], s);
    p.line_segment([pos2(center.x + rad + 2.0, center.y + 4.0), pos2(center.x + rad - 0.5, center.y + 2.0)], s);
}

pub fn phone(p: &Painter, r: Rect, c: Color32) {
    let s = stroke(c);
    let rr = Rect::from_center_size(r.center(), egui::vec2(r.width() * 0.36, r.height() * 0.56));
    p.rect_stroke(rr, egui::CornerRadius::same(2), s, egui::StrokeKind::Inside);
    p.line_segment([pos2(rr.center().x - 2.0, rr.max.y - 2.5), pos2(rr.center().x + 2.0, rr.max.y - 2.5)], s);
}

pub fn settings(p: &Painter, r: Rect, c: Color32) {
    let s = stroke(c);
    let ctr = r.center();
    let outer = r.width() * 0.24;
    let inner = r.width() * 0.11;
    p.circle_stroke(ctr, inner, s);
    for i in 0..8 {
        let a = (i as f32) * std::f32::consts::FRAC_PI_4;
        let p0 = pos2(ctr.x + a.cos() * (outer - 2.6), ctr.y + a.sin() * (outer - 2.6));
        let p1 = pos2(ctr.x + a.cos() * (outer + 0.6), ctr.y + a.sin() * (outer + 0.6));
        p.line_segment([p0, p1], Stroke::new(1.8, c));
    }
}

pub fn plugins(p: &Painter, r: Rect, c: Color32) {
    let s = stroke(c);
    let r = r.shrink(r.width() * 0.24);
    let half = r.width() * 0.43;
    let cr = egui::CornerRadius::same(1);
    p.rect_stroke(Rect::from_min_size(r.min, egui::vec2(half, half)), cr, s, egui::StrokeKind::Inside);
    p.rect_stroke(Rect::from_min_size(pos2(r.max.x - half, r.min.y), egui::vec2(half, half)), cr, s, egui::StrokeKind::Inside);
    p.rect_stroke(Rect::from_min_size(pos2(r.min.x, r.max.y - half), egui::vec2(half, half)), cr, s, egui::StrokeKind::Inside);
    p.rect_stroke(Rect::from_min_size(pos2(r.max.x - half, r.max.y - half), egui::vec2(half, half)), cr, s, egui::StrokeKind::Inside);
}

pub fn play(p: &Painter, r: Rect, c: Color32) {
    let r = r.shrink(r.width() * 0.26);
    p.add(Shape::convex_polygon(
        vec![pos2(r.min.x + 1.5, r.min.y), pos2(r.max.x, r.center().y), pos2(r.min.x + 1.5, r.max.y)],
        c,
        Stroke::NONE,
    ));
}

pub fn search(p: &Painter, r: Rect, c: Color32) {
    let s = stroke(c);
    let ctr = pos2(r.center().x - 1.5, r.center().y - 1.5);
    let rad = r.width() * 0.18;
    p.circle_stroke(ctr, rad, s);
    p.line_segment([pos2(ctr.x + rad * 0.72, ctr.y + rad * 0.72), pos2(r.center().x + rad * 1.45, r.center().y + rad * 1.45)], s);
}

pub fn chevron_left(p: &Painter, r: Rect, c: Color32) {
    let s = stroke(c);
    let ctr = r.center();
    p.line_segment([pos2(ctr.x + 2.5, ctr.y - 4.5), pos2(ctr.x - 2.5, ctr.y)], s);
    p.line_segment([pos2(ctr.x - 2.5, ctr.y), pos2(ctr.x + 2.5, ctr.y + 4.5)], s);
}

pub fn chevron_right(p: &Painter, r: Rect, c: Color32) {
    let s = stroke(c);
    let ctr = r.center();
    p.line_segment([pos2(ctr.x - 2.5, ctr.y - 4.5), pos2(ctr.x + 2.5, ctr.y)], s);
    p.line_segment([pos2(ctr.x + 2.5, ctr.y), pos2(ctr.x - 2.5, ctr.y + 4.5)], s);
}

pub fn chevron_down(p: &Painter, r: Rect, c: Color32) {
    let s = stroke(c);
    let ctr = r.center();
    p.line_segment([pos2(ctr.x - 4.5, ctr.y - 2.0), pos2(ctr.x, ctr.y + 2.5)], s);
    p.line_segment([pos2(ctr.x, ctr.y + 2.5), pos2(ctr.x + 4.5, ctr.y - 2.0)], s);
}

// ---------------------------------------------------------------------------
// Project tree & editor tab vector icons (folders, chevrons, file types)
// ---------------------------------------------------------------------------

use crate::fileicons::IconPackStyle;

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let inv = 1.0 - t;
    Color32::from_rgba_unmultiplied(
        (a.r() as f32 * inv + b.r() as f32 * t).round() as u8,
        (a.g() as f32 * inv + b.g() as f32 * t).round() as u8,
        (a.b() as f32 * inv + b.b() as f32 * t).round() as u8,
        (a.a() as f32 * inv + b.a() as f32 * t).round() as u8,
    )
}

fn with_alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// Crisp small disclosure chevron (`›` / `⌄`) for tree folders.
pub fn tree_chevron(p: &Painter, r: Rect, expanded: bool, c: Color32) {
    let s = Stroke::new(1.35, c);
    let ctr = r.center();
    if expanded {
        p.line_segment([pos2(ctr.x - 3.3, ctr.y - 1.5), pos2(ctr.x, ctr.y + 1.9)], s);
        p.line_segment([pos2(ctr.x, ctr.y + 1.9), pos2(ctr.x + 3.3, ctr.y - 1.5)], s);
    } else {
        p.line_segment([pos2(ctr.x - 1.5, ctr.y - 3.3), pos2(ctr.x + 1.9, ctr.y)], s);
        p.line_segment([pos2(ctr.x + 1.9, ctr.y), pos2(ctr.x - 1.5, ctr.y + 3.3)], s);
    }
}

/// Semantic folder icon color matching IntelliJ / Android Studio New UI conventions.
fn folder_accent(name: &str, light: bool) -> (Color32, Option<FolderBadge>) {
    let lower = name.to_ascii_lowercase();
    let base = match lower.as_str() {
        "src" | "main" | "java" | "kotlin" | "kt" | "lib" => {
            (if light { Color32::from_rgb(0x3B, 0x76, 0xD8) } else { Color32::from_rgb(0x5B, 0x9B, 0xF5) }, Some(FolderBadge::Source))
        }
        "res" | "resources" | "assets" | "raw" | "font" | "fonts" => {
            (if light { Color32::from_rgb(0x2E, 0x8F, 0x66) } else { Color32::from_rgb(0x54, 0xB8, 0x8A) }, Some(FolderBadge::Resources))
        }
        "layout" | "drawable" | "drawable-v24" | "mipmap" | "values" | "values-night" | "xml" | "color" | "menu" | "anim" | "animator" | "navigation" => {
            (if light { Color32::from_rgb(0x34, 0x8F, 0x88) } else { Color32::from_rgb(0x56, 0xBC, 0xB4) }, None)
        }
        "test" | "tests" | "androidtest" | "unittest" | "spec" => {
            (if light { Color32::from_rgb(0x37, 0x8C, 0x4A) } else { Color32::from_rgb(0x5F, 0xB8, 0x70) }, Some(FolderBadge::Test))
        }
        "gradle" | ".gradle" => {
            (if light { Color32::from_rgb(0x23, 0x87, 0x8A) } else { Color32::from_rgb(0x49, 0xB6, 0xB8) }, None)
        }
        "build" | "target" | "out" | "dist" => {
            (if light { Color32::from_rgb(0xB8, 0x7B, 0x2F) } else { Color32::from_rgb(0xD4, 0x9B, 0x52) }, None)
        }
        ".git" | ".github" => {
            (if light { Color32::from_rgb(0xC9, 0x52, 0x38) } else { Color32::from_rgb(0xE0, 0x72, 0x58) }, None)
        }
        "app" | "android" => {
            (if light { Color32::from_rgb(0x2E, 0x8B, 0x57) } else { Color32::from_rgb(0x57, 0xB8, 0x79) }, Some(FolderBadge::Module))
        }
        "docs" | "doc" => {
            (if light { Color32::from_rgb(0x6E, 0x67, 0xB8) } else { Color32::from_rgb(0x95, 0x8F, 0xDE) }, None)
        }
        "scripts" | "bin" | "tools" => {
            (if light { Color32::from_rgb(0x8C, 0x6F, 0x3E) } else { Color32::from_rgb(0xBD, 0x9B, 0x60) }, None)
        }
        _ if lower.starts_with('.') => {
            (if light { Color32::from_rgb(0x7A, 0x82, 0x90) } else { Color32::from_rgb(0x7F, 0x86, 0x94) }, None)
        }
        _ => {
            (if light { Color32::from_rgb(0x6B, 0x75, 0x85) } else { Color32::from_rgb(0x94, 0x9C, 0xAA) }, None)
        }
    };
    base
}

#[derive(Clone, Copy)]
enum FolderBadge {
    Source,
    Resources,
    Test,
    Module,
}

/// Clean outlined folder icon matching the obsidian target layout so colored file icons stand out.
pub fn folder_icon(
    p: &Painter,
    r: Rect,
    name: &str,
    expanded: bool,
    style: IconPackStyle,
    light: bool,
) {
    let (accent, badge) = folder_accent(name, light);
    let side = r.width().min(r.height());
    let shrink = match style {
        IconPackStyle::CompactIde => side * 0.14,
        _ => side * 0.08,
    };
    let b = Rect::from_center_size(r.center(), egui::vec2(side - shrink * 2.0, (side - shrink * 2.0) * 0.80));
    let tab_y = b.min.y + b.height() * 0.27;
    let neutral = if light {
        Color32::from_rgb(0x63, 0x6B, 0x78)
    } else {
        Color32::from_rgb(0x8D, 0x94, 0xA2)
    };
    let stroke_c = match style {
        IconPackStyle::Default => neutral,
        IconPackStyle::MaterialOutline => accent,
        IconPackStyle::CompactIde => lerp_color(neutral, accent, 0.35),
    };
    let fill_c = if matches!(style, IconPackStyle::MaterialOutline) {
        with_alpha(accent, if light { 30 } else { 38 })
    } else if expanded {
        with_alpha(neutral, if light { 28 } else { 32 })
    } else {
        with_alpha(neutral, if light { 14 } else { 18 })
    };
    let outline = vec![
        pos2(b.min.x, b.max.y),
        pos2(b.min.x, b.min.y),
        pos2(b.min.x + b.width() * 0.40, b.min.y),
        pos2(b.min.x + b.width() * 0.52, tab_y),
        pos2(b.max.x, tab_y),
        pos2(b.max.x, b.max.y),
    ];
    p.add(Shape::convex_polygon(outline.clone(), fill_c, Stroke::NONE));
    p.add(Shape::closed_line(outline, Stroke::new(1.15, stroke_c)));
    if expanded {
        p.line_segment(
            [pos2(b.min.x + 1.0, tab_y + 2.0), pos2(b.max.x - 1.0, tab_y + 2.0)],
            Stroke::new(0.85, with_alpha(stroke_c, 130)),
        );
    }
    if matches!(style, IconPackStyle::MaterialOutline) {
        if let Some(kind) = badge {
            let dot_c = match kind {
                FolderBadge::Source => Color32::from_rgb(0x3E, 0x6F, 0xF4),
                FolderBadge::Resources => Color32::from_rgb(0x3F, 0xB9, 0x71),
                FolderBadge::Test => Color32::from_rgb(0x59, 0xA8, 0x69),
                FolderBadge::Module => Color32::from_rgb(0x3D, 0xDC, 0x84),
            };
            let c = pos2(b.max.x - 1.5, b.max.y - 1.5);
            p.circle_filled(c, 2.0, dot_c);
        }
    }
}

/// Crisp folded-corner document helper used by text/markdown/generic file icons.
fn draw_doc_shell(p: &Painter, b: Rect, fill: Color32, border: Color32, fold: Color32, outline: bool) {
    let w = b.width();
    let _h = b.height();
    let dx = w * 0.14;
    let fold_sz = w * 0.28;
    let pts = vec![
        pos2(b.min.x + dx, b.min.y),
        pos2(b.max.x - dx - fold_sz, b.min.y),
        pos2(b.max.x - dx, b.min.y + fold_sz),
        pos2(b.max.x - dx, b.max.y),
        pos2(b.min.x + dx, b.max.y),
    ];
    p.add(Shape::convex_polygon(pts.clone(), fill, Stroke::NONE));
    p.add(Shape::closed_line(pts, Stroke::new(if outline { 1.1 } else { 0.85 }, border)));
    let flap = vec![
        pos2(b.max.x - dx - fold_sz, b.min.y),
        pos2(b.max.x - dx - fold_sz, b.min.y + fold_sz),
        pos2(b.max.x - dx, b.min.y + fold_sz),
    ];
    p.add(Shape::convex_polygon(flap, fold, Stroke::NONE));
}

fn draw_angle_brackets(p: &Painter, b: Rect, c: Color32, with_slash: bool) {
    let s = Stroke::new(1.35, c);
    let cy = b.center().y;
    let cx = b.center().x;
    let ox = b.width() * 0.42;
    let ix = b.width() * 0.20;
    let h = b.height() * 0.25;
    // <
    p.line_segment([pos2(cx - ix, cy - h), pos2(cx - ox, cy)], s);
    p.line_segment([pos2(cx - ox, cy), pos2(cx - ix, cy + h)], s);
    // >
    p.line_segment([pos2(cx + ix, cy - h), pos2(cx + ox, cy)], s);
    p.line_segment([pos2(cx + ox, cy), pos2(cx + ix, cy + h)], s);
    if with_slash {
        p.line_segment([pos2(cx + b.width() * 0.08, cy - h * 1.15), pos2(cx - b.width() * 0.08, cy + h * 1.15)], Stroke::new(1.2, c));
    }
}

/// Crisp anti-aliased vector icon for any project file name.
/// Replaces the old monospace ASCII letter squares (`K`, `J`, `X`, `P`, `F`, etc.).
pub fn file_icon(p: &Painter, r: Rect, name: &str, style: IconPackStyle, light: bool) {
    let side = r.width().min(r.height());
    let pad = match style {
        IconPackStyle::CompactIde => side * 0.14,
        _ => side * 0.09,
    };
    let b = Rect::from_center_size(r.center(), egui::vec2(side - pad * 2.0, side - pad * 2.0));
    let outline = matches!(style, IconPackStyle::MaterialOutline);
    let lower = name.rsplit(['/', '\\']).next().unwrap_or(name).to_ascii_lowercase();
    let ext = match lower.rfind('.') {
        Some(dot) if dot > 0 && dot + 1 < lower.len() => &lower[dot + 1..],
        _ => "",
    };

    // Special well-known filenames first
    if lower == "androidmanifest.xml" {
        // Bright green Android dome head (matches target screenshot)
        let c = if light { Color32::from_rgb(0x1E, 0x9C, 0x5A) } else { Color32::from_rgb(0x3D, 0xDC, 0x84) };
        let ctr = pos2(b.center().x, b.center().y + 1.5);
        let rad = b.width() * 0.40;
        p.line_segment([pos2(ctr.x - rad * 0.52, ctr.y - rad * 0.60), pos2(ctr.x - rad * 0.88, ctr.y - rad * 1.18)], Stroke::new(1.15, c));
        p.line_segment([pos2(ctr.x + rad * 0.52, ctr.y - rad * 0.60), pos2(ctr.x + rad * 0.88, ctr.y - rad * 1.18)], Stroke::new(1.15, c));
        let dome = Rect::from_min_max(pos2(ctr.x - rad, ctr.y - rad * 0.72), pos2(ctr.x + rad, ctr.y + rad * 0.52));
        p.rect_filled(dome, egui::CornerRadius { nw: 5, ne: 5, sw: 1, se: 1 }, c);
        let eye = if light { Color32::WHITE } else { Color32::from_rgb(0x1A, 0x1B, 0x20) };
        p.circle_filled(pos2(ctr.x - rad * 0.40, ctr.y - rad * 0.14), 0.9, eye);
        p.circle_filled(pos2(ctr.x + rad * 0.40, ctr.y - rad * 0.14), 0.9, eye);
        return;
    }
    if lower == "gradle-wrapper.properties" {
        // Clean slate gear icon for wrapper properties
        let c = if light { Color32::from_rgb(0x5B, 0x64, 0x72) } else { Color32::from_rgb(0x9C, 0xA4, 0xB4) };
        settings(p, r.expand(1.5), c);
        return;
    }
    if lower == "gradlew.bat" || lower == "gradlew" {
        // Blue terminal icon for Gradle wrapper launcher
        let c = if light { Color32::from_rgb(0x28, 0x6E, 0xBD) } else { Color32::from_rgb(0x5B, 0x9B, 0xF5) };
        let term = Rect::from_center_size(b.center(), egui::vec2(b.width() * 0.9, b.height() * 0.74));
        p.rect_filled(term, egui::CornerRadius::same(2), with_alpha(c, 42));
        p.rect_stroke(term, egui::CornerRadius::same(2), Stroke::new(1.15, c), egui::StrokeKind::Inside);
        let s = Stroke::new(1.2, c);
        p.line_segment([pos2(term.min.x + 2.3, term.center().y - 1.8), pos2(term.min.x + 4.6, term.center().y)], s);
        p.line_segment([pos2(term.min.x + 4.6, term.center().y), pos2(term.min.x + 2.3, term.center().y + 1.8)], s);
        p.line_segment([pos2(term.min.x + 5.6, term.center().y + 1.8), pos2(term.max.x - 2.1, term.center().y + 1.8)], s);
        return;
    }
    if ext == "gradle" {
        // Sleek teal diamond/cube inspired by Gradle
        let c = if light { Color32::from_rgb(0x17, 0x87, 0x83) } else { Color32::from_rgb(0x48, 0xC1, 0xB8) };
        let cx = b.center().x;
        let cy = b.center().y;
        let rx = b.width() * 0.44;
        let ry = b.height() * 0.44;
        let diamond = vec![
            pos2(cx, cy - ry),
            pos2(cx + rx, cy),
            pos2(cx, cy + ry),
            pos2(cx - rx, cy),
        ];
        if outline {
            p.add(Shape::convex_polygon(diamond.clone(), with_alpha(c, 38), Stroke::NONE));
            p.add(Shape::closed_line(diamond, Stroke::new(1.25, c)));
        } else {
            p.add(Shape::convex_polygon(diamond, c, Stroke::NONE));
            // Subtle inner facet sheen
            p.add(Shape::convex_polygon(
                vec![pos2(cx, cy - ry * 0.55), pos2(cx + rx * 0.5, cy), pos2(cx, cy + ry * 0.12), pos2(cx - rx * 0.5, cy)],
                with_alpha(Color32::WHITE, 85),
                Stroke::NONE,
            ));
            p.circle_filled(pos2(cx, cy + ry * 0.18), side * 0.08, if light { Color32::WHITE } else { Color32::from_rgb(0x1E, 0x1F, 0x22) });
        }
        return;
    }
    if lower == ".gitignore" || lower == ".gitattributes" || lower == ".gitmodules" {
        let c = if light { Color32::from_rgb(0xD9, 0x45, 0x28) } else { Color32::from_rgb(0xF0, 0x60, 0x42) };
        let cx = b.center().x;
        let cy = b.center().y;
        let s = Stroke::new(1.3, c);
        p.line_segment([pos2(cx - 2.6, cy - 3.6), pos2(cx - 2.6, cy + 3.6)], s);
        p.line_segment([pos2(cx - 2.6, cy - 1.2), pos2(cx + 2.8, cy + 2.2)], s);
        p.circle_filled(pos2(cx - 2.6, cy - 3.6), 1.9, c);
        p.circle_filled(pos2(cx - 2.6, cy + 3.6), 1.9, c);
        p.circle_filled(pos2(cx + 2.8, cy + 2.2), 1.9, c);
        return;
    }
    if lower == "dockerfile" || lower == "docker-compose.yml" || lower == "docker-compose.yaml" {
        let c = if light { Color32::from_rgb(0x1D, 0x63, 0xB8) } else { Color32::from_rgb(0x38, 0x99, 0xEE) };
        let s = Stroke::new(1.0, c);
        let y0 = b.center().y - 2.4;
        for row in 0..2 {
            for col in 0..3 {
                if row == 0 && col == 2 { continue; }
                let cell = Rect::from_min_size(pos2(b.min.x + 1.5 + col as f32 * 3.4, y0 + row as f32 * 3.0), egui::vec2(2.6, 2.2));
                if outline {
                    p.rect_stroke(cell, egui::CornerRadius::same(0), s, egui::StrokeKind::Inside);
                } else {
                    p.rect_filled(cell, egui::CornerRadius::same(0), c);
                }
            }
        }
        p.line_segment([pos2(b.min.x + 1.0, b.center().y + 3.6), pos2(b.max.x - 1.0, b.center().y + 3.6)], Stroke::new(1.4, c));
        return;
    }

    let doc_fill = if outline {
        Color32::TRANSPARENT
    } else if light {
        Color32::from_rgb(0xF5, 0xF7, 0xFA)
    } else {
        Color32::from_rgb(0x2B, 0x2F, 0x38)
    };
    let doc_border = if light { Color32::from_rgb(0x8C, 0x96, 0xA6) } else { Color32::from_rgb(0x74, 0x7C, 0x8C) };
    let doc_fold = if light { Color32::from_rgb(0xD8, 0xDF, 0xEA) } else { Color32::from_rgb(0x46, 0x4C, 0x5A) };

    match ext {
        // Kotlin — iconic diagonal purple/magenta ribbon K
        "kt" | "kts" => {
            let p1 = Color32::from_rgb(0x7F, 0x52, 0xFF);
            let p2 = Color32::from_rgb(0xC7, 0x11, 0xE1);
            let s = b.shrink(b.width() * 0.08);
            if outline {
                let pts = vec![s.min, pos2(s.max.x, s.min.y), s.center(), pos2(s.max.x, s.max.y), pos2(s.min.x, s.max.y)];
                p.add(Shape::convex_polygon(pts.clone(), with_alpha(p1, 44), Stroke::NONE));
                p.add(Shape::closed_line(pts, Stroke::new(1.25, p1)));
            } else {
                // Upper-left blue-violet wedge
                p.add(Shape::convex_polygon(
                    vec![s.min, pos2(s.max.x, s.min.y), pos2(s.min.x, s.max.y)],
                    p1,
                    Stroke::NONE,
                ));
                // Bottom-right magenta wedge
                p.add(Shape::convex_polygon(
                    vec![s.center(), pos2(s.max.x, s.max.y), pos2(s.min.x, s.max.y)],
                    p2,
                    Stroke::NONE,
                ));
                // Top-right warm violet highlight
                p.add(Shape::convex_polygon(
                    vec![pos2(s.max.x, s.min.y), s.center(), pos2(s.min.x, s.min.y)],
                    Color32::from_rgb(0xA4, 0x45, 0xF5),
                    Stroke::NONE,
                ));
            }
        }
        // Java — warm coffee cup + steam wisps
        "java" => {
            let cup_c = if light { Color32::from_rgb(0xD9, 0x62, 0x26) } else { Color32::from_rgb(0xEC, 0x7E, 0x3D) };
            let steam_c = if light { Color32::from_rgb(0x3D, 0x77, 0xA8) } else { Color32::from_rgb(0x69, 0xA8, 0xDE) };
            let cx = b.center().x;
            let cup = Rect::from_min_max(pos2(cx - 3.6, b.center().y - 0.6), pos2(cx + 2.4, b.max.y - 2.0));
            if outline {
                p.rect_stroke(cup, egui::CornerRadius { nw: 1, ne: 1, sw: 3, se: 3 }, Stroke::new(1.15, cup_c), egui::StrokeKind::Inside);
            } else {
                p.rect_filled(cup, egui::CornerRadius { nw: 1, ne: 1, sw: 3, se: 3 }, cup_c);
            }
            // Handle
            p.circle_stroke(pos2(cup.max.x + 1.0, cup.center().y), 1.6, Stroke::new(1.05, cup_c));
            // Saucer
            p.line_segment([pos2(cx - 4.4, b.max.y - 1.0), pos2(cx + 3.6, b.max.y - 1.0)], Stroke::new(1.15, steam_c));
            // Steam lines
            p.line_segment([pos2(cx - 1.7, b.min.y + 1.8), pos2(cx - 1.1, b.center().y - 1.7)], Stroke::new(1.05, steam_c));
            p.line_segment([pos2(cx + 0.9, b.min.y + 1.4), pos2(cx + 0.3, b.center().y - 1.9)], Stroke::new(1.05, steam_c));
        }
        // XML / XSD / SVG markup
        "xml" | "xsd" | "xsl" => {
            let c = if light { Color32::from_rgb(0xD4, 0x75, 0x22) } else { Color32::from_rgb(0xEB, 0x9B, 0x4A) };
            draw_angle_brackets(p, b, c, true);
        }
        // HTML
        "html" | "htm" => {
            let c = if light { Color32::from_rgb(0xD6, 0x42, 0x1E) } else { Color32::from_rgb(0xEE, 0x67, 0x44) };
            draw_angle_brackets(p, b, c, true);
        }
        // CSS / SCSS / SASS / LESS — sky-blue # hash
        "css" | "scss" | "sass" | "less" => {
            let c = if light { Color32::from_rgb(0x21, 0x78, 0xC8) } else { Color32::from_rgb(0x4F, 0xA8, 0xF5) };
            let s = Stroke::new(1.3, c);
            let cx = b.center().x;
            let cy = b.center().y;
            p.line_segment([pos2(cx - 1.6, cy - 4.0), pos2(cx - 2.6, cy + 4.0)], s);
            p.line_segment([pos2(cx + 2.4, cy - 4.0), pos2(cx + 1.4, cy + 4.0)], s);
            p.line_segment([pos2(cx - 4.2, cy - 1.6), pos2(cx + 4.0, cy - 1.6)], s);
            p.line_segment([pos2(cx - 4.4, cy + 1.7), pos2(cx + 3.8, cy + 1.7)], s);
        }
        // Rust — orange gear ring
        "rs" => {
            let c = if light { Color32::from_rgb(0xC9, 0x5A, 0x28) } else { Color32::from_rgb(0xE8, 0x82, 0x50) };
            let ctr = b.center();
            let rad = b.width() * 0.28;
            p.circle_stroke(ctr, rad, Stroke::new(if outline { 1.25 } else { 1.8 }, c));
            p.circle_filled(ctr, rad * 0.42, c);
            for i in 0..8 {
                let a = (i as f32) * std::f32::consts::FRAC_PI_4;
                p.line_segment(
                    [
                        pos2(ctr.x + a.cos() * (rad + 0.6), ctr.y + a.sin() * (rad + 0.6)),
                        pos2(ctr.x + a.cos() * (rad + 2.1), ctr.y + a.sin() * (rad + 2.1)),
                    ],
                    Stroke::new(1.4, c),
                );
            }
        }
        // Python — blue & gold interlocking blocks
        "py" | "pyi" | "pyw" => {
            let blue = if light { Color32::from_rgb(0x2E, 0x6A, 0x9C) } else { Color32::from_rgb(0x4D, 0x94, 0xCF) };
            let gold = if light { Color32::from_rgb(0xD4, 0xA2, 0x1E) } else { Color32::from_rgb(0xF2, 0xCA, 0x4E) };
            let top = Rect::from_min_max(pos2(b.min.x + 1.5, b.min.y + 1.0), pos2(b.max.x - 2.6, b.center().y + 0.9));
            let bot = Rect::from_min_max(pos2(b.min.x + 2.6, b.center().y - 0.9), pos2(b.max.x - 1.5, b.max.y - 1.0));
            if outline {
                p.rect_stroke(top, egui::CornerRadius::same(2), Stroke::new(1.15, blue), egui::StrokeKind::Inside);
                p.rect_stroke(bot, egui::CornerRadius::same(2), Stroke::new(1.15, gold), egui::StrokeKind::Inside);
            } else {
                p.rect_filled(top, egui::CornerRadius::same(2), blue);
                p.rect_filled(bot, egui::CornerRadius::same(2), gold);
                let eye = if light { Color32::WHITE } else { Color32::from_rgb(0x1E, 0x1F, 0x22) };
                p.circle_filled(pos2(top.min.x + 2.1, top.min.y + 2.0), 0.9, eye);
                p.circle_filled(pos2(bot.max.x - 2.1, bot.max.y - 2.0), 0.9, eye);
            }
        }
        // TypeScript — blue square with clean vector T
        "ts" | "tsx" | "mts" | "cts" => {
            let bg = if light { Color32::from_rgb(0x28, 0x6E, 0xBD) } else { Color32::from_rgb(0x31, 0x78, 0xC6) };
            let sq = b.shrink(b.width() * 0.08);
            if outline {
                p.rect_filled(sq, egui::CornerRadius::same(2), with_alpha(bg, 40));
                p.rect_stroke(sq, egui::CornerRadius::same(2), Stroke::new(1.2, bg), egui::StrokeKind::Inside);
                let s = Stroke::new(1.3, bg);
                p.line_segment([pos2(sq.min.x + 2.0, sq.center().y - 1.5), pos2(sq.max.x - 2.0, sq.center().y - 1.5)], s);
                p.line_segment([pos2(sq.center().x, sq.center().y - 1.5), pos2(sq.center().x, sq.max.y - 2.0)], s);
            } else {
                p.rect_filled(sq, egui::CornerRadius::same(2), bg);
                let s = Stroke::new(1.35, Color32::WHITE);
                let cx = sq.center().x - 1.2;
                p.line_segment([pos2(cx - 2.6, sq.center().y - 0.8), pos2(cx + 2.6, sq.center().y - 0.8)], s);
                p.line_segment([pos2(cx, sq.center().y - 0.8), pos2(cx, sq.max.y - 1.9)], s);
                // Minimal S hook
                p.line_segment([pos2(sq.max.x - 1.8, sq.center().y - 0.7), pos2(sq.max.x - 3.6, sq.center().y - 0.7)], Stroke::new(1.1, Color32::WHITE));
                p.line_segment([pos2(sq.max.x - 3.6, sq.center().y - 0.7), pos2(sq.max.x - 2.0, sq.max.y - 2.0)], Stroke::new(1.1, Color32::WHITE));
                p.line_segment([pos2(sq.max.x - 3.8, sq.max.y - 2.0), pos2(sq.max.x - 1.8, sq.max.y - 2.0)], Stroke::new(1.1, Color32::WHITE));
            }
        }
        // JavaScript — amber/yellow square with crisp dark J
        "js" | "jsx" | "mjs" | "cjs" => {
            let bg = if light { Color32::from_rgb(0xE0, 0xB8, 0x22) } else { Color32::from_rgb(0xF0, 0xCE, 0x45) };
            let ink = Color32::from_rgb(0x22, 0x24, 0x28);
            let sq = b.shrink(b.width() * 0.08);
            if outline {
                p.rect_filled(sq, egui::CornerRadius::same(2), with_alpha(bg, 44));
                p.rect_stroke(sq, egui::CornerRadius::same(2), Stroke::new(1.2, bg), egui::StrokeKind::Inside);
                let s = Stroke::new(1.25, bg);
                p.line_segment([pos2(sq.center().x + 0.5, sq.center().y - 1.8), pos2(sq.center().x + 0.5, sq.max.y - 2.2)], s);
                p.line_segment([pos2(sq.center().x + 0.5, sq.max.y - 2.2), pos2(sq.center().x - 2.0, sq.max.y - 2.2)], s);
            } else {
                p.rect_filled(sq, egui::CornerRadius::same(2), bg);
                let s = Stroke::new(1.3, ink);
                p.line_segment([pos2(sq.center().x - 0.8, sq.center().y - 1.0), pos2(sq.center().x - 0.8, sq.max.y - 2.1)], s);
                p.line_segment([pos2(sq.center().x - 0.8, sq.max.y - 2.1), pos2(sq.center().x - 3.2, sq.max.y - 2.1)], s);
                p.line_segment([pos2(sq.max.x - 1.8, sq.center().y - 0.8), pos2(sq.max.x - 3.7, sq.center().y - 0.8)], Stroke::new(1.1, ink));
                p.line_segment([pos2(sq.max.x - 3.7, sq.center().y - 0.8), pos2(sq.max.x - 2.0, sq.max.y - 2.0)], Stroke::new(1.1, ink));
                p.line_segment([pos2(sq.max.x - 3.8, sq.max.y - 2.0), pos2(sq.max.x - 1.8, sq.max.y - 2.0)], Stroke::new(1.1, ink));
            }
        }
        // Dart / Flutter — iconic dual cyan chevrons
        "dart" => {
            let c1 = Color32::from_rgb(0x01, 0x75, 0xC2);
            let c2 = Color32::from_rgb(0x13, 0xB9, 0xFD);
            let s = b.shrink(b.width() * 0.08);
            p.add(Shape::convex_polygon(
                vec![pos2(s.min.x, s.center().y), pos2(s.center().x + 1.0, s.min.y), pos2(s.max.x, s.min.y), pos2(s.min.x + 2.8, s.center().y)],
                c2,
                Stroke::NONE,
            ));
            p.add(Shape::convex_polygon(
                vec![pos2(s.min.x + 1.2, s.center().y + 1.0), pos2(s.center().x + 1.6, s.center().y - 2.4), pos2(s.max.x, s.center().y - 2.4), pos2(s.center().x + 1.0, s.max.y), pos2(s.min.x + 3.0, s.max.y)],
                c1,
                Stroke::NONE,
            ));
        }
        // Go — cyan capsule speed mark
        "go" => {
            let c = if light { Color32::from_rgb(0x00, 0x8F, 0xB5) } else { Color32::from_rgb(0x00, 0xC2, 0xEC) };
            let pill = Rect::from_center_size(pos2(b.center().x + 1.0, b.center().y), egui::vec2(b.width() * 0.62, b.height() * 0.56));
            if outline {
                p.rect_stroke(pill, egui::CornerRadius::same(4), Stroke::new(1.2, c), egui::StrokeKind::Inside);
            } else {
                p.rect_filled(pill, egui::CornerRadius::same(4), c);
            }
            p.line_segment([pos2(b.min.x + 0.5, b.center().y - 1.6), pos2(pill.min.x - 0.6, b.center().y - 1.6)], Stroke::new(1.1, c));
            p.line_segment([pos2(b.min.x + 1.5, b.center().y + 1.2), pos2(pill.min.x - 0.4, b.center().y + 1.2)], Stroke::new(1.1, c));
        }
        // C / C++ / C#
        "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "hh" | "cs" => {
            let c = match ext {
                "cs" => if light { Color32::from_rgb(0x68, 0x21, 0x7A) } else { Color32::from_rgb(0xA6, 0x69, 0xD6) },
                "c" | "h" => if light { Color32::from_rgb(0x3B, 0x66, 0x9C) } else { Color32::from_rgb(0x68, 0x9A, 0xD8) },
                _ => if light { Color32::from_rgb(0x00, 0x59, 0x9C) } else { Color32::from_rgb(0x4C, 0x8F, 0xD6) },
            };
            let ctr = b.center();
            let rad = b.width() * 0.42;
            let hex: Vec<egui::Pos2> = (0..6)
                .map(|i| {
                    let a = (i as f32) * std::f32::consts::FRAC_PI_3 - std::f32::consts::FRAC_PI_6;
                    pos2(ctr.x + a.cos() * rad, ctr.y + a.sin() * rad)
                })
                .collect();
            if outline {
                p.add(Shape::convex_polygon(hex.clone(), with_alpha(c, 36), Stroke::NONE));
                p.add(Shape::closed_line(hex, Stroke::new(1.2, c)));
            } else {
                p.add(Shape::convex_polygon(hex, c, Stroke::NONE));
            }
            let mark = if outline { c } else { Color32::WHITE };
            if matches!(ext, "cpp" | "cc" | "cxx" | "hpp" | "hh") {
                let s = Stroke::new(1.15, mark);
                p.line_segment([pos2(ctr.x - 2.4, ctr.y), pos2(ctr.x + 2.4, ctr.y)], s);
                p.line_segment([pos2(ctr.x, ctr.y - 2.4), pos2(ctr.x, ctr.y + 2.4)], s);
            } else {
                p.circle_stroke(ctr, rad * 0.36, Stroke::new(1.25, mark));
            }
        }
        // Vue — green nested V chevron
        "vue" => {
            let outer = Color32::from_rgb(0x41, 0xB8, 0x83);
            let inner = if light { Color32::from_rgb(0x35, 0x49, 0x5E) } else { Color32::from_rgb(0x64, 0x7E, 0x99) };
            let s = b.shrink(b.width() * 0.08);
            p.add(Shape::convex_polygon(vec![s.min, pos2(s.max.x, s.min.y), pos2(s.center().x, s.max.y)], outer, Stroke::NONE));
            p.add(Shape::convex_polygon(
                vec![pos2(s.min.x + s.width() * 0.24, s.min.y), pos2(s.max.x - s.width() * 0.24, s.min.y), pos2(s.center().x, s.center().y + 1.0)],
                inner,
                Stroke::NONE,
            ));
        }
        // Svelte
        "svelte" => {
            let c = Color32::from_rgb(0xFF, 0x3E, 0x00);
            let s = Stroke::new(1.8, c);
            let cx = b.center().x;
            let cy = b.center().y;
            p.line_segment([pos2(cx + 2.4, cy - 3.6), pos2(cx - 2.6, cy - 1.2)], s);
            p.line_segment([pos2(cx - 2.6, cy - 1.2), pos2(cx + 2.6, cy + 1.2)], s);
            p.line_segment([pos2(cx + 2.6, cy + 1.2), pos2(cx - 2.4, cy + 3.6)], s);
        }
        // JSON — crisp amber curly braces {}
        "json" | "jsonc" | "json5" => {
            let c = if light { Color32::from_rgb(0xC2, 0x88, 0x11) } else { Color32::from_rgb(0xE8, 0xBF, 0x4C) };
            let s = Stroke::new(1.3, c);
            let cx = b.center().x;
            let cy = b.center().y;
            let ty = b.min.y + 1.8;
            let by = b.max.y - 1.8;
            // {
            p.line_segment([pos2(cx - 1.8, ty), pos2(cx - 3.4, ty + 1.3)], s);
            p.line_segment([pos2(cx - 3.4, ty + 1.3), pos2(cx - 3.4, cy - 1.2)], s);
            p.line_segment([pos2(cx - 3.4, cy - 1.2), pos2(cx - 4.7, cy)], s);
            p.line_segment([pos2(cx - 4.7, cy), pos2(cx - 3.4, cy + 1.2)], s);
            p.line_segment([pos2(cx - 3.4, cy + 1.2), pos2(cx - 3.4, by - 1.3)], s);
            p.line_segment([pos2(cx - 3.4, by - 1.3), pos2(cx - 1.8, by)], s);
            // }
            p.line_segment([pos2(cx + 1.8, ty), pos2(cx + 3.4, ty + 1.3)], s);
            p.line_segment([pos2(cx + 3.4, ty + 1.3), pos2(cx + 3.4, cy - 1.2)], s);
            p.line_segment([pos2(cx + 3.4, cy - 1.2), pos2(cx + 4.7, cy)], s);
            p.line_segment([pos2(cx + 4.7, cy), pos2(cx + 3.4, cy + 1.2)], s);
            p.line_segment([pos2(cx + 3.4, cy + 1.2), pos2(cx + 3.4, by - 1.3)], s);
            p.line_segment([pos2(cx + 3.4, by - 1.3), pos2(cx + 1.8, by)], s);
        }
        // Plain properties / config documents vs YAML/TOML sliders
        "yaml" | "yml" | "toml" | "ini" | "cfg" | "env" => {
            let c = match ext {
                "yaml" | "yml" => if light { Color32::from_rgb(0xB8, 0x4B, 0x62) } else { Color32::from_rgb(0xE0, 0x6C, 0x84) },
                "toml" => if light { Color32::from_rgb(0x5B, 0x6B, 0xC0) } else { Color32::from_rgb(0x88, 0x99, 0xE6) },
                _ => if light { Color32::from_rgb(0x3B, 0x86, 0x8E) } else { Color32::from_rgb(0x6D, 0xBA, 0xC2) },
            };
            let s = Stroke::new(1.15, c);
            let x0 = b.min.x + 1.4;
            let x1 = b.max.x - 1.4;
            for (dy, kx) in [(-3.4f32, 0.32f32), (0.0, 0.72), (3.4, 0.45)] {
                let y = b.center().y + dy;
                p.line_segment([pos2(x0, y), pos2(x1, y)], s);
                p.circle_filled(pos2(x0 + (x1 - x0) * kx, y), 1.65, c);
            }
        }
        "properties" => {
            let line_c = if light { Color32::from_rgb(0x6D, 0x77, 0x86) } else { Color32::from_rgb(0x9C, 0xA4, 0xB2) };
            draw_doc_shell(p, b, doc_fill, doc_border, doc_fold, outline);
            let x0 = b.min.x + b.width() * 0.27;
            let x1 = b.max.x - b.width() * 0.27;
            for (i, frac) in [1.0f32, 0.76, 0.56].iter().enumerate() {
                let y = b.center().y - 1.4 + i as f32 * 2.5;
                p.line_segment([pos2(x0, y), pos2(x0 + (x1 - x0) * frac, y)], Stroke::new(1.0, line_c));
            }
        }
        // Markdown / Docs — folded page + down arrow
        "md" | "mdx" | "rst" | "adoc" => {
            let accent = if light { Color32::from_rgb(0x36, 0x6C, 0xA8) } else { Color32::from_rgb(0x66, 0xA4, 0xE8) };
            draw_doc_shell(p, b, doc_fill, accent, with_alpha(accent, 75), outline);
            let cx = b.center().x;
            let cy = b.center().y + 1.2;
            let s = Stroke::new(1.25, accent);
            p.line_segment([pos2(cx, cy - 3.0), pos2(cx, cy + 2.2)], s);
            p.line_segment([pos2(cx - 2.2, cy + 0.1), pos2(cx, cy + 2.3)], s);
            p.line_segment([pos2(cx + 2.2, cy + 0.1), pos2(cx, cy + 2.3)], s);
        }
        // Images — rounded frame + mountain + sun
        "png" | "jpg" | "jpeg" | "webp" | "svg" | "ico" | "gif" | "bmp" => {
            let c = if light { Color32::from_rgb(0xB8, 0x4E, 0x86) } else { Color32::from_rgb(0xDF, 0x7A, 0xB0) };
            let mtn = if light { Color32::from_rgb(0x2E, 0x8F, 0x66) } else { Color32::from_rgb(0x57, 0xBC, 0x8E) };
            let frame = Rect::from_center_size(b.center(), egui::vec2(b.width() * 0.9, b.height() * 0.78));
            if outline {
                p.rect_stroke(frame, egui::CornerRadius::same(2), Stroke::new(1.2, c), egui::StrokeKind::Inside);
            } else {
                p.rect_filled(frame, egui::CornerRadius::same(2), with_alpha(c, 45));
                p.rect_stroke(frame, egui::CornerRadius::same(2), Stroke::new(1.05, c), egui::StrokeKind::Inside);
            }
            p.circle_filled(pos2(frame.max.x - 3.2, frame.min.y + 3.0), 1.35, c);
            p.add(Shape::convex_polygon(
                vec![pos2(frame.min.x + 1.2, frame.max.y - 1.2), pos2(frame.center().x - 1.0, frame.center().y - 0.2), pos2(frame.max.x - 1.2, frame.max.y - 1.2)],
                mtn,
                Stroke::NONE,
            ));
        }
        // Shell / PowerShell / Batch — terminal >_
        "sh" | "bash" | "zsh" | "ps1" | "bat" | "cmd" => {
            let c = if light { Color32::from_rgb(0x2B, 0x82, 0x4C) } else { Color32::from_rgb(0x59, 0xB8, 0x72) };
            let term = Rect::from_center_size(b.center(), egui::vec2(b.width() * 0.9, b.height() * 0.76));
            p.rect_filled(term, egui::CornerRadius::same(2), with_alpha(c, if outline { 24 } else { 42 }));
            p.rect_stroke(term, egui::CornerRadius::same(2), Stroke::new(1.1, c), egui::StrokeKind::Inside);
            let s = Stroke::new(1.2, c);
            p.line_segment([pos2(term.min.x + 2.4, term.center().y - 2.0), pos2(term.min.x + 4.8, term.center().y)], s);
            p.line_segment([pos2(term.min.x + 4.8, term.center().y), pos2(term.min.x + 2.4, term.center().y + 2.0)], s);
            p.line_segment([pos2(term.min.x + 5.8, term.center().y + 2.0), pos2(term.max.x - 2.2, term.center().y + 2.0)], s);
        }
        // SQL / Databases — stacked cyan cylinder
        "sql" | "db" | "sqlite" | "sqlite3" => {
            let c = if light { Color32::from_rgb(0x1E, 0x88, 0x8E) } else { Color32::from_rgb(0x4D, 0xC2, 0xC8) };
            let s = Stroke::new(1.15, c);
            let w = b.width() * 0.72;
            let cx = b.center().x;
            for dy in [-3.2f32, 0.0, 3.2] {
                let r = Rect::from_center_size(pos2(cx, b.center().y + dy), egui::vec2(w, 2.7));
                if outline {
                    p.rect_stroke(r, egui::CornerRadius::same(2), s, egui::StrokeKind::Inside);
                } else {
                    p.rect_filled(r, egui::CornerRadius::same(2), with_alpha(c, 52));
                    p.rect_stroke(r, egui::CornerRadius::same(2), s, egui::StrokeKind::Inside);
                }
            }
        }
        // APK / AAB — iconic green Android head
        "apk" | "aab" => {
            let c = if light { Color32::from_rgb(0x1E, 0x9C, 0x5A) } else { Color32::from_rgb(0x3D, 0xDC, 0x84) };
            let ctr = pos2(b.center().x, b.center().y + 1.5);
            let rad = b.width() * 0.36;
            // Antennae
            p.line_segment([pos2(ctr.x - rad * 0.55, ctr.y - rad * 0.65), pos2(ctr.x - rad * 0.9, ctr.y - rad * 1.25)], Stroke::new(1.1, c));
            p.line_segment([pos2(ctr.x + rad * 0.55, ctr.y - rad * 0.65), pos2(ctr.x + rad * 0.9, ctr.y - rad * 1.25)], Stroke::new(1.1, c));
            // Head dome
            let dome = Rect::from_min_max(pos2(ctr.x - rad, ctr.y - rad * 0.8), pos2(ctr.x + rad, ctr.y + rad * 0.55));
            if outline {
                p.rect_stroke(dome, egui::CornerRadius { nw: 5, ne: 5, sw: 1, se: 1 }, Stroke::new(1.15, c), egui::StrokeKind::Inside);
            } else {
                p.rect_filled(dome, egui::CornerRadius { nw: 5, ne: 5, sw: 1, se: 1 }, c);
            }
            let eye = if outline { c } else if light { Color32::WHITE } else { Color32::from_rgb(0x1E, 0x1F, 0x22) };
            p.circle_filled(pos2(ctr.x - rad * 0.4, ctr.y - rad * 0.15), 0.9, eye);
            p.circle_filled(pos2(ctr.x + rad * 0.4, ctr.y - rad * 0.15), 0.9, eye);
        }
        // Binary / Archive / Jar / AAR
        "so" | "aar" | "jar" | "zip" | "tar" | "gz" | "7z" | "exe" | "dll" => {
            let c = if light { Color32::from_rgb(0xA6, 0x7A, 0x3D) } else { Color32::from_rgb(0xD2, 0xA4, 0x64) };
            let box_r = b.shrink(b.width() * 0.11);
            if outline {
                p.rect_stroke(box_r, egui::CornerRadius::same(2), Stroke::new(1.2, c), egui::StrokeKind::Inside);
            } else {
                p.rect_filled(box_r, egui::CornerRadius::same(2), with_alpha(c, 55));
                p.rect_stroke(box_r, egui::CornerRadius::same(2), Stroke::new(1.1, c), egui::StrokeKind::Inside);
            }
            p.line_segment([pos2(box_r.min.x, box_r.center().y - 1.2), pos2(box_r.max.x, box_r.center().y - 1.2)], Stroke::new(1.05, c));
            p.line_segment([pos2(box_r.center().x, box_r.min.y), pos2(box_r.center().x, box_r.center().y + 1.0)], Stroke::new(1.15, c));
        }
        // Lockfiles / Keystores / Certs
        "lock" | "jks" | "keystore" | "pem" | "crt" => {
            let c = if light { Color32::from_rgb(0xB5, 0x82, 0x16) } else { Color32::from_rgb(0xE0, 0xB0, 0x3A) };
            let body = Rect::from_min_max(pos2(b.min.x + 2.4, b.center().y - 0.8), pos2(b.max.x - 2.4, b.max.y - 1.4));
            p.circle_stroke(pos2(b.center().x, body.min.y - 0.3), 2.5, Stroke::new(1.2, c));
            if outline {
                p.rect_stroke(body, egui::CornerRadius::same(1), Stroke::new(1.15, c), egui::StrokeKind::Inside);
            } else {
                p.rect_filled(body, egui::CornerRadius::same(1), c);
            }
        }
        // Text / Log / CSV — clean folded document with lines
        "txt" | "log" | "csv" | "tsv" => {
            let line_c = if light { Color32::from_rgb(0x6D, 0x77, 0x86) } else { Color32::from_rgb(0x9C, 0xA4, 0xB2) };
            draw_doc_shell(p, b, doc_fill, doc_border, doc_fold, outline);
            let x0 = b.min.x + b.width() * 0.27;
            let x1 = b.max.x - b.width() * 0.27;
            for (i, frac) in [1.0f32, 0.82, 0.62].iter().enumerate() {
                let y = b.center().y - 1.4 + i as f32 * 2.5;
                p.line_segment([pos2(x0, y), pos2(x0 + (x1 - x0) * frac, y)], Stroke::new(1.0, line_c));
            }
        }
        // Default generic file
        _ => {
            draw_doc_shell(p, b, doc_fill, doc_border, doc_fold, outline);
        }
    }
}
