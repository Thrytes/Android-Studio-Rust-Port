//! Crisp, resolution-independent vector icons rasterized via analytic SDFs
//! into premultiplied BGRA buffers for GDI `AlphaBlend`.
//!
//! Zero external dependencies, consistent stroke weight (1.6 px on a 24x24
//! logical grid), rounded caps/joins, and smooth anti-aliasing at every DPI.

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Graphics::Gdi::{
    AlphaBlend, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC,
    AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, CreateDIBSection, DeleteObject,
    CreateCompatibleDC, DeleteDC, SelectObject,
};

use crate::theme::Rgb;

/// Consistent icon identifiers used across the vertical toolbar and startup view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum IconId {
    Apk,
    Back,
    Home,
    Recents,
    VolUp,
    VolDown,
    Rotate,
    Screenshot,
    More,
    Settings,
    PhoneEmblem,
}

/// Renders `icon` at `size_px x size_px` in `color` as a premultiplied BGRA
/// top-down buffer and alpha-blends it onto `hdc` at `(x, y)`.
pub(crate) fn draw_icon(
    hdc: HDC,
    icon: IconId,
    x: i32,
    y: i32,
    size_px: i32,
    color: Rgb,
    opacity: f32,
) {
    let size = size_px.max(8) as usize;
    let pixels = rasterize(icon, size, color, opacity.clamp(0.0, 1.0));
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size as i32,
            biHeight: -(size as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    // SAFETY: temporary memory DC and DIB section are created, used for a
    // synchronous AlphaBlend, deselected, and released before returning.
    unsafe {
        let mem_dc = CreateCompatibleDC(Some(hdc));
        if mem_dc.is_invalid() {
            return;
        }
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(hbmp) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(mem_dc);
            return;
        };
        if bits.is_null() {
            let _ = DeleteObject(hbmp.into());
            let _ = DeleteDC(mem_dc);
            return;
        }
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u8>(), pixels.len());
        let old = SelectObject(mem_dc, hbmp.into());
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = AlphaBlend(
            hdc,
            x,
            y,
            size as i32,
            size as i32,
            mem_dc,
            0,
            0,
            size as i32,
            size as i32,
            blend,
        );
        SelectObject(mem_dc, old);
        let _ = DeleteObject(hbmp.into());
        let _ = DeleteDC(mem_dc);
    }
}

/// Rasterizes an icon in a 24x24 design space into premultiplied BGRA bytes.
pub(crate) fn rasterize(icon: IconId, size: usize, color: Rgb, opacity: f32) -> Vec<u8> {
    let mut out = vec![0u8; size * size * 4];
    let inv = 24.0 / size as f32;
    // Feather width scales gracefully with pixel size (~1.05 physical px).
    let aa = (1.05 * inv).max(0.18);
    let sw = match icon {
        IconId::PhoneEmblem => 1.5,
        _ => 1.7,
    };

    for py in 0..size {
        let y = (py as f32 + 0.5) * inv;
        for px in 0..size {
            let x = (px as f32 + 0.5) * inv;
            let cov = coverage(icon, x, y, sw, aa) * opacity;
            if cov <= 0.002 {
                continue;
            }
            let a = (cov.clamp(0.0, 1.0) * 255.0).round() as u8;
            let af = a as f32 / 255.0;
            let o = (py * size + px) * 4;
            out[o] = (color.b as f32 * af).round() as u8;
            out[o + 1] = (color.g as f32 * af).round() as u8;
            out[o + 2] = (color.r as f32 * af).round() as u8;
            out[o + 3] = a;
        }
    }
    out
}

fn coverage(icon: IconId, x: f32, y: f32, sw: f32, aa: f32) -> f32 {
    let hr = sw * 0.5;
    let stroke = |d: f32| smooth_step(aa * 0.5, -aa * 0.5, d.abs() - hr);
    let fill = |d: f32| smooth_step(aa * 0.5, -aa * 0.5, d);

    match icon {
        IconId::Apk => {
            // Clean package tray + downward install arrow.
            let tray = sd_segment(x, y, 4.5, 14.5, 4.5, 18.0)
                .min(sd_segment(x, y, 4.5, 18.0, 19.5, 18.0))
                .min(sd_segment(x, y, 19.5, 18.0, 19.5, 14.5));
            let stem = sd_segment(x, y, 12.0, 4.5, 12.0, 14.0);
            let head = sd_segment(x, y, 7.8, 10.2, 12.0, 14.3)
                .min(sd_segment(x, y, 16.2, 10.2, 12.0, 14.3));
            stroke(tray.min(stem).min(head))
        }
        IconId::Back => {
            // Crisp left chevron matching modern Android navigation.
            let d = sd_segment(x, y, 14.5, 5.5, 8.2, 12.0)
                .min(sd_segment(x, y, 8.2, 12.0, 14.5, 18.5));
            stroke(d)
        }
        IconId::Home => {
            // Clean circular home glyph (matches Android 3-button nav).
            let c = sd_circle(x, y, 12.0, 12.0, 6.4);
            stroke(c)
        }
        IconId::Recents => {
            // Clean rounded square (Android Overview / Recents).
            let r = sd_round_box(x, y, 12.0, 12.0, 5.8, 5.8, 1.8);
            stroke(r)
        }
        IconId::VolUp => {
            // Clean speaker cone + spacious plus sign.
            let speaker = sd_speaker(x, y, 2.8);
            let plus = sd_segment(x, y, 14.8, 12.0, 20.6, 12.0)
                .min(sd_segment(x, y, 17.7, 9.1, 17.7, 14.9));
            stroke(speaker.min(plus))
        }
        IconId::VolDown => {
            // Clean speaker cone + spacious minus sign.
            let speaker = sd_speaker(x, y, 2.8);
            let minus = sd_segment(x, y, 15.0, 12.0, 20.4, 12.0);
            stroke(speaker.min(minus))
        }
        IconId::Rotate => {
            // Circular rotation arrow (open arc + bold crisp arrowhead).
            let ang = (y - 12.0).atan2(x - 12.0);
            let r = ((x - 12.0).powi(2) + (y - 12.0).powi(2)).sqrt();
            let d_gap = angle_diff(ang, -0.78);
            let arc = if d_gap > 0.65 {
                (r - 6.7).abs()
            } else {
                let a1: f32 = -0.78 - 0.65;
                let a2: f32 = -0.78 + 0.65;
                let p1 = sd_point(x, y, 12.0 + 6.7 * a1.cos(), 12.0 + 6.7 * a1.sin());
                let p2 = sd_point(x, y, 12.0 + 6.7 * a2.cos(), 12.0 + 6.7 * a2.sin());
                p1.min(p2)
            };
            let tip_x = 12.0 + 6.7 * (-0.78 - 0.65_f32).cos();
            let tip_y = 12.0 + 6.7 * (-0.78 - 0.65_f32).sin();
            let head = sd_segment(x, y, tip_x, tip_y, tip_x - 4.5, tip_y + 0.4)
                .min(sd_segment(x, y, tip_x, tip_y, tip_x - 0.4, tip_y + 4.4));
            stroke(arc.min(head))
        }
        IconId::Screenshot => {
            // Camera outline + lens ring.
            let body = sd_round_box(x, y, 12.0, 13.0, 7.6, 5.2, 1.8);
            let bump = sd_segment(x, y, 8.2, 7.8, 9.6, 5.8)
                .min(sd_segment(x, y, 9.6, 5.8, 14.4, 5.8))
                .min(sd_segment(x, y, 14.4, 5.8, 15.8, 7.8));
            let lens = sd_circle(x, y, 12.0, 13.0, 2.5);
            let d = if y < 7.8 && x > 8.6 && x < 15.4 {
                bump
            } else {
                body.min(bump).min(lens)
            };
            stroke(d)
        }
        IconId::More => {
            // Three horizontally aligned solid dots.
            let d = sd_circle(x, y, 6.2, 12.0, 1.55)
                .min(sd_circle(x, y, 12.0, 12.0, 1.55))
                .min(sd_circle(x, y, 17.8, 12.0, 1.55));
            fill(d)
        }
        IconId::Settings => {
            // Clean 6-tooth gear that stays crisp at 16-24 logical px.
            let dx = x - 12.0;
            let dy = y - 12.0;
            let r = (dx * dx + dy * dy).sqrt();
            let ang = dy.atan2(dx);
            let tooth = (ang * 6.0).cos().clamp(-1.0, 1.0);
            let outer_r = 6.6 + (tooth * 1.65).clamp(-0.65, 1.5);
            let outer = (r - outer_r).abs();
            let inner = sd_circle(x, y, 12.0, 12.0, 2.7);
            stroke(outer.min(inner))
        }
        IconId::PhoneEmblem => {
            // Minimal rounded phone outline + bottom pill indicator for startup screen.
            let body = sd_round_box(x, y, 12.0, 12.0, 6.0, 9.4, 2.0);
            let bar = sd_segment(x, y, 9.8, 18.4, 14.2, 18.4);
            let cam = sd_circle(x, y, 12.0, 5.2, 0.7);
            stroke(body.min(bar)).max(0.0).max(fill(cam))
        }
    }
}

fn sd_speaker(x: f32, y: f32, left: f32) -> f32 {
    // Small clean speaker outline on the left half of the 24x24 box.
    sd_segment(x, y, left, 9.5, left, 14.5)
        .min(sd_segment(x, y, left, 9.5, left + 3.2, 9.5))
        .min(sd_segment(x, y, left, 14.5, left + 3.2, 14.5))
        .min(sd_segment(x, y, left + 3.2, 9.5, left + 7.2, 6.2))
        .min(sd_segment(x, y, left + 3.2, 14.5, left + 7.2, 17.8))
        .min(sd_segment(x, y, left + 7.2, 6.2, left + 7.2, 17.8))
}

fn sd_point(x: f32, y: f32, px: f32, py: f32) -> f32 {
    ((x - px).powi(2) + (y - py).powi(2)).sqrt()
}

fn sd_circle(x: f32, y: f32, cx: f32, cy: f32, r: f32) -> f32 {
    ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r
}

fn sd_round_box(x: f32, y: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (x - cx).abs() - hw + r;
    let qy = (y - cy).abs() - hh + r;
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = bax * bax + bay * bay;
    let h = if denom > 0.0 {
        ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt()
}

fn angle_diff(a: f32, b: f32) -> f32 {
    let mut d = (a - b).abs();
    if d > std::f32::consts::PI {
        d = std::f32::consts::TAU - d;
    }
    d
}

fn smooth_step(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_icons_rasterize_with_non_empty_premultiplied_alpha() {
        let icons = [
            IconId::Apk,
            IconId::Back,
            IconId::Home,
            IconId::Recents,
            IconId::VolUp,
            IconId::VolDown,
            IconId::Rotate,
            IconId::Screenshot,
            IconId::More,
            IconId::Settings,
            IconId::PhoneEmblem,
        ];
        for icon in icons {
            let buf = rasterize(icon, 24, Rgb::hex(0xE6E9EF), 1.0);
            assert_eq!(buf.len(), 24 * 24 * 4);
            let opaque = buf.chunks_exact(4).filter(|p| p[3] > 128).count();
            assert!(opaque >= 6, "icon {icon:?} produced too few pixels: {opaque}");
            for p in buf.chunks_exact(4) {
                // Premultiplied invariant: color channels never exceed alpha.
                assert!(p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]);
            }
        }
    }
}
