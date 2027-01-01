//! Lightweight native emulator display window, separated from the VM core.
//!
//! Renders a [`remu_gpu::FramebufferDisplay`] using event-driven OS window
//! messages (`GetMessageW` on Windows, zero busy-waiting), zero-copy pixel
//! blitting (`StretchDIBits` directly from the locked framebuffer), and
//! aspect-ratio-preserving scaling with black letterbox/pillarbox margins.
//!
//! Optional input routes physical keys and the primary pointer to a host queue.

use std::io;
use std::sync::{atomic::AtomicBool, Arc};

use remu_gpu::FramebufferDisplay;

#[cfg(windows)]
mod icons;
#[cfg(windows)]
mod panel;
#[cfg(windows)]
mod theme;
#[cfg(windows)]
mod toolbar;
#[cfg(windows)]
mod win32;

/// Legacy height constant kept for compatibility with callers referencing it.
pub const TOOLBAR_HEIGHT: u32 = 40;

/// Width of the modern vertical native Win32 toolbar rail in logical pixels.
pub const TOOLBAR_WIDTH: u32 = 48;

/// Callback invoked on a worker thread when one or more `.apk` files are
/// dropped onto the emulator window or selected via the native file picker.
pub type ApkInstallCallback =
    Arc<dyn Fn(Vec<std::path::PathBuf>) -> Result<String, String> + Send + Sync>;

/// Callback invoked on a worker thread when an ordinary file is dropped onto
/// the emulator window for transfer to `/sdcard/Download/`.
pub type FilePushCallback = Arc<dyn Fn(std::path::PathBuf) -> Result<String, String> + Send + Sync>;

/// Callback invoked on a worker thread when the user explicitly requests
/// pasting host clipboard text into the focused Android input field.
pub type TextPasteCallback = Arc<dyn Fn(String) -> Result<(), String> + Send + Sync>;

/// Initial configuration for the native emulator window.
#[derive(Clone)]
pub struct WindowConfig {
    /// Optional destination for native input.
    pub input: Option<remu_core::input::InputQueue>,
    /// Show the slim native control bar (APK, Back, Home, Apps, Vol-, Vol+, Rot, Shot).
    pub show_toolbar: bool,
    /// Optional callback invoked when the user clicks the Rotate button.
    pub on_rotate: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Optional callback invoked when the user clicks Recents (`F2`).
    pub on_recents: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Optional callback invoked when `.apk` file(s) are dropped or picked.
    pub on_install_apk: Option<ApkInstallCallback>,
    /// Optional callback invoked when an ordinary file is dropped.
    pub on_push_file: Option<FilePushCallback>,
    /// Optional callback invoked on explicit `Ctrl+Shift+V` clipboard paste.
    pub on_paste_text: Option<TextPasteCallback>,
    /// Optional live device-control facade backing the Settings / Device
    /// Controls panel (battery, GPS, sensors, audio, webcam preview, ADB apps
    /// and files). When `None`, the Settings toolbar button is hidden.
    pub device_control: Option<Arc<remu_control::DeviceControl>>,
    /// Window title bar text.
    pub title: String,
    /// Initial client-area width in pixels.
    pub width: u32,
    /// Initial client-area height in pixels.
    pub height: u32,
}

impl std::fmt::Debug for WindowConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowConfig")
            .field("has_input", &self.input.is_some())
            .field("show_toolbar", &self.show_toolbar)
            .field("has_rotate", &self.on_rotate.is_some())
            .field("has_device_control", &self.device_control.is_some())
            .field("title", &self.title)
            .field("width", &self.width)
            .field("height", &self.height)
            .finish()
    }
}

impl WindowConfig {
    /// Creates a window configuration sized for `width` x `height` content.
    pub fn new(title: impl Into<String>, width: u32, height: u32) -> Self {
        Self {
            input: None,
            show_toolbar: false,
            on_rotate: None,
            on_recents: None,
            on_install_apk: None,
            on_push_file: None,
            on_paste_text: None,
            device_control: None,
            title: title.into(),
            width: width.max(1),
            height: height.max(1),
        }
    }
}

/// Computes an initial display canvas size `(canvas_w, canvas_h)` that
/// preserves the exact aspect ratio of `(panel_w, panel_h)` and fits inside
/// `(work_w, work_h)` leaving room for optional window chrome and a vertical
/// side toolbar of width `sidebar_w`.
///
/// Never enlarges beyond the native panel size so pixels stay sharp.
pub fn fit_window_to_work_area_with_sidebar(
    panel_w: u32,
    panel_h: u32,
    work_w: u32,
    work_h: u32,
    sidebar_w: u32,
) -> (u32, u32) {
    if panel_w == 0 || panel_h == 0 {
        return (1, 1);
    }
    let avail_w = work_w.saturating_sub(sidebar_w).saturating_sub(64).max(260);
    let avail_h = work_h.saturating_sub(96).max(240);
    if panel_w <= avail_w && panel_h <= avail_h {
        return (panel_w, panel_h);
    }
    let rect = aspect_fit_rect(panel_w, panel_h, avail_w, avail_h);
    (rect.width.max(1) as u32, rect.height.max(1) as u32)
}

/// Computes an initial display canvas size `(canvas_w, canvas_h)` that
/// preserves the exact aspect ratio of `(panel_w, panel_h)` and fits inside
/// `(max_w, max_h)` leaving room for optional window chrome and `toolbar_h`.
///
/// Never enlarges beyond the native panel size so pixels stay sharp.
pub fn fit_window_to_work_area(
    panel_w: u32,
    panel_h: u32,
    work_w: u32,
    work_h: u32,
    toolbar_h: u32,
) -> (u32, u32) {
    if panel_w == 0 || panel_h == 0 {
        return (1, 1);
    }
    // Leave generous room for title bar, frame borders, and taskbar breathing room.
    let avail_w = work_w.saturating_sub(64).max(320);
    let avail_h = work_h
        .saturating_sub(toolbar_h)
        .saturating_sub(112)
        .max(240);
    if panel_w <= avail_w && panel_h <= avail_h {
        return (panel_w, panel_h);
    }
    let rect = aspect_fit_rect(panel_w, panel_h, avail_w, avail_h);
    (rect.width.max(1) as u32, rect.height.max(1) as u32)
}

/// Map client pixels through the same half-open destination used by the blit.
pub fn map_client_point(rect: RectI, x: i32, y: i32) -> Option<(f32, f32)> {
    fn axis(p: i32, origin: i32, len: i32) -> Option<f32> {
        let delta = p.checked_sub(origin)?;
        (0..len)
            .contains(&delta)
            .then(|| delta as f32 / (len - 1).max(1) as f32)
    }
    Some((axis(x, rect.x, rect.width)?, axis(y, rect.y, rect.height)?))
}

/// Convert a Win32 set-1 make code and E0 flag to Linux evdev.
pub fn linux_key(scan: u8, extended: bool) -> Option<u16> {
    Some(match (extended, scan) {
        (false, 1..=83 | 86..=88) => u16::from(scan),
        (true, 0x1c) => 96,
        (true, 0x1d) => 97,
        (true, 0x35) => 98,
        (true, 0x37) => 99,
        (true, 0x38) => 100,
        (true, 0x47) => 102,
        (true, 0x48) => 103,
        (true, 0x49) => 104,
        (true, 0x4b) => 105,
        (true, 0x4d) => 106,
        (true, 0x4f) => 107,
        (true, 0x50) => 108,
        (true, 0x51) => 109,
        (true, 0x52) => 110,
        (true, 0x53) => 111,
        (true, 0x5b) => 125,
        (true, 0x5c) => 126,
        (true, 0x5d) => 127,
        (true, 0x6a) => 158,
        (true, 0x32) => 172,
        _ => return None,
    })
}

/// Signed pixel rectangle for window blitting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RectI {
    /// Left edge inside the client area.
    pub x: i32,
    /// Top edge inside the client area.
    pub y: i32,
    /// Destination width in pixels.
    pub width: i32,
    /// Destination height in pixels.
    pub height: i32,
}

/// Maps a dirty rectangle in guest panel coordinates into the corresponding
/// client-area rectangle inside the aspect-fit destination `dst`.
///
/// Uses floor for the top-left corner and ceiling for the bottom-right corner
/// so scaled partial invalidations never drop a boundary pixel row or column.
pub fn panel_to_client_rect(
    panel_w: u32,
    panel_h: u32,
    dst: RectI,
    src: remu_gpu::Rect,
) -> Option<RectI> {
    if panel_w == 0 || panel_h == 0 || dst.width <= 0 || dst.height <= 0 || src.is_empty() {
        return None;
    }
    let sx0 = src.x.min(panel_w);
    let sy0 = src.y.min(panel_h);
    let sx1 = src.x.saturating_add(src.width).min(panel_w);
    let sy1 = src.y.saturating_add(src.height).min(panel_h);
    if sx1 <= sx0 || sy1 <= sy0 {
        return None;
    }
    let pw = i64::from(panel_w);
    let ph = i64::from(panel_h);
    let dw = i64::from(dst.width);
    let dh = i64::from(dst.height);

    let left = i64::from(dst.x) + (i64::from(sx0) * dw) / pw;
    let top = i64::from(dst.y) + (i64::from(sy0) * dh) / ph;
    let right = i64::from(dst.x) + (i64::from(sx1) * dw + pw - 1) / pw;
    let bottom = i64::from(dst.y) + (i64::from(sy1) * dh + ph - 1) / ph;

    let max_right = i64::from(dst.x) + dw;
    let max_bottom = i64::from(dst.y) + dh;
    let right = right.max(left + 1).min(max_right);
    let bottom = bottom.max(top + 1).min(max_bottom);

    Some(RectI {
        x: left as i32,
        y: top as i32,
        width: (right - left) as i32,
        height: (bottom - top) as i32,
    })
}

/// Given a Win32 `rcPaint` rectangle in client coordinates, returns
/// `(src_panel_rect, dst_client_rect)` for a partial `StretchDIBits` blit.
///
/// Returns `None` if `paint` does not intersect the rendered panel image.
/// Uses floor/ceiling rounding so scaled repaints never leave 1-pixel seams.
pub fn client_to_panel_blit_rects(
    panel_w: u32,
    panel_h: u32,
    dst: RectI,
    paint: RectI,
) -> Option<(RectI, RectI)> {
    if panel_w == 0
        || panel_h == 0
        || dst.width <= 0
        || dst.height <= 0
        || paint.width <= 0
        || paint.height <= 0
    {
        return None;
    }
    let clip_left = paint.x.max(dst.x);
    let clip_top = paint.y.max(dst.y);
    let clip_right = paint
        .x
        .saturating_add(paint.width)
        .min(dst.x.saturating_add(dst.width));
    let clip_bottom = paint
        .y
        .saturating_add(paint.height)
        .min(dst.y.saturating_add(dst.height));
    if clip_right <= clip_left || clip_bottom <= clip_top {
        return None;
    }

    let pw = i64::from(panel_w);
    let ph = i64::from(panel_h);
    let dw = i64::from(dst.width);
    let dh = i64::from(dst.height);

    let sx0 = (i64::from(clip_left - dst.x) * pw) / dw;
    let sy0 = (i64::from(clip_top - dst.y) * ph) / dh;
    let sx1 = ((i64::from(clip_right - dst.x) * pw + dw - 1) / dw)
        .max(sx0 + 1)
        .min(pw);
    let sy1 = ((i64::from(clip_bottom - dst.y) * ph + dh - 1) / dh)
        .max(sy0 + 1)
        .min(ph);

    let dx0 = i64::from(dst.x) + (sx0 * dw) / pw;
    let dy0 = i64::from(dst.y) + (sy0 * dh) / ph;
    let dx1 = (i64::from(dst.x) + (sx1 * dw + pw - 1) / pw)
        .max(dx0 + 1)
        .min(i64::from(dst.x) + dw);
    let dy1 = (i64::from(dst.y) + (sy1 * dh + ph - 1) / ph)
        .max(dy0 + 1)
        .min(i64::from(dst.y) + dh);

    Some((
        RectI {
            x: sx0 as i32,
            y: sy0 as i32,
            width: (sx1 - sx0) as i32,
            height: (sy1 - sy0) as i32,
        },
        RectI {
            x: dx0 as i32,
            y: dy0 as i32,
            width: (dx1 - dx0) as i32,
            height: (dy1 - dy0) as i32,
        },
    ))
}

/// Computes the largest centered rectangle inside `(dst_w, dst_h)` that
/// preserves the aspect ratio of `(src_w, src_h)`.
///
/// Returns an empty rectangle at `(0, 0)` if any dimension is zero.
pub fn aspect_fit_rect(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> RectI {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return RectI {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
    }
    let sw = u64::from(src_w);
    let sh = u64::from(src_h);
    let dw = u64::from(dst_w);
    let dh = u64::from(dst_h);

    let (fit_w, fit_h) = if dw * sh >= dh * sw {
        // Container is wider than source -> pillarbox left/right.
        let w = (dh * sw / sh).max(1).min(dw);
        (w, dh)
    } else {
        // Container is taller than source -> letterbox top/bottom.
        let h = (dw * sh / sw).max(1).min(dh);
        (dw, h)
    };
    let x = ((dw - fit_w) / 2) as i32;
    let y = ((dh - fit_h) / 2) as i32;
    RectI {
        x,
        y,
        width: fit_w as i32,
        height: fit_h as i32,
    }
}

/// Thread-safe handle allowing the VM thread to signal the window loop.
#[derive(Clone)]
pub struct WindowNotifier {
    #[cfg(windows)]
    inner: win32::NotifierInner,
}

impl WindowNotifier {
    /// Requests that the window close once the VM worker has exited.
    pub fn request_close(&self) {
        #[cfg(windows)]
        self.inner.request_close();
    }
}

/// Opens a native window on the calling thread, spawns `worker` on a background
/// thread, and blocks inside the OS event loop until either the user closes the
/// window or `worker` signals completion via [`WindowNotifier::request_close`].
///
/// When the user closes the window, `stop` is set to `true` so the worker can
/// stop the VM cleanly and release hypervisor/disk resources before returning.
pub fn run_with_window<T: Send + 'static>(
    config: WindowConfig,
    display: &FramebufferDisplay,
    stop: Arc<AtomicBool>,
    worker: impl FnOnce(WindowNotifier) -> T + Send + 'static,
) -> io::Result<T> {
    #[cfg(windows)]
    {
        win32::run_with_window(config, display, stop, worker)
    }
    #[cfg(not(windows))]
    {
        let _ = (config, display, stop, worker);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "native emulator window is currently implemented on Windows only",
        ))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hit_test_shared_blit_edges() {
        for (w, h) in [(800, 600), (1200, 600), (800, 900)] {
            let r = aspect_fit_rect(1024, 768, w, h);
            assert_eq!(map_client_point(r, r.x, r.y), Some((0., 0.)));
            assert_eq!(map_client_point(r, r.x + 799, r.y + 599), Some((1., 1.)));
            for (x, y) in [
                (r.x - 1, r.y),
                (r.x, r.y - 1),
                (r.x + 800, r.y),
                (r.x, r.y + 600),
            ] {
                assert_eq!(map_client_point(r, x, y), None);
            }
        }
        assert_eq!(map_client_point(aspect_fit_rect(1, 1, 0, 0), 0, 0), None);
    }
    #[test]
    fn physical_keys_distinguish_extended_codes() {
        assert_eq!(linux_key(30, false), Some(30));
        assert_eq!(linux_key(0x1d, true), Some(97));
        assert_eq!(linux_key(0x48, true), Some(103));
        assert_eq!(linux_key(0x48, false), Some(72));
        assert_eq!(linux_key(0, false), None);
    }

    use super::*;

    #[test]
    fn aspect_fit_exact_match_fills_client_area() {
        assert_eq!(
            aspect_fit_rect(1024, 768, 1024, 768),
            RectI {
                x: 0,
                y: 0,
                width: 1024,
                height: 768
            }
        );
    }

    #[test]
    fn aspect_fit_pillarboxes_wide_window() {
        assert_eq!(
            aspect_fit_rect(1024, 768, 1600, 768),
            RectI {
                x: 288,
                y: 0,
                width: 1024,
                height: 768
            }
        );
    }

    #[test]
    fn aspect_fit_letterboxes_tall_window() {
        assert_eq!(
            aspect_fit_rect(1024, 768, 1024, 1000),
            RectI {
                x: 0,
                y: 116,
                width: 1024,
                height: 768
            }
        );
    }

    #[test]
    fn aspect_fit_handles_portrait_and_zero_sizes() {
        assert_eq!(
            aspect_fit_rect(720, 1280, 1000, 1000),
            RectI {
                x: 219,
                y: 0,
                width: 562,
                height: 1000
            }
        );
        assert_eq!(
            aspect_fit_rect(1024, 768, 0, 768),
            RectI {
                x: 0,
                y: 0,
                width: 0,
                height: 0
            }
        );
    }

    #[test]
    fn window_config_clamps_zero_dimensions() {
        let cfg = WindowConfig::new("REMU", 0, 0);
        assert_eq!(cfg.width, 1);
        assert_eq!(cfg.height, 1);
    }

    #[test]
    fn fit_window_to_work_area_preserves_portrait_aspect_without_enlarging() {
        // 720x1600 on a 1920x1040 work area scales down preserving 9:20 ratio.
        let (w, h) = fit_window_to_work_area(720, 1600, 1920, 1040, TOOLBAR_HEIGHT);
        assert!(h <= 1040 - TOOLBAR_HEIGHT - 112);
        assert!(w <= 720 && h <= 1600);
        let ratio_diff = ((w as f64 / h as f64) - (720.0 / 1600.0)).abs();
        assert!(ratio_diff < 0.01, "ratio drifted: {w}x{h}");

        // 540x1200 on a huge 3840x2160 monitor stays at exact native size.
        assert_eq!(
            fit_window_to_work_area(540, 1200, 3840, 2160, TOOLBAR_HEIGHT),
            (540, 1200)
        );
    }

    #[test]
    fn panel_to_client_handles_letterbox_pillarbox_and_scale() {
        let src = remu_gpu::Rect {
            x: 100,
            y: 200,
            width: 300,
            height: 150,
        };
        // Exact match: identity.
        let exact = aspect_fit_rect(1024, 768, 1024, 768);
        assert_eq!(
            panel_to_client_rect(1024, 768, exact, src),
            Some(RectI {
                x: 100,
                y: 200,
                width: 300,
                height: 150
            })
        );
        // Pillarbox: dst.x = 288 must be added, NOT subtracted from panel x.
        let wide = aspect_fit_rect(1024, 768, 1600, 768);
        assert_eq!(wide.x, 288);
        assert_eq!(
            panel_to_client_rect(1024, 768, wide, src),
            Some(RectI {
                x: 388,
                y: 200,
                width: 300,
                height: 150
            })
        );
        // Letterbox: dst.y = 116 must be added.
        let tall = aspect_fit_rect(1024, 768, 1024, 1000);
        assert_eq!(tall.y, 116);
        assert_eq!(
            panel_to_client_rect(1024, 768, tall, src),
            Some(RectI {
                x: 100,
                y: 316,
                width: 300,
                height: 150
            })
        );
        // Resized down to 720x680 (letterboxed 720x540 at y=70).
        let scaled = aspect_fit_rect(1024, 768, 720, 680);
        let mapped = panel_to_client_rect(1024, 768, scaled, src).unwrap();
        assert!(mapped.x >= scaled.x && mapped.y >= scaled.y);
        assert!(mapped.x + mapped.width <= scaled.x + scaled.width);
        assert!(mapped.y + mapped.height <= scaled.y + scaled.height);
        // Empty rect returns None.
        assert_eq!(
            panel_to_client_rect(1024, 768, exact, remu_gpu::Rect::default()),
            None
        );
    }

    #[test]
    fn client_to_panel_blit_skips_margins_and_covers_scaled_rect() {
        let wide = aspect_fit_rect(1024, 768, 1600, 768);
        // Margin-only paint rectangle must not blit.
        assert_eq!(
            client_to_panel_blit_rects(
                1024,
                768,
                wide,
                RectI {
                    x: 0,
                    y: 0,
                    width: 200,
                    height: 768
                }
            ),
            None
        );
        // Zero-sized dst returns None without dividing by zero.
        assert_eq!(
            client_to_panel_blit_rects(
                1024,
                768,
                RectI {
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0
                },
                RectI {
                    x: 0,
                    y: 0,
                    width: 10,
                    height: 10
                }
            ),
            None
        );
        // Partial scaled paint covers the requested region without going OOB.
        let scaled = aspect_fit_rect(1024, 768, 960, 600);
        let paint = RectI {
            x: scaled.x + 123,
            y: scaled.y + 77,
            width: 211,
            height: 149,
        };
        let (src, dst) = client_to_panel_blit_rects(1024, 768, scaled, paint).unwrap();
        assert!(src.x >= 0 && src.y >= 0 && src.width > 0 && src.height > 0);
        assert!(src.x + src.width <= 1024 && src.y + src.height <= 768);
        assert!(dst.x <= paint.x && dst.y <= paint.y);
        assert!(dst.x + dst.width >= paint.x + paint.width);
        assert!(dst.y + dst.height >= paint.y + paint.height);
    }
}
