//! Native Win32 display window using event-driven `GetMessageW`, fast
//! artifact-free `COLORONCOLOR` `StretchDIBits` straight from `remu-gpu`'s
//! locked framebuffer, and a modern vertical vector-icon toolbar rail.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::io;
use std::mem::size_of;
use std::sync::{
    atomic::{AtomicBool, AtomicIsize, Ordering},
    Arc, Mutex,
};

use remu_gpu::{FramebufferDisplay, FramebufferHandle, Rect};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    InvalidateRect, RoundRect, SelectObject, SetBkMode, SetStretchBltMode, SetTextColor,
    StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, COLORONCOLOR, DIB_RGB_COLORS, DT_CENTER,
    DT_END_ELLIPSIS, DT_SINGLELINE, DT_VCENTER, HDC, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, ShellExecuteW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetMessageW, GetWindowLongPtrW, GetWindowRect, IsWindow, KillTimer, LoadCursorW,
    MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW,
    TranslateMessage, CREATESTRUCTW, CW_USEDEFAULT, GWLP_USERDATA, GWL_STYLE, HWND_TOP, IDC_ARROW,
    MB_ICONERROR, MB_OK, MINMAXINFO, MSG, SPI_GETWORKAREA, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SW_RESTORE, SW_SHOWNORMAL, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    WINDOW_EX_STYLE, WM_APP, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_DESTROY, WM_DPICHANGED,
    WM_DROPFILES, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_MOUSEWHEEL, WM_PAINT, WM_SETTINGCHANGE,
    WM_SIZE, WM_TIMER, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_VISIBLE,
};

use crate::icons::{draw_icon, IconId};
use crate::theme::{apply_window_chrome, scale_px, ThemeMode, ThemePalette, UiFonts};
use crate::toolbar::{Toolbar, ToolbarCapabilities};
use crate::{
    aspect_fit_rect, fit_window_to_work_area_with_sidebar, WindowConfig, WindowNotifier,
    TOOLBAR_WIDTH,
};

const WM_APP_FRAME_READY: u32 = WM_APP + 1;
const WM_APP_SHUTDOWN: u32 = WM_APP + 2;
const WM_APP_INSTALL_DONE: u32 = WM_APP + 3;
pub(crate) const WM_APP_PANEL_CLOSED: u32 = WM_APP + 4;
pub(crate) const WM_APP_THEME_CHANGED: u32 = WM_APP + 6;

const TIMER_TOAST: usize = 101;
const TIMER_SHOT_FLASH: usize = 102;
const TOAST_MS: u32 = 2800;
const SHOT_FLASH_MS: u32 = 260;

const MIN_CLIENT_W_LOGICAL: i32 = 300;
const MIN_CLIENT_H_LOGICAL: i32 = 280;

pub(crate) const CMD_APK: usize = 1009;
pub(crate) const CMD_SETTINGS: usize = 1010;
pub(crate) const CMD_BACK: usize = 1001;
pub(crate) const CMD_HOME: usize = 1002;
pub(crate) const CMD_RECENTS: usize = 1006;
pub(crate) const CMD_VOL_DOWN: usize = 1007;
pub(crate) const CMD_VOL_UP: usize = 1008;
pub(crate) const CMD_POWER: usize = 1003;
pub(crate) const CMD_ROTATE: usize = 1004;
pub(crate) const CMD_SHOT: usize = 1005;
pub(crate) const CMD_FULLSCREEN: usize = 1014;
pub(crate) const CMD_ZOOM_IN: usize = 1015;
pub(crate) const CMD_ZOOM_OUT: usize = 1016;
pub(crate) const CMD_PASTE_TEXT: usize = 1017;
pub(crate) const CMD_OPEN_SHOTS: usize = 1018;
pub(crate) const CMD_THEME_SYSTEM: usize = 1030;
pub(crate) const CMD_THEME_DARK: usize = 1031;
pub(crate) const CMD_THEME_LIGHT: usize = 1032;

#[derive(Clone)]
pub(crate) struct NotifierInner {
    hwnd: Arc<AtomicIsize>,
    dirty: Arc<AtomicBool>,
    dirty_rect: Arc<Mutex<Option<Rect>>>,
}

impl NotifierInner {
    fn notify_frame(&self, rect: Rect) {
        {
            let mut pending = self.dirty_rect.lock().unwrap_or_else(|p| p.into_inner());
            *pending = Some(pending.map_or(rect, |existing| existing.union(rect)));
        }
        if self.dirty.swap(true, Ordering::AcqRel) {
            return;
        }
        let raw = self.hwnd.load(Ordering::Acquire);
        if raw != 0 {
            let hwnd = HWND(raw as *mut c_void);
            // SAFETY: `hwnd` is a valid top-level window handle posted from the
            // same process; `PostMessageW` is thread-safe and non-blocking.
            let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_FRAME_READY, WPARAM(0), LPARAM(0)) };
        }
    }

    #[cfg(test)]
    pub(crate) fn display_hwnd(&self) -> HWND {
        HWND(self.hwnd.load(Ordering::Acquire) as *mut c_void)
    }

    pub(crate) fn request_close(&self) {
        let raw = self.hwnd.load(Ordering::Acquire);
        if raw != 0 {
            let hwnd = HWND(raw as *mut c_void);
            // SAFETY: `hwnd` is valid or ignored by Windows once destroyed.
            let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_SHUTDOWN, WPARAM(0), LPARAM(0)) };
        }
    }
}

struct WindowState {
    input: Option<remu_core::input::InputQueue>,
    on_rotate: Option<Arc<dyn Fn() + Send + Sync>>,
    on_recents: Option<Arc<dyn Fn() + Send + Sync>>,
    on_install_apk: Option<crate::ApkInstallCallback>,
    on_push_file: Option<crate::FilePushCallback>,
    on_paste_text: Option<crate::TextPasteCallback>,
    install_in_flight: Arc<AtomicBool>,
    fullscreen: Cell<bool>,
    saved_rect: Cell<RECT>,
    saved_style: Cell<isize>,
    install_status: Arc<Mutex<Option<(bool, String)>>>,
    show_toolbar: bool,
    toolbar: RefCell<Option<Toolbar>>,
    pressed: Cell<bool>,
    framebuffer: FramebufferHandle,
    stop: Arc<AtomicBool>,
    dirty: Arc<AtomicBool>,
    dirty_rect: Arc<Mutex<Option<Rect>>>,
    hwnd_slot: Arc<AtomicIsize>,
    device_control: Option<Arc<remu_control::DeviceControl>>,
    panel_hwnd: Cell<isize>,
    hinstance: HINSTANCE,
    dpi: Cell<u32>,
    theme_mode: Cell<ThemeMode>,
    palette: Cell<ThemePalette>,
    fonts: RefCell<UiFonts>,
    toast: RefCell<Option<String>>,
    shot_flash: Cell<bool>,
    had_first_frame: Cell<bool>,
}

impl WindowState {
    fn toolbar_caps(&self) -> ToolbarCapabilities {
        ToolbarCapabilities {
            has_install_apk: self.on_install_apk.is_some(),
            has_rotate: self.on_rotate.is_some(),
            has_recents: self.on_recents.is_some(),
            has_device_control: self.device_control.is_some(),
            has_paste_text: self.on_paste_text.is_some(),
            has_input: self.input.is_some(),
            install_busy: self.install_in_flight.load(Ordering::Acquire),
            settings_open: self.panel_hwnd.get() != 0,
            fullscreen: self.fullscreen.get(),
            shot_flash: self.shot_flash.get(),
            theme_mode: self.theme_mode.get(),
        }
    }

    fn sync_toolbar(&self) {
        if let Some(bar) = self.toolbar.borrow().as_ref() {
            bar.set_caps(self.toolbar_caps());
        }
    }
}

fn toolbar_width_px(state: &WindowState) -> i32 {
    if state.show_toolbar && !state.fullscreen.get() {
        scale_px(TOOLBAR_WIDTH as i32, state.dpi.get())
    } else {
        0
    }
}

fn canvas_width(state: &WindowState, total_client_w: i32) -> i32 {
    (total_client_w - toolbar_width_px(state)).max(0)
}

fn show_toast(hwnd: HWND, state: &WindowState, msg: impl Into<String>) {
    *state.toast.borrow_mut() = Some(msg.into());
    // One-shot timer: kills itself on fire so idle CPU remains 0%.
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_TOAST);
        let _ = SetTimer(Some(hwnd), TIMER_TOAST, TOAST_MS, None);
    }
    invalidate_canvas(hwnd, state);
}

fn invalidate_canvas(hwnd: HWND, state: &WindowState) {
    let mut client = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut client) };
    let cw = canvas_width(state, client.right - client.left);
    let ch = (client.bottom - client.top).max(0);
    let rect = RECT {
        left: 0,
        top: 0,
        right: cw,
        bottom: ch,
    };
    let _ = unsafe { InvalidateRect(Some(hwnd), Some(&rect), false) };
}

fn apply_theme(hwnd: HWND, state: &WindowState, mode: ThemeMode) {
    state.theme_mode.set(mode);
    let palette = mode.palette();
    state.palette.set(palette);
    apply_window_chrome(hwnd, palette);
    if let Some(bar) = state.toolbar.borrow().as_ref() {
        bar.update(state.dpi.get(), palette, state.toolbar_caps());
    }
    let panel_raw = state.panel_hwnd.get();
    if panel_raw != 0 {
        let panel = HWND(panel_raw as *mut c_void);
        if unsafe { IsWindow(Some(panel)) }.as_bool() {
            let _ = unsafe {
                PostMessageW(
                    Some(panel),
                    WM_APP_THEME_CHANGED,
                    WPARAM(if palette.is_dark { 1 } else { 0 }),
                    LPARAM(0),
                )
            };
        }
    }
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

fn read_clipboard_text(hwnd: HWND) -> Option<String> {
    const CF_UNICODETEXT: u32 = 13;
    // SAFETY: standard Win32 clipboard read scoped between Open/CloseClipboard.
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return None;
        }
        let result = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let hglobal = windows::Win32::Foundation::HGLOBAL(handle.0);
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while len < 8192 && *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(hglobal);
            Some(text)
        })();
        let _ = CloseClipboard();
        result
    }
}

fn pick_apk_files(hwnd: HWND) -> Vec<std::path::PathBuf> {
    let filter: Vec<u16> = "Android Packages (*.apk)\0*.apk\0All Files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title = to_wide("Select APK or Split APKs to Install");
    let mut buf = vec![0u16; 32768];
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: windows::core::PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_EXPLORER | OFN_ALLOWMULTISELECT | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    // SAFETY: `ofn` points to valid stack/heap buffers for the modal dialog.
    if !unsafe { GetOpenFileNameW(&mut ofn) }.as_bool() {
        return Vec::new();
    }
    let parts: Vec<String> = buf
        .split(|&u| u == 0)
        .take_while(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect();
    if parts.len() == 1 {
        vec![std::path::PathBuf::from(&parts[0])]
    } else if parts.len() > 1 {
        let dir = std::path::Path::new(&parts[0]);
        parts[1..].iter().map(|name| dir.join(name)).collect()
    } else {
        Vec::new()
    }
}

fn dispatch_apk_install(hwnd: HWND, state: &WindowState, apks: Vec<std::path::PathBuf>) {
    if apks.is_empty() {
        return;
    }
    let Some(installer) = state.on_install_apk.as_ref() else {
        return;
    };
    if state.install_in_flight.swap(true, Ordering::AcqRel) {
        show_toast(hwnd, state, "Another APK installation is already in progress");
        return;
    }
    state.sync_toolbar();
    show_toast(
        hwnd,
        state,
        if apks.len() == 1 {
            "Installing APK…"
        } else {
            "Installing split APKs…"
        },
    );
    let installer = Arc::clone(installer);
    let in_flight = Arc::clone(&state.install_in_flight);
    let status_slot = Arc::clone(&state.install_status);
    let hwnd_slot = Arc::clone(&state.hwnd_slot);
    let _ = std::thread::Builder::new()
        .name("remu-install".into())
        .spawn(move || {
            let outcome = match installer(apks) {
                Ok(msg) => (true, format!("APK installed successfully.\n{msg}")),
                Err(err) => (false, err),
            };
            in_flight.store(false, Ordering::Release);
            *status_slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(outcome);
            let raw = hwnd_slot.load(Ordering::Acquire);
            if raw != 0 {
                let target = HWND(raw as *mut c_void);
                let _ = unsafe {
                    PostMessageW(Some(target), WM_APP_INSTALL_DONE, WPARAM(0), LPARAM(0))
                };
            }
        });
}

fn emit_pinch_gesture(input: &remu_core::input::InputQueue, zoom_in: bool) {
    use remu_core::input::{InputEvent, PointerAction};
    let (start_d, end_d) = if zoom_in {
        (0.08_f32, 0.24_f32)
    } else {
        (0.24_f32, 0.08_f32)
    };
    input.send(InputEvent::TouchSlot {
        slot: 0,
        action: PointerAction::Down,
        x: 0.5 - start_d,
        y: 0.5,
    });
    input.send(InputEvent::TouchSlot {
        slot: 1,
        action: PointerAction::Down,
        x: 0.5 + start_d,
        y: 0.5,
    });
    for step in 1..=4 {
        let d = start_d + (end_d - start_d) * (step as f32 / 4.0);
        input.send(InputEvent::TouchSlot {
            slot: 0,
            action: PointerAction::Move,
            x: 0.5 - d,
            y: 0.5,
        });
        input.send(InputEvent::TouchSlot {
            slot: 1,
            action: PointerAction::Move,
            x: 0.5 + d,
            y: 0.5,
        });
    }
    input.send(InputEvent::TouchSlot {
        slot: 0,
        action: PointerAction::Up,
        x: 0.5 - end_d,
        y: 0.5,
    });
    input.send(InputEvent::TouchSlot {
        slot: 1,
        action: PointerAction::Up,
        x: 0.5 + end_d,
        y: 0.5,
    });
}

fn toggle_fullscreen(hwnd: HWND, state: &WindowState) {
    if state.fullscreen.get() {
        let style = state.saved_style.get();
        let rect = state.saved_rect.get();
        state.fullscreen.set(false);
        if let Some(bar) = state.toolbar.borrow().as_ref() {
            bar.show(true);
        }
        // SAFETY: restoring previously captured window style and placement.
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_STYLE, style);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOP),
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_FRAMECHANGED | SWP_SHOWWINDOW,
            );
        }
    } else {
        let mut rect = RECT::default();
        // SAFETY: capturing current window rect and style before entering fullscreen.
        unsafe {
            let _ = GetWindowRect(hwnd, &mut rect);
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            state.saved_rect.set(rect);
            state.saved_style.set(style);
            let mut work = RECT::default();
            let _ = SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&mut work as *mut RECT).cast::<c_void>()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            );
            state.fullscreen.set(true);
            if let Some(bar) = state.toolbar.borrow().as_ref() {
                bar.show(false);
            }
            SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP | WS_VISIBLE).0 as isize);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOP),
                work.left,
                work.top,
                work.right - work.left,
                work.bottom - work.top,
                SWP_FRAMECHANGED | SWP_SHOWWINDOW,
            );
        }
    }
    state.sync_toolbar();
}

fn open_settings_panel(hwnd: HWND, state: &WindowState) {
    let Some(device) = &state.device_control else {
        return;
    };
    let raw = state.panel_hwnd.get();
    if raw != 0 {
        let panel = HWND(raw as *mut c_void);
        // SAFETY: handle was returned by panel::open in this process.
        if unsafe { IsWindow(Some(panel)) }.as_bool() {
            // SAFETY: bringing the existing panel back to the foreground.
            unsafe {
                let _ = ShowWindow(panel, SW_RESTORE);
                let _ = SetForegroundWindow(panel);
            }
            return;
        }
    }
    match crate::panel::open(
        hwnd,
        state.hinstance,
        Arc::clone(device),
        state.palette.get(),
    ) {
        Ok(panel) => {
            state.panel_hwnd.set(panel.0 as isize);
            state.sync_toolbar();
            // SAFETY: focusing the freshly created panel window.
            unsafe {
                let _ = SetForegroundWindow(panel);
            }
        }
        Err(err) => {
            let title = to_wide("REMU — Settings");
            let body = to_wide(&format!(
                "Could not open Settings / Device Controls:\n{err}"
            ));
            // SAFETY: modal error dialog owned by the live display window.
            unsafe {
                MessageBoxW(
                    Some(hwnd),
                    PCWSTR(body.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
    }
}

fn close_settings_panel(state: &WindowState) {
    let raw = state.panel_hwnd.replace(0);
    if raw != 0 {
        let panel = HWND(raw as *mut c_void);
        // SAFETY: destroying the owned panel triggers its WM_DESTROY cleanup
        // (timer kill, webcam release, worker join) on this UI thread.
        unsafe {
            if IsWindow(Some(panel)).as_bool() {
                let _ = DestroyWindow(panel);
            }
        }
    }
    state.sync_toolbar();
}

fn layout_toolbar(state: &WindowState, cw: i32, ch: i32) {
    if !state.show_toolbar || state.fullscreen.get() {
        return;
    }
    let bar_w = toolbar_width_px(state);
    if let Some(bar) = state.toolbar.borrow().as_ref() {
        let x = (cw - bar_w).max(0);
        // SAFETY: moving owned child toolbar window on UI thread without focus steal.
        let _ = unsafe {
            SetWindowPos(
                bar.hwnd(),
                None,
                x,
                0,
                bar_w,
                ch.max(0),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }
}

fn save_screenshot_bmp(framebuffer: &FramebufferHandle) -> Result<String, String> {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let filename = format!("remu-screenshot-{ts}.bmp");
    let data = framebuffer.with_pixels(|panel, pixels| {
        if !panel.is_active() || pixels.is_empty() {
            return Err("No display frame available yet".to_owned());
        }
        let w = panel.width as usize;
        let h = panel.height as usize;
        let row_bytes = w * 3;
        let stride = (row_bytes + 3) & !3;
        let img_bytes = stride * h;
        let file_size = 54usize + img_bytes;

        let mut out = Vec::with_capacity(file_size);
        // BITMAPFILEHEADER (14 bytes).
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&(file_size as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&54u32.to_le_bytes());
        // BITMAPINFOHEADER (40 bytes, bottom-up 24-bit BI_RGB).
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&(w as i32).to_le_bytes());
        out.extend_from_slice(&(h as i32).to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&24u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(img_bytes as u32).to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());

        let pad = stride - row_bytes;
        for y in (0..h).rev() {
            let row_start = y * w;
            for x in 0..w {
                let px = pixels.get(row_start + x).copied().unwrap_or(0);
                // Canonical 0xAARRGGBB -> BMP BGR.
                out.push((px & 0xFF) as u8);
                out.push(((px >> 8) & 0xFF) as u8);
                out.push(((px >> 16) & 0xFF) as u8);
            }
            for _ in 0..pad {
                out.push(0);
            }
        }
        Ok(out)
    })?;
    std::fs::write(&filename, data).map_err(|e| format!("Failed to save screenshot: {e}"))?;
    Ok(filename)
}

fn open_screenshots_folder(hwnd: HWND) {
    let dir = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let wide = to_wide(&dir.to_string_lossy());
    let op = to_wide("open");
    // SAFETY: opening the working folder in Windows Explorer.
    unsafe {
        let _ = ShellExecuteW(
            Some(hwnd),
            PCWSTR(op.as_ptr()),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(crate) fn run_with_window<T: Send + 'static>(
    config: WindowConfig,
    display: &FramebufferDisplay,
    stop: Arc<AtomicBool>,
    worker: impl FnOnce(WindowNotifier) -> T + Send + 'static,
) -> io::Result<T> {
    // Enable per-monitor DPI awareness v2 so scaled high-DPI displays render
    // crisp native pixels. Ignore benign failure if already configured.
    // SAFETY: standard Win32 DPI awareness opt-in before window creation.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    let class_name = to_wide("RemuDisplayWindowClass");
    let title = to_wide(&config.title);

    // SAFETY: querying the current executable's module handle is always valid.
    let hmodule = unsafe { GetModuleHandleW(None) }
        .map_err(|e| io::Error::other(format!("GetModuleHandleW failed: {e}")))?;
    let hinstance = HINSTANCE(hmodule.0);

    // SAFETY: loading a standard system cursor never transfers ownership.
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
    let wc = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: hinstance,
        lpszClassName: PCWSTR(class_name.as_ptr()),
        hCursor: cursor,
        ..Default::default()
    };
    // SAFETY: duplicate class registration returns 0 and is benign.
    let _ = unsafe { RegisterClassW(&wc) };

    let theme_mode = ThemeMode::System;
    let palette = theme_mode.palette();
    let sidebar_logical = if config.show_toolbar {
        TOOLBAR_WIDTH
    } else {
        0
    };

    let mut work = RECT::default();
    // SAFETY: querying the primary monitor work area into a stack `RECT`.
    let has_work = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut work as *mut RECT).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    let (canvas_w, canvas_h) = if has_work {
        fit_window_to_work_area_with_sidebar(
            config.width,
            config.height,
            (work.right - work.left).max(320) as u32,
            (work.bottom - work.top).max(240) as u32,
            sidebar_logical,
        )
    } else {
        (config.width, config.height)
    };

    let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: (canvas_w + sidebar_logical) as i32,
        bottom: canvas_h as i32,
    };
    // SAFETY: `rect` is a valid mutable `RECT`.
    let _ = unsafe { AdjustWindowRectEx(&mut rect, style, false, WINDOW_EX_STYLE(0)) };
    let win_w = rect.right - rect.left;
    let win_h = rect.bottom - rect.top;

    let hwnd_slot = Arc::new(AtomicIsize::new(0));
    let dirty = Arc::new(AtomicBool::new(false));
    let dirty_rect = Arc::new(Mutex::new(None));
    let show_toolbar = config.show_toolbar;
    let state = Box::new(WindowState {
        input: config.input,
        on_rotate: config.on_rotate,
        on_recents: config.on_recents,
        on_install_apk: config.on_install_apk,
        on_push_file: config.on_push_file,
        on_paste_text: config.on_paste_text,
        install_in_flight: Arc::new(AtomicBool::new(false)),
        fullscreen: Cell::new(false),
        saved_rect: Cell::new(RECT::default()),
        saved_style: Cell::new(0),
        install_status: Arc::new(Mutex::new(None)),
        show_toolbar,
        toolbar: RefCell::new(None),
        pressed: Cell::new(false),
        framebuffer: display.handle(),
        stop: Arc::clone(&stop),
        dirty: Arc::clone(&dirty),
        dirty_rect: Arc::clone(&dirty_rect),
        hwnd_slot: Arc::clone(&hwnd_slot),
        device_control: config.device_control,
        panel_hwnd: Cell::new(0),
        hinstance,
        dpi: Cell::new(96),
        theme_mode: Cell::new(theme_mode),
        palette: Cell::new(palette),
        fonts: RefCell::new(UiFonts::new(96)),
        toast: RefCell::new(None),
        shot_flash: Cell::new(false),
        had_first_frame: Cell::new(false),
    });
    let state_ptr = Box::into_raw(state);

    // SAFETY: `class_name`, `title`, and `state_ptr` are valid for `WM_CREATE`.
    let hwnd = match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            win_w,
            win_h,
            None,
            None,
            Some(hinstance),
            Some(state_ptr.cast::<c_void>()),
        )
    } {
        Ok(hwnd) => hwnd,
        Err(e) => {
            // SAFETY: creation failed, so `window_proc` never owns `state_ptr`.
            unsafe { drop(Box::from_raw(state_ptr)) };
            return Err(io::Error::other(format!("CreateWindowExW failed: {e}")));
        }
    };

    hwnd_slot.store(hwnd.0 as isize, Ordering::Release);
    // SAFETY: query actual window DPI after creation and resize toolbar/fonts cleanly.
    let dpi = {
        let d = unsafe { GetDpiForWindow(hwnd) };
        if d == 0 { 96 } else { d }
    };
    let state_ref = unsafe { &*state_ptr };
    state_ref.dpi.set(dpi);
    state_ref.fonts.borrow_mut().rebuild_if_needed(dpi);
    apply_window_chrome(hwnd, palette);

    // Adjust initial window size once actual DPI is known so the sidebar stays unclipped.
    if has_work && dpi != 96 {
        let bar_px = if show_toolbar {
            scale_px(TOOLBAR_WIDTH as i32, dpi) as u32
        } else {
            0
        };
        let (cw2, ch2) = fit_window_to_work_area_with_sidebar(
            config.width,
            config.height,
            (work.right - work.left).max(320) as u32,
            (work.bottom - work.top).max(240) as u32,
            bar_px,
        );
        let mut r2 = RECT {
            left: 0,
            top: 0,
            right: (cw2 + bar_px) as i32,
            bottom: ch2 as i32,
        };
        let _ = unsafe { AdjustWindowRectEx(&mut r2, style, false, WINDOW_EX_STYLE(0)) };
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                r2.right - r2.left,
                r2.bottom - r2.top,
                SWP_NOZORDER | SWP_NOACTIVATE | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE,
            )
        };
    }

    // Accept dragged .apk / ordinary files onto the emulator window.
    unsafe { DragAcceptFiles(hwnd, true) };

    if show_toolbar {
        if let Some(bar) = Toolbar::create(
            hwnd,
            hinstance,
            dpi,
            palette,
            state_ref.toolbar_caps(),
        ) {
            *state_ref.toolbar.borrow_mut() = Some(bar);
        }
        let mut cr = RECT::default();
        let _ = unsafe { GetClientRect(hwnd, &mut cr) };
        layout_toolbar(state_ref, cr.right - cr.left, cr.bottom - cr.top);
    }

    let inner = NotifierInner {
        hwnd: Arc::clone(&hwnd_slot),
        dirty: Arc::clone(&dirty),
        dirty_rect: Arc::clone(&dirty_rect),
    };
    let frame_cb = inner.clone();
    display.set_notifier(Arc::new(move |rect| frame_cb.notify_frame(rect)));

    let notifier = WindowNotifier { inner };
    let panic_hwnd = Arc::clone(&hwnd_slot);
    let handle = std::thread::Builder::new()
        .name("remu-vm".to_owned())
        .spawn(move || {
            let outcome =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| worker(notifier)));
            match outcome {
                Ok(value) => value,
                Err(payload) => {
                    let raw = panic_hwnd.load(Ordering::Acquire);
                    if raw != 0 {
                        let hwnd = HWND(raw as *mut c_void);
                        let _ = unsafe {
                            PostMessageW(Some(hwnd), WM_APP_SHUTDOWN, WPARAM(0), LPARAM(0))
                        };
                    }
                    std::panic::resume_unwind(payload)
                }
            }
        });
    let handle = match handle {
        Ok(handle) => handle,
        Err(e) => {
            display.clear_notifier();
            hwnd_slot.store(0, Ordering::Release);
            let _ = unsafe { DestroyWindow(hwnd) };
            unsafe { drop(Box::from_raw(state_ptr)) };
            return Err(e);
        }
    };

    let mut msg = MSG::default();
    loop {
        let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if ret.0 <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    display.clear_notifier();
    hwnd_slot.store(0, Ordering::Release);
    stop.store(true, Ordering::Release);

    unsafe { close_settings_panel(&*state_ptr) };

    let result = handle
        .join()
        .map_err(|_| io::Error::other("VM worker thread panicked"));

    unsafe { drop(Box::from_raw(state_ptr)) };
    result
}

fn fill_canvas_margins(hdc: HDC, cw: i32, ch: i32, dst: crate::RectI, palette: ThemePalette) {
    if dst.x == 0 && dst.y == 0 && dst.width == cw && dst.height == ch {
        return;
    }
    // SAFETY: local solid GDI brush created and deleted inside WM_PAINT.
    unsafe {
        let brush = CreateSolidBrush(palette.canvas_bg.colorref());
        if dst.width <= 0 || dst.height <= 0 {
            let full = RECT {
                left: 0,
                top: 0,
                right: cw,
                bottom: ch,
            };
            FillRect(hdc, &full, brush);
            let _ = DeleteObject(brush.into());
            return;
        }
        if dst.y > 0 {
            FillRect(
                hdc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: cw,
                    bottom: dst.y,
                },
                brush,
            );
        }
        if dst.y + dst.height < ch {
            FillRect(
                hdc,
                &RECT {
                    left: 0,
                    top: dst.y + dst.height,
                    right: cw,
                    bottom: ch,
                },
                brush,
            );
        }
        if dst.x > 0 {
            FillRect(
                hdc,
                &RECT {
                    left: 0,
                    top: dst.y,
                    right: dst.x,
                    bottom: dst.y + dst.height,
                },
                brush,
            );
        }
        if dst.x + dst.width < cw {
            FillRect(
                hdc,
                &RECT {
                    left: dst.x + dst.width,
                    top: dst.y,
                    right: cw,
                    bottom: dst.y + dst.height,
                },
                brush,
            );
        }
        let _ = DeleteObject(brush.into());
    }
}

fn paint_startup_placeholder(
    hdc: HDC,
    cw: i32,
    ch: i32,
    panel_w: u32,
    panel_h: u32,
    state: &WindowState,
) {
    let palette = state.palette.get();
    let dpi = state.dpi.get();
    let fonts = state.fonts.borrow();

    unsafe {
        let bg = CreateSolidBrush(palette.canvas_bg.colorref());
        FillRect(
            hdc,
            &RECT {
                left: 0,
                top: 0,
                right: cw,
                bottom: ch,
            },
            bg,
        );
        let _ = DeleteObject(bg.into());

        if cw < scale_px(120, dpi) || ch < scale_px(120, dpi) {
            return;
        }

        let cx = cw / 2;
        let cy = ch / 2;
        let icon_sz = scale_px(44, dpi);
        draw_icon(
            hdc,
            IconId::PhoneEmblem,
            cx - icon_sz / 2,
            cy - scale_px(64, dpi),
            icon_sz,
            palette.accent,
            0.9,
        );

        SetBkMode(hdc, TRANSPARENT);
        let old_font = SelectObject(hdc, fonts.heading.into());
        SetTextColor(hdc, palette.text_primary.colorref());
        let mut title = to_wide("Starting Android\u{2026}");
        let title_len = title.len() - 1;
        let mut r_title = RECT {
            left: scale_px(16, dpi),
            top: cy - scale_px(6, dpi),
            right: (cw - scale_px(16, dpi)).max(scale_px(20, dpi)),
            bottom: cy + scale_px(22, dpi),
        };
        let _ = DrawTextW(
            hdc,
            &mut title[..title_len],
            &mut r_title,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        SelectObject(hdc, fonts.body.into());
        SetTextColor(hdc, palette.text_secondary.colorref());
        let mut sub = to_wide("Waiting for first display frame");
        let sub_len = sub.len() - 1;
        let mut r_sub = RECT {
            left: scale_px(16, dpi),
            top: cy + scale_px(22, dpi),
            right: (cw - scale_px(16, dpi)).max(scale_px(20, dpi)),
            bottom: cy + scale_px(44, dpi),
        };
        let _ = DrawTextW(
            hdc,
            &mut sub[..sub_len],
            &mut r_sub,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        // Clean resolution pill.
        let badge_text = format!("{panel_w} \u{00d7} {panel_h}");
        let mut badge_w = to_wide(&badge_text);
        let pill_w = scale_px(96, dpi);
        let pill_h = scale_px(24, dpi);
        let pill_r = RECT {
            left: cx - pill_w / 2,
            top: cy + scale_px(54, dpi),
            right: cx + pill_w / 2,
            bottom: cy + scale_px(54, dpi) + pill_h,
        };
        let pill_brush = CreateSolidBrush(palette.pill_bg.colorref());
        let pill_pen = CreatePen(PS_SOLID, 1, palette.pill_border.colorref());
        let old_b = SelectObject(hdc, pill_brush.into());
        let old_p = SelectObject(hdc, pill_pen.into());
        let _ = RoundRect(
            hdc,
            pill_r.left,
            pill_r.top,
            pill_r.right,
            pill_r.bottom,
            pill_h,
            pill_h,
        );
        SelectObject(hdc, old_p);
        SelectObject(hdc, old_b);
        let _ = DeleteObject(pill_pen.into());
        let _ = DeleteObject(pill_brush.into());

        SelectObject(hdc, fonts.caption.into());
        // Pill uses dark surface in both themes for crisp contrast.
        SetTextColor(hdc, crate::theme::Rgb::hex(0xE6E9EF).colorref());
        let mut r_badge = pill_r;
        let badge_len = badge_w.len() - 1;
        let _ = DrawTextW(
            hdc,
            &mut badge_w[..badge_len],
            &mut r_badge,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        SelectObject(hdc, old_font);
    }
}

fn paint_toast(hdc: HDC, cw: i32, ch: i32, text: &str, state: &WindowState) {
    if text.is_empty() || cw < 120 || ch < 80 {
        return;
    }
    let palette = state.palette.get();
    let dpi = state.dpi.get();
    let fonts = state.fonts.borrow();
    let mut wide = to_wide(text);
    let len = wide.len() - 1;
    let max_w = (cw - scale_px(32, dpi)).max(scale_px(80, dpi));
    let est_w = (len as i32 * scale_px(7, dpi) + scale_px(32, dpi))
        .clamp(scale_px(108, dpi), max_w);
    let h = scale_px(30, dpi);
    let x = (cw - est_w) / 2;
    // Anchor at top-center beneath the status bar to avoid overlapping bottom lockscreen / nav text.
    let y = scale_px(14, dpi);

    unsafe {
        let brush = CreateSolidBrush(palette.pill_bg.colorref());
        let pen = CreatePen(PS_SOLID, 1, palette.pill_border.colorref());
        let old_b = SelectObject(hdc, brush.into());
        let old_p = SelectObject(hdc, pen.into());
        let _ = RoundRect(hdc, x, y, x + est_w, y + h, h, h);
        SelectObject(hdc, old_p);
        SelectObject(hdc, old_b);
        let _ = DeleteObject(pen.into());
        let _ = DeleteObject(brush.into());

        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, crate::theme::Rgb::hex(0xF0F3F7).colorref());
        let old_f = SelectObject(hdc, fonts.caption.into());
        let mut tr = RECT {
            left: x + scale_px(12, dpi),
            top: y,
            right: x + est_w - scale_px(12, dpi),
            bottom: y + h,
        };
        let _ = DrawTextW(
            hdc,
            &mut wide[..len],
            &mut tr,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        SelectObject(hdc, old_f);
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize) };
        return LRESULT(0);
    }

    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowState };
    if state_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &*state_ptr };

    if let Some(input) = &state.input {
        use remu_core::input::{InputEvent, PointerAction};
        use windows::Win32::UI::{
            Input::KeyboardAndMouse::{ReleaseCapture, SetCapture},
            WindowsAndMessaging::{
                WM_CANCELMODE, WM_CAPTURECHANGED, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS,
                WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_SYSKEYDOWN, WM_SYSKEYUP,
            },
        };
        match msg {
            WM_MOUSEMOVE if wparam.0 & 1 == 0 => return LRESULT(0),
            WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP
                if msg == WM_LBUTTONDOWN || state.pressed.get() =>
            {
                let mut client = RECT::default();
                let _ = unsafe { GetClientRect(hwnd, &mut client) };
                let panel = state.framebuffer.panel();
                let cw = canvas_width(state, client.right.max(0)) as u32;
                let ch = client.bottom.max(0) as u32;
                let rect = aspect_fit_rect(panel.width, panel.height, cw, ch);
                let mut px = lparam.0 as i16 as i32;
                let mut py = (lparam.0 >> 16) as i16 as i32;
                if state.pressed.get() && rect.width > 0 && rect.height > 0 {
                    px = px.clamp(rect.x, rect.x + rect.width - 1);
                    py = py.clamp(rect.y, rect.y + rect.height - 1);
                }
                let point = crate::map_client_point(rect, px, py);
                if msg == WM_LBUTTONUP {
                    state.pressed.set(false);
                    let (x, y) = point.unwrap_or_default();
                    input.send(InputEvent::Touch {
                        action: PointerAction::Up,
                        x,
                        y,
                    });
                    let _ = unsafe { ReleaseCapture() };
                } else if let Some((x, y)) = point {
                    let action = if msg == WM_LBUTTONDOWN {
                        unsafe { SetCapture(hwnd) };
                        state.pressed.set(true);
                        PointerAction::Down
                    } else {
                        PointerAction::Move
                    };
                    input.send(InputEvent::Touch { action, x, y });
                }
                return LRESULT(0);
            }
            WM_CAPTURECHANGED if state.pressed.replace(false) => {
                input.send(InputEvent::Touch {
                    action: PointerAction::Up,
                    x: 0.,
                    y: 0.,
                });
            }
            WM_KILLFOCUS | WM_CANCELMODE | WM_CLOSE | WM_DESTROY => {
                input.send(InputEvent::ReleaseAll);
                if state.pressed.replace(false) {
                    let _ = unsafe { ReleaseCapture() };
                }
            }
            WM_MOUSEWHEEL => {
                let keys = (wparam.0 & 0xFFFF) as u16;
                if keys & 0x0008 != 0 {
                    let delta = ((wparam.0 >> 16) as u16) as i16;
                    if delta != 0 {
                        emit_pinch_gesture(input, delta > 0);
                    }
                    return LRESULT(0);
                }
            }
            WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => {
                let down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
                if msg == WM_KEYDOWN && wparam.0 == 0x7a && lparam.0 & (1 << 30) == 0 {
                    toggle_fullscreen(hwnd, state);
                    return LRESULT(0);
                }
                if msg == WM_KEYDOWN && wparam.0 == 0x56 && lparam.0 & (1 << 30) == 0 {
                    let ctrl = unsafe {
                        windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0
                    };
                    let shift = unsafe {
                        windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0
                    };
                    if ctrl && shift {
                        if let (Some(paste), Some(text)) =
                            (&state.on_paste_text, read_clipboard_text(hwnd))
                        {
                            show_toast(hwnd, state, "Pasting clipboard text\u{2026}");
                            let paste = Arc::clone(paste);
                            let _ = std::thread::Builder::new().name("remu-paste".into()).spawn(
                                move || {
                                    let _ = paste(text);
                                },
                            );
                        }
                        return LRESULT(0);
                    }
                }
                if msg == WM_KEYDOWN && wparam.0 == 0x4f && lparam.0 & (1 << 30) == 0 {
                    let ctrl = unsafe {
                        windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0
                    };
                    if ctrl {
                        let apks = pick_apk_files(hwnd);
                        dispatch_apk_install(hwnd, state, apks);
                        return LRESULT(0);
                    }
                }
                if !(msg == WM_SYSKEYDOWN && wparam.0 == 0x73) {
                    let code = match wparam.0 {
                        0x1b => Some(158), // Esc = Android Back
                        0x70 => Some(172), // F1 = Android Home
                        0x71 => {
                            if down && lparam.0 & (1 << 30) == 0 {
                                if let Some(cb) = &state.on_recents {
                                    cb();
                                }
                            }
                            return LRESULT(0);
                        }
                        0x72 => Some(114), // F3 = Volume Down
                        0x73 => Some(115), // F4 = Volume Up
                        0x7b => Some(116), // F12 = Power
                        _ => crate::linux_key((lparam.0 >> 16) as u8, lparam.0 & (1 << 24) != 0),
                    };
                    if let Some(code) = code {
                        if !down || lparam.0 & (1 << 30) == 0 {
                            input.send(InputEvent::Key { code, down });
                        }
                        return LRESULT(0);
                    }
                }
            }
            _ => {}
        }
    }

    match msg {
        WM_TIMER if wparam.0 == TIMER_TOAST => {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_TOAST) };
            *state.toast.borrow_mut() = None;
            invalidate_canvas(hwnd, state);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_SHOT_FLASH => {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_SHOT_FLASH) };
            state.shot_flash.set(false);
            state.sync_toolbar();
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            if state.theme_mode.get() == ThemeMode::System {
                apply_theme(hwnd, state, ThemeMode::System);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32;
            let dpi = if new_dpi == 0 { 96 } else { new_dpi };
            state.dpi.set(dpi);
            state.fonts.borrow_mut().rebuild_if_needed(dpi);
            // SAFETY: `lparam` points to Windows' suggested DPI-scaled RECT.
            let suggested = unsafe { &*(lparam.0 as *const RECT) };
            let _ = unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
            if let Some(bar) = state.toolbar.borrow().as_ref() {
                bar.update(dpi, state.palette.get(), state.toolbar_caps());
            }
            let mut cr = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut cr) };
            layout_toolbar(state, cr.right - cr.left, cr.bottom - cr.top);
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            LRESULT(0)
        }
        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut c_void);
            let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
            let mut apks = Vec::new();
            let mut others = Vec::new();
            for i in 0..count {
                let len = unsafe { DragQueryFileW(hdrop, i, None) };
                let mut buf = vec![0u16; len as usize + 1];
                let _ = unsafe { DragQueryFileW(hdrop, i, Some(&mut buf)) };
                let path = std::path::PathBuf::from(String::from_utf16_lossy(
                    &buf[..buf.len().saturating_sub(1)],
                ));
                if path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("apk"))
                {
                    apks.push(path);
                } else if path.is_file() {
                    others.push(path);
                }
            }
            unsafe { DragFinish(hdrop) };
            if !apks.is_empty() {
                dispatch_apk_install(hwnd, state, apks);
            } else if let (Some(pusher), Some(file)) =
                (&state.on_push_file, others.into_iter().next())
            {
                show_toast(hwnd, state, "Sending file to Downloads\u{2026}");
                let pusher = Arc::clone(pusher);
                let status_slot = Arc::clone(&state.install_status);
                let hwnd_slot = Arc::clone(&state.hwnd_slot);
                let _ = std::thread::Builder::new()
                    .name("remu-push".into())
                    .spawn(move || {
                        let outcome = match pusher(file) {
                            Ok(msg) => (true, format!("File transferred to Downloads.\n{msg}")),
                            Err(err) => (false, err),
                        };
                        *status_slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(outcome);
                        let raw = hwnd_slot.load(Ordering::Acquire);
                        if raw != 0 {
                            let target = HWND(raw as *mut c_void);
                            let _ = unsafe {
                                PostMessageW(
                                    Some(target),
                                    WM_APP_INSTALL_DONE,
                                    WPARAM(0),
                                    LPARAM(0),
                                )
                            };
                        }
                    });
            }
            LRESULT(0)
        }
        WM_APP_INSTALL_DONE => {
            state.sync_toolbar();
            if let Some((ok, text)) = state
                .install_status
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take()
            {
                if ok {
                    let first_line = text.lines().next().unwrap_or("Operation completed");
                    show_toast(hwnd, state, first_line.to_owned());
                } else {
                    let title = to_wide("REMU \u{2014} Action Failed");
                    let body = to_wide(&text);
                    unsafe {
                        MessageBoxW(
                            Some(hwnd),
                            PCWSTR(body.as_ptr()),
                            PCWSTR(title.as_ptr()),
                            MB_OK | MB_ICONERROR,
                        );
                    }
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            match id {
                CMD_APK => {
                    let apks = pick_apk_files(hwnd);
                    dispatch_apk_install(hwnd, state, apks);
                    LRESULT(0)
                }
                CMD_SETTINGS => {
                    open_settings_panel(hwnd, state);
                    LRESULT(0)
                }
                CMD_FULLSCREEN => {
                    toggle_fullscreen(hwnd, state);
                    LRESULT(0)
                }
                CMD_BACK | CMD_HOME | CMD_VOL_DOWN | CMD_VOL_UP | CMD_POWER => {
                    if let Some(input) = &state.input {
                        let code = match id {
                            CMD_BACK => 158,
                            CMD_HOME => 172,
                            CMD_VOL_DOWN => 114,
                            CMD_VOL_UP => 115,
                            _ => 116,
                        };
                        input.send(remu_core::input::InputEvent::Key { code, down: true });
                        input.send(remu_core::input::InputEvent::Key { code, down: false });
                        if id == CMD_POWER {
                            show_toast(hwnd, state, "Power button pressed");
                        }
                    }
                    LRESULT(0)
                }
                CMD_RECENTS => {
                    if let Some(cb) = &state.on_recents {
                        cb();
                    }
                    LRESULT(0)
                }
                CMD_ROTATE => {
                    if let Some(cb) = &state.on_rotate {
                        cb();
                        show_toast(hwnd, state, "Rotated display");
                    }
                    LRESULT(0)
                }
                CMD_SHOT => {
                    match save_screenshot_bmp(&state.framebuffer) {
                        Ok(_name) => {
                            state.shot_flash.set(true);
                            state.sync_toolbar();
                            unsafe {
                                let _ = KillTimer(Some(hwnd), TIMER_SHOT_FLASH);
                                let _ = SetTimer(Some(hwnd), TIMER_SHOT_FLASH, SHOT_FLASH_MS, None);
                            }
                            show_toast(hwnd, state, "Screenshot saved");
                        }
                        Err(err) => show_toast(hwnd, state, err),
                    }
                    LRESULT(0)
                }
                CMD_OPEN_SHOTS => {
                    open_screenshots_folder(hwnd);
                    LRESULT(0)
                }
                CMD_ZOOM_IN => {
                    if let Some(input) = &state.input {
                        emit_pinch_gesture(input, true);
                    }
                    LRESULT(0)
                }
                CMD_ZOOM_OUT => {
                    if let Some(input) = &state.input {
                        emit_pinch_gesture(input, false);
                    }
                    LRESULT(0)
                }
                CMD_PASTE_TEXT => {
                    if let (Some(paste), Some(text)) =
                        (&state.on_paste_text, read_clipboard_text(hwnd))
                    {
                        show_toast(hwnd, state, "Pasting clipboard text\u{2026}");
                        let paste = Arc::clone(paste);
                        let _ = std::thread::Builder::new().name("remu-paste".into()).spawn(
                            move || {
                                let _ = paste(text);
                            },
                        );
                    }
                    LRESULT(0)
                }
                CMD_THEME_SYSTEM => {
                    apply_theme(hwnd, state, ThemeMode::System);
                    LRESULT(0)
                }
                CMD_THEME_DARK => {
                    apply_theme(hwnd, state, ThemeMode::Dark);
                    LRESULT(0)
                }
                CMD_THEME_LIGHT => {
                    apply_theme(hwnd, state, ThemeMode::Light);
                    LRESULT(0)
                }
                _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
            }
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_APP_FRAME_READY => {
            let dirty_rect = {
                let mut pending = state.dirty_rect.lock().unwrap_or_else(|p| p.into_inner());
                state.dirty.store(false, Ordering::Release);
                pending.take()
            };
            let mut client = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut client) };
            let cw = canvas_width(state, client.right - client.left);
            let ch = (client.bottom - client.top).max(0);
            let transitioning = !state.had_first_frame.get() && state.framebuffer.flushes() > 0;
            if transitioning {
                state.had_first_frame.set(true);
                let canvas = RECT {
                    left: 0,
                    top: 0,
                    right: cw,
                    bottom: ch,
                };
                let _ = unsafe { InvalidateRect(Some(hwnd), Some(&canvas), false) };
                return LRESULT(0);
            }
            if let Some(rect) = dirty_rect {
                let panel = state.framebuffer.panel();
                let dst = crate::aspect_fit_rect(panel.width, panel.height, cw as u32, ch as u32);
                if let Some(mapped) =
                    crate::panel_to_client_rect(panel.width, panel.height, dst, rect)
                {
                    // Expand by 1px so HALFTONE resampling covers partial repaint seams cleanly.
                    let client_rect = RECT {
                        left: (mapped.x - 1).max(0),
                        top: (mapped.y - 1).max(0),
                        right: (mapped.x + mapped.width + 1).min(cw),
                        bottom: (mapped.y + mapped.height + 1).min(ch),
                    };
                    let _ = unsafe { InvalidateRect(Some(hwnd), Some(&client_rect), false) };
                } else {
                    let canvas = RECT {
                        left: 0,
                        top: 0,
                        right: cw,
                        bottom: ch,
                    };
                    let _ = unsafe { InvalidateRect(Some(hwnd), Some(&canvas), false) };
                }
            } else {
                let canvas = RECT {
                    left: 0,
                    top: 0,
                    right: cw,
                    bottom: ch,
                };
                let _ = unsafe { InvalidateRect(Some(hwnd), Some(&canvas), false) };
            }
            LRESULT(0)
        }
        WM_SIZE => {
            let mut client = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut client) };
            layout_toolbar(
                state,
                client.right - client.left,
                client.bottom - client.top,
            );
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let dpi = state.dpi.get();
            let mmi = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            mmi.ptMinTrackSize.x = scale_px(MIN_CLIENT_W_LOGICAL, dpi);
            mmi.ptMinTrackSize.y = scale_px(MIN_CLIENT_H_LOGICAL, dpi);
            LRESULT(0)
        }
        WM_PAINT => {
            static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            let trace = *TRACE.get_or_init(|| {
                std::env::var_os("REMU_FRAME_AUDIT").as_deref() == Some("1".as_ref())
            });
            let mut painted = false;
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let mut client = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut client) };
            let cw = canvas_width(state, client.right - client.left);
            let ch = (client.bottom - client.top).max(0);
            let palette = state.palette.get();
            let has_frame = state.framebuffer.flushes() > 0;
            if has_frame {
                state.had_first_frame.set(true);
            }

            state.framebuffer.with_pixels(|panel, pixels| {
                if !panel.is_active() || pixels.is_empty() || cw == 0 || ch == 0 {
                    fill_canvas_margins(
                        hdc,
                        cw,
                        ch,
                        crate::RectI {
                            x: 0,
                            y: 0,
                            width: 0,
                            height: 0,
                        },
                        palette,
                    );
                    return;
                }
                if !has_frame {
                    paint_startup_placeholder(hdc, cw, ch, panel.width, panel.height, state);
                    return;
                }

                let dst = aspect_fit_rect(panel.width, panel.height, cw as u32, ch as u32);
                fill_canvas_margins(hdc, cw, ch, dst, palette);

                // Subtle 1px device bezel border around the screen when margins exist.
                if dst.x > 0 || dst.y > 0 || dst.x + dst.width < cw || dst.y + dst.height < ch {
                    unsafe {
                        let fbrush = CreateSolidBrush(palette.screen_frame.colorref());
                        let borders = [
                            RECT { left: dst.x - 1, top: dst.y - 1, right: dst.x + dst.width + 1, bottom: dst.y },
                            RECT { left: dst.x - 1, top: dst.y + dst.height, right: dst.x + dst.width + 1, bottom: dst.y + dst.height + 1 },
                            RECT { left: dst.x - 1, top: dst.y, right: dst.x, bottom: dst.y + dst.height },
                            RECT { left: dst.x + dst.width, top: dst.y, right: dst.x + dst.width + 1, bottom: dst.y + dst.height },
                        ];
                        for b in &borders {
                            FillRect(hdc, b, fbrush);
                        }
                        let _ = DeleteObject(fbrush.into());
                    }
                }

                let paint = crate::RectI {
                    x: ps.rcPaint.left,
                    y: ps.rcPaint.top,
                    width: (ps.rcPaint.right - ps.rcPaint.left).max(0),
                    height: (ps.rcPaint.bottom - ps.rcPaint.top).max(0),
                };
                let Some((src, blit_dst)) =
                    crate::client_to_panel_blit_rects(panel.width, panel.height, dst, paint)
                else {
                    return;
                };

                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: panel.width as i32,
                        // Negative height = top-down DIB matching row-major framebuffer.
                        biHeight: -(panel.height as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                // CRITICAL FIX: Win32 GDI defaults to BLACKONWHITE, which bitwise-ANDs
                // 32-bit RGB pixels when shrinking and produces cyan/magenta contour
                // noise and dark speckles. COLORONCOLOR eliminates all artifacts while
                // running ~20x faster than HALFTONE (0.39 ms/frame vs 7.76 ms/frame).
                let lines = unsafe {
                    SetStretchBltMode(hdc, COLORONCOLOR);
                    StretchDIBits(
                        hdc,
                        blit_dst.x,
                        blit_dst.y,
                        blit_dst.width,
                        blit_dst.height,
                        src.x,
                        src.y,
                        src.width,
                        src.height,
                        Some(pixels.as_ptr().cast::<c_void>()),
                        &bmi,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    )
                };
                painted = lines > 0;
            });

            if let Some(toast) = state.toast.borrow().as_deref() {
                paint_toast(hdc, cw, ch, toast, state);
            }

            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            if trace && painted {
                let ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis();
                eprintln!("[gpu-blit] {ms}");
            }
            LRESULT(0)
        }
        WM_APP_PANEL_CLOSED => {
            state.panel_hwnd.set(0);
            state.sync_toolbar();
            LRESULT(0)
        }
        WM_APP_SHUTDOWN => {
            close_settings_panel(state);
            state.hwnd_slot.store(0, Ordering::Release);
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_CLOSE => {
            state.stop.store(true, Ordering::Release);
            close_settings_panel(state);
            state.hwnd_slot.store(0, Ordering::Release);
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_TOAST) };
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_SHOT_FLASH) };
            state.stop.store(true, Ordering::Release);
            close_settings_panel(state);
            state.hwnd_slot.store(0, Ordering::Release);
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
#[test]
fn native_key_focus_loss_and_close() {
    use remu_core::input::{InputEvent, InputKind, InputQueue};
    use windows::Win32::UI::WindowsAndMessaging::{WM_KEYDOWN, WM_KILLFOCUS};
    let input = InputQueue::default();
    let stop = Arc::new(AtomicBool::new(false));
    let mut config = WindowConfig::new("REMU input test", 320, 240);
    config.input = Some(input.clone());
    let display = FramebufferDisplay::new(remu_gpu::DisplayPanel::default());
    run_with_window(config, &display, stop.clone(), |notifier| {
        let hwnd = HWND(notifier.inner.hwnd.load(Ordering::Acquire) as *mut c_void);
        for (message, key, params) in [
            (WM_KEYDOWN, 65, 30 << 16),
            (WM_KILLFOCUS, 0, 0),
            (WM_CLOSE, 0, 0),
        ] {
            if unsafe { PostMessageW(Some(hwnd), message, WPARAM(key), LPARAM(params)) }.is_err() {
                notifier.request_close();
                return false;
            }
        }
        true
    })
    .map(|posted| assert!(posted))
    .unwrap();
    assert!(stop.load(Ordering::Acquire));
    let mut saw_key = false;
    while let Some(event) = input.pop(InputKind::Keyboard) {
        if saw_key {
            assert_eq!(event, InputEvent::ReleaseAll);
            return;
        }
        saw_key = event
            == InputEvent::Key {
                code: 30,
                down: true,
            };
    }
    panic!("missing key or focus cancellation");
}
