//! Native Win32 display window using event-driven `GetMessageW` and zero-copy
//! `StretchDIBits` straight from `remu-gpu`'s locked framebuffer.

use std::ffi::c_void;
use std::io;
use std::mem::size_of;
use std::sync::{
    atomic::{AtomicBool, AtomicIsize, Ordering},
    Arc, Mutex,
};

use remu_gpu::{FramebufferDisplay, FramebufferHandle, Rect};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect, StretchDIBits,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetMessageW, GetWindowLongPtrW, GetWindowRect, IsWindow, LoadCursorW,
    MessageBoxW, MoveWindow, PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, TranslateMessage,
    CREATESTRUCTW, CW_USEDEFAULT, GWLP_USERDATA, GWL_STYLE, HMENU, HWND_TOP, IDC_ARROW,
    MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MINMAXINFO, MSG, SPI_GETWORKAREA, SWP_FRAMECHANGED,
    SWP_SHOWWINDOW, SW_RESTORE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_APP, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_DESTROY, WM_DROPFILES, WM_ERASEBKGND,
    WM_GETMINMAXINFO, WM_MOUSEWHEEL, WM_PAINT, WM_SIZE, WNDCLASSW, WS_CHILD, WS_OVERLAPPEDWINDOW,
    WS_POPUP, WS_VISIBLE,
};

use crate::{
    aspect_fit_rect, fit_window_to_work_area, WindowConfig, WindowNotifier, TOOLBAR_HEIGHT,
};

const WM_APP_FRAME_READY: u32 = WM_APP + 1;
const WM_APP_SHUTDOWN: u32 = WM_APP + 2;
const WM_APP_INSTALL_DONE: u32 = WM_APP + 3;
pub(crate) const WM_APP_PANEL_CLOSED: u32 = WM_APP + 4;

const MIN_CLIENT_W: i32 = 300;
const MIN_CLIENT_H: i32 = 240;

const CMD_APK: usize = 1009;
pub(crate) const CMD_SETTINGS: usize = 1010;
const CMD_BACK: usize = 1001;
const CMD_HOME: usize = 1002;
const CMD_RECENTS: usize = 1006;
const CMD_VOL_DOWN: usize = 1007;
const CMD_VOL_UP: usize = 1008;
const CMD_POWER: usize = 1003;
const CMD_ROTATE: usize = 1004;
const CMD_SHOT: usize = 1005;
pub(crate) const CMD_FULLSCREEN: usize = 1014;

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
            // A repaint notification is already in flight; the dirty region
            // above has been coalesced into it.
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
    fullscreen: std::cell::Cell<bool>,
    saved_rect: std::cell::Cell<RECT>,
    saved_style: std::cell::Cell<isize>,
    install_status: Arc<Mutex<Option<(bool, String)>>>,
    show_toolbar: bool,
    toolbar_buttons: std::cell::RefCell<Vec<(usize, HWND)>>,
    pressed: std::cell::Cell<bool>,
    framebuffer: FramebufferHandle,
    stop: Arc<AtomicBool>,
    dirty: Arc<AtomicBool>,
    dirty_rect: Arc<Mutex<Option<Rect>>>,
    hwnd_slot: Arc<AtomicIsize>,
    device_control: Option<Arc<remu_control::DeviceControl>>,
    panel_hwnd: std::cell::Cell<isize>,
    hinstance: HINSTANCE,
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

fn dispatch_apk_install(state: &WindowState, apks: Vec<std::path::PathBuf>) {
    if apks.is_empty() {
        return;
    }
    let Some(installer) = state.on_install_apk.as_ref() else {
        return;
    };
    if state.install_in_flight.swap(true, Ordering::AcqRel) {
        *state
            .install_status
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some((
            false,
            "Another APK installation is already in progress. Please wait.".to_owned(),
        ));
        let raw = state.hwnd_slot.load(Ordering::Acquire);
        if raw != 0 {
            let target = HWND(raw as *mut c_void);
            let _ =
                unsafe { PostMessageW(Some(target), WM_APP_INSTALL_DONE, WPARAM(0), LPARAM(0)) };
        }
        return;
    }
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
        state.fullscreen.set(false);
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
        state.fullscreen.set(true);
    }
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
    match crate::panel::open(hwnd, state.hinstance, Arc::clone(device)) {
        Ok(panel) => {
            state.panel_hwnd.set(panel.0 as isize);
            // SAFETY: focusing the freshly created panel window.
            unsafe {
                let _ = SetForegroundWindow(panel);
            }
        }
        Err(err) => {
            let title = to_wide("REMU - Settings");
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
}

fn canvas_height(state: &WindowState, total_client_h: i32) -> i32 {
    if state.show_toolbar {
        (total_client_h - TOOLBAR_HEIGHT as i32).max(0)
    } else {
        total_client_h.max(0)
    }
}

fn layout_toolbar(state: &WindowState, cw: i32, ch: i32) {
    if !state.show_toolbar {
        return;
    }
    let buttons = state.toolbar_buttons.borrow();
    if buttons.is_empty() {
        return;
    }
    let count = buttons.len() as i32;
    let btn_w = (cw / count).max(1);
    let y = (ch - TOOLBAR_HEIGHT as i32).max(0);
    for (idx, (_, btn)) in buttons.iter().enumerate() {
        let x = idx as i32 * btn_w;
        let w = if idx + 1 == buttons.len() {
            (cw - x).max(1)
        } else {
            btn_w
        };
        // SAFETY: valid child button HWND repositioned on the UI thread.
        let _ = unsafe { MoveWindow(*btn, x, y, w, TOOLBAR_HEIGHT as i32, true) };
    }
}

fn save_screenshot_ppm(framebuffer: &FramebufferHandle) {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = format!("remu-screenshot-{ts}.ppm");
    let data = framebuffer.with_pixels(|panel, pixels| {
        let header = format!("P6\n{} {}\n255\n", panel.width, panel.height);
        let mut out = Vec::with_capacity(header.len() + pixels.len() * 3);
        out.extend_from_slice(header.as_bytes());
        for &px in pixels {
            out.push(((px >> 16) & 0xFF) as u8);
            out.push(((px >> 8) & 0xFF) as u8);
            out.push((px & 0xFF) as u8);
        }
        out
    });
    let _ = std::fs::write(&path, data);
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
    // SAFETY: `wc` points to a valid NUL-terminated class name and proc.
    // Re-registering the same class returns 0; ignore benign duplicate class.
    let _ = unsafe { RegisterClassW(&wc) };

    let toolbar_h = if config.show_toolbar {
        TOOLBAR_HEIGHT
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
        fit_window_to_work_area(
            config.width,
            config.height,
            (work.right - work.left).max(320) as u32,
            (work.bottom - work.top).max(240) as u32,
            toolbar_h,
        )
    } else {
        (config.width, config.height)
    };

    let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: canvas_w as i32,
        bottom: (canvas_h + toolbar_h) as i32,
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
        fullscreen: std::cell::Cell::new(false),
        saved_rect: std::cell::Cell::new(RECT::default()),
        saved_style: std::cell::Cell::new(0),
        install_status: Arc::new(Mutex::new(None)),
        show_toolbar,
        toolbar_buttons: std::cell::RefCell::new(Vec::new()),
        pressed: std::cell::Cell::new(false),
        framebuffer: display.handle(),
        stop: Arc::clone(&stop),
        dirty: Arc::clone(&dirty),
        dirty_rect: Arc::clone(&dirty_rect),
        hwnd_slot: Arc::clone(&hwnd_slot),
        device_control: config.device_control,
        panel_hwnd: std::cell::Cell::new(0),
        hinstance,
    });
    let state_ptr = Box::into_raw(state);

    // SAFETY: `class_name`, `title`, and `state_ptr` are valid for `WM_CREATE`.
    // Ownership of `state_ptr` is reclaimed after the message loop exits.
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
    // Accept dragged .apk files onto the emulator window (Phase 10A).
    // SAFETY: `hwnd` is a valid top-level window on the UI thread.
    unsafe { DragAcceptFiles(hwnd, true) };

    if show_toolbar {
        let btn_class = to_wide("BUTTON");
        let mut defs = vec![
            (CMD_APK, "APK"),
            (CMD_BACK, "Back"),
            (CMD_HOME, "Home"),
            (CMD_RECENTS, "Apps"),
            (CMD_VOL_DOWN, "Vol-"),
            (CMD_VOL_UP, "Vol+"),
            (CMD_ROTATE, "Rot"),
            (CMD_SHOT, "Shot"),
        ];
        // SAFETY: `state_ptr` is live for the duration of window setup.
        let state_ref = unsafe { &*state_ptr };
        if state_ref.device_control.is_some() {
            defs.push((CMD_SETTINGS, "Settings"));
        }
        // SAFETY: creating standard child BUTTON controls owned by `hwnd`.
        for (id, label) in defs {
            let text = to_wide(label);
            if let Ok(btn) = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(btn_class.as_ptr()),
                    PCWSTR(text.as_ptr()),
                    WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0),
                    0,
                    0,
                    64,
                    TOOLBAR_HEIGHT as i32,
                    Some(hwnd),
                    Some(HMENU(id as *mut c_void)),
                    Some(hinstance),
                    None,
                )
            } {
                state_ref.toolbar_buttons.borrow_mut().push((id, btn));
            }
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
                        // SAFETY: posted to the display window created by
                        // this process; stale handles are ignored by Windows.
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
            // SAFETY: clean up window and reclaim state on spawn failure.
            let _ = unsafe { DestroyWindow(hwnd) };
            unsafe { drop(Box::from_raw(state_ptr)) };
            return Err(e);
        }
    };

    let mut msg = MSG::default();
    loop {
        // SAFETY: `msg` is a valid writable `MSG`. Blocks until a message arrives
        // (event-driven, zero busy-waiting).
        let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if ret.0 <= 0 {
            break;
        }
        // SAFETY: standard Win32 message dispatch.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    display.clear_notifier();
    hwnd_slot.store(0, Ordering::Release);
    stop.store(true, Ordering::Release);

    // SAFETY: the message loop has exited; if any owned panel survived a
    // failed destroy path, release it before reclaiming the window state.
    unsafe { close_settings_panel(&*state_ptr) };

    let result = handle
        .join()
        .map_err(|_| io::Error::other("VM worker thread panicked"));

    // SAFETY: worker is joined and window loop has exited, so no callback can
    // dereference `state_ptr` again.
    unsafe { drop(Box::from_raw(state_ptr)) };
    result
}

fn fill_black_margins(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    cw: i32,
    ch: i32,
    dst: crate::RectI,
) {
    if dst.x == 0 && dst.y == 0 && dst.width == cw && dst.height == ch {
        return;
    }
    // SAFETY: creates and deletes a local solid black GDI brush inside WM_PAINT.
    unsafe {
        let brush = CreateSolidBrush(COLORREF(0x0000_0000));
        if dst.y > 0 {
            let top = RECT {
                left: 0,
                top: 0,
                right: cw,
                bottom: dst.y,
            };
            FillRect(hdc, &top, brush);
        }
        if dst.y + dst.height < ch {
            let bot = RECT {
                left: 0,
                top: dst.y + dst.height,
                right: cw,
                bottom: ch,
            };
            FillRect(hdc, &bot, brush);
        }
        if dst.x > 0 {
            let left = RECT {
                left: 0,
                top: dst.y,
                right: dst.x,
                bottom: dst.y + dst.height,
            };
            FillRect(hdc, &left, brush);
        }
        if dst.x + dst.width < cw {
            let right = RECT {
                left: dst.x + dst.width,
                top: dst.y,
                right: cw,
                bottom: dst.y + dst.height,
            };
            FillRect(hdc, &right, brush);
        }
        let _ = DeleteObject(brush.into());
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, SetWindowLongPtrW};

    if msg == WM_CREATE {
        // SAFETY: `lparam` points to `CREATESTRUCTW` during `WM_CREATE`.
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize) };
        return LRESULT(0);
    }

    // SAFETY: pointer stored during `WM_CREATE` remains valid until after the
    // message loop returns.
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
            // Capture also sends hover movement with no button held.
            WM_MOUSEMOVE if wparam.0 & 1 == 0 => return LRESULT(0),
            WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP
                if msg == WM_LBUTTONDOWN || state.pressed.get() =>
            {
                let mut client = RECT::default();
                // SAFETY: current window and writable stack rectangle.
                let _ = unsafe { GetClientRect(hwnd, &mut client) };
                let panel = state.framebuffer.panel();
                let rect = aspect_fit_rect(
                    panel.width,
                    panel.height,
                    client.right.max(0) as u32,
                    canvas_height(state, client.bottom) as u32,
                );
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
                    // SAFETY: release this UI thread's active drag.
                    let _ = unsafe { ReleaseCapture() };
                } else if let Some((x, y)) = point {
                    let action = if msg == WM_LBUTTONDOWN {
                        // SAFETY: this window receives the rest of this drag.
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
                    // SAFETY: cancel capture on this UI thread.
                    let _ = unsafe { ReleaseCapture() };
                }
            }
            WM_MOUSEWHEEL => {
                // Ctrl + Mouse Wheel emits a two-finger pinch-to-zoom gesture.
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
                // F11 toggles borderless fullscreen on initial key down.
                if msg == WM_KEYDOWN && wparam.0 == 0x7a && lparam.0 & (1 << 30) == 0 {
                    toggle_fullscreen(hwnd, state);
                    return LRESULT(0);
                }
                // Explicit Ctrl+Shift+V pastes host clipboard text (never automatic).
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
                // Ctrl+O opens the native multi-select APK picker.
                if msg == WM_KEYDOWN && wparam.0 == 0x4f && lparam.0 & (1 << 30) == 0 {
                    let ctrl = unsafe {
                        windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0
                    };
                    if ctrl {
                        let apks = pick_apk_files(hwnd);
                        dispatch_apk_install(state, apks);
                        return LRESULT(0);
                    }
                }
                // Preserve the native Alt+F4 close shortcut. Android handles repeat.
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
        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut c_void);
            // SAFETY: querying dropped file paths during `WM_DROPFILES`.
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
                dispatch_apk_install(state, apks);
            } else if let (Some(pusher), Some(file)) =
                (&state.on_push_file, others.into_iter().next())
            {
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
            if let Some((ok, text)) = state
                .install_status
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take()
            {
                let title = to_wide(if ok {
                    "REMU — APK Installed"
                } else {
                    "REMU — APK Install Failed"
                });
                let body = to_wide(&text);
                let flags = if ok {
                    MB_OK | MB_ICONINFORMATION
                } else {
                    MB_OK | MB_ICONERROR
                };
                // SAFETY: displaying a modal status message on the UI thread.
                unsafe {
                    MessageBoxW(
                        Some(hwnd),
                        PCWSTR(body.as_ptr()),
                        PCWSTR(title.as_ptr()),
                        flags,
                    );
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            match id {
                CMD_APK => {
                    let apks = pick_apk_files(hwnd);
                    dispatch_apk_install(state, apks);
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
                    }
                    LRESULT(0)
                }
                CMD_SHOT => {
                    save_screenshot_ppm(&state.framebuffer);
                    LRESULT(0)
                }
                _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
            }
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_APP_FRAME_READY => {
            // Take the accumulated dirty rect and clear `dirty` under the same
            // lock so a concurrent `notify_frame` cannot lose a rect or miss
            // posting a follow-up wake.
            let dirty_rect = {
                let mut pending = state.dirty_rect.lock().unwrap_or_else(|p| p.into_inner());
                state.dirty.store(false, Ordering::Release);
                pending.take()
            };
            let mut client = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut client) };
            let cw = (client.right - client.left).max(0);
            let ch = canvas_height(state, client.bottom - client.top);
            if let Some(rect) = dirty_rect {
                let panel = state.framebuffer.panel();
                let dst = crate::aspect_fit_rect(panel.width, panel.height, cw as u32, ch as u32);
                if let Some(mapped) =
                    crate::panel_to_client_rect(panel.width, panel.height, dst, rect)
                {
                    let client_rect = RECT {
                        left: mapped.x,
                        top: mapped.y,
                        right: mapped.x + mapped.width,
                        bottom: mapped.y + mapped.height,
                    };
                    let _ = unsafe {
                        InvalidateRect(Some(hwnd), Some(&client_rect as *const RECT), false)
                    };
                } else {
                    let canvas = RECT {
                        left: 0,
                        top: 0,
                        right: cw,
                        bottom: ch,
                    };
                    let _ =
                        unsafe { InvalidateRect(Some(hwnd), Some(&canvas as *const RECT), false) };
                }
            } else {
                let canvas = RECT {
                    left: 0,
                    top: 0,
                    right: cw,
                    bottom: ch,
                };
                let _ = unsafe { InvalidateRect(Some(hwnd), Some(&canvas as *const RECT), false) };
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
            // SAFETY: `lparam` points to a writable `MINMAXINFO`.
            let mmi = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            mmi.ptMinTrackSize.x = MIN_CLIENT_W;
            mmi.ptMinTrackSize.y = MIN_CLIENT_H;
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
            let cw = (client.right - client.left).max(0);
            let ch = canvas_height(state, client.bottom - client.top);
            state.framebuffer.with_pixels(|panel, pixels| {
                if !panel.is_active() || pixels.is_empty() || cw == 0 || ch == 0 {
                    fill_black_margins(
                        hdc,
                        cw,
                        ch,
                        crate::RectI {
                            x: 0,
                            y: 0,
                            width: 0,
                            height: 0,
                        },
                    );
                    return;
                }
                let dst = aspect_fit_rect(panel.width, panel.height, cw as u32, ch as u32);
                fill_black_margins(hdc, cw, ch, dst);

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
                // SAFETY: `pixels` stays borrowed under the mutex for the full
                // `StretchDIBits` call. `src` is clamped to the panel bounds.
                let lines = unsafe {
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
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            // Print outside the framebuffer lock. Includes repaints.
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
            // SAFETY: the window has been created and these messages have no pointer payload.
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
