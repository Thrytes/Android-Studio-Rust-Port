//! Modern vertical Win32 toolbar docked beside the Android display canvas.
//!
//! Renders grouped anti-aliased vector icons inside rounded interactive
//! surfaces with idle, hover, pressed, active, and disabled states, native
//! Win32 tooltips, light/dark palette support, and an overflow popup menu.
//!
//! Clicking toolbar controls never steals keyboard focus from the display
//! window (`MA_NOACTIVATE`), keeping Android keyboard forwarding seamless.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::mem::size_of;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, EndPaint, FillRect, RoundRect, SelectObject,
    HDC, PAINTSTRUCT, PS_NULL, PS_SOLID, SRCCOPY,
};
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, INITCOMMONCONTROLSEX, ICC_WIN95_CLASSES, TOOLTIPS_CLASSW,
    TTF_ABSOLUTE, TTF_IDISHWND, TTF_TRACK, TTM_ADDTOOLW, TTM_SETMAXTIPWIDTH, TTM_TRACKACTIVATE,
    TTM_TRACKPOSITION, TTM_UPDATETIPTEXTW, TTTOOLINFOW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
const WM_MOUSELEAVE: u32 = 0x02A3;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GetClientRect, GetWindowLongPtrW, LoadCursorW, PostMessageW, RegisterClassW, SendMessageW,
    SetWindowLongPtrW, SetWindowPos, TrackPopupMenu, CREATESTRUCTW, GWLP_USERDATA, HWND_TOPMOST,
    IDC_ARROW, IDC_HAND, MA_NOACTIVATE, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, TPM_LEFTALIGN, TPM_RIGHTBUTTON, TPM_TOPALIGN,
    WINDOW_EX_STYLE, WM_COMMAND, WM_CREATE, WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_PAINT, WM_SETCURSOR, WM_SIZE, WNDCLASSW,
    WS_CHILD, WS_POPUP, WS_VISIBLE,
};

use crate::icons::{draw_icon, IconId};
use crate::theme::{scale_px, ThemeMode, ThemePalette};
use crate::win32::{
    CMD_APK, CMD_BACK, CMD_FULLSCREEN, CMD_HOME, CMD_OPEN_SHOTS, CMD_PASTE_TEXT, CMD_POWER,
    CMD_RECENTS, CMD_ROTATE, CMD_SETTINGS, CMD_SHOT, CMD_THEME_DARK, CMD_THEME_LIGHT,
    CMD_THEME_SYSTEM, CMD_VOL_DOWN, CMD_VOL_UP, CMD_ZOOM_IN, CMD_ZOOM_OUT,
};

/// Overflow menu trigger button ID (handled internally by the toolbar).
pub(crate) const CMD_MORE: usize = 1020;

/// Toolbar capability flags passed from the main window.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ToolbarCapabilities {
    pub has_install_apk: bool,
    pub has_rotate: bool,
    pub has_recents: bool,
    pub has_device_control: bool,
    pub has_paste_text: bool,
    pub has_input: bool,
    pub install_busy: bool,
    pub settings_open: bool,
    pub fullscreen: bool,
    pub shot_flash: bool,
    pub theme_mode: ThemeMode,
}

#[derive(Clone, Copy)]
enum Entry {
    Button(BtnDef),
    Separator,
    FlexSpacer,
}

#[derive(Clone, Copy)]
struct BtnDef {
    id: usize,
    icon: IconId,
    tooltip: &'static str,
    /// Secondary buttons move gracefully into the overflow menu on ultra-short windows.
    collapsible: bool,
}

const BUTTON_ENTRIES: &[Entry] = &[
    Entry::Button(BtnDef {
        id: CMD_APK,
        icon: IconId::Apk,
        tooltip: "Install APK (Ctrl+O)",
        collapsible: true,
    }),
    Entry::Separator,
    Entry::Button(BtnDef {
        id: CMD_VOL_UP,
        icon: IconId::VolUp,
        tooltip: "Volume Up (F4)",
        collapsible: true,
    }),
    Entry::Button(BtnDef {
        id: CMD_VOL_DOWN,
        icon: IconId::VolDown,
        tooltip: "Volume Down (F3)",
        collapsible: true,
    }),
    Entry::Separator,
    Entry::Button(BtnDef {
        id: CMD_ROTATE,
        icon: IconId::Rotate,
        tooltip: "Rotate Display",
        collapsible: true,
    }),
    Entry::Button(BtnDef {
        id: CMD_SHOT,
        icon: IconId::Screenshot,
        tooltip: "Take Screenshot",
        collapsible: true,
    }),
    Entry::Separator,
    Entry::Button(BtnDef {
        id: CMD_MORE,
        icon: IconId::More,
        tooltip: "More Controls",
        collapsible: false,
    }),
    Entry::FlexSpacer,
    Entry::Button(BtnDef {
        id: CMD_BACK,
        icon: IconId::Back,
        tooltip: "Back (Esc)",
        collapsible: false,
    }),
    Entry::Button(BtnDef {
        id: CMD_HOME,
        icon: IconId::Home,
        tooltip: "Home (F1)",
        collapsible: false,
    }),
    Entry::Button(BtnDef {
        id: CMD_RECENTS,
        icon: IconId::Recents,
        tooltip: "Recents / Overview (F2)",
        collapsible: false,
    }),
    Entry::Separator,
    Entry::Button(BtnDef {
        id: CMD_SETTINGS,
        icon: IconId::Settings,
        tooltip: "Settings & Device Controls",
        collapsible: false,
    }),
];

#[derive(Clone, Copy)]
struct PlacedItem {
    rect: RECT,
    kind: PlacedKind,
}

#[derive(Clone, Copy)]
enum PlacedKind {
    Button(BtnDef),
    Separator,
}

struct ToolbarState {
    owner: HWND,
    palette: Cell<ThemePalette>,
    dpi: Cell<u32>,
    caps: Cell<ToolbarCapabilities>,
    items: RefCell<Vec<PlacedItem>>,
    hover_id: Cell<Option<usize>>,
    pressed_id: Cell<Option<usize>>,
    tracking_leave: Cell<bool>,
    tooltip_hwnd: Cell<isize>,
    tooltip_active_id: Cell<Option<usize>>,
}

impl ToolbarState {
    fn is_enabled(&self, id: usize) -> bool {
        let caps = self.caps.get();
        match id {
            CMD_APK => caps.has_install_apk && !caps.install_busy,
            CMD_VOL_UP | CMD_VOL_DOWN | CMD_BACK | CMD_HOME => caps.has_input,
            CMD_RECENTS => caps.has_recents,
            CMD_ROTATE => caps.has_rotate,
            CMD_SETTINGS => caps.has_device_control,
            CMD_SHOT | CMD_MORE => true,
            _ => true,
        }
    }

    fn is_active(&self, id: usize) -> bool {
        let caps = self.caps.get();
        match id {
            CMD_SETTINGS => caps.settings_open,
            CMD_APK => caps.install_busy,
            CMD_SHOT => caps.shot_flash,
            _ => false,
        }
    }

    fn tooltip_for(&self, btn: BtnDef) -> &'static str {
        let caps = self.caps.get();
        match btn.id {
            CMD_APK if caps.install_busy => "Installing APK...",
            CMD_APK if !caps.has_install_apk => "Install APK (ADB unavailable)",
            CMD_ROTATE if !caps.has_rotate => "Rotate Display (ADB unavailable)",
            CMD_RECENTS if !caps.has_recents => "Recents (ADB unavailable)",
            CMD_SETTINGS if !caps.has_device_control => "Settings (unavailable)",
            _ => btn.tooltip,
        }
    }

    fn recompute_layout(&self, cw: i32, ch: i32) {
        let dpi = self.dpi.get();
        let caps = self.caps.get();
        // Decide whether we have room for all buttons or should collapse secondary ones.
        let btn_std = scale_px(36, dpi);
        let btn_compact = scale_px(30, dpi);
        let gap_std = scale_px(4, dpi);
        let gap_compact = scale_px(2, dpi);
        let pad_v = scale_px(8, dpi);
        let sep_h = scale_px(9, dpi);

        let all_entries: Vec<Entry> = BUTTON_ENTRIES
            .iter()
            .copied()
            .filter(|e| match e {
                Entry::Button(b) if b.id == CMD_SETTINGS => caps.has_device_control,
                _ => true,
            })
            .collect();

        let measure = |entries: &[Entry], btn_sz: i32, gap: i32| -> i32 {
            let mut total = pad_v * 2;
            let mut prev_sep = true;
            for (i, e) in entries.iter().enumerate() {
                match e {
                    Entry::Button(_) => {
                        total += btn_sz;
                        if i + 1 < entries.len() {
                            total += gap;
                        }
                        prev_sep = false;
                    }
                    Entry::Separator => {
                        if !prev_sep {
                            total += sep_h;
                            prev_sep = true;
                        }
                    }
                    Entry::FlexSpacer => {}
                }
            }
            total
        };

        let (entries, btn_sz, gap) = if measure(&all_entries, btn_std, gap_std) <= ch {
            (all_entries, btn_std, gap_std)
        } else if measure(&all_entries, btn_compact, gap_compact) <= ch {
            (all_entries, btn_compact, gap_compact)
        } else {
            // Ultra-short window: show essential controls + More menu.
            let core: Vec<Entry> = all_entries
                .into_iter()
                .filter(|e| match e {
                    Entry::Button(b) => !b.collapsible,
                    Entry::Separator | Entry::FlexSpacer => true,
                })
                .collect();
            (core, btn_compact, gap_compact)
        };

        // Remove redundant leading/trailing/consecutive separators.
        let mut clean = Vec::with_capacity(entries.len());
        let mut last_was_sep = true;
        for e in entries {
            match e {
                Entry::Separator => {
                    if !last_was_sep {
                        clean.push(e);
                        last_was_sep = true;
                    }
                }
                Entry::FlexSpacer => {
                    clean.push(e);
                    last_was_sep = true;
                }
                Entry::Button(_) => {
                    clean.push(e);
                    last_was_sep = false;
                }
            }
        }
        while matches!(clean.last(), Some(Entry::Separator)) {
            clean.pop();
        }

        let split_idx = clean
            .iter()
            .position(|e| matches!(e, Entry::FlexSpacer))
            .unwrap_or(clean.len());
        let top_slice = &clean[..split_idx];
        let bot_slice = if split_idx < clean.len() {
            &clean[split_idx + 1..]
        } else {
            &[]
        };

        let btn_w = btn_sz.min((cw - scale_px(10, dpi)).max(24));
        let bx = (cw - btn_w) / 2;

        let mut placed = Vec::with_capacity(clean.len());
        let mut y = pad_v;
        for e in top_slice {
            match *e {
                Entry::Button(def) => {
                    placed.push(PlacedItem {
                        rect: RECT {
                            left: bx,
                            top: y,
                            right: bx + btn_w,
                            bottom: y + btn_sz,
                        },
                        kind: PlacedKind::Button(def),
                    });
                    y += btn_sz + gap;
                }
                Entry::Separator => {
                    placed.push(PlacedItem {
                        rect: RECT {
                            left: scale_px(10, dpi),
                            top: y + sep_h / 2 - 1,
                            right: (cw - scale_px(10, dpi)).max(scale_px(12, dpi)),
                            bottom: y + sep_h / 2,
                        },
                        kind: PlacedKind::Separator,
                    });
                    y += sep_h;
                }
                Entry::FlexSpacer => {}
            }
        }

        // Measure bottom group height to anchor it cleanly at the bottom edge.
        let mut bot_h = 0;
        for (i, e) in bot_slice.iter().enumerate() {
            match e {
                Entry::Button(_) => {
                    bot_h += btn_sz;
                    if i + 1 < bot_slice.len() {
                        bot_h += gap;
                    }
                }
                Entry::Separator => bot_h += sep_h,
                Entry::FlexSpacer => {}
            }
        }
        let mut by = (ch - pad_v - bot_h).max(y + scale_px(6, dpi));
        for e in bot_slice {
            match *e {
                Entry::Button(def) => {
                    if by + btn_sz <= ch + 2 {
                        placed.push(PlacedItem {
                            rect: RECT {
                                left: bx,
                                top: by,
                                right: bx + btn_w,
                                bottom: by + btn_sz,
                            },
                            kind: PlacedKind::Button(def),
                        });
                    }
                    by += btn_sz + gap;
                }
                Entry::Separator => {
                    placed.push(PlacedItem {
                        rect: RECT {
                            left: scale_px(10, dpi),
                            top: by + sep_h / 2 - 1,
                            right: (cw - scale_px(10, dpi)).max(scale_px(12, dpi)),
                            bottom: by + sep_h / 2,
                        },
                        kind: PlacedKind::Separator,
                    });
                    by += sep_h;
                }
                Entry::FlexSpacer => {}
            }
        }

        *self.items.borrow_mut() = placed;
    }

    fn hit_test(&self, x: i32, y: i32) -> Option<BtnDef> {
        let items = self.items.borrow();
        for item in items.iter() {
            if let PlacedKind::Button(def) = item.kind {
                if x >= item.rect.left
                    && x < item.rect.right
                    && y >= item.rect.top
                    && y < item.rect.bottom
                {
                    return Some(def);
                }
            }
        }
        None
    }

    fn button_rect(&self, id: usize) -> Option<RECT> {
        let items = self.items.borrow();
        items.iter().find_map(|item| match item.kind {
            PlacedKind::Button(def) if def.id == id => Some(item.rect),
            _ => None,
        })
    }
}

/// Public handle held by the main emulator window.
pub(crate) struct Toolbar {
    hwnd: HWND,
}

impl Toolbar {
    pub(crate) fn create(
        owner: HWND,
        hinstance: HINSTANCE,
        dpi: u32,
        palette: ThemePalette,
        caps: ToolbarCapabilities,
    ) -> Option<Self> {
        // Ensure common controls tooltip class is registered.
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_WIN95_CLASSES,
        };
        // SAFETY: standard Common Controls initialization.
        unsafe {
            let _ = InitCommonControlsEx(&icc);
        }

        let class_name = to_wide("RemuToolbarWindowClass");
        let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(toolbar_proc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            hCursor: cursor,
            ..Default::default()
        };
        // SAFETY: duplicate class registration returns 0 and is benign.
        let _ = unsafe { RegisterClassW(&wc) };

        let state = Box::new(ToolbarState {
            owner,
            palette: Cell::new(palette),
            dpi: Cell::new(if dpi == 0 { 96 } else { dpi }),
            caps: Cell::new(caps),
            items: RefCell::new(Vec::new()),
            hover_id: Cell::new(None),
            pressed_id: Cell::new(None),
            tracking_leave: Cell::new(false),
            tooltip_hwnd: Cell::new(0),
            tooltip_active_id: Cell::new(None),
        });
        let state_ptr = Box::into_raw(state);

        let hwnd = match unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_name.as_ptr()),
                PCWSTR::null(),
                WS_CHILD | WS_VISIBLE,
                0,
                0,
                scale_px(crate::TOOLBAR_WIDTH as i32, dpi),
                400,
                Some(owner),
                None,
                Some(hinstance),
                Some(state_ptr.cast::<c_void>()),
            )
        } {
            Ok(h) => h,
            Err(_) => {
                unsafe { drop(Box::from_raw(state_ptr)) };
                return None;
            }
        };

        // Create native tooltip window owned by the toolbar.
        // SAFETY: creating a standard Win32 tooltip tracking control.
        let tt = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                TOOLTIPS_CLASSW,
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                Some(hwnd),
                None,
                Some(hinstance),
                None,
            )
        };
        if let Ok(tt_hwnd) = tt {
            // SAFETY: positioning tooltip above normal windows and registering tool.
            unsafe {
                let _ = SetWindowPos(
                    tt_hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                let _ = SendMessageW(tt_hwnd, TTM_SETMAXTIPWIDTH, None, Some(LPARAM(260)));
                let empty = to_wide("");
                let ti = TTTOOLINFOW {
                    cbSize: size_of::<TTTOOLINFOW>() as u32,
                    uFlags: TTF_IDISHWND | TTF_TRACK | TTF_ABSOLUTE,
                    hwnd,
                    uId: hwnd.0 as usize,
                    lpszText: windows::core::PWSTR(empty.as_ptr().cast_mut()),
                    ..Default::default()
                };
                let _ = SendMessageW(
                    tt_hwnd,
                    TTM_ADDTOOLW,
                    None,
                    Some(LPARAM((&ti as *const TTTOOLINFOW) as isize)),
                );
                (*state_ptr).tooltip_hwnd.set(tt_hwnd.0 as isize);
            }
        }

        Some(Self { hwnd })
    }

    pub(crate) fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub(crate) fn update(&self, dpi: u32, palette: ThemePalette, caps: ToolbarCapabilities) {
        let state_ptr = unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *const ToolbarState };
        if state_ptr.is_null() {
            return;
        }
        let state = unsafe { &*state_ptr };
        let dpi = if dpi == 0 { 96 } else { dpi };
        state.dpi.set(dpi);
        state.palette.set(palette);
        state.caps.set(caps);
        let mut cr = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut cr) };
        state.recompute_layout(cr.right - cr.left, cr.bottom - cr.top);
        let _ = unsafe {
            windows::Win32::Graphics::Gdi::InvalidateRect(Some(self.hwnd), None, false)
        };
    }

    pub(crate) fn set_caps(&self, caps: ToolbarCapabilities) {
        let state_ptr = unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *const ToolbarState };
        if state_ptr.is_null() {
            return;
        }
        let state = unsafe { &*state_ptr };
        state.caps.set(caps);
        let _ = unsafe {
            windows::Win32::Graphics::Gdi::InvalidateRect(Some(self.hwnd), None, false)
        };
    }

    pub(crate) fn show(&self, visible: bool) {
        let cmd = if visible {
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNOACTIVATE
        } else {
            windows::Win32::UI::WindowsAndMessaging::SW_HIDE
        };
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::ShowWindow(self.hwnd, cmd) };
    }
}

fn update_tooltip(hwnd: HWND, state: &ToolbarState, hovered: Option<BtnDef>) {
    let raw = state.tooltip_hwnd.get();
    if raw == 0 {
        return;
    }
    let tt = HWND(raw as *mut c_void);
    let prev = state.tooltip_active_id.get();
    let next_id = hovered.map(|b| b.id);
    if prev == next_id {
        return;
    }
    state.tooltip_active_id.set(next_id);

    let Some(btn) = hovered else {
        let empty = to_wide("");
        let ti = TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            hwnd,
            uId: hwnd.0 as usize,
            lpszText: windows::core::PWSTR(empty.as_ptr().cast_mut()),
            ..Default::default()
        };
        // SAFETY: hiding the tooltip tracking control owned by `hwnd`.
        unsafe {
            let _ = SendMessageW(
                tt,
                TTM_TRACKACTIVATE,
                Some(WPARAM(0)),
                Some(LPARAM((&ti as *const TTTOOLINFOW) as isize)),
            );
        }
        return;
    };

    let text = to_wide(state.tooltip_for(btn));
    let mut pt = POINT { x: 0, y: 0 };
    if let Some(r) = state.button_rect(btn.id) {
        // Place tooltip neatly to the left of the vertical toolbar button.
        let approx_w = (state.tooltip_for(btn).len() as i32 * 7 + 16).min(240);
        pt.x = r.left - scale_px(10, state.dpi.get()) - approx_w;
        pt.y = (r.top + r.bottom) / 2 - scale_px(11, state.dpi.get());
    }
    // SAFETY: converting client coordinates to screen coordinates for tooltip placement.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pt);
        let ti = TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_IDISHWND | TTF_TRACK | TTF_ABSOLUTE,
            hwnd,
            uId: hwnd.0 as usize,
            lpszText: windows::core::PWSTR(text.as_ptr().cast_mut()),
            ..Default::default()
        };
        let _ = SendMessageW(
            tt,
            TTM_UPDATETIPTEXTW,
            None,
            Some(LPARAM((&ti as *const TTTOOLINFOW) as isize)),
        );
        let packed = ((pt.x & 0xFFFF) as isize) | (((pt.y & 0xFFFF) as isize) << 16);
        let _ = SendMessageW(tt, TTM_TRACKPOSITION, None, Some(LPARAM(packed)));
        let _ = SendMessageW(
            tt,
            TTM_TRACKACTIVATE,
            Some(WPARAM(1)),
            Some(LPARAM((&ti as *const TTTOOLINFOW) as isize)),
        );
    }
}

fn show_overflow_menu(hwnd: HWND, state: &ToolbarState, btn_rect: RECT) {
    let caps = state.caps.get();
    // SAFETY: creating, populating, displaying, and destroying a native popup menu.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let add = |id: usize, label: &str, enabled: bool, checked: bool| {
            let mut flags = MF_STRING;
            if !enabled {
                flags |= MF_GRAYED;
            }
            if checked {
                flags |= MF_CHECKED;
            }
            let wide = to_wide(label);
            let _ = AppendMenuW(menu, flags, id, PCWSTR(wide.as_ptr()));
        };
        let sep = || {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        };

        add(CMD_APK, "Install APK...\tCtrl+O", caps.has_install_apk && !caps.install_busy, false);
        add(CMD_SHOT, "Save Screenshot", true, false);
        add(CMD_OPEN_SHOTS, "Open Screenshots Folder", true, false);
        sep();
        add(CMD_ROTATE, "Rotate Display", caps.has_rotate, false);
        add(CMD_VOL_UP, "Volume Up\tF4", caps.has_input, false);
        add(CMD_VOL_DOWN, "Volume Down\tF3", caps.has_input, false);
        add(CMD_POWER, "Power Button\tF12", caps.has_input, false);
        sep();
        add(CMD_ZOOM_IN, "Zoom In (Pinch)\tCtrl+Wheel Up", caps.has_input, false);
        add(CMD_ZOOM_OUT, "Zoom Out (Pinch)\tCtrl+Wheel Down", caps.has_input, false);
        add(CMD_PASTE_TEXT, "Paste Clipboard Text\tCtrl+Shift+V", caps.has_paste_text, false);
        sep();
        add(
            CMD_FULLSCREEN,
            if caps.fullscreen {
                "Exit Fullscreen\tF11"
            } else {
                "Fullscreen\tF11"
            },
            true,
            caps.fullscreen,
        );
        if caps.has_device_control {
            add(CMD_SETTINGS, "Settings & Device Controls", true, caps.settings_open);
        }
        sep();

        if let Ok(sub) = CreatePopupMenu() {
            let add_sub = |id: usize, label: &str, checked: bool| {
                let mut flags = MF_STRING;
                if checked {
                    flags |= MF_CHECKED;
                }
                let wide = to_wide(label);
                let _ = AppendMenuW(sub, flags, id, PCWSTR(wide.as_ptr()));
            };
            add_sub(CMD_THEME_SYSTEM, "Follow Windows Theme", caps.theme_mode == ThemeMode::System);
            add_sub(CMD_THEME_DARK, "Dark", caps.theme_mode == ThemeMode::Dark);
            add_sub(CMD_THEME_LIGHT, "Light", caps.theme_mode == ThemeMode::Light);
            let label = to_wide("Appearance");
            let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, PCWSTR(label.as_ptr()));
        }

        let mut pt = POINT {
            x: btn_rect.left,
            y: btn_rect.top,
        };
        let _ = ClientToScreen(hwnd, &mut pt);
        let _ = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RIGHTBUTTON,
            pt.x - scale_px(4, state.dpi.get()),
            pt.y,
            Some(0),
            state.owner,
            None,
        );
        let _ = DestroyMenu(menu);
    }
}

fn paint_toolbar(hdc: HDC, cw: i32, ch: i32, state: &ToolbarState) {
    let palette = state.palette.get();
    let dpi = state.dpi.get();
    let hover = state.hover_id.get();
    let pressed = state.pressed_id.get();
    let items = state.items.borrow();

    // SAFETY: double-buffered GDI painting onto a compatible bitmap.
    unsafe {
        let mem_dc = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, cw.max(1), ch.max(1));
        if mem_dc.is_invalid() || bmp.is_invalid() {
            if !bmp.is_invalid() {
                let _ = DeleteObject(bmp.into());
            }
            if !mem_dc.is_invalid() {
                let _ = DeleteDC(mem_dc);
            }
            return;
        }
        let old_bmp = SelectObject(mem_dc, bmp.into());

        // Background surface.
        let bg_brush = CreateSolidBrush(palette.toolbar_bg.colorref());
        let full = RECT {
            left: 0,
            top: 0,
            right: cw,
            bottom: ch,
        };
        FillRect(mem_dc, &full, bg_brush);
        let _ = DeleteObject(bg_brush.into());

        // Hairline left & top borders framing the toolbar cleanly against canvas and title bar.
        let border_brush = CreateSolidBrush(palette.border.colorref());
        let left_border = RECT {
            left: 0,
            top: 0,
            right: 1,
            bottom: ch,
        };
        let top_border = RECT {
            left: 0,
            top: 0,
            right: cw,
            bottom: 1,
        };
        FillRect(mem_dc, &left_border, border_brush);
        FillRect(mem_dc, &top_border, border_brush);
        let _ = DeleteObject(border_brush.into());

        let sep_brush = CreateSolidBrush(palette.separator.colorref());
        let null_pen = CreatePen(PS_NULL, 0, palette.toolbar_bg.colorref());
        let radius = scale_px(8, dpi) * 2;

        for item in items.iter() {
            match item.kind {
                PlacedKind::Separator => {
                    FillRect(mem_dc, &item.rect, sep_brush);
                }
                PlacedKind::Button(def) => {
                    let enabled = state.is_enabled(def.id);
                    let active = state.is_active(def.id);
                    let is_hover = enabled && hover == Some(def.id);
                    let is_pressed = enabled && pressed == Some(def.id);
                    let r = item.rect;

                    // Button interactive rounded surface.
                    let bg_color = if is_pressed {
                        Some(palette.btn_pressed)
                    } else if active {
                        Some(palette.btn_active_bg)
                    } else if is_hover {
                        Some(palette.btn_hover)
                    } else {
                        None
                    };

                    if let Some(bg) = bg_color {
                        let fill = CreateSolidBrush(bg.colorref());
                        let old_b = SelectObject(mem_dc, fill.into());
                        let old_p = SelectObject(mem_dc, null_pen.into());
                        let _ = RoundRect(mem_dc, r.left, r.top, r.right, r.bottom, radius, radius);
                        SelectObject(mem_dc, old_p);
                        SelectObject(mem_dc, old_b);
                        let _ = DeleteObject(fill.into());
                    }

                    // Active left accent bar (subtle 2.5px pill with clean inset from border).
                    if active {
                        let bar_w = scale_px(3, dpi).max(2);
                        let bar_h = ((r.bottom - r.top) as f32 * 0.44).round() as i32;
                        let bar_y = (r.top + r.bottom - bar_h) / 2;
                        let bar_brush = CreateSolidBrush(palette.accent.colorref());
                        let old_b = SelectObject(mem_dc, bar_brush.into());
                        let old_p = SelectObject(mem_dc, null_pen.into());
                        let _ = RoundRect(
                            mem_dc,
                            r.left,
                            bar_y,
                            r.left + bar_w,
                            bar_y + bar_h,
                            bar_w,
                            bar_w,
                        );
                        SelectObject(mem_dc, old_p);
                        SelectObject(mem_dc, old_b);
                        let _ = DeleteObject(bar_brush.into());
                    }

                    // Vector icon centered cleanly inside button rect.
                    let btn_h = r.bottom - r.top;
                    let icon_sz = (btn_h as f32 * 0.56).round().max(16.0) as i32;
                    let shift = if is_pressed { 1 } else { 0 };
                    let ix = (r.left + r.right - icon_sz) / 2;
                    let iy = (r.top + r.bottom - icon_sz) / 2 + shift;
                    let (icon_color, opacity) = if active {
                        (palette.accent, 1.0)
                    } else if !enabled {
                        (palette.text_disabled, 0.72)
                    } else if is_hover || is_pressed {
                        (palette.text_primary, 1.0)
                    } else {
                        (palette.text_primary, 0.88)
                    };
                    draw_icon(mem_dc, def.icon, ix, iy, icon_sz, icon_color, opacity);
                }
            }
        }

        // Suppress unused-import warning on PS_SOLID while keeping border crisp.
        let _ = PS_SOLID;
        let _ = DeleteObject(null_pen.into());
        let _ = DeleteObject(sep_brush.into());

        let _ = BitBlt(hdc, 0, 0, cw, ch, Some(mem_dc), 0, 0, SRCCOPY);
        SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem_dc);
    }
}

unsafe extern "system" fn toolbar_proc(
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
    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ToolbarState };
    if state_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &*state_ptr };

    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let cw = (lparam.0 & 0xFFFF) as i32;
            let ch = ((lparam.0 >> 16) & 0xFFFF) as i32;
            state.recompute_layout(cw, ch);
            let _ = unsafe {
                windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false)
            };
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if let Some(id) = state.hover_id.get() {
                if state.is_enabled(id) {
                    if let Ok(hand) = unsafe { LoadCursorW(None, IDC_HAND) } {
                        unsafe {
                            let _ = windows::Win32::UI::WindowsAndMessaging::SetCursor(Some(hand));
                        }
                        return LRESULT(1);
                    }
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEMOVE => {
            let x = lparam.0 as i16 as i32;
            let y = (lparam.0 >> 16) as i16 as i32;
            let hit = state.hit_test(x, y);
            let new_hover = hit.map(|b| b.id);
            if new_hover != state.hover_id.get() {
                state.hover_id.set(new_hover);
                let _ = unsafe {
                    windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false)
                };
            }
            update_tooltip(hwnd, state, hit);
            if !state.tracking_leave.replace(true) {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = unsafe { TrackMouseEvent(&mut tme) };
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            state.tracking_leave.set(false);
            let changed = state.hover_id.replace(None).is_some()
                || state.pressed_id.replace(None).is_some();
            update_tooltip(hwnd, state, None);
            if changed {
                let _ = unsafe {
                    windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false)
                };
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = lparam.0 as i16 as i32;
            let y = (lparam.0 >> 16) as i16 as i32;
            if let Some(btn) = state.hit_test(x, y) {
                if state.is_enabled(btn.id) {
                    state.pressed_id.set(Some(btn.id));
                    let _ = unsafe {
                        windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd)
                    };
                    let _ = unsafe {
                        windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false)
                    };
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let pressed = state.pressed_id.replace(None);
            let _ = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture() };
            let x = lparam.0 as i16 as i32;
            let y = (lparam.0 >> 16) as i16 as i32;
            let hit = state.hit_test(x, y);
            let _ = unsafe {
                windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false)
            };
            if let (Some(pid), Some(btn)) = (pressed, hit) {
                if pid == btn.id && state.is_enabled(btn.id) {
                    update_tooltip(hwnd, state, None);
                    if btn.id == CMD_MORE {
                        if let Some(r) = state.button_rect(CMD_MORE) {
                            show_overflow_menu(hwnd, state, r);
                        }
                    } else {
                        // Forward action to the owner display window.
                        let _ = unsafe {
                            PostMessageW(
                                Some(state.owner),
                                WM_COMMAND,
                                WPARAM(btn.id),
                                LPARAM(0),
                            )
                        };
                    }
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let mut cr = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut cr) };
            paint_toolbar(hdc, (cr.right - cr.left).max(0), (cr.bottom - cr.top).max(0), state);
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let tt_raw = state.tooltip_hwnd.replace(0);
            if tt_raw != 0 {
                let _ = unsafe { DestroyWindow(HWND(tt_raw as *mut c_void)) };
            }
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            unsafe { drop(Box::from_raw(state_ptr)) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}
