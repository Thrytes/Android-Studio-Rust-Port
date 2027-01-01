//! Native Win32 Settings / Device Controls panel.
//!
//! The panel is a normal owned top-level window in the same Win32 message loop
//! as the emulator display. All controls are standard Win32 child windows
//! (STATIC, BUTTON, EDIT, COMBOBOX, LISTBOX); no browser, Electron, Qt, Java
//! or managed UI runtime is involved.
//!
//! ADB and host-webcam work is delegated to one bounded single-flight worker
//! queue owned by the panel. Completions are posted back to the panel window
//! and applied on the UI thread. Closing the panel destroys the timer, releases
//! any host camera immediately, stops GPS route playback and joins the single
//! worker thread before the panel state is dropped.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::mem::size_of;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicIsize, Ordering},
    Arc, Mutex,
};

use remu_control::{
    format_battery, simulated_fix, webcam_android_blocker, BatteryState, DeviceControl,
    OrientationPreset, SensorState, WebcamConfig, WebcamDevice, WebcamFrame, WebcamPreview,
    WorkQueue, PROFILES,
};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect,
    SetBkColor, SetBkMode, SetStretchBltMode, SetTextColor, StretchDIBits,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, COLORONCOLOR, COLOR_BTNFACE, DIB_RGB_COLORS, HBRUSH, HDC,
    PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
    OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::Controls::BST_CHECKED;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetDlgCtrlID,
    GetDlgItem, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, KillTimer, LoadCursorW,
    MessageBoxW, MoveWindow, PostMessageW, RegisterClassW, SendMessageW, SetTimer,
    SetWindowLongPtrW, SetWindowTextW, SystemParametersInfoW, BM_GETCHECK, BM_SETCHECK,
    CB_ADDSTRING, CB_GETCURSEL, CB_RESETCONTENT, CB_SETCURSEL, CREATESTRUCTW, CW_USEDEFAULT,
    GWLP_USERDATA, HMENU, IDC_ARROW, IDYES, LBN_DBLCLK, LB_ADDSTRING, LB_GETCURSEL, LB_GETTEXT,
    LB_GETTEXTLEN, LB_RESETCONTENT, LB_SETCURSEL, MB_ICONQUESTION, MB_YESNO, MINMAXINFO,
    SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP,
    WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX,
    WM_CTLCOLORSTATIC, WM_DESTROY, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_PAINT, WM_SETFONT, WM_SIZE,
    WM_TIMER, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

use crate::theme::{apply_window_chrome, ThemePalette, UiFonts};
use crate::win32::{CMD_FULLSCREEN, WM_APP_PANEL_CLOSED, WM_APP_THEME_CHANGED};

const WM_APP_PANEL_DONE: u32 = WM_APP + 5;
const TIMER_ID: usize = 1;
const TIMER_MS: u32 = 250;

// Control identifiers. Section headers and labels have their own ids so the
// layout pass can move every child window with a simple table-driven loop.
const ID_SEC_DEVICE: i32 = 2200;
const ID_SEC_BATTERY: i32 = 2201;
const ID_SEC_GPS: i32 = 2202;
const ID_SEC_SENSORS: i32 = 2203;
const ID_SEC_AUDIO: i32 = 2204;
const ID_SEC_WEBCAM: i32 = 2205;
const ID_SEC_APPS: i32 = 2206;
const ID_SEC_FILES: i32 = 2207;
const ID_SEC_STATUS: i32 = 2208;

const ID_PROFILE_COMBO: i32 = 2001;
const ID_ANDROID_INFO: i32 = 2002;
const ID_DEVICE_STATUS: i32 = 2003;
const ID_RESTART_NOTE: i32 = 2004;
const ID_FULLSCREEN_BTN: i32 = 2005;

const ID_BATT_LEVEL: i32 = 2010;
const ID_BATT_STATUS: i32 = 2011;
const ID_BATT_AC: i32 = 2012;
const ID_BATT_USB: i32 = 2013;
const ID_BATT_TEMP: i32 = 2014;
const ID_BATT_APPLY: i32 = 2015;
const ID_BATT_RESET: i32 = 2016;
const ID_BATT_REFRESH: i32 = 2017;
const ID_BATT_LIVE: i32 = 2018;

const ID_GPS_LAT: i32 = 2020;
const ID_GPS_LON: i32 = 2021;
const ID_GPS_ACC: i32 = 2022;
const ID_GPS_APPLY: i32 = 2023;
const ID_GPS_CLEAR: i32 = 2024;
const ID_GPS_LIVE: i32 = 2025;
const ID_ROUTE_PATH: i32 = 2026;
const ID_ROUTE_BROWSE: i32 = 2027;
const ID_ROUTE_LOAD: i32 = 2028;
const ID_ROUTE_START: i32 = 2029;
const ID_ROUTE_STOP: i32 = 2030;
const ID_ROUTE_CLEAR: i32 = 2031;
const ID_ROUTE_INTERVAL: i32 = 2032;
const ID_ROUTE_LIVE: i32 = 2033;

const ID_ACCEL_X: i32 = 2040;
const ID_ACCEL_Y: i32 = 2041;
const ID_ACCEL_Z: i32 = 2042;
const ID_GYRO_X: i32 = 2043;
const ID_GYRO_Y: i32 = 2044;
const ID_GYRO_Z: i32 = 2045;
const ID_MAG_X: i32 = 2046;
const ID_MAG_Y: i32 = 2047;
const ID_MAG_Z: i32 = 2048;
const ID_SENSORS_APPLY: i32 = 2049;
const ID_ORIENT_PRESET: i32 = 2050;
const ID_ORIENT_APPLY: i32 = 2051;
const ID_SENSORS_RESET: i32 = 2052;
const ID_SENSORS_LIVE: i32 = 2053;

const ID_AUDIO_VOL: i32 = 2060;
const ID_AUDIO_SET: i32 = 2061;
const ID_AUDIO_MUTE: i32 = 2062;
const ID_AUDIO_MIC: i32 = 2063;
const ID_AUDIO_LIVE: i32 = 2064;

const ID_CAM_OPTIN: i32 = 2070;
const ID_CAM_ENUM: i32 = 2071;
const ID_CAM_DEVICE: i32 = 2072;
const ID_CAM_WIDTH: i32 = 2073;
const ID_CAM_HEIGHT: i32 = 2074;
const ID_CAM_FPS: i32 = 2075;
const ID_CAM_START: i32 = 2076;
const ID_CAM_STOP: i32 = 2077;
const ID_CAM_SYNTH: i32 = 2078;
const ID_CAM_LIVE: i32 = 2079;
const ID_CAM_BLOCKER: i32 = 2080;

const ID_APK_PATH: i32 = 2090;
const ID_APK_BROWSE: i32 = 2091;
const ID_APK_INSTALL: i32 = 2092;
const ID_PKG_LIST: i32 = 2093;
const ID_PKG_REFRESH: i32 = 2094;
const ID_PKG_LAUNCH: i32 = 2095;
const ID_PKG_UNINSTALL: i32 = 2096;
const ID_COMPONENT_EDIT: i32 = 2097;
const ID_LAUNCH_COMPONENT: i32 = 2098;

const ID_UPLOAD_LOCAL: i32 = 2100;
const ID_UPLOAD_BROWSE: i32 = 2101;
const ID_REMOTE_EDIT: i32 = 2102;
const ID_UPLOAD_BTN: i32 = 2103;
const ID_DOWNLOAD_REMOTE: i32 = 2104;
const ID_DOWNLOAD_LOCAL: i32 = 2105;
const ID_DOWNLOAD_BROWSE: i32 = 2106;
const ID_DOWNLOAD_BTN: i32 = 2107;
const ID_SHOT_BTN: i32 = 2108;

const ID_BUSY_STATUS: i32 = 2110;
const ID_LAST_STATUS: i32 = 2111;

const ID_LABEL_PROFILE: i32 = 2300;
const ID_LABEL_BATT_LEVEL: i32 = 2301;
const ID_LABEL_BATT_STATUS: i32 = 2302;
const ID_LABEL_BATT_TEMP: i32 = 2303;
const ID_LABEL_GPS_LAT: i32 = 2304;
const ID_LABEL_GPS_LON: i32 = 2305;
const ID_LABEL_GPS_ACC: i32 = 2306;
const ID_LABEL_ROUTE_HEAD: i32 = 2307;
const ID_LABEL_ROUTE_INTERVAL: i32 = 2308;
const ID_LABEL_ACCEL: i32 = 2309;
const ID_LABEL_GYRO: i32 = 2310;
const ID_LABEL_MAG: i32 = 2311;
const ID_LABEL_AX: i32 = 2312;
const ID_LABEL_AY: i32 = 2313;
const ID_LABEL_AZ: i32 = 2314;
const ID_LABEL_GX: i32 = 2315;
const ID_LABEL_GY: i32 = 2316;
const ID_LABEL_GZ: i32 = 2317;
const ID_LABEL_MX: i32 = 2318;
const ID_LABEL_MY: i32 = 2319;
const ID_LABEL_MZ: i32 = 2320;
const ID_LABEL_UNIT1: i32 = 2321;
const ID_LABEL_UNIT2: i32 = 2322;
const ID_LABEL_UNIT3: i32 = 2323;
const ID_LABEL_ORIENT: i32 = 2324;
const ID_LABEL_AUDIO_VOL: i32 = 2325;
const ID_LABEL_CAM_DEVICE: i32 = 2326;
const ID_LABEL_CAM_FPS: i32 = 2327;
const ID_LABEL_CAM_WIDTH: i32 = 2328;
const ID_LABEL_CAM_HEIGHT: i32 = 2329;
const ID_LABEL_APK: i32 = 2330;
const ID_LABEL_COMPONENT: i32 = 2331;
const ID_LABEL_UPLOAD: i32 = 2332;
const ID_LABEL_REMOTE: i32 = 2333;
const ID_LABEL_DL_REMOTE: i32 = 2334;
const ID_LABEL_DL_LOCAL: i32 = 2335;
const ID_APPS_HINT: i32 = 2336;
const ID_DL_HINT: i32 = 2337;

// Raw Win32 style bits used by the static control table below.
const S_CHILD_VISIBLE: u32 = 0x1000_0000 | 0x4000_0000;
const SS_NOPREFIX: u32 = 0x0000_0080;
const S_STATIC: u32 = S_CHILD_VISIBLE | SS_NOPREFIX;
const S_TABSTOP: u32 = 0x0001_0000;
const S_BORDER: u32 = 0x0080_0000;
const S_VSCROLL: u32 = 0x0020_0000;
const S_EDIT: u32 = S_CHILD_VISIBLE | S_TABSTOP | S_BORDER | 0x80; // ES_AUTOHSCROLL
const S_BUTTON: u32 = S_CHILD_VISIBLE | S_TABSTOP;
const S_CHECKBOX: u32 = S_CHILD_VISIBLE | S_TABSTOP | 0x3; // BS_AUTOCHECKBOX
const S_COMBO: u32 = S_CHILD_VISIBLE | S_TABSTOP | S_VSCROLL | 0x3; // CBS_DROPDOWNLIST
const S_LISTBOX: u32 = S_CHILD_VISIBLE | S_TABSTOP | S_BORDER | S_VSCROLL | 0x1; // LBS_NOTIFY

enum Width {
    Fixed(i32),
    Fill(i32),
}

struct CtlSpec {
    id: i32,
    class: &'static str,
    text: &'static str,
    style: u32,
    col: u8,
    x: i32,
    y: i32,
    width: Width,
    h: i32,
}

const fn fixed(w: i32) -> Width {
    Width::Fixed(w)
}

const fn fill(right: i32) -> Width {
    Width::Fill(right)
}

#[allow(clippy::too_many_arguments)]
const fn spec(
    id: i32,
    class: &'static str,
    text: &'static str,
    style: u32,
    col: u8,
    x: i32,
    y: i32,
    width: Width,
    h: i32,
) -> CtlSpec {
    CtlSpec {
        id,
        class,
        text,
        style,
        col,
        x,
        y,
        width,
        h,
    }
}

const L: u8 = 0;
const R: u8 = 1;
const STATIC: &str = "STATIC";
const BUTTON: &str = "BUTTON";
const EDIT: &str = "EDIT";
const COMBO: &str = "COMBOBOX";
const LISTBOX: &str = "LISTBOX";

const CONTROLS: &[CtlSpec] = &[
    // ----- Left column: device, battery, location/route, sensors -----
    spec(
        ID_SEC_DEVICE,
        STATIC,
        "Device & session (restart to change profile/display)",
        S_STATIC,
        L,
        0,
        0,
        fill(0),
        18,
    ),
    spec(ID_ANDROID_INFO, STATIC, "", S_STATIC, L, 0, 20, fill(0), 34),
    spec(
        ID_LABEL_PROFILE,
        STATIC,
        "Profile:",
        S_STATIC,
        L,
        0,
        58,
        fixed(50),
        18,
    ),
    spec(
        ID_PROFILE_COMBO,
        COMBO,
        "",
        S_COMBO,
        L,
        54,
        56,
        fixed(200),
        200,
    ),
    spec(
        ID_FULLSCREEN_BTN,
        BUTTON,
        "Fullscreen (F11)",
        S_BUTTON,
        L,
        260,
        56,
        fixed(108),
        24,
    ),
    spec(
        ID_RESTART_NOTE,
        STATIC,
        "Profile, display resolution/DPI and camera source changes require a REMU restart.",
        S_STATIC,
        L,
        0,
        84,
        fill(0),
        36,
    ),
    spec(
        ID_DEVICE_STATUS,
        STATIC,
        "",
        S_STATIC,
        L,
        0,
        122,
        fill(0),
        32,
    ),
    spec(
        ID_SEC_BATTERY,
        STATIC,
        "Battery (simulated via dumpsys battery)",
        S_STATIC,
        L,
        0,
        160,
        fill(0),
        18,
    ),
    spec(
        ID_LABEL_BATT_LEVEL,
        STATIC,
        "Level",
        S_STATIC,
        L,
        0,
        182,
        fixed(38),
        18,
    ),
    spec(ID_BATT_LEVEL, EDIT, "", S_EDIT, L, 40, 180, fixed(40), 22),
    spec(
        ID_LABEL_BATT_STATUS,
        STATIC,
        "Status",
        S_STATIC,
        L,
        86,
        182,
        fixed(42),
        18,
    ),
    spec(
        ID_BATT_STATUS,
        COMBO,
        "",
        S_COMBO,
        L,
        130,
        180,
        fixed(112),
        200,
    ),
    spec(
        ID_LABEL_BATT_TEMP,
        STATIC,
        "Temp",
        S_STATIC,
        L,
        248,
        182,
        fixed(36),
        18,
    ),
    spec(ID_BATT_TEMP, EDIT, "", S_EDIT, L, 286, 180, fixed(76), 22),
    spec(
        ID_BATT_AC,
        BUTTON,
        "AC power",
        S_CHECKBOX,
        L,
        0,
        208,
        fixed(84),
        22,
    ),
    spec(
        ID_BATT_USB,
        BUTTON,
        "USB power",
        S_CHECKBOX,
        L,
        88,
        208,
        fixed(90),
        22,
    ),
    spec(
        ID_BATT_APPLY,
        BUTTON,
        "Apply",
        S_BUTTON,
        L,
        186,
        207,
        fixed(56),
        24,
    ),
    spec(
        ID_BATT_RESET,
        BUTTON,
        "Reset",
        S_BUTTON,
        L,
        246,
        207,
        fixed(56),
        24,
    ),
    spec(
        ID_BATT_REFRESH,
        BUTTON,
        "Refresh",
        S_BUTTON,
        L,
        306,
        207,
        fixed(62),
        24,
    ),
    spec(
        ID_BATT_LIVE,
        STATIC,
        "Battery state: querying...",
        S_STATIC,
        L,
        0,
        236,
        fill(0),
        18,
    ),
    spec(
        ID_SEC_GPS,
        STATIC,
        "Location (mock GPS; SIMULATED)",
        S_STATIC,
        L,
        0,
        262,
        fill(0),
        18,
    ),
    spec(
        ID_LABEL_GPS_LAT,
        STATIC,
        "Lat",
        S_STATIC,
        L,
        0,
        284,
        fixed(22),
        18,
    ),
    spec(ID_GPS_LAT, EDIT, "", S_EDIT, L, 24, 282, fixed(104), 22),
    spec(
        ID_LABEL_GPS_LON,
        STATIC,
        "Lon",
        S_STATIC,
        L,
        134,
        284,
        fixed(26),
        18,
    ),
    spec(ID_GPS_LON, EDIT, "", S_EDIT, L, 162, 282, fixed(104), 22),
    spec(
        ID_LABEL_GPS_ACC,
        STATIC,
        "Acc m",
        S_STATIC,
        L,
        272,
        284,
        fixed(36),
        18,
    ),
    spec(ID_GPS_ACC, EDIT, "", S_EDIT, L, 310, 282, fixed(54), 22),
    spec(
        ID_GPS_APPLY,
        BUTTON,
        "Apply",
        S_BUTTON,
        L,
        0,
        308,
        fixed(64),
        24,
    ),
    spec(
        ID_GPS_CLEAR,
        BUTTON,
        "Clear",
        S_BUTTON,
        L,
        70,
        308,
        fixed(64),
        24,
    ),
    spec(
        ID_GPS_LIVE,
        STATIC,
        "No simulated location",
        S_STATIC,
        L,
        142,
        311,
        fill(0),
        18,
    ),
    spec(
        ID_LABEL_ROUTE_HEAD,
        STATIC,
        "Route playback (CSV or GPX file)",
        S_STATIC,
        L,
        0,
        336,
        fill(0),
        18,
    ),
    spec(ID_ROUTE_PATH, EDIT, "", S_EDIT, L, 0, 356, fixed(176), 22),
    spec(
        ID_ROUTE_BROWSE,
        BUTTON,
        "Browse",
        S_BUTTON,
        L,
        180,
        355,
        fixed(56),
        24,
    ),
    spec(
        ID_ROUTE_LOAD,
        BUTTON,
        "Load",
        S_BUTTON,
        L,
        240,
        355,
        fixed(56),
        24,
    ),
    spec(
        ID_LABEL_ROUTE_INTERVAL,
        STATIC,
        "Interval ms",
        S_STATIC,
        L,
        0,
        384,
        fixed(64),
        18,
    ),
    spec(
        ID_ROUTE_INTERVAL,
        EDIT,
        "1000",
        S_EDIT,
        L,
        66,
        382,
        fixed(46),
        22,
    ),
    spec(
        ID_ROUTE_START,
        BUTTON,
        "Start",
        S_BUTTON,
        L,
        118,
        381,
        fixed(50),
        24,
    ),
    spec(
        ID_ROUTE_STOP,
        BUTTON,
        "Stop",
        S_BUTTON,
        L,
        172,
        381,
        fixed(46),
        24,
    ),
    spec(
        ID_ROUTE_CLEAR,
        BUTTON,
        "Clear",
        S_BUTTON,
        L,
        222,
        381,
        fixed(46),
        24,
    ),
    spec(
        ID_ROUTE_LIVE,
        STATIC,
        "No route loaded",
        S_STATIC,
        L,
        0,
        410,
        fill(0),
        30,
    ),
    spec(
        ID_SEC_SENSORS,
        STATIC,
        "Motion sensors (live WHPX/Goldfish sensor backend)",
        S_STATIC,
        L,
        0,
        446,
        fill(0),
        18,
    ),
    spec(
        ID_LABEL_ACCEL,
        STATIC,
        "Accel",
        S_STATIC,
        L,
        0,
        468,
        fixed(40),
        18,
    ),
    spec(
        ID_LABEL_AX,
        STATIC,
        "X",
        S_STATIC,
        L,
        46,
        468,
        fixed(10),
        18,
    ),
    spec(ID_ACCEL_X, EDIT, "", S_EDIT, L, 58, 466, fixed(40), 22),
    spec(
        ID_LABEL_AY,
        STATIC,
        "Y",
        S_STATIC,
        L,
        102,
        468,
        fixed(10),
        18,
    ),
    spec(ID_ACCEL_Y, EDIT, "", S_EDIT, L, 114, 466, fixed(40), 22),
    spec(
        ID_LABEL_AZ,
        STATIC,
        "Z",
        S_STATIC,
        L,
        158,
        468,
        fixed(10),
        18,
    ),
    spec(ID_ACCEL_Z, EDIT, "", S_EDIT, L, 170, 466, fixed(40), 22),
    spec(
        ID_LABEL_UNIT1,
        STATIC,
        "m/s2",
        S_STATIC,
        L,
        214,
        468,
        fixed(34),
        18,
    ),
    spec(
        ID_SENSORS_APPLY,
        BUTTON,
        "Apply",
        S_BUTTON,
        L,
        304,
        465,
        fixed(62),
        24,
    ),
    spec(
        ID_LABEL_GYRO,
        STATIC,
        "Gyro",
        S_STATIC,
        L,
        0,
        494,
        fixed(40),
        18,
    ),
    spec(
        ID_LABEL_GX,
        STATIC,
        "X",
        S_STATIC,
        L,
        46,
        494,
        fixed(10),
        18,
    ),
    spec(ID_GYRO_X, EDIT, "", S_EDIT, L, 58, 492, fixed(40), 22),
    spec(
        ID_LABEL_GY,
        STATIC,
        "Y",
        S_STATIC,
        L,
        102,
        494,
        fixed(10),
        18,
    ),
    spec(ID_GYRO_Y, EDIT, "", S_EDIT, L, 114, 492, fixed(40), 22),
    spec(
        ID_LABEL_GZ,
        STATIC,
        "Z",
        S_STATIC,
        L,
        158,
        494,
        fixed(10),
        18,
    ),
    spec(ID_GYRO_Z, EDIT, "", S_EDIT, L, 170, 492, fixed(40), 22),
    spec(
        ID_LABEL_UNIT2,
        STATIC,
        "rad/s",
        S_STATIC,
        L,
        214,
        494,
        fixed(34),
        18,
    ),
    spec(
        ID_LABEL_MAG,
        STATIC,
        "Mag",
        S_STATIC,
        L,
        0,
        520,
        fixed(40),
        18,
    ),
    spec(
        ID_LABEL_MX,
        STATIC,
        "X",
        S_STATIC,
        L,
        46,
        520,
        fixed(10),
        18,
    ),
    spec(ID_MAG_X, EDIT, "", S_EDIT, L, 58, 518, fixed(40), 22),
    spec(
        ID_LABEL_MY,
        STATIC,
        "Y",
        S_STATIC,
        L,
        102,
        520,
        fixed(10),
        18,
    ),
    spec(ID_MAG_Y, EDIT, "", S_EDIT, L, 114, 518, fixed(40), 22),
    spec(
        ID_LABEL_MZ,
        STATIC,
        "Z",
        S_STATIC,
        L,
        158,
        520,
        fixed(10),
        18,
    ),
    spec(ID_MAG_Z, EDIT, "", S_EDIT, L, 170, 518, fixed(40), 22),
    spec(
        ID_LABEL_UNIT3,
        STATIC,
        "uT",
        S_STATIC,
        L,
        214,
        520,
        fixed(24),
        18,
    ),
    spec(
        ID_LABEL_ORIENT,
        STATIC,
        "Orientation",
        S_STATIC,
        L,
        0,
        546,
        fixed(66),
        18,
    ),
    spec(
        ID_ORIENT_PRESET,
        COMBO,
        "",
        S_COMBO,
        L,
        68,
        544,
        fixed(180),
        200,
    ),
    spec(
        ID_ORIENT_APPLY,
        BUTTON,
        "Apply",
        S_BUTTON,
        L,
        254,
        543,
        fixed(52),
        24,
    ),
    spec(
        ID_SENSORS_RESET,
        BUTTON,
        "Reset",
        S_BUTTON,
        L,
        312,
        543,
        fixed(54),
        24,
    ),
    spec(
        ID_SENSORS_LIVE,
        STATIC,
        "Sensors: waiting...",
        S_STATIC,
        L,
        0,
        572,
        fill(0),
        34,
    ),
    spec(
        ID_SEC_STATUS,
        STATIC,
        "Status",
        S_STATIC,
        L,
        0,
        622,
        fill(0),
        18,
    ),
    spec(
        ID_BUSY_STATUS,
        STATIC,
        "Idle",
        S_STATIC,
        L,
        0,
        642,
        fill(0),
        18,
    ),
    spec(
        ID_LAST_STATUS,
        STATIC,
        "Panel ready.",
        S_STATIC,
        L,
        0,
        662,
        fill(0),
        116,
    ),
    // ----- Right column: audio, webcam, apps, files -----
    spec(
        ID_SEC_AUDIO,
        STATIC,
        "Audio & microphone (runtime opt-in)",
        S_STATIC,
        R,
        0,
        0,
        fill(0),
        18,
    ),
    spec(
        ID_LABEL_AUDIO_VOL,
        STATIC,
        "Volume",
        S_STATIC,
        R,
        0,
        22,
        fixed(42),
        18,
    ),
    spec(ID_AUDIO_VOL, EDIT, "", S_EDIT, R, 44, 20, fixed(38), 22),
    spec(
        ID_AUDIO_SET,
        BUTTON,
        "Set",
        S_BUTTON,
        R,
        86,
        19,
        fixed(42),
        24,
    ),
    spec(
        ID_AUDIO_MUTE,
        BUTTON,
        "Mute",
        S_CHECKBOX,
        R,
        134,
        20,
        fixed(58),
        22,
    ),
    spec(
        ID_AUDIO_MIC,
        BUTTON,
        "Enable mic (opt-in)",
        S_CHECKBOX,
        R,
        198,
        20,
        fixed(164),
        22,
    ),
    spec(
        ID_AUDIO_LIVE,
        STATIC,
        "Audio: waiting...",
        S_STATIC,
        R,
        0,
        46,
        fill(0),
        32,
    ),
    spec(
        ID_SEC_WEBCAM,
        STATIC,
        "Webcam preview (local opt-in; HAL read-only)",
        S_STATIC,
        R,
        0,
        84,
        fill(0),
        18,
    ),
    spec(
        ID_CAM_OPTIN,
        BUTTON,
        "Enable host webcam (opt-in)",
        S_CHECKBOX,
        R,
        0,
        105,
        fixed(206),
        22,
    ),
    spec(
        ID_CAM_ENUM,
        BUTTON,
        "Enumerate cameras",
        S_BUTTON,
        R,
        214,
        104,
        fixed(138),
        24,
    ),
    spec(
        ID_LABEL_CAM_DEVICE,
        STATIC,
        "Camera",
        S_STATIC,
        R,
        0,
        132,
        fixed(46),
        18,
    ),
    spec(
        ID_CAM_DEVICE,
        COMBO,
        "",
        S_COMBO,
        R,
        48,
        130,
        fixed(188),
        200,
    ),
    spec(
        ID_LABEL_CAM_FPS,
        STATIC,
        "FPS",
        S_STATIC,
        R,
        240,
        132,
        fixed(26),
        18,
    ),
    spec(ID_CAM_FPS, EDIT, "15", S_EDIT, R, 268, 130, fixed(34), 22),
    spec(
        ID_CAM_START,
        BUTTON,
        "Start",
        S_BUTTON,
        R,
        306,
        129,
        fixed(60),
        24,
    ),
    spec(
        ID_LABEL_CAM_WIDTH,
        STATIC,
        "Width",
        S_STATIC,
        R,
        0,
        158,
        fixed(38),
        18,
    ),
    spec(ID_CAM_WIDTH, EDIT, "640", S_EDIT, R, 40, 156, fixed(42), 22),
    spec(
        ID_LABEL_CAM_HEIGHT,
        STATIC,
        "Height",
        S_STATIC,
        R,
        88,
        158,
        fixed(42),
        18,
    ),
    spec(
        ID_CAM_HEIGHT,
        EDIT,
        "480",
        S_EDIT,
        R,
        132,
        156,
        fixed(42),
        22,
    ),
    spec(
        ID_CAM_SYNTH,
        BUTTON,
        "Synthetic",
        S_BUTTON,
        R,
        180,
        155,
        fixed(88),
        24,
    ),
    spec(
        ID_CAM_STOP,
        BUTTON,
        "Stop",
        S_BUTTON,
        R,
        272,
        155,
        fixed(56),
        24,
    ),
    spec(
        ID_CAM_LIVE,
        STATIC,
        "Preview: synthetic (local only; no host camera opened)",
        S_STATIC,
        R,
        0,
        184,
        fill(0),
        30,
    ),
    spec(
        ID_CAM_BLOCKER,
        STATIC,
        "",
        S_STATIC,
        R,
        0,
        352,
        fill(0),
        120,
    ),
    spec(
        ID_SEC_APPS,
        STATIC,
        "Apps & APK (authenticated ADB; single worker)",
        S_STATIC,
        R,
        0,
        478,
        fill(0),
        18,
    ),
    spec(
        ID_LABEL_APK,
        STATIC,
        "APK",
        S_STATIC,
        R,
        0,
        500,
        fixed(26),
        18,
    ),
    spec(ID_APK_PATH, EDIT, "", S_EDIT, R, 28, 498, fixed(180), 22),
    spec(
        ID_APK_BROWSE,
        BUTTON,
        "Browse",
        S_BUTTON,
        R,
        212,
        497,
        fixed(54),
        24,
    ),
    spec(
        ID_APK_INSTALL,
        BUTTON,
        "Install",
        S_BUTTON,
        R,
        272,
        497,
        fixed(58),
        24,
    ),
    spec(
        ID_PKG_LIST,
        LISTBOX,
        "",
        S_LISTBOX,
        R,
        0,
        526,
        fixed(250),
        84,
    ),
    spec(
        ID_PKG_REFRESH,
        BUTTON,
        "Refresh",
        S_BUTTON,
        R,
        258,
        525,
        fixed(66),
        24,
    ),
    spec(
        ID_PKG_LAUNCH,
        BUTTON,
        "Launch",
        S_BUTTON,
        R,
        258,
        551,
        fixed(66),
        24,
    ),
    spec(
        ID_PKG_UNINSTALL,
        BUTTON,
        "Uninstall",
        S_BUTTON,
        R,
        258,
        577,
        fixed(66),
        24,
    ),
    spec(
        ID_LABEL_COMPONENT,
        STATIC,
        "Component",
        S_STATIC,
        R,
        0,
        614,
        fixed(74),
        18,
    ),
    spec(
        ID_COMPONENT_EDIT,
        EDIT,
        "com.android.settings/.Settings",
        S_EDIT,
        R,
        76,
        612,
        fixed(216),
        22,
    ),
    spec(
        ID_LAUNCH_COMPONENT,
        BUTTON,
        "Launch",
        S_BUTTON,
        R,
        298,
        611,
        fixed(68),
        24,
    ),
    spec(
        ID_APPS_HINT,
        STATIC,
        "Double-click a package to launch. Uninstall asks for confirmation.",
        S_STATIC,
        R,
        0,
        640,
        fill(0),
        18,
    ),
    spec(
        ID_SEC_FILES,
        STATIC,
        "Files & screenshot (authenticated ADB)",
        S_STATIC,
        R,
        0,
        666,
        fill(0),
        18,
    ),
    spec(
        ID_LABEL_UPLOAD,
        STATIC,
        "Upload",
        S_STATIC,
        R,
        0,
        686,
        fixed(44),
        18,
    ),
    spec(
        ID_UPLOAD_LOCAL,
        EDIT,
        "",
        S_EDIT,
        R,
        46,
        684,
        fixed(206),
        22,
    ),
    spec(
        ID_UPLOAD_BROWSE,
        BUTTON,
        "Browse",
        S_BUTTON,
        R,
        256,
        683,
        fixed(52),
        24,
    ),
    spec(
        ID_UPLOAD_BTN,
        BUTTON,
        "Upload",
        S_BUTTON,
        R,
        312,
        683,
        fixed(56),
        24,
    ),
    spec(
        ID_LABEL_REMOTE,
        STATIC,
        "Remote",
        S_STATIC,
        R,
        0,
        712,
        fixed(46),
        18,
    ),
    spec(
        ID_REMOTE_EDIT,
        EDIT,
        "/sdcard/Download/",
        S_EDIT,
        R,
        48,
        710,
        fixed(206),
        22,
    ),
    spec(
        ID_SHOT_BTN,
        BUTTON,
        "Screenshot",
        S_BUTTON,
        R,
        258,
        709,
        fixed(84),
        24,
    ),
    spec(
        ID_LABEL_DL_REMOTE,
        STATIC,
        "Download",
        S_STATIC,
        R,
        0,
        738,
        fixed(62),
        18,
    ),
    spec(
        ID_DOWNLOAD_REMOTE,
        EDIT,
        "",
        S_EDIT,
        R,
        64,
        736,
        fixed(186),
        22,
    ),
    spec(
        ID_DOWNLOAD_BROWSE,
        BUTTON,
        "Save As",
        S_BUTTON,
        R,
        254,
        735,
        fixed(54),
        24,
    ),
    spec(
        ID_DOWNLOAD_BTN,
        BUTTON,
        "Get",
        S_BUTTON,
        R,
        312,
        735,
        fixed(54),
        24,
    ),
    spec(
        ID_LABEL_DL_LOCAL,
        STATIC,
        "Local",
        S_STATIC,
        R,
        0,
        764,
        fixed(36),
        18,
    ),
    spec(
        ID_DOWNLOAD_LOCAL,
        EDIT,
        "",
        S_EDIT,
        R,
        38,
        762,
        fixed(208),
        22,
    ),
    spec(
        ID_DL_HINT,
        STATIC,
        "Saves device file locally",
        S_STATIC,
        R,
        252,
        765,
        fill(0),
        18,
    ),
];

const PANEL_CLIENT_W: i32 = 864;
const PANEL_CLIENT_H: i32 = 824;
const PREVIEW_Y: i32 = 218;
const PREVIEW_H: i32 = 126;

#[link(name = "uxtheme")]
extern "system" {
    fn SetWindowTheme(hwnd: HWND, psz_sub_app_name: PCWSTR, psz_sub_id_list: PCWSTR) -> i32;
}

fn apply_child_theme(hwnd: HWND, is_dark: bool) {
    let theme_name = to_wide(if is_dark { "DarkMode_Explorer" } else { "Explorer" });
    for spec in CONTROLS {
        if let Some(child) = ctl(hwnd, spec.id) {
            if matches!(spec.class, BUTTON | EDIT | COMBO | LISTBOX) {
                // SAFETY: applying standard uxtheme visual style name to live child controls.
                unsafe {
                    let _ = SetWindowTheme(
                        child,
                        PCWSTR(theme_name.as_ptr()),
                        PCWSTR::null(),
                    );
                }
            }
        }
    }
}

fn px(value: i32, scale: f32) -> i32 {
    (value as f32 * scale).round() as i32
}

/// Result of one queued panel job, applied on the UI thread.
enum PanelResult {
    Status(Result<String, String>),
    Battery(Result<(BatteryState, String), String>),
    BatteryAuto(Result<BatteryState, String>),
    Packages(Result<(Vec<String>, String), String>),
    Cameras(Result<Vec<WebcamDevice>, String>),
    HostPreview(Result<WebcamPreview, String>),
    RouteFix(Result<String, String>),
}

struct PanelState {
    main_hwnd: HWND,
    device: Arc<DeviceControl>,
    queue: WorkQueue,
    busy: Cell<bool>,
    result_slot: Arc<Mutex<Option<PanelResult>>>,
    hwnd_slot: Arc<AtomicIsize>,
    preview: RefCell<WebcamPreview>,
    latest_frame: RefCell<Option<WebcamFrame>>,
    preview_rect: Cell<RECT>,
    devices: RefCell<Vec<WebcamDevice>>,
    tick: Cell<u64>,
    scale: f32,
    battery_prefilled: Cell<bool>,
    palette: Cell<ThemePalette>,
    bg_brush: Cell<HBRUSH>,
    input_brush: Cell<HBRUSH>,
    fonts: UiFonts,
}

impl PanelState {
    fn set_palette(&self, hwnd: HWND, palette: ThemePalette) {
        self.palette.set(palette);
        let old_bg = self.bg_brush.replace(unsafe { CreateSolidBrush(palette.panel_bg.colorref()) });
        if !old_bg.is_invalid() {
            unsafe {
                let _ = DeleteObject(old_bg.into());
            }
        }
        let old_in = self.input_brush.replace(unsafe { CreateSolidBrush(palette.input_bg.colorref()) });
        if !old_in.is_invalid() {
            unsafe {
                let _ = DeleteObject(old_in.into());
            }
        }
        apply_window_chrome(hwnd, palette);
        apply_child_theme(hwnd, palette.is_dark);
        let _ = unsafe { InvalidateRect(Some(hwnd), None, true) };
    }
}

impl Drop for PanelState {
    fn drop(&mut self) {
        for b in [self.bg_brush.get(), self.input_brush.get()] {
            if !b.is_invalid() {
                unsafe {
                    let _ = DeleteObject(b.into());
                }
            }
        }
    }
}

const fn is_section_header(id: i32) -> bool {
    matches!(id, ID_SEC_DEVICE..=ID_SEC_STATUS)
}

const fn is_hint_label(id: i32) -> bool {
    matches!(
        id,
        ID_RESTART_NOTE
            | ID_APPS_HINT
            | ID_DL_HINT
            | ID_CAM_BLOCKER
            | ID_BATT_LIVE
            | ID_GPS_LIVE
            | ID_ROUTE_LIVE
            | ID_SENSORS_LIVE
            | ID_AUDIO_LIVE
            | ID_CAM_LIVE
    )
}

fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn ctl(hwnd: HWND, id: i32) -> Option<HWND> {
    // SAFETY: querying a child control owned by the live panel window.
    unsafe { GetDlgItem(Some(hwnd), id) }.ok()
}

fn set_text(hwnd: HWND, id: i32, text: &str) {
    if let Some(c) = ctl(hwnd, id) {
        let wide = to_wide(text);
        // SAFETY: `wide` is NUL-terminated and valid for the call.
        let _ = unsafe { SetWindowTextW(c, PCWSTR(wide.as_ptr())) };
    }
}

fn get_text(hwnd: HWND, id: i32) -> String {
    let Some(c) = ctl(hwnd, id) else {
        return String::new();
    };
    // SAFETY: querying text length/content of an owned child control.
    let len = unsafe { GetWindowTextLengthW(c) }.max(0) as usize;
    if len > 16_384 {
        return String::new();
    }
    let mut buf = vec![0u16; len + 1];
    // SAFETY: `buf` is writable and sized to hold the control text.
    let n = unsafe { GetWindowTextW(c, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

fn set_text_if_changed(hwnd: HWND, id: i32, text: &str) {
    if get_text(hwnd, id) != text {
        set_text(hwnd, id, text);
    }
}

fn is_checked(hwnd: HWND, id: i32) -> bool {
    let Some(c) = ctl(hwnd, id) else {
        return false;
    };
    // SAFETY: BM_GETCHECK has no pointer payload.
    let res = unsafe { SendMessageW(c, BM_GETCHECK, None, None) };
    res.0 == BST_CHECKED.0 as isize
}

fn set_checked(hwnd: HWND, id: i32, checked: bool) {
    if let Some(c) = ctl(hwnd, id) {
        let state = if checked { BST_CHECKED.0 as usize } else { 0 };
        // SAFETY: BM_SETCHECK takes the check state in wparam.
        unsafe { SendMessageW(c, BM_SETCHECK, Some(WPARAM(state)), None) };
    }
}

fn combo_set_items(hwnd: HWND, id: i32, items: &[String], select: usize) {
    let Some(c) = ctl(hwnd, id) else {
        return;
    };
    // SAFETY: standard combo box messages on an owned control.
    unsafe {
        SendMessageW(c, CB_RESETCONTENT, None, None);
    }
    for item in items {
        let wide = to_wide(item);
        // SAFETY: `wide` stays alive for this synchronous message.
        unsafe {
            SendMessageW(c, CB_ADDSTRING, None, Some(LPARAM(wide.as_ptr() as isize)));
        }
    }
    let sel = if items.is_empty() {
        -1isize
    } else {
        select.min(items.len() - 1) as isize
    };
    // SAFETY: CB_SETCURSEL with -1 clears selection.
    unsafe {
        SendMessageW(c, CB_SETCURSEL, Some(WPARAM(sel as usize)), None);
    }
}

fn combo_selected(hwnd: HWND, id: i32) -> Option<usize> {
    let c = ctl(hwnd, id)?;
    // SAFETY: CB_GETCURSEL has no pointer payload.
    let res = unsafe { SendMessageW(c, CB_GETCURSEL, None, None) }.0;
    (res >= 0).then_some(res as usize)
}

fn list_set_items(hwnd: HWND, id: i32, items: &[String]) {
    let Some(c) = ctl(hwnd, id) else {
        return;
    };
    // SAFETY: standard list box messages on an owned control.
    unsafe {
        SendMessageW(c, LB_RESETCONTENT, None, None);
    }
    for item in items {
        let wide = to_wide(item);
        // SAFETY: `wide` stays alive for this synchronous message.
        unsafe {
            SendMessageW(c, LB_ADDSTRING, None, Some(LPARAM(wide.as_ptr() as isize)));
        }
    }
    if !items.is_empty() {
        // SAFETY: selecting the first item.
        unsafe {
            SendMessageW(c, LB_SETCURSEL, Some(WPARAM(0)), None);
        }
    }
}

fn list_selected_text(hwnd: HWND, id: i32) -> Option<String> {
    let c = ctl(hwnd, id)?;
    // SAFETY: LB_GETCURSEL/LB_GETTEXTLEN have no pointer payloads.
    let sel = unsafe { SendMessageW(c, LB_GETCURSEL, None, None) }.0;
    if sel < 0 {
        return None;
    }
    let len = unsafe { SendMessageW(c, LB_GETTEXTLEN, Some(WPARAM(sel as usize)), None) }.0;
    if !(0..=4096).contains(&len) {
        return None;
    }
    let mut buf = vec![0u16; len as usize + 1];
    // SAFETY: `buf` is writable and sized for `len + 1` UTF-16 units.
    unsafe {
        SendMessageW(
            c,
            LB_GETTEXT,
            Some(WPARAM(sel as usize)),
            Some(LPARAM(buf.as_mut_ptr() as isize)),
        );
    }
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

fn pick_file(
    hwnd: HWND,
    title: &str,
    filter: &str,
    save: bool,
    default_ext: Option<&str>,
) -> Option<PathBuf> {
    let mut filter_wide: Vec<u16> = filter.encode_utf16().collect();
    filter_wide.push(0);
    let title_wide = to_wide(title);
    let ext_wide = default_ext.map(to_wide);
    let mut buf = vec![0u16; 32768];
    let flags = if save {
        OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_OVERWRITEPROMPT
    } else {
        OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR
    };
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter_wide.as_ptr()),
        lpstrFile: PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        lpstrTitle: PCWSTR(title_wide.as_ptr()),
        lpstrDefExt: ext_wide
            .as_ref()
            .map_or(PCWSTR::null(), |e| PCWSTR(e.as_ptr())),
        Flags: flags,
        ..Default::default()
    };
    // SAFETY: `ofn` holds valid pointers to buffers that outlive the dialog.
    let ok = unsafe {
        if save {
            GetSaveFileNameW(&mut ofn)
        } else {
            GetOpenFileNameW(&mut ofn)
        }
    }
    .as_bool();
    if !ok {
        return None;
    }
    let text = buf
        .split(|&u| u == 0)
        .next()
        .map(String::from_utf16_lossy)
        .unwrap_or_default();
    (!text.is_empty()).then(|| PathBuf::from(text))
}

fn show_status(hwnd: HWND, result: Result<String, String>) {
    match result {
        Ok(msg) => set_text(hwnd, ID_LAST_STATUS, &format!("OK: {msg}")),
        Err(err) => set_text(hwnd, ID_LAST_STATUS, &format!("Error: {err}")),
    }
}

fn submit_job<F>(hwnd: HWND, state: &PanelState, label: &str, job: F)
where
    F: FnOnce() -> PanelResult + Send + 'static,
{
    if state.busy.get() {
        set_text(
            hwnd,
            ID_BUSY_STATUS,
            &format!(
                "Busy: {} (wait before starting {label})",
                current_busy_label(hwnd)
            ),
        );
        return;
    }
    state.busy.set(true);
    set_text(hwnd, ID_BUSY_STATUS, &format!("Working: {label}..."));
    let slot = Arc::clone(&state.result_slot);
    let hwnd_slot = Arc::clone(&state.hwnd_slot);
    let submit = state.queue.try_submit(move || {
        let result = job();
        *slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(result);
        let raw = hwnd_slot.load(Ordering::Acquire);
        if raw != 0 {
            let target = HWND(raw as *mut c_void);
            // SAFETY: posting a wake-up notification to the panel window.
            let _ = unsafe { PostMessageW(Some(target), WM_APP_PANEL_DONE, WPARAM(0), LPARAM(0)) };
        }
    });
    if let Err(err) = submit {
        state.busy.set(false);
        set_text(hwnd, ID_BUSY_STATUS, "Idle");
        show_status(hwnd, Err(err));
    }
}

fn current_busy_label(hwnd: HWND) -> String {
    get_text(hwnd, ID_BUSY_STATUS)
}

fn invalidate_preview(hwnd: HWND, state: &PanelState) {
    let rect = state.preview_rect.get();
    // SAFETY: invalidating the live preview rectangle on the panel window.
    let _ = unsafe { InvalidateRect(Some(hwnd), Some(&rect as *const RECT), false) };
}

fn update_audio_label(hwnd: HWND, state: &PanelState) {
    let text = match state.device.audio_status() {
        Some(status) => format!(
            "Volume {} | {} | Mic: {}",
            status.volume,
            if status.muted { "muted" } else { "unmuted" },
            status.microphone_label()
        ),
        None => "Audio disabled for this session (start without --no-audio).".to_owned(),
    };
    set_text_if_changed(hwnd, ID_AUDIO_LIVE, &text);
}

fn update_sensor_label(hwnd: HWND, state: &PanelState) {
    let text = match state.device.sensor_snapshot() {
        Some((s, emitted)) => format!(
            "ACC {:.2},{:.2},{:.2} | GYRO {:.2},{:.2},{:.2}\nMAG {:.2},{:.2},{:.2} | emit={} | rot={} deg",
            s.accel[0],
            s.accel[1],
            s.accel[2],
            s.gyro[0],
            s.gyro[1],
            s.gyro[2],
            s.mag[0],
            s.mag[1],
            s.mag[2],
            emitted,
            state.device.orientation_degrees()
        ),
        None => "Motion sensors are not attached to this VM session.".to_owned(),
    };
    set_text_if_changed(hwnd, ID_SENSORS_LIVE, &text);
}

fn update_route_label(hwnd: HWND, state: &PanelState) {
    let route = state.device.route_status();
    let text = if route.total == 0 {
        "No route loaded".to_owned()
    } else if route.playing {
        format!(
            "Route playing (SIMULATED): {}/{} waypoints emitted",
            route.index, route.total
        )
    } else if let Some(last) = route.last {
        format!(
            "Route stopped (SIMULATED): {}/{} emitted; last lat {:.6}, lon {:.6}",
            route.index, route.total, last.latitude, last.longitude
        )
    } else {
        format!(
            "Route loaded: {} waypoint(s), stopped. Press Start to play.",
            route.total
        )
    };
    set_text_if_changed(hwnd, ID_ROUTE_LIVE, &text);
    let gps = if state.device.gps_simulated() {
        "SIMULATED location ACTIVE (lat/lon/acc)"
    } else {
        "No simulated location"
    };
    set_text_if_changed(hwnd, ID_GPS_LIVE, gps);
}

fn update_device_status(hwnd: HWND, state: &PanelState) {
    let uptime = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        .saturating_sub(state.device.started_unix());
    let text = format!(
        "{}\nSession uptime: {}s",
        state.device.status_text(),
        uptime
    );
    set_text_if_changed(hwnd, ID_DEVICE_STATUS, &text);
}

fn fill_battery_controls(hwnd: HWND, state: &BatteryState) {
    set_text(hwnd, ID_BATT_LEVEL, &state.level.to_string());
    let idx = state.charging_status.saturating_sub(1) as usize;
    // SAFETY: selecting an entry in the owned battery status combo box.
    if let Some(c) = ctl(hwnd, ID_BATT_STATUS) {
        unsafe {
            SendMessageW(c, CB_SETCURSEL, Some(WPARAM(idx.min(4))), None);
        }
    }
    set_checked(hwnd, ID_BATT_AC, state.ac_powered);
    set_checked(hwnd, ID_BATT_USB, state.usb_powered);
    set_text(hwnd, ID_BATT_TEMP, &state.temperature_tenths_c.to_string());
    set_text(
        hwnd,
        ID_BATT_LIVE,
        &format!("Live: {}", format_battery(state)),
    );
}

fn fill_sensor_controls(hwnd: HWND, state: &PanelState) {
    let Some((s, _)) = state.device.sensor_snapshot() else {
        return;
    };
    for (id, value) in [
        (ID_ACCEL_X, s.accel[0]),
        (ID_ACCEL_Y, s.accel[1]),
        (ID_ACCEL_Z, s.accel[2]),
        (ID_GYRO_X, s.gyro[0]),
        (ID_GYRO_Y, s.gyro[1]),
        (ID_GYRO_Z, s.gyro[2]),
        (ID_MAG_X, s.mag[0]),
        (ID_MAG_Y, s.mag[1]),
        (ID_MAG_Z, s.mag[2]),
    ] {
        set_text(hwnd, id, &format!("{value:.2}"));
    }
}

fn parse_f64(text: &str, name: &str) -> Result<f64, String> {
    text.trim()
        .parse::<f64>()
        .map_err(|_| format!("{name} must be a number"))
        .and_then(|v| {
            if v.is_finite() {
                Ok(v)
            } else {
                Err(format!("{name} must be finite"))
            }
        })
}

fn parse_sensor_triplet(
    hwnd: HWND,
    x: i32,
    y: i32,
    z: i32,
    name: &str,
) -> Result<[f32; 3], String> {
    let mut out = [0f32; 3];
    for (idx, id) in [x, y, z].into_iter().enumerate() {
        let v: f32 = get_text(hwnd, id)
            .trim()
            .parse()
            .map_err(|_| format!("{name} components must be finite numbers"))?;
        if !v.is_finite() {
            return Err(format!("{name} components must be finite numbers"));
        }
        out[idx] = v;
    }
    Ok(out)
}

fn layout_panel(hwnd: HWND, state: &PanelState, cw: i32, _ch: i32) {
    let scale = state.scale;
    let margin = px(12, scale);
    let gap = px(12, scale);
    let col_w = ((cw - 2 * margin - gap) / 2).max(px(300, scale));
    let origins = [margin, margin + col_w + gap];
    for spec in CONTROLS {
        let Some(child) = ctl(hwnd, spec.id) else {
            continue;
        };
        let x_off = px(spec.x, scale);
        let w = match spec.width {
            Width::Fixed(w) => px(w, scale),
            Width::Fill(right) => (col_w - x_off - px(right, scale)).max(px(24, scale)),
        };
        let x = origins[spec.col as usize] + x_off;
        let y = margin + px(spec.y, scale);
        // SAFETY: moving an owned child window on the UI thread.
        let _ = unsafe { MoveWindow(child, x, y, w, px(spec.h, scale), true) };
    }
    let preview_top = margin + px(PREVIEW_Y, scale);
    let preview = RECT {
        left: origins[1],
        top: preview_top,
        right: origins[1] + col_w,
        bottom: preview_top + px(PREVIEW_H, scale),
    };
    state.preview_rect.set(preview);
}

fn create_controls(hwnd: HWND, hinstance: HINSTANCE, scale: f32, fonts: &UiFonts) {
    let initial_col_w = px((PANEL_CLIENT_W - 24 - 12) / 2, scale);
    for spec in CONTROLS {
        let class = to_wide(spec.class);
        let text = to_wide(spec.text);
        let initial_w = match spec.width {
            Width::Fixed(w) => px(w, scale),
            Width::Fill(right) => (initial_col_w - px(spec.x + right, scale)).max(px(24, scale)),
        };
        // SAFETY: creating standard child controls owned by the live panel.
        let child = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class.as_ptr()),
                PCWSTR(text.as_ptr()),
                WINDOW_STYLE(spec.style),
                0,
                0,
                initial_w,
                px(spec.h, scale),
                Some(hwnd),
                Some(HMENU(spec.id as *mut c_void)),
                Some(hinstance),
                None,
            )
        };
        if let Ok(child) = child {
            let font = if is_section_header(spec.id) {
                fonts.body_semibold
            } else {
                fonts.body
            };
            // SAFETY: applying DPI-scaled Segoe UI font to a live child control.
            unsafe {
                SendMessageW(
                    child,
                    WM_SETFONT,
                    Some(WPARAM(font.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
        }
    }
}

fn combo_items_for_profiles(current_profile: &str) -> (Vec<String>, usize) {
    let mut items = Vec::with_capacity(PROFILES.len());
    let mut selected = 1usize;
    for (idx, p) in PROFILES.iter().enumerate() {
        items.push(format!("{} ({} MiB)", p.label, p.ram_mib));
        if current_profile.contains(p.label) {
            selected = idx;
        }
    }
    (items, selected)
}

fn prefill_controls(hwnd: HWND, state: &PanelState) {
    let summary = state.device.summary();
    set_text(
        hwnd,
        ID_ANDROID_INFO,
        &format!(
            "Android: {}\n{} @ {} DPI | RAM {} MiB | ADB {}",
            summary.android_version,
            summary.resolution,
            summary.dpi,
            summary.ram_mib,
            summary.adb_serial.as_deref().unwrap_or("disabled")
        ),
    );
    let (profiles, selected) = combo_items_for_profiles(&summary.profile);
    combo_set_items(hwnd, ID_PROFILE_COMBO, &profiles, selected);
    let batt_statuses: Vec<String> = [
        "1 Unknown",
        "2 Charging",
        "3 Discharging",
        "4 Not charging",
        "5 Full",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    combo_set_items(hwnd, ID_BATT_STATUS, &batt_statuses, 2);
    set_text(hwnd, ID_BATT_LEVEL, "50");
    set_text(hwnd, ID_BATT_TEMP, "300");
    set_text(
        hwnd,
        ID_BATT_LIVE,
        "Battery state: querying guest via ADB...",
    );
    set_text(hwnd, ID_GPS_LAT, "37.421998");
    set_text(hwnd, ID_GPS_LON, "-122.084000");
    set_text(hwnd, ID_GPS_ACC, "5.0");
    set_text(hwnd, ID_ROUTE_INTERVAL, "1000");
    let orientations: Vec<String> = OrientationPreset::ALL
        .iter()
        .map(|p| p.label().to_owned())
        .collect();
    combo_set_items(hwnd, ID_ORIENT_PRESET, &orientations, 0);
    fill_sensor_controls(hwnd, state);
    update_sensor_label(hwnd, state);
    let audio = state.device.audio_status();
    if let Some(a) = audio {
        set_text(hwnd, ID_AUDIO_VOL, &a.volume.to_string());
        set_checked(hwnd, ID_AUDIO_MUTE, a.muted);
        set_checked(hwnd, ID_AUDIO_MIC, a.microphone_enabled);
    } else {
        set_text(hwnd, ID_AUDIO_VOL, "100");
    }
    set_checked(hwnd, ID_CAM_OPTIN, false);
    set_text(hwnd, ID_CAM_BLOCKER, webcam_android_blocker());
    set_text(
        hwnd,
        ID_CAM_LIVE,
        "Preview: synthetic (local only; no host camera opened)",
    );
    set_text(
        hwnd,
        ID_APPS_HINT,
        "Double-click a package to launch. Uninstall asks for confirmation.",
    );
    update_audio_label(hwnd, state);
    update_route_label(hwnd, state);
    update_device_status(hwnd, state);
    set_text(hwnd, ID_BUSY_STATUS, "Idle");
    set_text(
        hwnd,
        ID_LAST_STATUS,
        "Panel ready. ADB actions run on one bounded worker; host webcam is opt-in and local-only.",
    );
}

fn submit_battery_auto(hwnd: HWND, state: &PanelState) {
    if state.device.adb().is_none() {
        set_text(
            hwnd,
            ID_BATT_LIVE,
            "Battery: ADB disabled for this session (start with --adb-port).",
        );
        return;
    }
    let dev = Arc::clone(&state.device);
    submit_job(hwnd, state, "Battery query", move || {
        PanelResult::BatteryAuto(dev.battery_state())
    });
}

/// Opens the Settings / Device Controls panel owned by `main_hwnd`.
pub(crate) fn open(
    main_hwnd: HWND,
    hinstance: HINSTANCE,
    device: Arc<DeviceControl>,
    palette: ThemePalette,
) -> Result<HWND, String> {
    let class_name = to_wide("RemuControlPanelClass");
    let title = to_wide("REMU \u{2014} Settings & Device Controls");
    // SAFETY: loading a standard system cursor never transfers ownership.
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
    let sys_brush = (COLOR_BTNFACE.0 + 1) as usize as *mut c_void;
    let wc = WNDCLASSW {
        lpfnWndProc: Some(panel_proc),
        hInstance: hinstance,
        lpszClassName: PCWSTR(class_name.as_ptr()),
        hCursor: cursor,
        hbrBackground: HBRUSH(sys_brush),
        ..Default::default()
    };
    // SAFETY: registering the panel window class; duplicate registration is benign.
    let _ = unsafe { RegisterClassW(&wc) };

    let queue = WorkQueue::new("remu-panel-job", 2)
        .map_err(|e| format!("could not start device-control worker: {e}"))?;
    // SAFETY: querying DPI of the live owner window; 0 falls back to 96 DPI.
    let dpi = unsafe { GetDpiForWindow(main_hwnd) };
    let eff_dpi = if dpi == 0 { 96 } else { dpi };
    let scale = eff_dpi as f32 / 96.0;
    let bg_brush = unsafe { CreateSolidBrush(palette.panel_bg.colorref()) };
    let input_brush = unsafe { CreateSolidBrush(palette.input_bg.colorref()) };
    let state = Box::new(PanelState {
        main_hwnd,
        device,
        queue,
        busy: Cell::new(false),
        result_slot: Arc::new(Mutex::new(None)),
        hwnd_slot: Arc::new(AtomicIsize::new(0)),
        preview: RefCell::new(WebcamPreview::synthetic(320, 240)),
        latest_frame: RefCell::new(None),
        preview_rect: Cell::new(RECT::default()),
        devices: RefCell::new(Vec::new()),
        tick: Cell::new(0),
        scale,
        battery_prefilled: Cell::new(false),
        palette: Cell::new(palette),
        bg_brush: Cell::new(bg_brush),
        input_brush: Cell::new(input_brush),
        fonts: UiFonts::new(eff_dpi),
    });
    let state_ptr = Box::into_raw(state);

    let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: px(PANEL_CLIENT_W, scale),
        bottom: px(PANEL_CLIENT_H, scale),
    };
    // SAFETY: `rect` is a valid mutable RECT.
    let _ = unsafe {
        AdjustWindowRectEx(
            &mut rect,
            style,
            false,
            windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE(0),
        )
    };
    let win_w = rect.right - rect.left;
    let win_h = rect.bottom - rect.top;
    // Center the panel inside the monitor work area (excludes the taskbar) so
    // it fits at 200% DPI and inside a 1440x900 logical work area.
    let mut work = RECT::default();
    // SAFETY: `work` is a valid writable RECT for SPI_GETWORKAREA.
    let work_ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut work as *mut RECT as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok()
        && work.right > work.left
        && work.bottom > work.top;
    let (win_x, win_y) = if work_ok {
        (
            work.left + ((work.right - work.left - win_w).max(0) / 2),
            work.top + ((work.bottom - work.top - win_h).max(0) / 2),
        )
    } else {
        (CW_USEDEFAULT, CW_USEDEFAULT)
    };
    // SAFETY: creates the owned top-level panel window and passes the state pointer.
    let hwnd = match unsafe {
        CreateWindowExW(
            windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE(0),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            style,
            win_x,
            win_y,
            win_w,
            win_h,
            Some(main_hwnd),
            None,
            Some(hinstance),
            Some(state_ptr.cast::<c_void>()),
        )
    } {
        Ok(hwnd) => hwnd,
        Err(e) => {
            // SAFETY: creation failed, so panel_proc never owned state_ptr.
            unsafe { drop(Box::from_raw(state_ptr)) };
            return Err(format!("CreateWindowExW(panel) failed: {e}"));
        }
    };
    // SAFETY: state_ptr is live and owned by the newly created panel window.
    let state_ref = unsafe { &*state_ptr };
    state_ref
        .hwnd_slot
        .store(hwnd.0 as isize, Ordering::Release);
    apply_window_chrome(hwnd, state_ref.palette.get());
    create_controls(hwnd, hinstance, state_ref.scale, &state_ref.fonts);
    apply_child_theme(hwnd, state_ref.palette.get().is_dark);
    prefill_controls(hwnd, state_ref);
    let mut client = RECT::default();
    // SAFETY: querying the live panel client rectangle.
    let _ = unsafe { GetClientRect(hwnd, &mut client) };
    layout_panel(
        hwnd,
        state_ref,
        client.right - client.left,
        client.bottom - client.top,
    );
    // SAFETY: installing a UI-thread timer owned by the panel window.
    unsafe { SetTimer(Some(hwnd), TIMER_ID, TIMER_MS, None) };
    submit_battery_auto(hwnd, state_ref);
    Ok(hwnd)
}

fn panel_timer(hwnd: HWND, state: &PanelState) {
    let tick = state.tick.get().wrapping_add(1);
    state.tick.set(tick);
    update_device_status(hwnd, state);
    update_sensor_label(hwnd, state);
    update_audio_label(hwnd, state);
    update_route_label(hwnd, state);

    // Route playback: advance at most one waypoint per idle worker slot.
    let route = state.device.route_status();
    if route.playing && state.device.adb().is_none() {
        state.device.route_stop();
        show_status(
            hwnd,
            Err("Route playback stopped: ADB is disabled for this session, so simulated waypoints cannot be injected.".to_owned()),
        );
    } else if route.playing && !state.busy.get() {
        if let Some(fix) = state.device.route_poll_due() {
            let dev = Arc::clone(&state.device);
            submit_job(hwnd, state, "Route GPS waypoint", move || {
                let res = dev.gps_apply(&fix).map(|_| {
                    format!(
                        "Simulated route waypoint applied: lat {:.6}, lon {:.6}, accuracy {:.1} m",
                        fix.latitude, fix.longitude, fix.accuracy_m
                    )
                });
                PanelResult::RouteFix(res)
            });
        }
    }

    // Slow battery metric poll while the panel is open; stops when the panel closes.
    if tick.is_multiple_of(20) && !state.busy.get() && state.device.adb().is_some() {
        let dev = Arc::clone(&state.device);
        submit_job(hwnd, state, "Battery auto-refresh", move || {
            PanelResult::BatteryAuto(dev.battery_state())
        });
    }

    // Webcam preview: synthetic animation or bounded host queue drain.
    let mut preview = state.preview.borrow_mut();
    let stats_before = preview.stats();
    if let Some(err) = stats_before.error {
        preview.stop();
        *preview = WebcamPreview::synthetic(320, 240);
        state.latest_frame.borrow_mut().take();
        drop(preview);
        set_checked(hwnd, ID_CAM_OPTIN, false);
        let msg =
            format!("Host webcam stopped/denied: {err}. Synthetic preview fallback is active; opt-in cleared.");
        set_text(
            hwnd,
            ID_CAM_LIVE,
            "Preview: synthetic fallback (host webcam error - see status)",
        );
        show_status(hwnd, Err(msg));
        invalidate_preview(hwnd, state);
    } else if let Some(frame) = preview.poll_frame() {
        let stats = preview.stats();
        *state.latest_frame.borrow_mut() = Some(frame);
        let label = if stats.source.starts_with("host:") {
            format!(
                "Host capture ACTIVE: {} | {}x{} @ {} fps | frames={} dropped={}",
                stats.source, stats.width, stats.height, stats.fps, stats.frames, stats.dropped
            )
        } else {
            format!(
                "Preview: synthetic local fallback | {}x{} | frames={} | no host camera opened",
                stats.width, stats.height, stats.frames
            )
        };
        set_text(hwnd, ID_CAM_LIVE, &label);
        invalidate_preview(hwnd, state);
    } else if stats_before.source.starts_with("host:") && !stats_before.active {
        set_text(
            hwnd,
            ID_CAM_LIVE,
            "Host capture stopped; no frames. Click Synthetic to restore fallback.",
        );
    }
}

fn handle_panel_result(hwnd: HWND, state: &PanelState, result: PanelResult) {
    match result {
        PanelResult::Status(res) => show_status(hwnd, res),
        PanelResult::Battery(res) => match res {
            Ok((batt, msg)) => {
                fill_battery_controls(hwnd, &batt);
                state.battery_prefilled.set(true);
                show_status(hwnd, Ok(msg));
            }
            Err(err) => {
                state.battery_prefilled.set(true);
                set_text(hwnd, ID_BATT_LIVE, &format!("Battery error: {err}"));
                show_status(hwnd, Err(err));
            }
        },
        PanelResult::BatteryAuto(res) => match res {
            Ok(batt) => {
                // Only seed the edit controls on the first successful query so a
                // periodic refresh never overwrites values the user is editing.
                if state.battery_prefilled.get() {
                    set_text(
                        hwnd,
                        ID_BATT_LIVE,
                        &format!("Live: {}", format_battery(&batt)),
                    );
                } else {
                    fill_battery_controls(hwnd, &batt);
                    state.battery_prefilled.set(true);
                }
            }
            Err(err) => {
                state.battery_prefilled.set(true);
                set_text(hwnd, ID_BATT_LIVE, &format!("Battery unavailable: {err}"));
            }
        },
        PanelResult::Packages(res) => match res {
            Ok((packages, msg)) => {
                list_set_items(hwnd, ID_PKG_LIST, &packages);
                set_text(
                    hwnd,
                    ID_APPS_HINT,
                    &format!(
                        "{} user package(s) listed. Double-click to launch.",
                        packages.len()
                    ),
                );
                show_status(hwnd, Ok(msg));
            }
            Err(err) => show_status(hwnd, Err(err)),
        },
        PanelResult::Cameras(res) => match res {
            Ok(devices) => {
                let items: Vec<String> = devices.iter().map(|d| d.name.clone()).collect();
                combo_set_items(hwnd, ID_CAM_DEVICE, &items, 0);
                let count = devices.len();
                *state.devices.borrow_mut() = devices;
                if count == 0 {
                    show_status(
                        hwnd,
                        Err("No host cameras enumerated (or camera access denied). Synthetic fallback remains active.".to_owned()),
                    );
                } else {
                    show_status(
                        hwnd,
                        Ok(format!(
                            "Enumerated {count} host camera(s). Check opt-in and click Start to preview locally."
                        )),
                    );
                }
            }
            Err(err) => show_status(hwnd, Err(format!("Host camera enumeration failed: {err}"))),
        },
        PanelResult::HostPreview(res) => {
            if !is_checked(hwnd, ID_CAM_OPTIN) {
                // Opt-in was cleared while the capture open was pending: release
                // the freshly opened device immediately and stay on synthetic.
                if let Ok(mut new_preview) = res {
                    new_preview.stop();
                }
                set_text(
                    hwnd,
                    ID_CAM_LIVE,
                    "Preview: synthetic (local only; no host camera opened)",
                );
                show_status(
                    hwnd,
                    Ok("Host webcam opt-in was cleared before capture started; device released and synthetic fallback restored.".to_owned()),
                );
                invalidate_preview(hwnd, state);
                return;
            }
            match res {
                Ok(new_preview) => {
                    let mut slot = state.preview.borrow_mut();
                    slot.stop();
                    *slot = new_preview;
                    state.latest_frame.borrow_mut().take();
                    let stats = slot.stats();
                    set_text(
                        hwnd,
                        ID_CAM_LIVE,
                        &format!(
                            "Host capture ACTIVE: {} | {}x{} @ {} fps | local preview only",
                            stats.source, stats.width, stats.height, stats.fps
                        ),
                    );
                    show_status(
                        hwnd,
                        Ok("Host webcam preview started (local-only; Android camera remains the guest synthetic HAL).".to_owned()),
                    );
                }
                Err(err) => {
                    show_status(
                        hwnd,
                        Err(format!(
                            "Host webcam failed: {err}. Synthetic preview remains active."
                        )),
                    );
                    set_text(
                        hwnd,
                        ID_CAM_LIVE,
                        "Preview: synthetic fallback (host webcam unavailable/denied)",
                    );
                }
            }
            invalidate_preview(hwnd, state);
        }
        PanelResult::RouteFix(res) => {
            match res {
                Ok(msg) => set_text(hwnd, ID_LAST_STATUS, &format!("OK: {msg}")),
                Err(err) => show_status(hwnd, Err(err)),
            }
            update_route_label(hwnd, state);
        }
    }
    update_device_status(hwnd, state);
    update_route_label(hwnd, state);
    update_audio_label(hwnd, state);
    update_sensor_label(hwnd, state);
}

fn handle_command(hwnd: HWND, state: &PanelState, id: usize, code: u32) {
    let is_click = code == 0; // BN_CLICKED
    match id as i32 {
        ID_PROFILE_COMBO if code == 1 => {
            // CBN_SELCHANGE
            if let Some(idx) = combo_selected(hwnd, ID_PROFILE_COMBO) {
                if let Some(p) = PROFILES.get(idx) {
                    set_text(
                        hwnd,
                        ID_RESTART_NOTE,
                        &format!(
                            "Restart required: next launch '{}' ({} MiB); current session stays {} MiB.",
                            p.label,
                            p.ram_mib,
                            state.device.summary().ram_mib
                        ),
                    );
                }
            }
        }
        ID_FULLSCREEN_BTN if is_click => {
            // SAFETY: posting a toolbar command to the main display window.
            let _ = unsafe {
                PostMessageW(
                    Some(state.main_hwnd),
                    WM_COMMAND,
                    WPARAM(CMD_FULLSCREEN),
                    LPARAM(0),
                )
            };
        }
        ID_BATT_APPLY if is_click => {
            let level = get_text(hwnd, ID_BATT_LEVEL).trim().parse::<u8>();
            let temp = get_text(hwnd, ID_BATT_TEMP).trim().parse::<i32>();
            let status_idx = combo_selected(hwnd, ID_BATT_STATUS).unwrap_or(2);
            match (level, temp) {
                (Ok(level), Ok(temp)) => {
                    let state_batt = BatteryState {
                        level,
                        charging_status: (status_idx as u8 + 1).min(5),
                        ac_powered: is_checked(hwnd, ID_BATT_AC),
                        usb_powered: is_checked(hwnd, ID_BATT_USB),
                        temperature_tenths_c: temp,
                    };
                    if let Err(err) = state_batt.validate() {
                        show_status(hwnd, Err(err.to_string()));
                        return;
                    }
                    let dev = Arc::clone(&state.device);
                    submit_job(hwnd, state, "Battery apply", move || {
                        let res = dev
                            .set_battery(&state_batt)
                            .and_then(|_| dev.battery_state())
                            .map(|b| (b, "Simulated battery state applied.".to_owned()));
                        PanelResult::Battery(res)
                    });
                }
                _ => show_status(
                    hwnd,
                    Err("Level must be 0..=100 and temperature must be an integer (tenths C).".to_owned()),
                ),
            }
        }
        ID_BATT_RESET if is_click => {
            let dev = Arc::clone(&state.device);
            submit_job(hwnd, state, "Battery reset", move || {
                let res = dev
                    .reset_battery()
                    .and_then(|_| dev.battery_state())
                    .map(|b| (b, "Battery simulation reset to guest defaults.".to_owned()));
                PanelResult::Battery(res)
            });
        }
        ID_BATT_REFRESH if is_click => {
            let dev = Arc::clone(&state.device);
            submit_job(hwnd, state, "Battery refresh", move || {
                let res = dev
                    .battery_state()
                    .map(|b| (b, "Battery state refreshed from guest.".to_owned()));
                PanelResult::Battery(res)
            });
        }
        ID_GPS_APPLY if is_click => {
            let parsed = (|| {
                let lat = parse_f64(&get_text(hwnd, ID_GPS_LAT), "latitude")?;
                let lon = parse_f64(&get_text(hwnd, ID_GPS_LON), "longitude")?;
                let acc = parse_f64(&get_text(hwnd, ID_GPS_ACC), "accuracy")?;
                let fix = simulated_fix(lat, lon, acc);
                fix.validate().map_err(|e| e.to_string())?;
                Ok::<_, String>(fix)
            })();
            match parsed {
                Ok(fix) => {
                    let dev = Arc::clone(&state.device);
                    submit_job(hwnd, state, "GPS apply", move || {
                        let res = dev.gps_apply(&fix).map(|_| {
                            format!(
                                "Simulated GPS fix applied: lat {:.6}, lon {:.6}, accuracy {:.1} m (SIMULATED).",
                                fix.latitude, fix.longitude, fix.accuracy_m
                            )
                        });
                        PanelResult::Status(res)
                    });
                }
                Err(err) => show_status(hwnd, Err(err)),
            }
        }
        ID_GPS_CLEAR if is_click => {
            let dev = Arc::clone(&state.device);
            submit_job(hwnd, state, "GPS clear", move || {
                let res = dev
                    .gps_clear()
                    .map(|_| "Simulated GPS cleared; mock provider removed and AppOps restored.".to_owned());
                PanelResult::Status(res)
            });
        }
        ID_ROUTE_BROWSE if is_click => {
            if let Some(path) = pick_file(
                hwnd,
                "Select GPS Route (CSV or GPX)",
                "GPS Routes (*.csv;*.gpx)\0*.csv;*.gpx\0CSV Files (*.csv)\0*.csv\0GPX Files (*.gpx)\0*.gpx\0All Files (*.*)\0*.*\0",
                false,
                None,
            ) {
                set_text(hwnd, ID_ROUTE_PATH, &path.to_string_lossy());
            }
        }
        ID_ROUTE_LOAD if is_click => {
            let path_text = get_text(hwnd, ID_ROUTE_PATH);
            if path_text.trim().is_empty() {
                show_status(hwnd, Err("Choose a CSV or GPX route file first.".to_owned()));
                return;
            }
            let path = PathBuf::from(path_text.trim());
            let dev = Arc::clone(&state.device);
            submit_job(hwnd, state, "Route load", move || {
                let res = dev
                    .route_load_file(&path)
                    .map(|count| format!("Route loaded: {count} waypoint(s). Press Start to play (SIMULATED)."));
                PanelResult::Status(res)
            });
        }
        ID_ROUTE_START if is_click => {
            let interval = get_text(hwnd, ID_ROUTE_INTERVAL)
                .trim()
                .parse::<u64>()
                .unwrap_or(1000);
            match state.device.route_start(interval) {
                Ok(count) => {
                    update_route_label(hwnd, state);
                    show_status(
                        hwnd,
                        Ok(format!(
                            "Route playback started (SIMULATED): {count} waypoint(s), {} ms interval.",
                            interval.clamp(20, 60_000)
                        )),
                    );
                }
                Err(err) => show_status(hwnd, Err(err)),
            }
        }
        ID_ROUTE_STOP if is_click => {
            state.device.route_stop();
            update_route_label(hwnd, state);
            show_status(hwnd, Ok("Route playback stopped (route kept loaded).".to_owned()));
        }
        ID_ROUTE_CLEAR if is_click => {
            state.device.route_clear();
            update_route_label(hwnd, state);
            show_status(hwnd, Ok("Route cleared.".to_owned()));
        }
        ID_SENSORS_APPLY if is_click => {
            let parsed = (|| {
                let accel = parse_sensor_triplet(hwnd, ID_ACCEL_X, ID_ACCEL_Y, ID_ACCEL_Z, "accel")?;
                let gyro = parse_sensor_triplet(hwnd, ID_GYRO_X, ID_GYRO_Y, ID_GYRO_Z, "gyro")?;
                let mag = parse_sensor_triplet(hwnd, ID_MAG_X, ID_MAG_Y, ID_MAG_Z, "mag")?;
                Ok::<_, String>(remu_machine_sensor_state(accel, gyro, mag))
            })();
            match parsed {
                Ok(sensor_state) => match state.device.set_sensors(sensor_state) {
                    Ok(()) => {
                        update_sensor_label(hwnd, state);
                        show_status(
                            hwnd,
                            Ok("Sensor vectors applied to live machine sensor backend.".to_owned()),
                        );
                    }
                    Err(err) => show_status(hwnd, Err(err)),
                },
                Err(err) => show_status(hwnd, Err(err)),
            }
        }
        ID_ORIENT_APPLY if is_click => {
            let idx = combo_selected(hwnd, ID_ORIENT_PRESET).unwrap_or(0);
            if let Some(preset) = OrientationPreset::ALL.get(idx).copied() {
                apply_orientation(hwnd, state, preset);
            }
        }
        ID_SENSORS_RESET if is_click => {
            apply_orientation(hwnd, state, OrientationPreset::Portrait);
            fill_sensor_controls(hwnd, state);
            let _ = ctl(hwnd, ID_ORIENT_PRESET).map(|c| {
                // SAFETY: resetting combo selection to the first preset.
                unsafe {
                    SendMessageW(c, CB_SETCURSEL, Some(WPARAM(0)), None);
                }
            });
        }
        ID_AUDIO_SET if is_click => {
            let volume = get_text(hwnd, ID_AUDIO_VOL).trim().parse::<u8>();
            match volume {
                Ok(v) => match state.device.set_volume(v) {
                    Ok(clamped) => {
                        set_text(hwnd, ID_AUDIO_VOL, &clamped.to_string());
                        update_audio_label(hwnd, state);
                        show_status(hwnd, Ok(format!("Playback volume set to {clamped}.")));
                    }
                    Err(err) => show_status(hwnd, Err(err)),
                },
                Err(_) => show_status(hwnd, Err("Volume must be an integer 0..=100.".to_owned())),
            }
        }
        ID_AUDIO_MUTE if is_click => {
            let muted = is_checked(hwnd, ID_AUDIO_MUTE);
            match state.device.set_muted(muted) {
                Ok(()) => {
                    update_audio_label(hwnd, state);
                    show_status(hwnd, Ok(format!("Playback {}.", if muted { "muted" } else { "unmuted" })));
                }
                Err(err) => show_status(hwnd, Err(err)),
            }
        }
        ID_AUDIO_MIC if is_click => {
            let enabled = is_checked(hwnd, ID_AUDIO_MIC);
            match state.device.set_microphone_enabled(enabled) {
                Ok(()) => {
                    update_audio_label(hwnd, state);
                    show_status(
                        hwnd,
                        Ok(if enabled {
                            "Microphone opt-in enabled; host capture opens only if Windows permission allows and guest capture starts.".to_owned()
                        } else {
                            "Microphone opt-in disabled; host capture is released.".to_owned()
                        }),
                    );
                }
                Err(err) => show_status(hwnd, Err(err)),
            }
        }
        ID_CAM_OPTIN if is_click => {
            if is_checked(hwnd, ID_CAM_OPTIN) {
                show_status(
                    hwnd,
                    Ok("Host webcam opt-in enabled. Enumerate, select a device and click Start (local preview only; no Android injection).".to_owned()),
                );
            } else {
                // Immediate privacy action: unchecking opt-in releases any host
                // capture and falls back to the local synthetic pattern.
                let mut preview = state.preview.borrow_mut();
                let was_host = matches!(*preview, WebcamPreview::Host(_));
                if was_host {
                    preview.stop();
                    *preview = WebcamPreview::synthetic(320, 240);
                    state.latest_frame.borrow_mut().take();
                    invalidate_preview(hwnd, state);
                    set_text(
                        hwnd,
                        ID_CAM_LIVE,
                        "Preview: synthetic (local only; no host camera opened)",
                    );
                    show_status(
                        hwnd,
                        Ok("Host webcam opt-in cleared; host capture released and synthetic fallback restored.".to_owned()),
                    );
                } else {
                    show_status(hwnd, Ok("Host webcam opt-in disabled (synthetic fallback remains active).".to_owned()));
                }
            }
        }
        ID_CAM_ENUM if is_click => {
            submit_job(hwnd, state, "Enumerate host cameras", || {
                PanelResult::Cameras(remu_control::enumerate_webcams())
            });
        }
        ID_CAM_START if is_click => {
            if !is_checked(hwnd, ID_CAM_OPTIN) {
                show_status(
                    hwnd,
                    Err("Host webcam is disabled by default. Check 'Enable host webcam (explicit opt-in)' first.".to_owned()),
                );
                return;
            }
            let devices = state.devices.borrow();
            let selected = combo_selected(hwnd, ID_CAM_DEVICE).unwrap_or(0);
            let Some(device) = devices.get(selected) else {
                show_status(
                    hwnd,
                    Err("Click 'Enumerate cameras' and select a host camera first.".to_owned()),
                );
                return;
            };
            let width = get_text(hwnd, ID_CAM_WIDTH).trim().parse::<u32>().unwrap_or(640);
            let height = get_text(hwnd, ID_CAM_HEIGHT).trim().parse::<u32>().unwrap_or(480);
            let fps = get_text(hwnd, ID_CAM_FPS).trim().parse::<u32>().unwrap_or(15);
            let config = WebcamConfig {
                device_index: device.index,
                width,
                height,
                fps,
            }
            .normalized();
            drop(devices);
            // Release any active host stream before opening the new selection.
            {
                let mut preview = state.preview.borrow_mut();
                preview.stop();
                *preview = WebcamPreview::synthetic(320, 240);
                state.latest_frame.borrow_mut().take();
            }
            invalidate_preview(hwnd, state);
            submit_job(hwnd, state, "Start host webcam", move || {
                PanelResult::HostPreview(WebcamPreview::host(config))
            });
        }
        ID_CAM_SYNTH if is_click => {
            let mut preview = state.preview.borrow_mut();
            let was_host = matches!(*preview, WebcamPreview::Host(_));
            preview.stop();
            *preview = WebcamPreview::synthetic(320, 240);
            state.latest_frame.borrow_mut().take();
            drop(preview);
            set_text(
                hwnd,
                ID_CAM_LIVE,
                "Preview: synthetic (local only; no host camera opened)",
            );
            invalidate_preview(hwnd, state);
            show_status(
                hwnd,
                Ok(if was_host {
                    "Host capture released; synthetic fallback preview active.".to_owned()
                } else {
                    "Synthetic fallback preview active.".to_owned()
                }),
            );
        }
        ID_CAM_STOP if is_click => {
            let mut preview = state.preview.borrow_mut();
            preview.stop();
            *preview = WebcamPreview::synthetic(320, 240);
            state.latest_frame.borrow_mut().take();
            drop(preview);
            set_text(
                hwnd,
                ID_CAM_LIVE,
                "Preview: synthetic (host capture stopped and released)",
            );
            invalidate_preview(hwnd, state);
            show_status(
                hwnd,
                Ok("Host webcam capture stopped and device released; synthetic fallback active.".to_owned()),
            );
        }
        ID_APK_BROWSE if is_click => {
            if let Some(path) = pick_file(
                hwnd,
                "Select APK to Install",
                "Android Packages (*.apk)\0*.apk\0All Files (*.*)\0*.*\0",
                false,
                None,
            ) {
                set_text(hwnd, ID_APK_PATH, &path.to_string_lossy());
            }
        }
        ID_APK_INSTALL if is_click => {
            let text = get_text(hwnd, ID_APK_PATH);
            let path = PathBuf::from(text.trim());
            if text.trim().is_empty() || !path.is_file() {
                show_status(hwnd, Err("Choose an existing .apk file first.".to_owned()));
                return;
            }
            let dev = Arc::clone(&state.device);
            submit_job(hwnd, state, "Install APK", move || {
                let res = dev.install_apk(&path).and_then(|msg| {
                    let packages = dev.list_packages()?;
                    Ok((packages, format!("APK installed: {msg}")))
                });
                PanelResult::Packages(res)
            });
        }
        ID_PKG_REFRESH if is_click => {
            let dev = Arc::clone(&state.device);
            submit_job(hwnd, state, "List packages", move || {
                let res = dev
                    .list_packages()
                    .map(|packages| (packages, "User packages refreshed.".to_owned()));
                PanelResult::Packages(res)
            });
        }
        ID_PKG_LAUNCH | ID_PKG_LIST if is_click || code == LBN_DBLCLK => {
            let Some(package) = list_selected_text(hwnd, ID_PKG_LIST) else {
                show_status(hwnd, Err("Select a package in the list first.".to_owned()));
                return;
            };
            let dev = Arc::clone(&state.device);
            submit_job(hwnd, state, "Launch package", move || {
                let res = dev
                    .launch_package(&package)
                    .map(|out| format!("Launched {package}: {out}"));
                PanelResult::Status(res)
            });
        }
        ID_PKG_UNINSTALL if is_click => {
            let Some(package) = list_selected_text(hwnd, ID_PKG_LIST) else {
                show_status(hwnd, Err("Select a package in the list first.".to_owned()));
                return;
            };
            let body = to_wide(&format!(
                "Uninstall package `{package}` and delete all of its app data?\nThis destructive action cannot be undone."
            ));
            let title = to_wide("REMU - Confirm Uninstall");
            // SAFETY: modal confirmation dialog owned by the panel window.
            let answer = unsafe {
                MessageBoxW(Some(hwnd), PCWSTR(body.as_ptr()), PCWSTR(title.as_ptr()), MB_YESNO | MB_ICONQUESTION)
            };
            if answer.0 != IDYES.0 {
                show_status(hwnd, Ok(format!("Uninstall cancelled for {package}.")));
                return;
            }
            let dev = Arc::clone(&state.device);
            submit_job(hwnd, state, "Uninstall package", move || {
                let res = dev.uninstall_package(&package).and_then(|_| {
                    let packages = dev.list_packages()?;
                    Ok((packages, format!("Uninstalled {package}.")))
                });
                PanelResult::Packages(res)
            });
        }
        ID_LAUNCH_COMPONENT if is_click => {
            let component = get_text(hwnd, ID_COMPONENT_EDIT);
            let dev = Arc::clone(&state.device);
            submit_job(hwnd, state, "Launch component", move || {
                let res = dev
                    .launch_component(component.trim())
                    .map(|out| format!("Launched component: {out}"));
                PanelResult::Status(res)
            });
        }
        ID_UPLOAD_BROWSE if is_click => {
            if let Some(path) = pick_file(hwnd, "Select File to Upload", "All Files (*.*)\0*.*\0", false, None) {
                set_text(hwnd, ID_UPLOAD_LOCAL, &path.to_string_lossy());
                let remote = get_text(hwnd, ID_REMOTE_EDIT);
                if remote.trim().ends_with('/') {
                    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                        set_text(hwnd, ID_REMOTE_EDIT, &format!("{}{name}", remote.trim()));
                    }
                }
            }
        }
        ID_UPLOAD_BTN if is_click => {
            let local_text = get_text(hwnd, ID_UPLOAD_LOCAL);
            let remote = get_text(hwnd, ID_REMOTE_EDIT);
            let local = PathBuf::from(local_text.trim());
            if local_text.trim().is_empty() || !local.is_file() {
                show_status(hwnd, Err("Choose an existing local file to upload.".to_owned()));
                return;
            }
            if remote.trim().is_empty() {
                show_status(hwnd, Err("Enter a remote Android path (for example /sdcard/Download/file.txt).".to_owned()));
                return;
            }
            let dev = Arc::clone(&state.device);
            submit_job(hwnd, state, "Upload file", move || {
                let res = dev
                    .push_file(&local, remote.trim())
                    .map(|msg| format!("Uploaded {}: {msg}", local.display()));
                PanelResult::Status(res)
            });
        }
        ID_DOWNLOAD_BROWSE if is_click => {
            if let Some(path) = pick_file(
                hwnd,
                "Save Android File As",
                "All Files (*.*)\0*.*\0",
                true,
                None,
            ) {
                set_text(hwnd, ID_DOWNLOAD_LOCAL, &path.to_string_lossy());
            }
        }
        ID_DOWNLOAD_BTN if is_click => {
            let remote = get_text(hwnd, ID_DOWNLOAD_REMOTE);
            let local_text = get_text(hwnd, ID_DOWNLOAD_LOCAL);
            let mut local = PathBuf::from(local_text.trim());
            if remote.trim().is_empty() {
                show_status(hwnd, Err("Enter the remote Android file path to download.".to_owned()));
                return;
            }
            if local_text.trim().is_empty() {
                let name = remote
                    .trim()
                    .rsplit('/')
                    .next()
                    .filter(|n| !n.is_empty())
                    .unwrap_or("android-download");
                local = PathBuf::from(name);
            }
            let dev = Arc::clone(&state.device);
            submit_job(hwnd, state, "Download file", move || {
                let res = dev
                    .pull_file(remote.trim(), &local)
                    .map(|msg| format!("Downloaded to {}: {msg}", local.display()));
                PanelResult::Status(res)
            });
        }
        ID_SHOT_BTN if is_click => {
            let dev = Arc::clone(&state.device);
            submit_job(hwnd, state, "Android screenshot", move || {
                let name = DeviceControl::default_screenshot_path();
                let path = PathBuf::from(&name);
                let res = dev
                    .android_screenshot(&path)
                    .map(|_| format!("Android screenshot saved: {name}"));
                PanelResult::Status(res)
            });
        }
        _ => {}
    }
}

/// Builds a sensor state from the three editable XYZ triplets.
fn remu_machine_sensor_state(accel: [f32; 3], gyro: [f32; 3], mag: [f32; 3]) -> SensorState {
    SensorState { accel, gyro, mag }
}

fn apply_orientation(hwnd: HWND, state: &PanelState, preset: OrientationPreset) {
    if state.busy.get() {
        show_status(
            hwnd,
            Err("Another device-control action is running; try orientation again.".to_owned()),
        );
        return;
    }
    match state.device.apply_orientation(preset) {
        Ok(()) => {
            update_sensor_label(hwnd, state);
            let label = preset.label();
            let degrees = preset.degrees();
            if state.device.adb().is_none() {
                show_status(
                    hwnd,
                    Ok(format!(
                        "Orientation '{label}' applied to live sensors; Android display rotation skipped (ADB disabled)."
                    )),
                );
                return;
            }
            let dev = Arc::clone(&state.device);
            submit_job(hwnd, state, "Orientation rotation", move || {
                let res = dev
                    .set_display_rotation(degrees)
                    .map(|_| format!("Orientation '{label}' applied: live sensors + Android user_rotation={degrees}"));
                PanelResult::Status(res)
            });
        }
        Err(err) => show_status(hwnd, Err(err)),
    }
}

unsafe extern "system" fn panel_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        // SAFETY: `lparam` points to CREATESTRUCTW during WM_CREATE.
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize) };
        return LRESULT(0);
    }
    // SAFETY: pointer stored during WM_CREATE remains valid until WM_DESTROY.
    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PanelState };
    if state_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &*state_ptr };
    match msg {
        WM_APP_THEME_CHANGED => {
            let palette = if wparam.0 != 0 {
                ThemePalette::dark()
            } else {
                ThemePalette::light()
            };
            state.set_palette(hwnd, palette);
            LRESULT(0)
        }
        WM_ERASEBKGND => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let mut cr = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut cr) };
            unsafe { FillRect(hdc, &cr, state.bg_brush.get()) };
            LRESULT(1)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let child = HWND(lparam.0 as *mut c_void);
            let id = unsafe { GetDlgCtrlID(child) };
            let palette = state.palette.get();
            unsafe {
                SetBkMode(hdc, TRANSPARENT);
                SetBkColor(hdc, palette.panel_bg.colorref());
                if is_section_header(id) {
                    SetTextColor(hdc, palette.accent.colorref());
                } else if is_hint_label(id) {
                    SetTextColor(hdc, palette.text_secondary.colorref());
                } else {
                    SetTextColor(hdc, palette.text_primary.colorref());
                }
            }
            LRESULT(state.bg_brush.get().0 as isize)
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let palette = state.palette.get();
            unsafe {
                SetBkColor(hdc, palette.input_bg.colorref());
                SetTextColor(hdc, palette.text_primary.colorref());
            }
            LRESULT(state.input_brush.get().0 as isize)
        }
        WM_COMMAND => {
            // WM_COMMAND packs the control id in LOWORD(wParam) and the
            // notification code (BN_CLICKED, CBN_SELCHANGE, LBN_DBLCLK, ...)
            // in HIWORD(wParam); lParam is the child window handle.
            let id = wparam.0 & 0xFFFF;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            handle_command(hwnd, state, id, code);
            LRESULT(0)
        }
        WM_APP_PANEL_DONE => {
            let result = state
                .result_slot
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
            if let Some(result) = result {
                state.busy.set(false);
                set_text(hwnd, ID_BUSY_STATUS, "Idle");
                handle_panel_result(hwnd, state, result);
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_ID => {
            panel_timer(hwnd, state);
            LRESULT(0)
        }
        WM_SIZE => {
            let packed = lparam.0 as usize;
            let cw = (packed & 0xFFFF) as i32;
            let ch = ((packed >> 16) & 0xFFFF) as i32;
            layout_panel(hwnd, state, cw, ch);
            // SAFETY: full repaint after reflow.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            // SAFETY: lparam points to a writable MINMAXINFO.
            let mmi = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            mmi.ptMinTrackSize.x = px(PANEL_CLIENT_W, state.scale);
            mmi.ptMinTrackSize.y = px(PANEL_CLIENT_H + 28, state.scale);
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: BeginPaint/EndPaint bracket the WM_PAINT handler.
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let palette = state.palette.get();
            let scale = state.scale;
            let mut cr = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut cr) };
            let cw = (cr.right - cr.left).max(0);
            let margin = px(12, scale);
            let gap = px(12, scale);
            let col_w = ((cw - 2 * margin - gap) / 2).max(px(300, scale));
            let origins = [margin, margin + col_w + gap];

            // Subtle hairline divider lines above secondary sections + vertical column divider.
            unsafe {
                let sep = CreateSolidBrush(palette.separator.colorref());
                let mid_x = origins[0] + col_w + gap / 2;
                let ch = (cr.bottom - cr.top).max(0);
                FillRect(
                    hdc,
                    &RECT {
                        left: mid_x,
                        top: margin,
                        right: mid_x + 1,
                        bottom: (ch - margin).max(margin),
                    },
                    sep,
                );
                for spec in CONTROLS {
                    if is_section_header(spec.id) && spec.y > 0 {
                        let ox = origins[spec.col as usize];
                        let dy = margin + px(spec.y - 4, scale);
                        FillRect(
                            hdc,
                            &RECT {
                                left: ox,
                                top: dy,
                                right: ox + col_w,
                                bottom: dy + 1,
                            },
                            sep,
                        );
                    }
                }
                let _ = DeleteObject(sep.into());
            }

            let rect = state.preview_rect.get();
            let pw = (rect.right - rect.left).max(0);
            let ph = (rect.bottom - rect.top).max(0);
            if pw > 0 && ph > 0 {
                // SAFETY: local GDI brush created and deleted inside WM_PAINT.
                unsafe {
                    let black = CreateSolidBrush(COLORREF(0x000E_0E10));
                    FillRect(hdc, &rect, black);
                    let _ = DeleteObject(black.into());
                }
                let frame = state.latest_frame.borrow();
                if let Some(frame) = frame.as_ref() {
                    let fw = frame.width as i32;
                    let fh = frame.height as i32;
                    if fw > 0
                        && fh > 0
                        && frame.rgb.len() == (frame.width * frame.height * 3) as usize
                    {
                        let dst =
                            crate::aspect_fit_rect(frame.width, frame.height, pw as u32, ph as u32);
                        let mut dib = vec![0u8; frame.rgb.len() / 3 * 4];
                        for (i, px) in frame.rgb.as_chunks::<3>().0.iter().enumerate() {
                            let o = i * 4;
                            dib[o] = px[2];
                            dib[o + 1] = px[1];
                            dib[o + 2] = px[0];
                        }
                        let bmi = BITMAPINFO {
                            bmiHeader: BITMAPINFOHEADER {
                                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                                biWidth: fw,
                                biHeight: -fh,
                                biPlanes: 1,
                                biBitCount: 32,
                                biCompression: BI_RGB.0,
                                ..Default::default()
                            },
                            ..Default::default()
                        };
                        // SAFETY: `dib` stays alive for the synchronous StretchDIBits call.
                        unsafe {
                            SetStretchBltMode(hdc, COLORONCOLOR);
                            StretchDIBits(
                                hdc,
                                rect.left + dst.x,
                                rect.top + dst.y,
                                dst.width,
                                dst.height,
                                0,
                                0,
                                fw,
                                fh,
                                Some(dib.as_ptr().cast::<c_void>()),
                                &bmi,
                                DIB_RGB_COLORS,
                                SRCCOPY,
                            );
                        }
                    }
                }
            }
            // SAFETY: balances BeginPaint.
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // SAFETY: closing the panel destroys it and triggers WM_DESTROY cleanup.
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: clear user data before freeing state so later messages are safe.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_ID) };
            // SAFETY: WM_DESTROY runs once on the UI thread; reclaim Box<PanelState>.
            let state = unsafe { Box::from_raw(state_ptr) };
            // Stop worker wakeups before joining the queue and dropping preview.
            state.hwnd_slot.store(0, Ordering::Release);
            state.preview.borrow_mut().stop();
            state.device.route_stop();
            let main_hwnd = state.main_hwnd;
            let raw = hwnd.0 as isize;
            // Dropping the panel state joins the bounded queue worker and
            // releases the webcam/capture resources immediately.
            drop(state);
            // SAFETY: main_hwnd is a live owner window in this process.
            let _ = unsafe {
                PostMessageW(
                    Some(main_hwnd),
                    WM_APP_PANEL_CLOSED,
                    WPARAM(raw as usize),
                    LPARAM(0),
                )
            };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32::run_with_window;
    use crate::WindowConfig;
    use remu_control::{
        orientation_state, AudioControl, DeviceControl, DeviceSummary, SensorsHandle,
    };
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, BN_CLICKED, CBN_SELCHANGE, LBN_DBLCLK, WM_GETTEXT, WM_GETTEXTLENGTH,
        WM_SETTEXT,
    };

    fn wait_for<T>(timeout: Duration, mut probe: impl FnMut() -> Option<T>) -> Option<T> {
        let start = Instant::now();
        loop {
            if let Some(value) = probe() {
                return Some(value);
            }
            if start.elapsed() >= timeout {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn find_panel() -> Option<HWND> {
        let class = to_wide("RemuControlPanelClass");
        // SAFETY: NUL-terminated class name, no window title filter.
        let hwnd = unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) }.ok()?;
        (!hwnd.0.is_null()).then_some(hwnd)
    }

    fn panel_text(hwnd: HWND, id: i32) -> String {
        let c = ctl(hwnd, id).expect("control exists");
        // SAFETY: standard messages to a live child control; buffers valid.
        let len = unsafe { SendMessageW(c, WM_GETTEXTLENGTH, None, None) }
            .0
            .max(0) as usize;
        if len > 32_768 {
            return String::new();
        }
        let mut buf = vec![0u16; len + 1];
        unsafe {
            SendMessageW(
                c,
                WM_GETTEXT,
                Some(WPARAM(buf.len())),
                Some(LPARAM(buf.as_mut_ptr() as isize)),
            );
        }
        String::from_utf16_lossy(&buf[..len])
    }

    fn panel_set_text(hwnd: HWND, id: i32, text: &str) {
        let c = ctl(hwnd, id).expect("control exists");
        let mut wide = to_wide(text);
        // SAFETY: `wide` is NUL-terminated and outlives the synchronous message.
        unsafe {
            SendMessageW(
                c,
                WM_SETTEXT,
                None,
                Some(LPARAM(wide.as_mut_ptr() as isize)),
            );
        }
    }

    fn panel_click(hwnd: HWND, id: i32) {
        // SAFETY: BN_CLICKED notification to the live panel window.
        unsafe {
            SendMessageW(hwnd, WM_COMMAND, Some(WPARAM(id as usize)), Some(LPARAM(0)));
        }
    }

    fn panel_toggle_checkbox(hwnd: HWND, id: i32, checked: bool) {
        let c = ctl(hwnd, id).expect("checkbox exists");
        let state = if checked { BST_CHECKED.0 as usize } else { 0 };
        // SAFETY: BM_SETCHECK on the live child control.
        unsafe {
            SendMessageW(c, BM_SETCHECK, Some(WPARAM(state)), None);
        }
        // SAFETY: BN_CLICKED notification with the new check state.
        unsafe {
            SendMessageW(
                hwnd,
                WM_COMMAND,
                Some(WPARAM(id as usize)),
                Some(LPARAM((BN_CLICKED as isize) << 16)),
            );
        }
    }

    #[test]
    fn native_panel_opens_controls_guest_state_and_releases_cleanly() {
        let sensors = SensorsHandle::default();
        let audio = AudioControl::new(60, false, false);
        let control = Arc::new(DeviceControl::new(
            DeviceSummary::new("Balanced (2048 MiB)", 720, 1600, 320, 2048, None),
            None,
            Some(sensors.clone()),
            Some(audio.clone()),
        ));
        let mut config = WindowConfig::new("REMU panel test", 320, 240);
        config.show_toolbar = true;
        config.device_control = Some(Arc::clone(&control));
        let display = remu_gpu::FramebufferDisplay::new(remu_gpu::DisplayPanel::default());
        let stop = Arc::new(AtomicBool::new(false));
        let route_path =
            std::env::temp_dir().join(format!("remu-panel-route-{}.csv", std::process::id()));
        std::fs::write(
            &route_path,
            "lat,lon,alt,accuracy\n37.421998,-122.084000,10.0,3.0\n37.422500,-122.085000,12.0,4.0\n",
        )
        .unwrap();

        let worker_route = route_path.clone();
        run_with_window(config, &display, Arc::clone(&stop), move |notifier| {
            let hwnd = notifier.inner.display_hwnd();
            // SAFETY: posting a toolbar command to the live display window.
            unsafe {
                PostMessageW(
                    Some(hwnd),
                    WM_COMMAND,
                    WPARAM(crate::win32::CMD_SETTINGS),
                    LPARAM(0),
                )
            }
            .unwrap();
            let panel = wait_for(Duration::from_secs(5), find_panel).expect("panel window opened");
            wait_for(Duration::from_secs(5), || ctl(panel, ID_AUDIO_SET))
                .expect("controls created");

            // Header metadata and restart label are populated from DeviceSummary.
            let header = panel_text(panel, ID_ANDROID_INFO);
            assert!(header.contains("720x1600 @ 320 DPI"));
            assert!(header.contains("RAM 2048 MiB"));
            assert!(header.contains("ADB disabled"));
            assert!(panel_text(panel, ID_PROFILE_COMBO).contains("Balanced"));
            assert!(panel_text(panel, ID_RESTART_NOTE).contains("restart"));
            assert!(
                !is_checked(panel, ID_CAM_OPTIN),
                "webcam opt-in defaults off"
            );

            // Notification codes arrive in HIWORD(wParam): selecting a profile
            // (CBN_SELCHANGE) must update the restart-required note, and merely
            // selecting a package in the list box must not trigger launch.
            let profile = ctl(panel, ID_PROFILE_COMBO).unwrap();
            let perf_idx = PROFILES.iter().position(|p| p.id == "performance").unwrap();
            // SAFETY: CB_SETCURSEL on the live profile combo box.
            unsafe {
                SendMessageW(profile, CB_SETCURSEL, Some(WPARAM(perf_idx)), None);
                SendMessageW(
                    panel,
                    WM_COMMAND,
                    Some(WPARAM(
                        (ID_PROFILE_COMBO as usize) | ((CBN_SELCHANGE as usize) << 16),
                    )),
                    Some(LPARAM(profile.0 as isize)),
                );
            }
            let note = panel_text(panel, ID_RESTART_NOTE);
            assert!(
                note.contains("Performance") && note.contains("4096 MiB"),
                "profile CBN_SELCHANGE decoded from HIWORD(wParam): {note:?}"
            );
            let pkg_list = ctl(panel, ID_PKG_LIST).unwrap();
            panel_set_text(panel, ID_LAST_STATUS, "sentinel");
            // SAFETY: LBN_SELCHANGE notification for the live list box.
            unsafe {
                SendMessageW(
                    panel,
                    WM_COMMAND,
                    Some(WPARAM(
                        (ID_PKG_LIST as usize) | ((CBN_SELCHANGE as usize) << 16),
                    )),
                    Some(LPARAM(pkg_list.0 as isize)),
                );
            }
            assert_eq!(
                panel_text(panel, ID_LAST_STATUS),
                "sentinel",
                "list box selection must not launch a package"
            );
            // SAFETY: LBN_DBLCLK notification for the live list box.
            unsafe {
                SendMessageW(
                    panel,
                    WM_COMMAND,
                    Some(WPARAM(
                        (ID_PKG_LIST as usize) | ((LBN_DBLCLK as usize) << 16),
                    )),
                    Some(LPARAM(pkg_list.0 as isize)),
                );
            }
            assert!(
                panel_text(panel, ID_LAST_STATUS).contains("Select a package in the list first."),
                "list box double-click dispatches package launch"
            );

            // Audio volume/mute/mic controls mutate the live shared AudioControl.
            panel_set_text(panel, ID_AUDIO_VOL, "55");
            panel_click(panel, ID_AUDIO_SET);
            assert_eq!(audio.volume(), 55);
            assert!(panel_text(panel, ID_AUDIO_VOL) == "55");
            panel_toggle_checkbox(panel, ID_AUDIO_MUTE, true);
            assert!(audio.is_muted());
            panel_toggle_checkbox(panel, ID_AUDIO_MUTE, false);
            assert!(!audio.is_muted());
            panel_toggle_checkbox(panel, ID_AUDIO_MIC, true);
            assert!(audio.microphone_enabled());
            let audio_label = panel_text(panel, ID_AUDIO_LIVE);
            assert!(audio_label.contains("Volume 55"));
            assert!(audio_label.contains("waiting for guest capture"));
            panel_toggle_checkbox(panel, ID_AUDIO_MIC, false);
            assert!(!audio.microphone_enabled());

            // Sensor XYZ edits and orientation presets drive the live machine backend.
            panel_set_text(panel, ID_ACCEL_X, "1.5");
            panel_set_text(panel, ID_ACCEL_Y, "-2.0");
            panel_set_text(panel, ID_ACCEL_Z, "9.5");
            panel_set_text(panel, ID_GYRO_X, "0.1");
            panel_set_text(panel, ID_GYRO_Y, "0.2");
            panel_set_text(panel, ID_GYRO_Z, "0.3");
            panel_set_text(panel, ID_MAG_X, "20");
            panel_set_text(panel, ID_MAG_Y, "-10");
            panel_set_text(panel, ID_MAG_Z, "40");
            panel_click(panel, ID_SENSORS_APPLY);
            let state = sensors.state();
            assert_eq!(state.accel, [1.5, -2.0, 9.5]);
            assert_eq!(state.gyro, [0.1, 0.2, 0.3]);
            assert_eq!(state.mag, [20.0, -10.0, 40.0]);
            assert!(panel_text(panel, ID_SENSORS_LIVE).contains("ACC 1.50,-2.00,9.50"));

            let orientation = ctl(panel, ID_ORIENT_PRESET).unwrap();
            let preset = OrientationPreset::LandscapeRight;
            let idx = OrientationPreset::ALL
                .iter()
                .position(|p| *p == preset)
                .unwrap();
            // SAFETY: CB_SETCURSEL on the live combo box.
            unsafe {
                SendMessageW(orientation, CB_SETCURSEL, Some(WPARAM(idx)), None);
            }
            panel_click(panel, ID_ORIENT_APPLY);
            assert_eq!(sensors.state(), orientation_state(preset));
            assert_eq!(control.orientation_degrees(), preset.degrees());
            panel_click(panel, ID_SENSORS_RESET);
            assert_eq!(sensors.state(), SensorState::default());
            assert_eq!(control.orientation_degrees(), 0);

            // Route load/start/stop/clear works through the bounded worker queue
            // even without ADB (no camera/adb worker deadlock, busy returns to Idle).
            panel_set_text(panel, ID_ROUTE_PATH, &worker_route.to_string_lossy());
            panel_click(panel, ID_ROUTE_LOAD);
            assert!(
                wait_for(Duration::from_secs(5), || {
                    (control.route_status().total == 2
                        && panel_text(panel, ID_BUSY_STATUS) == "Idle")
                        .then_some(())
                })
                .is_some(),
                "route load job completed"
            );
            panel_click(panel, ID_ROUTE_START);
            assert!(control.route_status().playing);
            assert!(panel_text(panel, ID_ROUTE_LIVE).contains("SIMULATED"));
            panel_click(panel, ID_ROUTE_STOP);
            assert!(!control.route_status().playing);
            panel_click(panel, ID_ROUTE_CLEAR);
            assert_eq!(control.route_status().total, 0);

            // Explicit webcam opt-in gate: Start is refused while unchecked and
            // the synthetic local fallback stays active (no host device opened).
            panel_click(panel, ID_CAM_START);
            assert!(!is_checked(panel, ID_CAM_OPTIN));
            assert!(panel_text(panel, ID_LAST_STATUS).contains("disabled by default"));
            panel_toggle_checkbox(panel, ID_CAM_OPTIN, true);
            assert!(panel_text(panel, ID_LAST_STATUS).contains("opt-in enabled"));
            panel_toggle_checkbox(panel, ID_CAM_OPTIN, false);
            assert!(panel_text(panel, ID_LAST_STATUS).contains("opt-in"));
            panel_click(panel, ID_CAM_SYNTH);
            panel_click(panel, ID_CAM_STOP);
            assert!(wait_for(Duration::from_secs(2), || {
                panel_text(panel, ID_CAM_LIVE)
                    .contains("synthetic")
                    .then_some(())
            })
            .is_some());
            assert!(panel_text(panel, ID_CAM_BLOCKER).contains("protected APEX"));

            // Resize reflows the two-column layout (control moves with wider column).
            let audio_ctl = ctl(panel, ID_AUDIO_SET).unwrap();
            let mut rect = RECT::default();
            // SAFETY: querying child position of a live control.
            unsafe {
                let _ =
                    windows::Win32::UI::WindowsAndMessaging::GetWindowRect(audio_ctl, &mut rect);
            }
            let before_x = rect.left;
            // SAFETY: WM_SIZE with a wider client reflows the layout on the UI thread.
            let layout_height = 1700isize;
            let layout_width = 2200isize;
            unsafe {
                SendMessageW(
                    panel,
                    WM_SIZE,
                    Some(WPARAM(0)),
                    Some(LPARAM((layout_height << 16) | layout_width)),
                );
            }
            let mut rect2 = RECT::default();
            unsafe {
                let _ =
                    windows::Win32::UI::WindowsAndMessaging::GetWindowRect(audio_ctl, &mut rect2);
            }
            assert!(rect2.left > before_x, "right column reflowed on resize");

            // Close panel (timers killed, worker joined, preview synthetic) then reopen.
            let old_panel_raw = panel.0 as isize;
            // SAFETY: posting close to the live panel window.
            unsafe { PostMessageW(Some(panel), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
            assert!(
                wait_for(Duration::from_secs(3), || {
                    // SAFETY: non-blocking handle state check.
                    (!unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(panel)) }
                        .as_bool())
                    .then_some(())
                })
                .is_some(),
                "panel closed"
            );
            // SAFETY: posting Settings again after the panel was destroyed.
            unsafe {
                PostMessageW(
                    Some(hwnd),
                    WM_COMMAND,
                    WPARAM(crate::win32::CMD_SETTINGS),
                    LPARAM(0),
                )
            }
            .unwrap();
            let reopened = wait_for(Duration::from_secs(5), || {
                find_panel().filter(|h| h.0 as isize != old_panel_raw)
            })
            .expect("panel reopened as a new window");
            wait_for(Duration::from_secs(5), || ctl(reopened, ID_AUDIO_SET))
                .expect("reopened panel controls created");
            assert!(!is_checked(reopened, ID_CAM_OPTIN));

            // Close main window: owned panel is destroyed and shutdown proceeds.
            // SAFETY: posting close to the live display window.
            unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
            true
        })
        .map(|ok| assert!(ok))
        .unwrap();
        let _ = std::fs::remove_file(&route_path);
        assert!(stop.load(Ordering::Acquire));
    }
}
