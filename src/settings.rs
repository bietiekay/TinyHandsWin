//! The settings window — the Windows counterpart of
//! `SettingsView.swift` / `SettingsWindow.swift`: a classic top-level
//! window with grouped native controls.
//!
//! Layout: fixed 680×500 window with seven tabs, Segoe UI text and
//! spacious rows. Each tab has a task-focused group and short help text.
//!
//! - **Pointer** tab: style combo (built-ins + custom hands,
//!   "current" marked; v0.10.0 owner-drawn rows — each row shows a
//!   24 px **hand-only** thumbnail, laser row a red dot), pointer-size
//!   trackbar (0.08…0.20, step 0.01, reference default 0.13),
//!   "Show shadow" checkbox, "Show ink button in the toolbar"
//!   checkbox (reference `showInkButton`).
//! - **Ink** tab: colour combo ("Match the pointer" + 8 fixed
//!   colours), fade combo ("Until cleared" = 0, "3 s", "6 s", "10 s").
//! - **Sound** tab: tap-sound combo (thock/click/pop/wood/boop/
//!   squeak), "Hand styles" checkbox, "Laser dot" checkbox.
//! - **Hotkeys** tab: interact-key combo (Alt/Win/Ctrl/Off),
//!   "Click through by default; hold the key to tap" checkbox (v0.9
//!   `interact_taps`, same visibility rule),
//!   and the two reassignable shortcut recorders — "Turn the pointer
//!   on or off" and "Clear the drawing" buttons capture a key chord
//!   (Ctrl/Alt/Win/Shift + letter/digit/F1–F12; Esc cancels), the app
//!   re-registers atomically (both-or-none, rollback + error line).
//! - **Toolbar** tab: a listbox of every style (pinned
//!   entries carry a "● "; v0.10.0 owner-drawn rows with the same
//!   hand-only thumbnails as the style combo); clicking an entry
//!   pins/unpins it (insert before the trailing laser, max 8, empty →
//!   defaults), plus a "Reset to defaults" button.
//! - **Hands** tab: the custom-hands listbox, "Import PNG…"
//!   (PNG open dialog → `custom_hands::add` import pipeline) and
//!   "Remove" (deletes the selected hand; the app falls back to
//!   lavender when it was the current style).
//! - **General** tab: "Start TinyHands when I log in" (HKCU Run
//!   key, reference `launchAtLogin`), the render-mode combo
//!   ("overlay" GDI+ layered window / "capture" D3D11/D2D flip swap
//!   chain — reference settings had it, the port now exposes the
//!   control too), a "Getting started…" button that re-opens the
//!   first-start wizard (reference welcome sheet), the about lines
//!   (version from `CARGO_PKG_VERSION`, MIT license, original-app
//!   reference) and a "Reset settings" button.
//!
//! Tab switching: the controls stay children of the settings window
//! (so control notifications keep reaching the window's WndProc);
//! each tab owns a list of its controls, shown/hidden when the tab
//! selection changes. The `TCN_SELCHANGE` notification is NOT
//! delivered by this display session's windowing layer (probe:
//! `src/bin/tabmode_probe.rs`) — so `poll_changes()` polls
//! `TCM_GETCURSEL` instead and re-applies the per-tab visibility on
//! change. The crate's `TCM_*` constants (0x1300 base) are the values
//! this session's comctl32 honors (same probe). Tab labels are
//! inserted with the crate 7-field `TCITEMW` (extended layout,
//! `cchTextMax = len`): this session's comctl32 reads that layout —
//! the classic 5-field struct with `cch = 0` stored no text (blank
//! labels) and with `cch > 0` crashed the control (probe:
//! `src/bin/settingsprobe3.rs`, `src/bin/settingsprobe4.rs`).
//!
//! Changes are reported live: the child controls post to the settings
//! window's WndProc, which translates them into `SettingsChange`
//! values queued for the app's `poll_changes()`. The window is
//! activated when opened (it may steal focus — the reference does the
//! same: opening settings deactivates the pointer via `exit()`).
//!
//! `InitCommonControlsEx` is called once before creating the window
//! (TrackBar). Window class is registered lazily via a `Once` guard.
//!
//! NOTE (windows-rs 0.61.3): `SS_LEFT` (the default static style, 0),
//! `TBM_GETPOS` (1028), `TBS_ENABLE` (1), `BM_GETCHECK` (240), the
//! trackbar notifications `TBH_TRACKING` (3) /
//! `TBSCHEMCHANGETRACKING` (6) and `LBN_SELCHANGE` (1) are not bound by
//! the crate — this module keeps the documented winuser.h/comctl32
//! values as local constants. For combo and listbox notifications the
//! WM_COMMAND lparam is the control's own handle (not the control
//! id), so the WndProc identifies the control by the handles
//! registered in the static child registry.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{LazyLock, Mutex, Once};

use windows::core::{BOOL, PWSTR, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, COLOR_WINDOW, COLOR_WINDOWTEXT, DrawTextW, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, FillRect, GetSysColor, GetSysColorBrush, HDC, SetTextColor, SYS_COLOR_INDEX,
};
use windows::Win32::Graphics::GdiPlus::InterpolationModeHighQualityBicubic;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, ICC_BAR_CLASSES, ICC_TAB_CLASSES, INITCOMMONCONTROLSEX,
    INITCOMMONCONTROLSEX_ICC, InitCommonControlsEx, MEASUREITEMSTRUCT, ODA_FOCUS, ODS_SELECTED,
    ODT_COMBOBOX, ODT_LISTBOX, TBM_SETPOS, TBM_SETRANGE, TBS_HORZ, TCM_GETCURSEL,
    TCM_INSERTITEMW, TCM_SETCURSEL, TAB_CONTROL_ITEM_STATE, TCIF_TEXT, TCITEMW,
};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    OPEN_FILENAME_FLAGS,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetAsyncKeyState, SetFocus, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_GROUPBOX, BS_PUSHBUTTON, CB_ADDSTRING,
    CB_GETCOUNT, CB_GETCURSEL, CB_GETDROPPEDSTATE, CB_GETITEMHEIGHT,
    CB_RESETCONTENT, CB_SETCURSEL, CBN_SELCHANGE, CBS_DROPDOWNLIST, CBS_HASSTRINGS,
    CBS_OWNERDRAWFIXED, CreateWindowExW,
    DefWindowProcW, DestroyWindow, EnumWindows, GetClassNameW, GetWindowRect, HMENU,
    HWND_TOPMOST, IsWindowVisible, LB_ADDSTRING, LB_GETCOUNT, LB_GETCURSEL,
    LB_GETTOPINDEX, LB_RESETCONTENT, LB_SETCURSEL, LB_SETTOPINDEX,
    LBS_HASSTRINGS, LBS_NOTIFY, LBS_OWNERDRAWFIXED, MB_ICONQUESTION, MB_YESNO,
    MessageBoxW, MoveWindow, RegisterClassW, SendMessageW,
    SetForegroundWindow,
    SetWindowPos, SetWindowTextW, ShowWindow,
    SW_HIDE, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SWP_DRAWFRAME, SWP_NOMOVE, SWP_NOACTIVATE, SWP_NOSIZE, WS_BORDER,
    WS_CAPTION, WS_CHILD, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL, WNDCLASSW,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_DRAWITEM, WM_KEYDOWN, WM_MEASUREITEM,
};

use crate::custom_hands;
use crate::discovery;
use crate::gdiplus::{self, Framebuffer, GdiPlus, HandImage};
use crate::hotkeys;
use crate::paths;
use crate::styles;
use crate::types::Rect;

/// One user-initiated settings change, queued for the app.
pub enum SettingsChange {
    Style(String),
    PointerSize(f32),
    ShowShadow(bool),
    /// "Show ink button in the toolbar" (reference `showInkButton`).
    ShowInkButton(bool),
    FadeSeconds(i32),
    InkChoice(String),
    /// Overlay rendering mode: "overlay" (GDI+ layered window) or
    /// "capture" (D3D11/D2D flip swap chain, live DWM background).
    RenderMode(String),
    SoundChoice(String),
    SoundHands(bool),
    SoundLaser(bool),
    InteractKey(String),
    /// "Interact taps" mode (v0.9): invert the interact key's role —
    /// a bare click passes through as a real click, holding the
    /// interact key makes the hand tap.
    InteractTaps(bool),
    /// "Tap + passthrough" (v0.9.3, only with `InteractTaps` on):
    /// an interact-key-held click passes through to the OS as well;
    /// the hand still taps (animation + sound).
    InteractTapsPassthrough(bool),
    /// "Enable toolbar" (v0.9.3, default on): the bottom toolbar is
    /// created/revealed on activation and toggled live in the app.
    ToolbarEnabled(bool),
    /// Draw-key modifier ("shift" | "ctrl" | "win" | "none").
    DrawKey(String),
    /// "Start TinyHands when I log in" (reference `launchAtLogin`).
    LaunchAtLogin(bool),
    /// A new toggle-pairing shortcut was recorded.
    ToggleShortcut(Vec<String>),
    /// A new clear-drawing shortcut was recorded.
    ClearShortcut(Vec<String>),
    /// A style was toggled in the pin listbox.
    PinToggled(String),
    /// "Reset to defaults" in the pin group.
    PinReset,
    /// A custom hand was imported (PNG + index written by the
    /// settings window; the app pins + adopts it).
    CustomHandAdded {
        id: String,
        name: String,
        ink: u32,
    },
    /// A custom hand was removed from the list.
    CustomHandRemove(String),
    /// "Reset settings" pressed (the app applies `Prefs::reset`).
    Reset,
    /// "Getting started…" pressed — the app opens the wizard.
    OpenHelp,
    /// The window was closed by the user (X button or Close).
    Close,
}

/// The rendered state of the settings window (filled from Prefs +
/// the custom-hands index).
#[derive(Debug, Clone)]
pub struct SettingsState {
    pub style_ids: Vec<String>,
    pub style_titles: Vec<String>,
    pub current_style: String,
    pub pointer_size: f32,
    pub show_shadow: bool,
    pub show_ink_button: bool,
    pub fade_seconds: i32,
    pub ink_choice: String,
    pub sound_choice: String,
    pub sound_hands: bool,
    pub sound_laser: bool,
    pub interact_key: String,
    /// "Interact taps" mode (v0.9): bare clicks pass through, a
    /// held interact key taps (see [`SettingsChange::InteractTaps`]).
    pub interact_taps: bool,
    /// "Tap + passthrough" (v0.9.3, only with interact taps on): the
    /// interact-key click also reaches the OS (see
    /// [`SettingsChange::InteractTapsPassthrough`]).
    pub interact_taps_passthrough: bool,
    /// Draw-key modifier: "shift" | "ctrl" | "win" | "none".
    pub draw_key: String,
    /// Whether the bottom toolbar is enabled at all (v0.9.3, default
    /// true; see [`SettingsChange::ToolbarEnabled`]).
    pub toolbar_enabled: bool,
    pub launch_at_login: bool,
    /// Overlay render mode: "overlay" (GDI+ layered window) or
    /// "capture" (D3D11/D2D flip swap chain, live DWM background).
    pub render_mode: String,
    /// Display string for the toggle shortcut (e.g. "Ctrl+Alt+H").
    pub toggle_label: String,
    /// Display string for the clear shortcut (e.g. "Ctrl+Alt+X").
    pub clear_label: String,
    /// Last shortcut (de)registration failure (shown in red text).
    pub shortcut_error: Option<String>,
    /// Pinned style ids (toolbar order).
    pub pinned: Vec<String>,
    /// Custom hands as (id, name) pairs, display order.
    pub custom_styles: Vec<(String, String)>,
    /// Auto-discovery errors: one user-facing line per invalid
    /// `hand_*.png` file found in the assets folder at startup
    /// (empty while the assets folder is clean).
    pub discovery_errors: Vec<String>,
}

/// The settings window (created once per app run, hidden until `open`).
pub struct Settings {
    hwnd: HWND,
    _screen: Rect,
    open: bool,
    tab: HWND,
    /// Last tab selection applied (poll_tab re-applies on change).
    last_tab: i32,
    /// Index (0–6, `poll_open_lists` order) of the combo whose
    /// dropdown list is open; -1 = none.
    open_combo: i32,
    /// Geometry of the open dropdown list (`None` while none is open).
    open_list: Option<OpenList>,
    /// Accumulated wheel delta for the open list (one step per ±120).
    wheel_acc: i32,
    /// Interact key active (drives the "while holding" row together
    /// with the tab state).
    interact_on: bool,
    /// Per-tab control lists (padded with invalid handles).
    tab_controls: [[HWND; TAB_MAX_CONTROLS]; TAB_COUNT],
    tab_counts: [i32; TAB_COUNT],
    style_combo: HWND,
    size_track: HWND,
    size_value: HWND,
    shadow_check: HWND,
    inkbtn_check: HWND,
    _pointer_group: HWND,
    _colour_static: HWND,
    ink_combo: HWND,
    fade_combo: HWND,
    draw_combo: HWND,
    _fade_static: HWND,
    _draw_static: HWND,
    _ink_group: HWND,
    sound_combo: HWND,
    hands_check: HWND,
    laser_check: HWND,
    _sound_group: HWND,
    interact_combo: HWND,
    interact_taps_check: HWND,
    /// v0.9.3: tap + passthrough checkbox (Hotkeys tab, conditional
    /// visibility like `interact_taps_check`).
    tap_passthrough_check: HWND,
    toggle_btn: HWND,
    clear_btn: HWND,
    _hotkeys_group: HWND,
    _shortcuts_section: HWND,
    login_check: HWND,
    /// v0.9.3: "Enable toolbar" checkbox (Toolbar tab).
    toolbar_enabled_check: HWND,
    /// Render-mode combo ("overlay" / "capture"); synced in
    /// `update_state` after a render-mode change.
    render_combo: HWND,
    _render_static: HWND,
    _help_btn: HWND,
    pin_list: HWND,
    _pin_reset_btn: HWND,
    _pin_hint_static: HWND,
    _toolbar_group: HWND,
    hands_list: HWND,
    hands_hint_static: HWND,
    _add_hand: HWND,
    _remove_hand: HWND,
    _hands_group: HWND,
    toggle_label_static: HWND,
    clear_label_static: HWND,
    shortcut_error_static: HWND,
    _hands_error_static: HWND,
    _discovery_errors_static: HWND,
    _about_static: HWND,
    _license_static: HWND,
    _reference_static: HWND,
    _reset_btn: HWND,
    _general_group: HWND,
}

const CLASS_NAME: &str = "TinyHandsSettings";
const WINDOW_TITLE: &str = "TinyHands — Settings";
const WIN_W: i32 = 680;
const WIN_H: i32 = 500;

/// Tab order + the Hotkeys tab index (drives the "while holding" row).
const TAB_COUNT: usize = 7;
const TAB_HOTKEYS: i32 = 3;
/// Max controls on one tab (Pointer tab); lists are padded to this.
const TAB_MAX_CONTROLS: usize = 11;

/// Tab labels (tab order).
const TAB_LABELS: [&str; TAB_COUNT] = [
    "Pointer", "Ink", "Sound", "Hotkeys", "Toolbar", "Hands", "General",
];

// Control ids (the CreateWindowExW `hmenu` parameter doubles as the
// control id for child windows).
const ID_STYLE_COMBO: u16 = 101;
const ID_SIZE_TRACK: u16 = 102;
const ID_SHADOW_CHECK: u16 = 103;
const ID_INK_COMBO: u16 = 104;
const ID_FADE_COMBO: u16 = 105;
const ID_SOUND_COMBO: u16 = 106;
const ID_HANDS_CHECK: u16 = 107;
const ID_LASER_CHECK: u16 = 108;
const ID_INTERACT_COMBO: u16 = 109;
const ID_RESET_BTN: u16 = 110;
const ID_INKBTN_CHECK: u16 = 111;
const ID_TOGGLE_BTN: u16 = 113;
const ID_CLEAR_BTN: u16 = 114;
const ID_LOGIN_CHECK: u16 = 115;
const ID_PIN_LIST: u16 = 116;
const ID_HANDS_LIST: u16 = 117;
const ID_ADD_HAND: u16 = 118;
const ID_REMOVE_HAND: u16 = 119;
const ID_PIN_RESET: u16 = 120;
const ID_RENDER_COMBO: u16 = 121;
const ID_HELP_BTN: u16 = 122;
const ID_DRAW_KEY_COMBO: u16 = 123;
const ID_INTERACT_TAPS_CHECK: u16 = 124;
const ID_TAP_PASSTHROUGH_CHECK: u16 = 125;
const ID_TOOLBAR_ENABLED_CHECK: u16 = 126;

const WM_COMMAND: u32 = 0x0111;
const WM_HSCROLL: u32 = 0x0114;

/// Row height for the owner-drawn rows of the style combo and pin
/// list (v0.10.0): 32 px leaves room for the 24 px hand-only
/// thumbnail. The style combo itself grew from 24 to 32 px to match.
const STYLE_ROW_H: u32 = 32;
/// Hand-only thumbnail size inside owner-drawn rows (rod excluded —
/// same crop as the toolbar buttons).
const STYLE_THUMB: i32 = 24;
/// winuser.h owner-draw item-action value not bound in windows-rs
/// 0.61.3 (ODA_DRAWENTIRE = 1, ODA_SELECT = 2, ODA_DRAWITEMSTATIC = 3,
/// ODA_FOCUS = 4 are the remaining documented values).
const ODA_DRAWITEMBACKGROUND: u32 = 0;

// Not bound in windows-rs 0.61.3 — documented winuser.h/comctl32 values
// (see the module note).
const SS_LEFT: u32 = 0;
/// winuser.h/commctrl.h trackbar messages not bound in windows-rs
/// 0.61.3. `TBM_GETPOS` is `WM_USER+0` — reading it with any other
/// value (1028 = `TBM_SETTIC`, a setter) silently returns garbage, so
/// the pointer size slider never reported a change (v0.11.0 UI).
const TBM_GETPOS: u32 = 1024;
const TBS_ENABLE: u32 = 1;
const TBH_TRACKING: u32 = 3;
const TBSCHEMCHANGETRACKING: u32 = 6;
const BM_GETCHECK: u32 = 240;
const LBN_SELCHANGE: u32 = 1;
/// winuser.h sys-color indices not bound in windows-rs 0.61.3
/// (COLOR_WINDOW / COLOR_WINDOWTEXT are bound in `Win32::Graphics::Gdi`).
const COLOR_HILIGHT: SYS_COLOR_INDEX = SYS_COLOR_INDEX(14);
const COLOR_HILIGHTTEXT: SYS_COLOR_INDEX = SYS_COLOR_INDEX(15);

/// All child control handles (the WndProc has no `self`; it identifies
/// combos/listboxes by handle, and reads state through these handles).
// Handles are stored as raw `isize` so the registry can live in a
// process-wide `static` (`HWND` wraps a raw pointer and is not `Send`).
struct ChildRegistry {
    style_combo: isize,
    size_track: isize,
    size_value: isize,
    shadow_check: isize,
    inkbtn_check: isize,
    ink_combo: isize,
    fade_combo: isize,
    draw_combo: isize,
    sound_combo: isize,
    hands_check: isize,
    laser_check: isize,
    interact_combo: isize,
    interact_taps_check: isize,
    tap_passthrough_check: isize,
    toggle_btn: isize,
    clear_btn: isize,
    login_check: isize,
    toolbar_enabled_check: isize,
    pin_list: isize,
    _pin_reset_btn: isize,
    hands_list: isize,
    add_hand: isize,
    _remove_hand: isize,
    render_combo: isize,
    _help_btn: isize,
    _toggle_label_static: isize,
    _clear_label_static: isize,
    _shortcut_error_static: isize,
    hands_error_static: isize,
    _reset_btn: isize,
}

/// WndProc → app: the translated settings changes.
static CHANGES: Mutex<Vec<SettingsChange>> = Mutex::new(Vec::new());
/// The live child controls (registered in `create`, cleared in `Drop`).
static REGISTRY: Mutex<Option<ChildRegistry>> = Mutex::new(None);
/// Control id → option ids (combo/listbox order), for the
/// CBN_SELCHANGE / LBN_SELCHANGE → `SettingsChange` translation.
static COMBO_OPTIONS: LazyLock<Mutex<HashMap<u16, Vec<String>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// Control id → row display titles (combo/listbox row order), for the
/// owner-drawn rows (v0.10.0). The row text is resolved from this
/// registry, NOT from `CB_GETLBTEXT` / `LB_GETTEXT`: sending that
/// message to the control while it is mid-`WM_DRAWITEM` dispatch
/// corrupts its native state and crashes the process (repro: first
/// closed-state draw of the style combo — `0xC0000005` →
/// `0xC000041D`; the same query from outside the draw dispatch works
/// fine). Populated in lockstep with the combo/listbox fills.
static ROW_TITLES: LazyLock<Mutex<HashMap<u16, Vec<String>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// Shortcut recording in flight: 0 = idle, 1 = toggle, 2 = clear.
static RECORDING: AtomicU8 = AtomicU8::new(0);
/// The last accepted shortcut labels (restores the recorder button
/// text after an Esc cancel, before the app's update_state lands).
static SHORTCUT_LABELS: Mutex<(String, String)> = Mutex::new((String::new(), String::new()));

/// Hand-only thumbnail as plain pixel data — the `Framebuffer` type
/// holds GDI handles (not `Send`), so the process-wide cache below
/// stores the decoded pixels instead and rebuilds a short-lived
/// `Framebuffer` at draw time.
#[derive(Clone)]
struct ThumbBits {
    w: i32,
    h: i32,
    /// Premultiplied `0xAARRGGBB`, row-major, row 0 = top.
    px: Vec<u32>,
}

/// Hand-only thumbnails for the owner-drawn rows of the style combo
/// and pin list (v0.10.0), keyed by style id. Filled lazily on first
/// draw (one PNG load + metrics + `STYLE_THUMB` px crop per style),
/// kept for the app's lifetime. `None` entry = laser dot or a load
/// failure (row draws text only).
static STYLE_THUMBS: LazyLock<Mutex<HashMap<String, Option<ThumbBits>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn hinstance() -> std::io::Result<HINSTANCE> {
    unsafe { GetModuleHandleW(PCWSTR(std::ptr::null())) }
        .map(|m| HINSTANCE(m.0))
        .map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("GetModuleHandleW failed: {e:?}"),
            )
        })
}

/// `InitCommonControlsEx` once per process (TrackBar needs it).
fn ensure_init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            // TrackBar (bar) + the SysTabControl32 tab class.
            dwICC: INITCOMMONCONTROLSEX_ICC(ICC_BAR_CLASSES.0 | ICC_TAB_CLASSES.0),
        };
        let _ = unsafe { InitCommonControlsEx(std::ptr::addr_of!(icc)) };
    });
}

/// Register the settings window class once per process.
fn ensure_class() -> std::io::Result<()> {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let instance = hinstance().expect("module handle for the running process");
        let class = wide(CLASS_NAME);
        let mut wc = WNDCLASSW::default();
        wc.lpfnWndProc = Some(settings_wnd_proc);
        wc.hInstance = instance;
        // The class background must be a real brush: with `NULL`
        // (the `default()`) `DefWindowProcW`'s `WM_ERASEBKGND` erases
        // nothing, so hiding one tab's controls (`SW_HIDE`) leaves the
        // previous tab's pixels behind — ghost controls bleed through
        // the newly shown tab (verified by screenshot + tabdump).
        // `COLOR_BTNFACE` is the standard dialog-face colour.
        wc.hbrBackground = unsafe { GetSysColorBrush(COLOR_BTNFACE) };
        wc.lpszClassName = PCWSTR(class.as_ptr());
        let atom = unsafe { RegisterClassW(std::ptr::addr_of!(wc)) };
        if atom == 0 {
            panic!("RegisterClassW failed for {CLASS_NAME}");
        }
    });
    Ok(())
}

/// Push one translated change into the app queue.
fn push_change(change: SettingsChange) {
    if let Ok(mut q) = CHANGES.lock() {
        q.push(change);
    }
}

fn hwin(v: isize) -> HWND {
    HWND(v as *mut core::ffi::c_void)
}

fn option_ids(id: u16) -> Option<Vec<String>> {
    COMBO_OPTIONS.lock().ok()?.get(&id).cloned()
}

fn combo_change(id: u16, value: String) -> Option<SettingsChange> {
    match id {
        ID_STYLE_COMBO => Some(SettingsChange::Style(value)),
        ID_INK_COMBO => Some(SettingsChange::InkChoice(value)),
        ID_SOUND_COMBO => Some(SettingsChange::SoundChoice(value)),
        ID_RENDER_COMBO => Some(SettingsChange::RenderMode(value)),
        ID_DRAW_KEY_COMBO => Some(SettingsChange::DrawKey(value)),
        ID_INTERACT_COMBO => Some(SettingsChange::InteractKey(value)),
        _ => None,
    }
}

/// CBN_SELCHANGE (combo) / LBN_SELCHANGE (listbox): `idx` is the
/// selected row; the control is identified by `id`.
fn push_option_change(id: u16, idx: usize) {
    let change = if id == ID_FADE_COMBO {
        // The fade combo's rows are the fixed FADE_CHOICES (not
        // registered in COMBO_OPTIONS).
        styles::FADE_CHOICES.get(idx).copied().map(SettingsChange::FadeSeconds)
    } else if id == ID_PIN_LIST {
        option_ids(id)
            .and_then(|l| l.get(idx).cloned())
            .map(SettingsChange::PinToggled)
    } else if id == ID_HANDS_LIST {
        None // selection is read on the Remove click
    } else {
        option_ids(id)
            .and_then(|l| l.get(idx).cloned())
            .and_then(|v| combo_change(id, v))
    };
    if let Some(c) = change {
        push_change(c);
    }
}

/// BN_CLICKED (checkbox): read the new state from the control and push
/// the matching change.
fn push_check_state(check: HWND, make: fn(bool) -> SettingsChange) {
    let on = unsafe { SendMessageW(check, BM_GETCHECK, None, None) }.0 != 0;
    push_change(make(on));
}

/// Set a child control's window text.
fn set_text(control: HWND, text: &str) {
    let tw = wide(text);
    let _ = unsafe { SetWindowTextW(control, PCWSTR(tw.as_ptr())) };
}

/// Begin capturing a key chord for one of the recorders. `btn` is the
/// recorder button, `hwnd` the settings window itself. (No `REGISTRY`
/// lock here: the `WM_COMMAND` dispatch that calls it already holds
/// that mutex, which is not re-entrant.)
fn begin_recording(which: u8, btn: HWND, hwnd: HWND) {
    RECORDING.store(which, Ordering::SeqCst);
    set_text(btn, "Press keys… (Esc to cancel)");
    // Move focus to the top-level window so the key chords arrive at
    // THIS window proc (a focused button would swallow them).
    // `SetFocus(None)` is a no-op here (NULL is not a valid focus
    // target), so the settings window's own handle is required.
    let _ = unsafe { SetFocus(Some(hwnd)) };
}

/// A virtual key → chord-key token, or `None` (keep recording).
fn key_token(vk: u32) -> Option<String> {
    if (0x41..=0x5A).contains(&vk) {
        return Some((vk as u8 as char).to_ascii_lowercase().to_string());
    }
    if (0x30..=0x39).contains(&vk) {
        return Some((vk as u8 as char).to_string());
    }
    if (0x70..=0x7B).contains(&vk) {
        return Some(format!("f{}", vk - 0x70 + 1));
    }
    None
}

fn modifier_held(vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) -> bool {
    // SAFETY: GetAsyncKeyState takes a virtual-key code; no memory is
    // exchanged. The high bit (0x8000) marks the key as pressed.
    (unsafe { GetAsyncKeyState(vk.0 as i32) }) as u16 & 0x8000 != 0
}

/// Restore both recorder buttons from the last accepted labels.
fn restore_recorder_buttons() {
    if let (Ok(reg), Ok(labels)) = (REGISTRY.lock(), SHORTCUT_LABELS.lock()) {
        if let Some(r) = reg.as_ref() {
            set_text(hwin(r.toggle_btn), &format!("Record: {}", labels.0));
            set_text(hwin(r.clear_btn), &format!("Record: {}", labels.1));
        }
    }
}

/// The PNG open dialog (reference "Make your own…" picker).
///
/// Uses the windows crate's typed `OPENFILENAMEW` + `GetOpenFileNameW`
/// (`Win32_UI_Controls_Dialogs`). The previous hand-rolled struct had
/// the field order wrong from offset 60 on (`flags` at 88 instead of
/// 92): comdlg32 then read a garbage `lpstrTitle` pointer (the low
/// word of the title string's address) and `GetOpenFileNameW` returned
/// 0 immediately without showing the dialog — an isolated probe with
/// that layout even crashed with a stack-buffer overrun.
fn pick_png_file(owner: HWND) -> Option<PathBuf> {
    let mut file = vec![0u16; 260];
    let filter = wide("PNG images\0*.png\0All files\0*.*\0");
    let title = wide("Choose a hand image (PNG with a transparent background)");
    let mut ofn = OPENFILENAMEW::default();
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = PCWSTR(filter.as_ptr());
    ofn.lpstrFile = PWSTR(file.as_mut_ptr());
    ofn.nMaxFile = file.len() as u32;
    ofn.lpstrTitle = PCWSTR(title.as_ptr());
    ofn.Flags = OPEN_FILENAME_FLAGS(
        OFN_FILEMUSTEXIST.0 | OFN_PATHMUSTEXIST.0 | OFN_HIDEREADONLY.0,
    );
    // SAFETY: a fully populated OPENFILENAMEW with a NUL-terminated
    // file buffer of the declared size.
    let ok = unsafe { GetOpenFileNameW(std::ptr::addr_of_mut!(ofn)) };
    if !ok.as_bool() {
        // Diagnostic: distinguish user cancel from a dialog error.
        crate::log::log(&format!(
            "pick_png_file: GetOpenFileNameW -> false (win32 error {})",
            unsafe { GetLastError().0 }
        ));
        return None; // cancelled or dialog error
    }
    let end = file.iter().position(|&c| c == 0).unwrap_or(file.len() - 1);
    Some(PathBuf::from(String::from_utf16_lossy(&file[..end])))
}

/// WndProc of the settings window: translate control notifications
/// into `SettingsChange` values; WM_CLOSE hides (the window stays
/// alive — the app may reopen it).
/// Read the pointer-size trackbar, refresh its value readout and
/// queue the size change (shared by the `WM_HSCROLL` path and the
/// legacy `WM_COMMAND` tracking path).
fn push_size_change(reg: &ChildRegistry) {
    let track = hwin(reg.size_track);
    let pos = unsafe { SendMessageW(track, TBM_GETPOS, None, None) }.0 as i32;
    if pos > 0 {
        set_text(hwin(reg.size_value), &format!("{} %", pos));
        push_change(SettingsChange::PointerSize(pos as f32 / 100.0));
    }
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    if msg == WM_CLOSE {
        push_change(SettingsChange::Close);
        let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        return LRESULT(0);
    }
    if msg == WM_KEYDOWN {
        // Shortcut recording: capture the chord (or Esc cancel).
        let recording = RECORDING.load(Ordering::SeqCst);
        if recording != 0 {
            let vk = w.0 as u32;
            if vk == VK_ESCAPE.0 as u32 {
                RECORDING.store(0, Ordering::SeqCst);
                restore_recorder_buttons();
                return LRESULT(0);
            }
            if let Some(token) = key_token(vk) {
                RECORDING.store(0, Ordering::SeqCst);
                let mut tokens: Vec<String> = Vec::new();
                if modifier_held(VK_CONTROL) {
                    tokens.push("ctrl".into());
                }
                if modifier_held(VK_MENU) {
                    tokens.push("alt".into());
                }
                if modifier_held(VK_LWIN) {
                    tokens.push("win".into());
                }
                if modifier_held(VK_SHIFT) {
                    tokens.push("shift".into());
                }
                tokens.push(token);
                // Temporary label; the app's update_state re-syncs
                // after it accepts (or rolls back) the registration.
                let label = hotkeys::display_label(&tokens);
                if let Ok(reg) = REGISTRY.lock() {
                    if let Some(r) = reg.as_ref() {
                        if recording == 1 {
                            set_text(hwin(r.toggle_btn), &format!("Record: {label}"));
                        } else {
                            set_text(hwin(r.clear_btn), &format!("Record: {label}"));
                        }
                    }
                }
                let change = if recording == 1 {
                    SettingsChange::ToggleShortcut(tokens)
                } else {
                    SettingsChange::ClearShortcut(tokens)
                };
                push_change(change);
            }
            return LRESULT(0); // swallow the key while recording
        }
        return unsafe { DefWindowProcW(hwnd, msg, w, l) };
    }
    // Owner-drawn rows of the style combo + pin list (v0.10.0): fixed
    // row height, then background + hand-only thumbnail + row text.
    if msg == WM_MEASUREITEM {
        let mi = l.0 as *mut MEASUREITEMSTRUCT;
        if !mi.is_null() {
            // SAFETY: the system owns the struct for the duration of
            // the message; we read CtlType/CtlID and write itemHeight.
            let mi = unsafe { &mut *mi };
            if (mi.CtlID == ID_STYLE_COMBO as u32 || mi.CtlID == ID_PIN_LIST as u32)
                && (mi.CtlType == ODT_COMBOBOX || mi.CtlType == ODT_LISTBOX)
            {
                mi.itemHeight = STYLE_ROW_H;
                return LRESULT(1);
            }
        }
        return unsafe { DefWindowProcW(hwnd, msg, w, l) };
    }
    if msg == WM_DRAWITEM {
        let di = l.0 as *const DRAWITEMSTRUCT;
        if !di.is_null() {
            // SAFETY: the system owns the struct for the duration of
            // the message; the handler only reads it.
            let di = unsafe { &*di };
            if (di.CtlID == ID_STYLE_COMBO as u32 && di.CtlType == ODT_COMBOBOX)
                || (di.CtlID == ID_PIN_LIST as u32 && di.CtlType == ODT_LISTBOX)
            {
                draw_style_row(di);
                return LRESULT(1);
            }
        }
        return unsafe { DefWindowProcW(hwnd, msg, w, l) };
    }
    if msg == WM_HSCROLL {
        // Trackbar notifications arrive as WM_HSCROLL (lParam = the
        // trackbar hwnd), not WM_COMMAND — without this branch the
        // pointer size slider never reports a change.
        if let Ok(reg) = REGISTRY.lock() {
            if let Some(r) = reg.as_ref() {
                if l.0 == r.size_track {
                    push_size_change(r);
                    return LRESULT(0);
                }
            }
        }
        return unsafe { DefWindowProcW(hwnd, msg, w, l) };
    }
    if msg == WM_COMMAND {
        let notif = ((w.0 >> 16) & 0xFFFF) as u32;
        // The control id is LOWORD(wparam) for standard
        // notifications (buttons, checkboxes, trackbar). The lparam
        // carries the control's own handle — which is how the
        // combo/listbox rows are identified below — and is not an id.
        let control_id = (w.0 & 0xFFFF) as u16;
        if let Ok(reg) = REGISTRY.lock() {
            if let Some(r) = reg.as_ref() {
                if notif == CBN_SELCHANGE || notif == LBN_SELCHANGE {
                    // For combo boxes and listboxes the lparam is the
                    // control's own handle, not the control id.
                    let id = if l.0 == r.style_combo {
                        ID_STYLE_COMBO
                    } else if l.0 == r.ink_combo {
                        ID_INK_COMBO
                    } else if l.0 == r.fade_combo {
                        ID_FADE_COMBO
                    } else if l.0 == r.sound_combo {
                        ID_SOUND_COMBO
                    } else if l.0 == r.interact_combo {
                        ID_INTERACT_COMBO
                    } else if l.0 == r.draw_combo {
                        ID_DRAW_KEY_COMBO
                    } else if l.0 == r.render_combo {
                        ID_RENDER_COMBO
                    } else if l.0 == r.pin_list {
                        ID_PIN_LIST
                    } else if l.0 == r.hands_list {
                        ID_HANDS_LIST
                    } else {
                        0
                    };
                    if id != 0 {
                        // Query both selection messages: CB_GETCURSEL
                        // (0x0147) is valid on combos, LB_GETCURSEL
                        // (0x0170) on listboxes — the wrong one
                        // returns -1.
                        let cb =
                            unsafe { SendMessageW(hwin(l.0), CB_GETCURSEL, None, None) }.0 as i32;
                        let lb =
                            unsafe { SendMessageW(hwin(l.0), LB_GETCURSEL, None, None) }.0 as i32;
                        let idx = cb.max(lb);
                        if id == ID_HANDS_LIST {
                            let _ = unsafe { EnableWindow(hwin(r._remove_hand), idx >= 0) };
                        }
                        if idx >= 0 {
                            push_option_change(id, idx as usize);
                        }
                    }
                } else if notif == TBH_TRACKING || notif == TBSCHEMCHANGETRACKING {
                    push_size_change(r);
                } else if notif == BN_CLICKED {
                    match control_id {
                        ID_SHADOW_CHECK => {
                            push_check_state(
                                hwin(r.shadow_check),
                                SettingsChange::ShowShadow,
                            )
                        }
                        ID_INKBTN_CHECK => {
                            push_check_state(
                                hwin(r.inkbtn_check),
                                SettingsChange::ShowInkButton,
                            )
                        }
                        ID_HANDS_CHECK => {
                            push_check_state(
                                hwin(r.hands_check),
                                SettingsChange::SoundHands,
                            )
                        }
                        ID_LASER_CHECK => {
                            push_check_state(
                                hwin(r.laser_check),
                                SettingsChange::SoundLaser,
                            )
                        }
                        ID_INTERACT_TAPS_CHECK => {
                            push_check_state(
                                hwin(r.interact_taps_check),
                                SettingsChange::InteractTaps,
                            )
                        }
                        ID_TAP_PASSTHROUGH_CHECK => {
                            push_check_state(
                                hwin(r.tap_passthrough_check),
                                SettingsChange::InteractTapsPassthrough,
                            )
                        }
                        ID_TOOLBAR_ENABLED_CHECK => {
                            push_check_state(
                                hwin(r.toolbar_enabled_check),
                                SettingsChange::ToolbarEnabled,
                            )
                        }
                        ID_LOGIN_CHECK => {
                            push_check_state(hwin(r.login_check), SettingsChange::LaunchAtLogin)
                        }
                        ID_TOGGLE_BTN => begin_recording(1, hwin(r.toggle_btn), hwnd),
                        ID_CLEAR_BTN => begin_recording(2, hwin(r.clear_btn), hwnd),
                        ID_PIN_RESET => push_change(SettingsChange::PinReset),
                        ID_HELP_BTN => push_change(SettingsChange::OpenHelp),
                        ID_ADD_HAND => {
                            if let Some(path) = pick_png_file(hwin(r.add_hand)) {
                                crate::log::log(&format!(
                                    "add hand: picker selected {}",
                                    path.display()
                                ));
                                match custom_hands::add(&path) {
                                    Ok(hand) => {
                                        set_text(
                                            hwin(r.hands_error_static),
                                            &format!("\"{}\" added.", hand.name),
                                        );
                                        push_change(SettingsChange::CustomHandAdded {
                                            id: hand.id,
                                            name: hand.name,
                                            ink: hand.ink,
                                        });
                                    }
                                    Err(e) => {
                                        set_text(hwin(r.hands_error_static), &e.to_string());
                                    }
                                }
                            }
                        }
                        ID_REMOVE_HAND => {
                            let sel = unsafe { SendMessageW(hwin(r.hands_list), LB_GETCURSEL, None, None) }
                                .0 as i32;
                            if sel >= 0 {
                                if let Some(id) = option_ids(ID_HANDS_LIST)
                                    .and_then(|l| l.get(sel as usize).cloned())
                                {
                                    push_change(SettingsChange::CustomHandRemove(id));
                                }
                            }
                        }
                        ID_RESET_BTN => {
                            let message = wide("Reset pointer, ink, sound and shortcut settings to their defaults?\n\nImported hands and the Windows sign-in setting are kept.");
                            let title = wide("Reset TinyHands settings");
                            if unsafe {
                                MessageBoxW(Some(hwnd), PCWSTR(message.as_ptr()), PCWSTR(title.as_ptr()), MB_YESNO | MB_ICONQUESTION)
                            } == windows::Win32::UI::WindowsAndMessaging::IDYES {
                                push_change(SettingsChange::Reset);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// Insert one tab item (probe-verified in this session).
///
/// This session's comctl32 reads the EXTENDED 7-field `TCITEMW`
/// layout (`mask, dwState, dwStateMask, pszText, cchTextMax, iImage,
/// lParam`) — the crate's struct. The classic 5-field struct with
/// `cch = 0` stored no text at all (labels rendered blank) and with
/// `cch > 0` crashed the control (access violation), so the crate
/// `TCITEMW` is the only working insert path (probe:
/// `src/bin/settingsprobe3.rs`, `src/bin/settingsprobe4.rs`).
fn insert_tab_item(tab: HWND, idx: u32, text: &str) {
    let mut t = wide(text);
    let item = TCITEMW {
        mask: TCIF_TEXT,
        dwState: TAB_CONTROL_ITEM_STATE(0),
        dwStateMask: TAB_CONTROL_ITEM_STATE(0),
        pszText: PWSTR(t.as_mut_ptr()),
        cchTextMax: text.len() as i32,
        iImage: 0,
        lParam: LPARAM(0),
    };
    unsafe {
        let _ = SendMessageW(
            tab,
            TCM_INSERTITEMW,
            Some(WPARAM(idx as usize)),
            Some(LPARAM(std::ptr::addr_of!(item) as isize)),
        );
    }
}

/// The tab control's current selection (0 on failure).
fn query_tab_sel(tab: HWND) -> i32 {
    let sel = unsafe { SendMessageW(tab, TCM_GETCURSEL, None, None) }.0 as i32;
    if sel < 0 {
        0
    } else {
        sel
    }
}

/// Show the controls of tab `current`, hide all the others.
/// Interact options are visible only while an interaction key is set.
fn set_tab_visibility(
    controls: &[[HWND; TAB_MAX_CONTROLS]; TAB_COUNT],
    counts: &[i32; TAB_COUNT],
    current: i32,
    interact_taps: HWND,
    tap_passthrough: HWND,
    interact_on: bool,
) {
    for (i, list) in controls.iter().enumerate() {
        let show = (i as i32) == current;
        for &h in list.iter().take(counts[i] as usize) {
            if h.is_invalid() {
                continue;
            }
            let _ = unsafe {
                ShowWindow(h, if show { SW_SHOWNOACTIVATE } else { SW_HIDE })
            };
        }
    }
    let show_kh = current == TAB_HOTKEYS && interact_on;
    for h in [interact_taps, tap_passthrough] {
        let _ = unsafe {
            ShowWindow(
                h,
                if show_kh { SW_SHOWNOACTIVATE } else { SW_HIDE },
            )
        };
    }
}

/// Scratch state for the `EnumWindows` scan inside
/// [`repair_open_combo_list`] (the scan is synchronous on the
/// settings thread; one open dropdown list is expected).
struct ComboListScan {
    left: i32,
    bottom: i32,
    found: isize,
}

/// One open dropdown list: the top-level `ComboLBox` handle, its
/// on-screen rect and item height. Tracked by
/// [`Settings::poll_open_lists`] while a combo is dropped down; the
/// app publishes the rect to the hook as the wheel-capture region and
/// the main thread scrolls the list with `LB_SETTOPINDEX`
/// ([`Settings::apply_list_wheel`]).
#[derive(Clone, Copy)]
struct OpenList {
    hwnd: isize,
    rect: Rect,
    item_h: i32,
}

/// Re-assert the real rect of an open combo dropdown list and report
/// its final geometry.
///
/// Host quirks (probes: `src/bin/combodump.rs` `resizelist`/`scrolltest`
/// and `src/bin/comboprobe.rs`): on this display session the top-level
/// `ComboLBox` popup of a `CBS_DROPDOWNLIST` is sized with the correct
/// left/top/width but a 2px height (zero rows + frame), so the user
/// sees a single sliver and cannot select; the list carries no
/// `WS_VSCROLL` and ignores `WM_MOUSEWHEEL`, and the host positions its
/// top index around the current selection — so a long dropdown (38
/// hand themes) would show a fixed ~8-row window starting at the
/// selection. The items are all present and selection works as soon as
/// the list gets a real height, so while a dropdown is open we:
///
/// - resize the list to as many rows as fit between the combo's bottom
///   and the virtual-screen bottom (never more than the item count),
///   so all — or as many as possible — items are visible at once;
///
/// The remainder of long lists is reachable with the mouse wheel: the
/// LL hook captures wheel events over the list and the main thread
/// applies `LB_SETTOPINDEX` ([`Settings::apply_list_wheel`]), and
/// [`Settings::position_open_list_top`] starts each open at the top.
/// A list that already has enough height is left untouched.
fn repair_open_combo_list(combo: HWND, screen: &Rect) -> Option<OpenList> {
    let count = unsafe { SendMessageW(combo, CB_GETCOUNT, None, None) }.0 as i32;
    if count <= 0 {
        return None;
    }
    let item_h = unsafe { SendMessageW(combo, CB_GETITEMHEIGHT, Some(WPARAM(0)), None) }.0 as i32;
    let item_h = if item_h > 0 { item_h } else { 16 };
    let mut cr = RECT::default();
    if unsafe { GetWindowRect(combo, &mut cr) }.is_err() {
        return None;
    }
    // Fit as many rows as the space below the combo allows (the 2px
    // list frame included), capped at the item count.
    let rows = ((screen.y + screen.h - cr.bottom - 2) / item_h).max(1).min(count);
    let want_h = rows * item_h + 2;
    let mut scan = ComboListScan { left: cr.left, bottom: cr.bottom, found: 0 };
    // SAFETY: `scan` lives until the synchronous `EnumWindows` returns;
    // the callback runs on this thread and only writes `found`.
    unsafe extern "system" fn list_cb(h: HWND, l: LPARAM) -> BOOL {
        let s = &mut *(l.0 as *mut ComboListScan);
        if s.found != 0 {
            return BOOL(1);
        }
        let mut buf = vec![0u16; 64];
        let n = unsafe { GetClassNameW(h, &mut buf[..]) };
        let end = (n as usize).min(buf.len());
        if String::from_utf16_lossy(&buf[..end]) != "ComboLBox" {
            return BOOL(1);
        }
        if unsafe { IsWindowVisible(h) } != BOOL(1) {
            return BOOL(1);
        }
        let mut r = RECT::default();
        if unsafe { GetWindowRect(h, &mut r) }.is_err() {
            return BOOL(1);
        }
        if r.left != s.left || r.top < s.bottom {
            return BOOL(1);
        }
        s.found = h.0 as isize;
        BOOL(0)
    }
    unsafe {
        let _ = EnumWindows(Some(list_cb), LPARAM(std::ptr::addr_of_mut!(scan) as isize));
    }
    if scan.found == 0 {
        return None;
    }
    let list = HWND(scan.found as *mut core::ffi::c_void);
    let mut lr = RECT::default();
    if unsafe { GetWindowRect(list, &mut lr) }.is_err() {
        return None;
    }
    if lr.bottom - lr.top < want_h {
        unsafe {
            let _ = MoveWindow(list, cr.left, cr.bottom, cr.right - cr.left, want_h, true);
        }
        lr.top = cr.bottom;
        lr.bottom = cr.bottom + want_h;
    }
    Some(OpenList {
        hwnd: list.0 as isize,
        rect: Rect::new(lr.left, lr.top, lr.right - lr.left, lr.bottom - lr.top),
        item_h,
    })
}

/// Create one child control (id via the `hmenu` parameter).
fn create_child(
    parent: HWND,
    class: &str,
    text: &str,
    style: WINDOW_STYLE,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: u16,
    instance: HINSTANCE,
) -> std::io::Result<HWND> {
    let cw = wide(class);
    let tw = wide(text);
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(cw.as_ptr()),
            PCWSTR(tw.as_ptr()),
            style,
            x,
            y,
            w,
            h,
            Some(parent),
            Some(HMENU(id as usize as *mut core::ffi::c_void)),
            Some(instance),
            None,
        )
    }
    .map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::Other,
            format!("CreateWindowExW ({class}) failed: {e:?}"),
        )
    })
}

/// Populate a combo (CB_ADDSTRING per title) and select by id.
fn fill_combo(combo: HWND, titles: &[String], ids: &[String], select: &str) {
    for t in titles {
        let tw = wide(t);
        unsafe {
            let _ = SendMessageW(
                combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(tw.as_ptr() as isize)),
            );
        }
    }
    if let Some(idx) = ids.iter().position(|id| id == select) {
        unsafe {
            let _ = SendMessageW(
                combo,
                CB_SETCURSEL,
                Some(WPARAM(idx)),
                None,
            );
        }
    }
}

/// Rebuild a combo from scratch (CB_RESETCONTENT + refill + select).
fn rebuild_combo(combo: HWND, titles: &[String], ids: &[String], select: &str) {
    unsafe {
        let _ = SendMessageW(combo, CB_RESETCONTENT, None, None);
    }
    fill_combo(combo, titles, ids, select);
}

// ---- Owner-drawn row rendering (v0.10.0) ---------------------------------

/// Resolve a style's asset path: built-ins + discovered hands from
/// `assets/`, custom hands from the hands dir; `None` for the laser
/// (no asset). Same resolution logic as `toolbar::hand_thumb`.
fn style_asset_path(style_id: &str) -> Option<PathBuf> {
    if let Some(name) = styles::asset_name(style_id) {
        Some(paths::asset_path(&name))
    } else if styles::is_custom(style_id) {
        Some(custom_hands::hand_path(style_id))
    } else {
        discovery::path_for(style_id)
    }
}

/// `STYLE_THUMB`×`STYLE_THUMB` hand-only thumbnail (rod excluded, same
/// crop as the toolbar buttons) for a style, or `None` for the laser /
/// on any load or measure failure.
fn thumb_for_style(style_id: &str) -> Option<ThumbBits> {
    let path = style_asset_path(style_id)?;
    let img = HandImage::load(&path).ok()?;
    let metrics = img.metrics()?;
    let fb = img.thumbnail(&metrics, STYLE_THUMB).ok()?;
    let (w, h) = fb.size();
    let mut px = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            px.push(fb.pixel(x, y));
        }
    }
    Some(ThumbBits { w, h, px })
}

/// Cached thumbnail for `style_id`; loaded on first use and kept for
/// the app's lifetime (one entry per style id, a few KB each).
fn thumb_cached(style_id: &str) -> Option<ThumbBits> {
    let mut thumbs = STYLE_THUMBS.lock().ok()?;
    if !thumbs.contains_key(style_id) {
        thumbs.insert(style_id.to_string(), thumb_for_style(style_id));
    }
    thumbs.get(style_id).and_then(|t| t.as_ref().cloned())
}

/// The row's own text (incl. the "(current)" marker and the pinned
/// "● " prefix), read from the `ROW_TITLES` registry.
///
/// v0.10.1: this previously queried the control via `CB_GETLBTEXT` /
/// `LB_GETTEXT` from inside the control's own `WM_DRAWITEM` dispatch.
/// That re-entrant send corrupted the control's native state and
/// crashed the process on the first closed-state draw of the style
/// combo (`0xC0000005` access violation → `0xC000041D` stack buffer
/// overrun; the identical query from outside the draw dispatch works
/// fine). The registry holds exactly the strings the control was
/// filled with, so the result is identical — without re-entrancy.
fn row_text(di: &DRAWITEMSTRUCT) -> String {
    ROW_TITLES
        .lock()
        .ok()
        .map(|guard| {
            guard
                .get(&(di.CtlID as u16))
                .and_then(|rows| rows.get(di.itemID as usize))
                .cloned()
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

/// The style id of an owner-drawn row (row index → `COMBO_OPTIONS` list).
fn row_style_id(di: &DRAWITEMSTRUCT) -> Option<String> {
    option_ids(di.CtlID as u16).and_then(|ids| ids.get(di.itemID as usize).cloned())
}

/// The laser-dot icon for owner-drawn rows (matches the red dot the
/// toolbar uses for the laser style).
fn draw_laser_dot(hdc: HDC, rc: RECT) {
    let Ok(g) = gdiplus::graphics_from_dc(hdc) else {
        return;
    };
    let Ok(fill) = gdiplus::create_solid_fill(styles::INK_RED) else {
        let _ = gdiplus::delete_graphics(g);
        return;
    };
    let cx = rc.left as f32 + 16.0;
    let cy = (rc.top as f32 + rc.bottom as f32) / 2.0;
    let r = 6.0;
    let _ = gdiplus::fill_ellipse(g, fill, cx - r, cy - r, 2.0 * r, 2.0 * r);
    let _ = gdiplus::delete_solid_fill(fill);
    let _ = gdiplus::delete_graphics(g);
}

/// Owner-draw one row of the style combo or pin list (v0.10.0):
/// background, hand-only thumbnail (or laser dot), then the row text.
/// Called from the settings window's WndProc on `WM_DRAWITEM`.
fn draw_style_row(di: &DRAWITEMSTRUCT) {
    let hdc = di.hDC;
    let rc = di.rcItem;
    let selected = di.itemState.0 & ODS_SELECTED.0 != 0;

    // 1) Background — covers ODA_DRAWITEMBACKGROUND (0) on its own.
    let bg = unsafe { GetSysColorBrush(if selected { COLOR_HILIGHT } else { COLOR_WINDOW }) };
    unsafe {
        FillRect(hdc, std::ptr::addr_of!(rc), bg);
    }

    // Focus-only request: keep the default focus rectangle.
    if di.itemAction.0 == ODA_FOCUS.0 || di.itemAction.0 == ODA_DRAWITEMBACKGROUND {
        return;
    }

    // 2) Thumbnail (hand-only, rod excluded) or laser dot.
    if let Some(id) = row_style_id(di) {
        if id == styles::LASER_ID {
            draw_laser_dot(hdc, rc);
        } else if let Some(tb) = thumb_cached(&id) {
            if let Ok(fb) = Framebuffer::new(tb.w, tb.h) {
                // SAFETY: `fb.bits` points at `w*h*4` writable bytes of
                // the freshly created DIB; `tb.px` holds exactly
                // `w*h` u32 values.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        tb.px.as_ptr(),
                        fb.bits() as *mut u32,
                        tb.px.len(),
                    );
                }
                if let Ok(timg) = fb.as_image() {
                    if let Ok(g) = gdiplus::graphics_from_dc(hdc) {
                        let _ = gdiplus::set_interpolation_mode(
                            g,
                            InterpolationModeHighQualityBicubic,
                        );
                        let ty = (rc.top + rc.bottom) / 2 - STYLE_THUMB / 2;
                        let _ = gdiplus::draw_image_rect_rect_i(
                            g,
                            timg,
                            rc.left + 4,
                            ty,
                            STYLE_THUMB,
                            STYLE_THUMB,
                            0,
                            0,
                            STYLE_THUMB,
                            STYLE_THUMB,
                        );
                        let _ = gdiplus::delete_graphics(g);
                    }
                    gdiplus::dispose_image(timg);
                }
                // `fb` drops here: DIB + DC are released.
            }
        }
    }

    // 3) Row text in the system (highlight-aware) colour.
    let text = row_text(di);
    if text.is_empty() {
        return;
    }
    let mut tw = wide(&text);
    unsafe {
        SetTextColor(
            hdc,
            COLORREF(GetSysColor(if selected {
                COLOR_HILIGHTTEXT
            } else {
                COLOR_WINDOWTEXT
            })),
        );
        let mut tr = rc;
        tr.left += 34;
        tr.right -= 4;
        let _ = DrawTextW(
            hdc,
            &mut tw,
            std::ptr::addr_of_mut!(tr),
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

fn interact_title(k: &str) -> String {
    match k {
        "alt" => "Alt".to_string(),
        "win" => "Win".to_string(),
        "ctrl" => "Ctrl".to_string(),
        _ => "Off".to_string(),
    }
}

fn draw_title(k: &str) -> String {
    match k {
        "shift" => "Shift".to_string(),
        "ctrl" => "Ctrl".to_string(),
        "win" => "Win".to_string(),
        _ => "Off (no drawing)".to_string(),
    }
}

fn fade_title(s: i32) -> String {
    if s == 0 {
        "Until cleared".to_string()
    } else {
        format!("{s} s")
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    #[test]
    fn draw_and_interaction_keys_route_to_separate_settings() {
        assert!(matches!(combo_change(ID_DRAW_KEY_COMBO, "shift".into()), Some(SettingsChange::DrawKey(k)) if k == "shift"));
        assert!(matches!(combo_change(ID_INTERACT_COMBO, "alt".into()), Some(SettingsChange::InteractKey(k)) if k == "alt"));
    }
}

impl Settings {
    /// Create the window + child controls from `state`. The window is
    /// hidden until `open()`.
    pub fn create(gdip: &GdiPlus, screen: Rect, state: &SettingsState) -> std::io::Result<Settings> {
        let _ = gdip; // Native controls — no GDI+ drawing needed.
        ensure_init();
        ensure_class()?;
        let instance = hinstance()?;
        let class = wide(CLASS_NAME);
        let title = wide(WINDOW_TITLE);
        let x = screen.x + (screen.w - WIN_W) / 2;
        let y = screen.y + (screen.h - WIN_H) / 2;
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_CAPTION | WS_SYSMENU,
                x,
                y,
                WIN_W,
                WIN_H,
                None,
                None,
                Some(instance),
                None,
            )
        }
        .map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("CreateWindowExW (settings) failed: {e:?}"),
            )
        })?;

        // ---- Tab control (probe-verified in this session) ----------
        // `SysTabControl32` needs WS_CHILD + WS_VISIBLE (without
        // WS_VISIBLE real clicks don't reach the control) and the
        // TCS_TABS|TCS_FOCUSONBUTTONDOWN style bits (0x1004).
        let tab = create_child(
            hwnd, "SysTabControl32", "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(0x1004),
            12, 10, 640, 36, 0, instance,
        )?;
        for (i, label) in TAB_LABELS.iter().enumerate() {
            insert_tab_item(tab, i as u32, label);
        }
        unsafe {
            let _ = SendMessageW(tab, TCM_SETCURSEL, Some(WPARAM(0)), None);
        }

        // ---- Pointer tab --------------------------------------------
        // v0.10.0: owner-drawn rows (hand-only thumbnail + text); the
        // 32 px height matches `STYLE_ROW_H` so the closed control and
        // the dropdown rows render identically.
        let style_label = create_child(
            hwnd, "Static", "Pointer style",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 82, 240, 24, 0, instance,
        )?;
        let style_combo = create_child(
            hwnd, "ComboBox", "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP
                | WINDOW_STYLE((CBS_DROPDOWNLIST | CBS_HASSTRINGS | CBS_OWNERDRAWFIXED) as u32),
            32, 108, 388, 36, ID_STYLE_COMBO, instance,
        )?;
        let size_label = create_child(
            hwnd, "Static", "Pointer size",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 168, 240, 24, 0, instance,
        )?;
        let size_track = create_child(
            hwnd, "msctls_trackbar32", "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(TBS_HORZ | TBS_ENABLE),
            32, 198, 572, 48, ID_SIZE_TRACK, instance,
        )?;
        let small_label = create_child(
            hwnd, "Static", "Small",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 248, 100, 24, 0, instance,
        )?;
        let large_label = create_child(
            hwnd, "Static", "Large",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            548, 248, 76, 24, 0, instance,
        )?;
        // v0.12.1: live value readout next to the "Pointer size"
        // label — the trackbar alone gives no numeric feedback.
        let size_value = create_child(
            hwnd, "Static", "",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            548, 168, 76, 24, 0, instance,
        )?;
        let shadow_check = create_child(
            hwnd, "Button", "Show a shadow under the hand",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
            32, 274, 572, 26, ID_SHADOW_CHECK, instance,
        )?;
        // Full-width row of its own — the label no longer truncates
        // at the window edge.
        let inkbtn_check = create_child(
            hwnd, "Button", "Show the ink colour button in the toolbar",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
            32, 316, 572, 26, ID_INKBTN_CHECK, instance,
        )?;
        let pointer_hint = create_child(
            hwnd, "Static", "The hand replaces your normal cursor while the pointer is on.",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 382, 592, 40, 0, instance,
        )?;
        let pointer_group = create_child(
            hwnd, "Button", "Appearance",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_GROUPBOX as u32),
            16, 54, 632, 394, 0, instance,
        )?;

        // ---- Ink tab --------------------------------------------------
        let colour_static = create_child(
            hwnd, "Static", "Ink colour",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 90, 160, 24, 0, instance,
        )?;
        let ink_combo = create_child(
            hwnd, "ComboBox", "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP
                | WINDOW_STYLE((CBS_DROPDOWNLIST | CBS_HASSTRINGS) as u32),
            210, 86, 320, 32, ID_INK_COMBO, instance,
        )?;
        let fade_static = create_child(
            hwnd, "Static", "Strokes remain for",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 150, 170, 24, 0, instance,
        )?;
        let fade_combo = create_child(
            hwnd, "ComboBox", "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP
                | WINDOW_STYLE((CBS_DROPDOWNLIST | CBS_HASSTRINGS) as u32),
            210, 146, 320, 32, ID_FADE_COMBO, instance,
        )?;
        let draw_static = create_child(
            hwnd, "Static", "Hold to draw",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 210, 170, 24, 0, instance,
        )?;
        let draw_combo = create_child(
            hwnd, "ComboBox", "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP
                | WINDOW_STYLE((CBS_DROPDOWNLIST | CBS_HASSTRINGS) as u32),
            210, 206, 320, 32, ID_DRAW_KEY_COMBO, instance,
        )?;
        let ink_hint = create_child(
            hwnd, "Static",
            "Hold the draw key and drag to draw. Clear strokes with your clear shortcut or from the tray menu.",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 286, 576, 56, 0, instance,
        )?;
        let ink_group = create_child(
            hwnd, "Button", "Drawing",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_GROUPBOX as u32),
            16, 54, 632, 394, 0, instance,
        )?;

        // ---- Sound tab -------------------------------------------------
        let sound_label = create_child(
            hwnd, "Static", "Tap sound",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 88, 240, 24, 0, instance,
        )?;
        let sound_combo = create_child(
            hwnd, "ComboBox", "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP
                | WINDOW_STYLE((CBS_DROPDOWNLIST | CBS_HASSTRINGS) as u32),
            32, 118, 360, 32, ID_SOUND_COMBO, instance,
        )?;
        let hands_check = create_child(
            hwnd, "Button", "Play a sound when a hand taps",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
            32, 182, 576, 26, ID_HANDS_CHECK, instance,
        )?;
        let laser_check = create_child(
            hwnd, "Button", "Play a sound when the laser dot taps",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
            32, 224, 576, 26, ID_LASER_CHECK, instance,
        )?;
        let sound_hint = create_child(
            hwnd, "Static", "These switches let you mute either pointer type independently.",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 300, 576, 40, 0, instance,
        )?;
        let sound_group = create_child(
            hwnd, "Button", "Tap feedback",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_GROUPBOX as u32),
            16, 54, 632, 394, 0, instance,
        )?;

        // ---- Hotkeys tab -----------------------------------------------
        let interact_label = create_child(
            hwnd, "Static", "Interaction key",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 82, 320, 24, 0, instance,
        )?;
        let interact_combo = create_child(
            hwnd, "ComboBox", "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP
                | WINDOW_STYLE((CBS_DROPDOWNLIST | CBS_HASSTRINGS) as u32),
            364, 78, 244, 32, ID_INTERACT_COMBO, instance,
        )?;
        let toggle_label = create_child(
            hwnd, "Static",
            "Pointer on or off",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 256, 260, 24, 0, instance,
        )?;
        let toggle_btn = create_child(
            hwnd, "Button",
            &format!("Record: {}", state.toggle_label),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            326, 252, 282, 32, ID_TOGGLE_BTN, instance,
        )?;
        let clear_label = create_child(
            hwnd, "Static",
            "Clear the drawing",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 300, 260, 24, 0, instance,
        )?;
        let clear_btn = create_child(
            hwnd, "Button",
            &format!("Record: {}", state.clear_label),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            326, 296, 282, 32, ID_CLEAR_BTN, instance,
        )?;
        let shortcut_error = create_child(
            hwnd, "Static", "",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 382, 576, 42, 0, instance,
        )?;
        let interact_taps_check = create_child(
            hwnd, "Button", "Click through by default; hold the key to tap",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
            32, 134, 576, 26, ID_INTERACT_TAPS_CHECK, instance,
        )?;
        // v0.9.3: tap + passthrough — indented under the "Invert" row,
        // same conditional visibility (interact key on + Hotkeys tab).
        let tap_passthrough_check = create_child(
            hwnd, "Button", "Also animate and sound taps on clicks that pass through",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
            52, 174, 556, 26, ID_TAP_PASSTHROUGH_CHECK, instance,
        )?;
        // v0.12.1: section label separating the click-behaviour
        // checkboxes above from the shortcut recorders below.
        let shortcuts_section = create_child(
            hwnd, "Static", "Keyboard shortcuts",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 222, 400, 24, 0, instance,
        )?;
        let hotkeys_hint = create_child(
            hwnd, "Static", "Click a shortcut button, then press its new key combination. Esc cancels.",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 340, 576, 24, 0, instance,
        )?;
        let hotkeys_group = create_child(
            hwnd, "Button", "Click behaviour and shortcuts",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_GROUPBOX as u32),
            16, 54, 632, 394, 0, instance,
        )?;

        // ---- Toolbar (pin styles) tab ---------------------------------
        // v0.10.0: owner-drawn rows (hand-only thumbnail + text;
        // pinned rows keep the "● " prefix from `pin_titles`).
        let pin_label = create_child(
            hwnd, "Static", "Choose up to eight styles",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 82, 360, 24, 0, instance,
        )?;
        let pin_list = create_child(
            hwnd, "ListBox", "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | WS_BORDER
                | WINDOW_STYLE((LBS_NOTIFY | LBS_HASSTRINGS | LBS_OWNERDRAWFIXED) as u32),
            32, 112, 384, 220, ID_PIN_LIST, instance,
        )?;
        let pin_reset_btn = create_child(
            hwnd, "Button", "Reset to defaults",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            438, 112, 186, 32, ID_PIN_RESET, instance,
        )?;
        let pin_hint = create_child(
            hwnd, "Static",
            "Click a style to pin it. Click it again to remove it. A dot marks pinned styles.",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 344, 592, 44, 0, instance,
        )?;
        // v0.9.3: master switch for the toolbar (default on).
        let toolbar_enabled_check = create_child(
            hwnd, "Button", "Show the toolbar",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
            32, 404, 384, 26, ID_TOOLBAR_ENABLED_CHECK, instance,
        )?;
        let toolbar_group = create_child(
            hwnd, "Button", "Toolbar styles",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_GROUPBOX as u32),
            16, 54, 632, 394, 0, instance,
        )?;

        // ---- Hands (custom) tab ---------------------------------------
        let hands_label = create_child(
            hwnd, "Static", "Imported hands",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 82, 360, 24, 0, instance,
        )?;
        let hands_list = create_child(
            hwnd, "ListBox", "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | WS_BORDER
                | WINDOW_STYLE((LBS_NOTIFY | LBS_HASSTRINGS) as u32),
            32, 112, 384, 194, ID_HANDS_LIST, instance,
        )?;
        let add_hand = create_child(
            hwnd, "Button", "Import PNG…",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            438, 112, 186, 32, ID_ADD_HAND, instance,
        )?;
        let remove_hand = create_child(
            hwnd, "Button", "Remove",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            438, 156, 186, 32, ID_REMOVE_HAND, instance,
        )?;
        let hands_hint = create_child(
            hwnd, "Static",
            if state.custom_styles.is_empty() {
                "No custom hands yet. Import a PNG to add one."
            } else {
                "Select a hand in the list to remove it."
            },
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 318, 592, 24, 0, instance,
        )?;
        let hands_error = create_child(
            hwnd, "Static",
            "Use a transparent PNG of one upright hand, with the finger at the top and wrist at the bottom.",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 350, 592, 40, 0, instance,
        )?;
        // Auto-discovery errors: one line per invalid `hand_*.png` in
        // the assets folder (populated in "Populate from state" below;
        // empty text while the assets folder is clean).
        let discovery_errors = create_child(
            hwnd, "Static",
            "",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 396, 592, 42, 0, instance,
        )?;
        let hands_group = create_child(
            hwnd, "Button", "Custom hands",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_GROUPBOX as u32),
            16, 54, 632, 394, 0, instance,
        )?;

        // ---- General / About tab --------------------------------------
        // Version comes from `version` in Cargo.toml via the compile-time
        // `CARGO_PKG_VERSION` — single source of truth, no hardcoded copy.
        let about_title =
            format!("TinyHands for Windows — v{}", env!("CARGO_PKG_VERSION"));
        let login_check = create_child(
            hwnd, "Button", "Start TinyHands when I sign in to Windows",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
            32, 82, 576, 26, ID_LOGIN_CHECK, instance,
        )?;
        let render_static = create_child(
            hwnd, "Static", "Rendering mode",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 142, 166, 24, 0, instance,
        )?;
        let render_combo = create_child(
            hwnd, "ComboBox", "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP
                | WINDOW_STYLE((CBS_DROPDOWNLIST | CBS_HASSTRINGS) as u32),
            210, 138, 320, 32, ID_RENDER_COMBO, instance,
        )?;
        let render_hint = create_child(
            hwnd, "Static", "Overlay is the standard mode. Live capture displays the desktop behind the pointer.",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 184, 576, 48, 0, instance,
        )?;
        let help_btn = create_child(
            hwnd, "Button", "Open getting started guide…",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            32, 246, 260, 32, ID_HELP_BTN, instance,
        )?;
        let about_static = create_child(
            hwnd, "Static", &about_title,
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 302, 576, 24, 0, instance,
        )?;
        let license_static = create_child(
            hwnd, "Static", "MIT licence · See LICENSE for details",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 330, 576, 24, 0, instance,
        )?;
        let reference_static = create_child(
            hwnd, "Static",
            "Based on TinyHand for macOS by Kamran Ahmed (github.com/nilbuild/tinyhand)",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT),
            32, 356, 592, 24, 0, instance,
        )?;
        let reset_btn = create_child(
            hwnd, "Button", "Reset settings",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            32, 398, 200, 32, ID_RESET_BTN, instance,
        )?;
        let general_group = create_child(
            hwnd, "Button", "General",
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_GROUPBOX as u32),
            16, 54, 632, 394, 0, instance,
        )?;

        // ---- Populate from state -------------------------------------
        unsafe {
            let range = (((styles::POINTER_SIZE_MIN * 100.0).round() as i32)
                | (((styles::POINTER_SIZE_MAX * 100.0).round() as i32) << 16)) as isize;
            let _ = SendMessageW(
                size_track,
                TBM_SETRANGE,
                Some(WPARAM(1)),
                Some(LPARAM(range)),
            );
            let _ = SendMessageW(
                size_track,
                TBM_SETPOS,
                Some(WPARAM(1)),
                Some(LPARAM((state.pointer_size * 100.0).round() as isize)),
            );
            set_text(
                size_value,
                &format!("{} %", (state.pointer_size * 100.0).round() as i32),
            );
            let _ = SendMessageW(
                shadow_check,
                BM_SETCHECK,
                Some(WPARAM(if state.show_shadow { 1 } else { 0 })),
                None,
            );
            let _ = SendMessageW(
                inkbtn_check,
                BM_SETCHECK,
                Some(WPARAM(if state.show_ink_button { 1 } else { 0 })),
                None,
            );
            let _ = SendMessageW(
                hands_check,
                BM_SETCHECK,
                Some(WPARAM(if state.sound_hands { 1 } else { 0 })),
                None,
            );
            let _ = SendMessageW(
                laser_check,
                BM_SETCHECK,
                Some(WPARAM(if state.sound_laser { 1 } else { 0 })),
                None,
            );
            let _ = SendMessageW(
                interact_taps_check,
                BM_SETCHECK,
                Some(WPARAM(if state.interact_taps { 1 } else { 0 })),
                None,
            );
            let _ = SendMessageW(
                login_check,
                BM_SETCHECK,
                Some(WPARAM(if state.launch_at_login { 1 } else { 0 })),
                None,
            );
        }
        let render_titles = vec![
            "Overlay window".to_string(),
            "Live capture".to_string(),
        ];
        let render_ids = vec!["overlay".to_string(), "capture".to_string()];
        // The render-mode rows are the fixed overlay/capture ids. The
        // combo was never populated before this rework (empty
        // dropdown) — fill it like the other combos.
        fill_combo(render_combo, &render_titles, &render_ids, &state.render_mode);
        let interact_on = state.interact_key != "off";
        let none = HWND(std::ptr::null_mut());
        // Per-tab control lists (padded with invalid handles) — the
        // tab switch shows one list, hides the others.
        let tab_controls: [[HWND; TAB_MAX_CONTROLS]; TAB_COUNT] = [
            [style_label, style_combo, size_label, size_track, size_value,
             shadow_check, inkbtn_check, pointer_hint, pointer_group,
             small_label, large_label],
            [colour_static, ink_combo, fade_static, fade_combo,
             draw_static, draw_combo, ink_hint, ink_group, none, none, none],
            [sound_label, sound_combo, hands_check, laser_check, sound_hint,
             sound_group, none, none, none, none, none],
            [interact_label, interact_combo, toggle_label, toggle_btn,
             clear_label, clear_btn, shortcut_error, hotkeys_hint,
             hotkeys_group, shortcuts_section, none],
            [pin_label, pin_list, pin_reset_btn, pin_hint, toolbar_group,
             toolbar_enabled_check, none, none, none, none, none],
            [hands_label, hands_list, add_hand, remove_hand, hands_hint,
             hands_error, hands_group, discovery_errors, none, none, none],
            [login_check, render_static, render_combo, render_hint, help_btn,
             about_static, license_static, reference_static, reset_btn,
             general_group, none],
        ];
        let tab_counts: [i32; TAB_COUNT] = [11, 8, 6, 10, 6, 8, 10];
        crate::ui_font::apply_to_children(hwnd);
        let _ = unsafe { EnableWindow(tap_passthrough_check, state.interact_taps) };
        let _ = unsafe { EnableWindow(remove_hand, false) };
        set_tab_visibility(
            &tab_controls,
            &tab_counts,
            0,
            interact_taps_check,
            tap_passthrough_check,
            interact_on,
        );
        // Register the style id lists + row display titles before the
        // first fill, so the owner-drawn rows (v0.10.0) can resolve
        // their style id and text on the very first paint — before
        // `update_state` re-registers them.
        let style_titles = style_titles_with_marker(state);
        let pin_rows = pin_titles(state);
        if let Ok(mut m) = COMBO_OPTIONS.lock() {
            m.insert(ID_STYLE_COMBO, state.style_ids.clone());
            m.insert(ID_PIN_LIST, style_ids_of(state));
        }
        if let Ok(mut m) = ROW_TITLES.lock() {
            m.insert(ID_STYLE_COMBO, style_titles.clone());
            m.insert(ID_PIN_LIST, pin_rows.clone());
        }
        fill_combo(style_combo, &style_titles, &state.style_ids, &state.current_style);
        let ink_ids = std::iter::once(styles::INK_MATCH.to_string())
            .chain(styles::INK_FIXED.iter().map(|(id, _, _)| id.to_string()))
            .collect::<Vec<_>>();
        let ink_titles = std::iter::once("Match the pointer".to_string())
            .chain(styles::INK_FIXED.iter().map(|(_, t, _)| t.to_string()))
            .collect::<Vec<_>>();
        fill_combo(ink_combo, &ink_titles, &ink_ids, &state.ink_choice);
        let fade_ids: Vec<String> =
            styles::FADE_CHOICES.iter().map(|s| s.to_string()).collect();
        let fade_titles: Vec<String> =
            styles::FADE_CHOICES.iter().map(|s| fade_title(*s)).collect();
        fill_combo(fade_combo, &fade_titles, &fade_ids, &state.fade_seconds.to_string());
        let draw_ids: Vec<String> =
            styles::DRAW_CHOICES.iter().map(|k| k.to_string()).collect();
        let draw_titles: Vec<String> =
            styles::DRAW_CHOICES.iter().map(|k| draw_title(k)).collect();
        fill_combo(draw_combo, &draw_titles, &draw_ids, &state.draw_key);
        let sound_ids: Vec<String> =
            styles::SOUND_CHOICES.iter().map(|s| s.to_string()).collect();
        let sound_titles: Vec<String> =
            styles::SOUND_CHOICES.iter().map(|s| s.to_string()).collect();
        fill_combo(sound_combo, &sound_titles, &sound_ids, &state.sound_choice);
        let interact_ids: Vec<String> =
            styles::INTERACT_CHOICES.iter().map(|k| k.to_string()).collect();
        let interact_titles: Vec<String> =
            styles::INTERACT_CHOICES.iter().map(|k| interact_title(k)).collect();
        fill_combo(interact_combo, &interact_titles, &interact_ids, &state.interact_key);
        rebuild_listbox(pin_list, &pin_rows, &style_ids_of(state));
        rebuild_listbox(hands_list, &state.custom_styles.iter().map(|(_, n)| n.clone()).collect::<Vec<_>>(), &state.custom_styles.iter().map(|(i, _)| i.clone()).collect::<Vec<_>>());

        // ---- Register for the WndProc ---------------------------------
        if let Ok(mut m) = COMBO_OPTIONS.lock() {
            m.insert(ID_STYLE_COMBO, state.style_ids.clone());
            m.insert(ID_INK_COMBO, ink_ids);
            m.insert(ID_DRAW_KEY_COMBO, draw_ids);
            m.insert(ID_SOUND_COMBO, sound_ids);
            m.insert(ID_INTERACT_COMBO, interact_ids);
            // Fixed render-mode options ("overlay" / "capture" — see
            // `App::set_render_mode` + `Prefs::validate`).
            m.insert(
                ID_RENDER_COMBO,
                vec!["overlay".to_string(), "capture".to_string()],
            );
            m.insert(
                ID_PIN_LIST,
                style_ids_of(state),
            );
            m.insert(
                ID_HANDS_LIST,
                state.custom_styles.iter().map(|(i, _)| i.clone()).collect(),
            );
        }
        if let Ok(mut m) = ROW_TITLES.lock() {
            m.insert(ID_STYLE_COMBO, style_titles.clone());
            m.insert(ID_PIN_LIST, pin_rows.clone());
        }
        *SHORTCUT_LABELS.lock().expect("SHORTCUT_LABELS poisoned") =
            (state.toggle_label.clone(), state.clear_label.clone());
        if let Some(err) = &state.shortcut_error {
            set_text(shortcut_error, err);
        }
        // Auto-discovery errors (invalid `hand_*.png` files in the
        // assets folder at startup), one per line; the static stays
        // empty while the assets folder is clean.
        if !state.discovery_errors.is_empty() {
            let mut lines = state.discovery_errors.iter().take(3).cloned().collect::<Vec<_>>();
            if state.discovery_errors.len() > 3 {
                lines.push(format!("... ({} more)", state.discovery_errors.len() - 3));
            }
            set_text(discovery_errors, &lines.join("\n"));
        }
        if let Ok(mut reg) = REGISTRY.lock() {
            *reg = Some(ChildRegistry {
                style_combo: style_combo.0 as isize,
                size_track: size_track.0 as isize,
                size_value: size_value.0 as isize,
                shadow_check: shadow_check.0 as isize,
                inkbtn_check: inkbtn_check.0 as isize,
                ink_combo: ink_combo.0 as isize,
                fade_combo: fade_combo.0 as isize,
                draw_combo: draw_combo.0 as isize,
                sound_combo: sound_combo.0 as isize,
                hands_check: hands_check.0 as isize,
                laser_check: laser_check.0 as isize,
                interact_combo: interact_combo.0 as isize,
                interact_taps_check: interact_taps_check.0 as isize,
                tap_passthrough_check: tap_passthrough_check.0 as isize,
                toggle_btn: toggle_btn.0 as isize,
                clear_btn: clear_btn.0 as isize,
                login_check: login_check.0 as isize,
                toolbar_enabled_check: toolbar_enabled_check.0 as isize,
                pin_list: pin_list.0 as isize,
                _pin_reset_btn: pin_reset_btn.0 as isize,
                hands_list: hands_list.0 as isize,
                add_hand: add_hand.0 as isize,
                _remove_hand: remove_hand.0 as isize,
                render_combo: render_combo.0 as isize,
                _help_btn: help_btn.0 as isize,
                _toggle_label_static: toggle_label.0 as isize,
                _clear_label_static: clear_label.0 as isize,
                _shortcut_error_static: shortcut_error.0 as isize,
                hands_error_static: hands_error.0 as isize,
                _reset_btn: reset_btn.0 as isize,
            });
        }

        Ok(Settings {
            hwnd,
            _screen: screen,
            open: false,
            tab,
            last_tab: 0,
            open_combo: -1,
            open_list: None,
            wheel_acc: 0,
            interact_on,
            tab_controls,
            tab_counts,
            style_combo,
            size_track,
            size_value,
            shadow_check,
            inkbtn_check,
            _pointer_group: pointer_group,
            _colour_static: colour_static,
            ink_combo,
            fade_combo,
            draw_combo,
            _fade_static: fade_static,
            _draw_static: draw_static,
            _ink_group: ink_group,
            sound_combo,
            hands_check,
            laser_check,
            _sound_group: sound_group,
            interact_combo,
            interact_taps_check,
            tap_passthrough_check,
            toggle_btn,
            clear_btn,
            _hotkeys_group: hotkeys_group,
            _shortcuts_section: shortcuts_section,
            login_check,
            toolbar_enabled_check,
            render_combo,
            _render_static: render_static,
            _help_btn: help_btn,
            pin_list,
            _pin_reset_btn: pin_reset_btn,
            _pin_hint_static: pin_hint,
            _toolbar_group: toolbar_group,
            hands_list,
            hands_hint_static: hands_hint,
            _add_hand: add_hand,
            _remove_hand: remove_hand,
            _hands_group: hands_group,
            toggle_label_static: toggle_label,
            clear_label_static: clear_label,
            shortcut_error_static: shortcut_error,
            _hands_error_static: hands_error,
            _discovery_errors_static: discovery_errors,
            _about_static: about_static,
            _license_static: license_static,
            _reference_static: reference_static,
            _reset_btn: reset_btn,
            _general_group: general_group,
        })
    }

    /// Refresh the control values from a new state (style/ink/etc.
    /// changed in the toolbar, via a settings change, or by the
    /// custom-hands list).
    pub fn update_state(&mut self, state: &SettingsState) {
        unsafe {
            // Style combo rebuilds: custom hands appear/disappear.
            let style_titles = style_titles_with_marker(state);
            rebuild_combo(
                self.style_combo,
                &style_titles,
                &state.style_ids,
                &state.current_style,
            );
            if let Ok(mut m) = COMBO_OPTIONS.lock() {
                m.insert(ID_STYLE_COMBO, state.style_ids.clone());
            }
            if let Ok(mut m) = ROW_TITLES.lock() {
                m.insert(ID_STYLE_COMBO, style_titles);
            }
            let _ = SendMessageW(
                self.size_track,
                TBM_SETPOS,
                Some(WPARAM(1)),
                Some(LPARAM((state.pointer_size * 100.0).round() as isize)),
            );
            set_text(
                self.size_value,
                &format!("{} %", (state.pointer_size * 100.0).round() as i32),
            );
            let _ = SendMessageW(
                self.shadow_check,
                BM_SETCHECK,
                Some(WPARAM(if state.show_shadow { 1 } else { 0 })),
                None,
            );
            let _ = SendMessageW(
                self.inkbtn_check,
                BM_SETCHECK,
                Some(WPARAM(if state.show_ink_button { 1 } else { 0 })),
                None,
            );
            let _ = SendMessageW(
                self.hands_check,
                BM_SETCHECK,
                Some(WPARAM(if state.sound_hands { 1 } else { 0 })),
                None,
            );
            let _ = SendMessageW(
                self.laser_check,
                BM_SETCHECK,
                Some(WPARAM(if state.sound_laser { 1 } else { 0 })),
                None,
            );
            let _ = SendMessageW(
                self.interact_taps_check,
                BM_SETCHECK,
                Some(WPARAM(if state.interact_taps { 1 } else { 0 })),
                None,
            );
            let _ = SendMessageW(
                self.tap_passthrough_check,
                BM_SETCHECK,
                Some(WPARAM(if state.interact_taps_passthrough { 1 } else { 0 })),
                None,
            );
            let _ = EnableWindow(self.tap_passthrough_check, state.interact_taps);
            // "Invert" + "Tap + passthrough" rows:
            // only while the interact key is active AND the Hotkeys
            // tab is the visible one (all are meaningless without an
            // interact key).
            self.interact_on = state.interact_key != "off";
            let show_kh =
                self.interact_on && query_tab_sel(self.tab) == TAB_HOTKEYS;
            for h in [
                self.interact_taps_check,
                self.tap_passthrough_check,
            ] {
                let _ = ShowWindow(
                    h,
                    if show_kh {
                        SW_SHOWNOACTIVATE
                    } else {
                        SW_HIDE
                    },
                );
            }
            let _ = SendMessageW(
                self.toolbar_enabled_check,
                BM_SETCHECK,
                Some(WPARAM(if state.toolbar_enabled { 1 } else { 0 })),
                None,
            );
            let _ = SendMessageW(
                self.login_check,
                BM_SETCHECK,
                Some(WPARAM(if state.launch_at_login { 1 } else { 0 })),
                None,
            );
            if state.ink_choice == styles::INK_MATCH {
                let _ = SendMessageW(
                    self.ink_combo,
                    CB_SETCURSEL,
                    Some(WPARAM(0)),
                    None,
                );
            } else if let Some(i) = styles::INK_FIXED
                .iter()
                .position(|(id, _, _)| *id == state.ink_choice)
            {
                let _ = SendMessageW(
                    self.ink_combo,
                    CB_SETCURSEL,
                    Some(WPARAM(i + 1)),
                    None,
                );
            }
            if let Some(idx) =
                styles::FADE_CHOICES.iter().position(|s| *s == state.fade_seconds)
            {
                let _ = SendMessageW(
                    self.fade_combo,
                    CB_SETCURSEL,
                    Some(WPARAM(idx)),
                    None,
                );
            }
            if let Some(idx) = styles::SOUND_CHOICES
                .iter()
                .position(|s| *s == state.sound_choice)
            {
                let _ = SendMessageW(
                    self.sound_combo,
                    CB_SETCURSEL,
                    Some(WPARAM(idx)),
                    None,
                );
            }
            if let Some(idx) = styles::INTERACT_CHOICES
                .iter()
                .position(|k| *k == state.interact_key)
            {
                let _ = SendMessageW(
                    self.interact_combo,
                    CB_SETCURSEL,
                    Some(WPARAM(idx)),
                    None,
                );
            }
            if let Some(idx) =
                styles::DRAW_CHOICES.iter().position(|k| *k == state.draw_key)
            {
                let _ = SendMessageW(
                    self.draw_combo,
                    CB_SETCURSEL,
                    Some(WPARAM(idx)),
                    None,
                );
            }
            // Render-mode combo: fixed two rows, no rebuild needed.
            let _ = SendMessageW(
                self.render_combo,
                CB_SETCURSEL,
                Some(WPARAM(if state.render_mode == "capture" { 1 } else { 0 })),
                None,
            );
            // Pin listbox + hands listbox rebuilds.
            let pin_rows = pin_titles(state);
            rebuild_listbox(self.pin_list, &pin_rows, &style_ids_of(state));
            if let Ok(mut m) = COMBO_OPTIONS.lock() {
                m.insert(ID_PIN_LIST, style_ids_of(state));
            }
            if let Ok(mut m) = ROW_TITLES.lock() {
                m.insert(ID_PIN_LIST, pin_rows);
            }
            rebuild_listbox(
                self.hands_list,
                &state.custom_styles.iter().map(|(_, n)| n.clone()).collect::<Vec<_>>(),
                &state.custom_styles.iter().map(|(i, _)| i.clone()).collect::<Vec<_>>(),
            );
            set_text(
                self.hands_hint_static,
                if state.custom_styles.is_empty() {
                    "No custom hands yet. Import a PNG to add one."
                } else {
                    "Select a hand in the list to remove it."
                },
            );
            let _ = EnableWindow(self._remove_hand, false);
            if let Ok(mut m) = COMBO_OPTIONS.lock() {
                m.insert(
                    ID_HANDS_LIST,
                    state.custom_styles.iter().map(|(i, _)| i.clone()).collect(),
                );
            }
            // Shortcut recorders + error line.
            *SHORTCUT_LABELS.lock().expect("SHORTCUT_LABELS poisoned") =
                (state.toggle_label.clone(), state.clear_label.clone());
            if RECORDING.load(Ordering::SeqCst) == 0 {
                set_text(
                    self.toggle_btn,
                    &format!("Record: {}", state.toggle_label),
                );
                set_text(
                    self.clear_btn,
                    &format!("Record: {}", state.clear_label),
                );
            }
            set_text(self.toggle_label_static, "Pointer on or off");
            set_text(self.clear_label_static, "Clear the drawing");
            set_text(
                self.shortcut_error_static,
                state.shortcut_error.as_deref().unwrap_or(""),
            );
            // Force a refresh of the whole window.
            let _ = SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_DRAWFRAME,
            );
        }
    }

    pub fn open(&mut self) {
        self.open = true;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Poll the tab selection and re-apply the per-tab visibility on
    /// change. This display session does not deliver the
    /// `TCN_SELCHANGE` notification at all (probe:
    /// `src/bin/tabmode_probe.rs`), so polling is the only reliable
    /// switch source; the app calls `poll_changes` every tick.
    fn poll_tab(&mut self) {
        let t = query_tab_sel(self.tab);
        if t != self.last_tab {
            self.last_tab = t;
            set_tab_visibility(
                &self.tab_controls,
                &self.tab_counts,
                t,
                self.interact_taps_check,
                self.tap_passthrough_check,
                self.interact_on,
            );
        }
    }

    /// Repair the geometry of every open combo dropdown list.
    ///
    /// On this display session the `ComboLBox` popup is sized to a 2px
    /// strip until re-asserted, carries no scrollbar and ignores the
    /// mouse wheel (see [`repair_open_combo_list`]), and the
    /// dropdown-open notification cannot be relied on either, so the
    /// open state is polled with `CB_GETDROPPEDSTATE` — the same
    /// polling contract as the tab selection. While a list is open,
    /// its geometry is tracked in [`Self::open_list`]: the app
    /// publishes the rect to the hook as the wheel-capture region and
    /// the main thread scrolls the list with the wheel
    /// ([`Self::apply_list_wheel`]).
    fn poll_open_lists(&mut self) {
        if !self.open {
            self.open_combo = -1;
            self.open_list = None;
            self.wheel_acc = 0;
            return;
        }
        let Ok(reg) = REGISTRY.lock() else {
            return;
        };
        let Some(r) = reg.as_ref() else {
            return;
        };
        let combos = [
            r.style_combo,
            r.ink_combo,
            r.fade_combo,
            r.draw_combo,
            r.sound_combo,
            r.interact_combo,
            r.render_combo,
        ];
        // Only one dropdown can be open at a time; the first found
        // wins, and its index doubles as the identity for the
        // just-opened transition.
        let mut found: Option<(i32, OpenList)> = None;
        for (i, &raw) in combos.iter().enumerate() {
            let combo = hwin(raw);
            if combo.is_invalid() {
                continue;
            }
            let dropped = unsafe { SendMessageW(combo, CB_GETDROPPEDSTATE, None, None) }.0;
            if dropped != 0 {
                if let Some(ol) = repair_open_combo_list(combo, &self._screen) {
                    found = Some((i as i32, ol));
                    break;
                }
            }
        }
        match found {
            Some((idx, ol)) => {
                if self.open_combo != idx {
                    // Just opened (first tick with the list visible):
                    // the host positions the top index around the
                    // current selection ("only shows from there on"),
                    // so re-position it for a full list view.
                    self.open_combo = idx;
                    self.wheel_acc = 0;
                    self.position_open_list_top(&ol);
                }
                self.open_list = Some(ol);
            }
            None => {
                self.open_combo = -1;
                self.open_list = None;
                self.wheel_acc = 0;
            }
        }
    }

    /// Position the top index of a just-opened list so the list is
    /// visible from the top: `top = 0` while the current selection
    /// fits in the visible window, otherwise the selection sits on the
    /// bottom row (standard combobox "show the selection" behaviour).
    fn position_open_list_top(&self, ol: &OpenList) {
        let list = hwin(ol.hwnd);
        if list.is_invalid() {
            return;
        }
        let visible = ((ol.rect.h - 2) / ol.item_h).max(1);
        let count = unsafe { SendMessageW(list, LB_GETCOUNT, None, None) }.0 as i32;
        let cursel = unsafe { SendMessageW(list, LB_GETCURSEL, None, None) }.0 as i32;
        let top = if cursel >= visible {
            (cursel - visible + 1).max(0)
        } else {
            0
        };
        if count > visible {
            let top = top.min(count - visible);
            unsafe {
                let _ = SendMessageW(list, LB_SETTOPINDEX, Some(WPARAM(top as usize)), None);
            }
        }
    }

    /// The open dropdown list's on-screen rect (the app publishes it to
    /// the hook as the wheel-capture region), or `None` while no list
    /// is open.
    pub fn open_list_rect(&self) -> Option<Rect> {
        self.open_list.map(|ol| ol.rect)
    }

    /// Apply a captured mouse-wheel delta to the open dropdown list.
    ///
    /// The host's `ComboLBox` has no scrollbar and ignores
    /// `WM_MOUSEWHEEL`, so the LL hook captures wheel events over the
    /// list and posts `WM_APP_LIST_WHEEL` to the main window
    /// (`hook::mouse_hook_proc`); this converts the delta into
    /// `LB_SETTOPINDEX` steps here. One step per ±120 of accumulated
    /// delta (mouse notches and trackpad swipes both work). Wheel
    /// deltas are *negative* for wheel-down, while scrolling down
    /// *increases* the top index — hence the sign flip.
    pub fn apply_list_wheel(&mut self, delta: i32) {
        let Some(ol) = self.open_list else {
            return;
        };
        let list = hwin(ol.hwnd);
        if list.is_invalid() {
            return;
        }
        self.wheel_acc += delta;
        let mut rows: i32 = 0;
        while self.wheel_acc <= -120 {
            self.wheel_acc += 120;
            rows += 1; // wheel down → later items → top increases
        }
        while self.wheel_acc >= 120 {
            self.wheel_acc -= 120;
            rows -= 1; // wheel up → earlier items → top decreases
        }
        if rows == 0 {
            return;
        }
        let count = unsafe { SendMessageW(list, LB_GETCOUNT, None, None) }.0 as i32;
        let top = unsafe { SendMessageW(list, LB_GETTOPINDEX, None, None) }.0 as i32;
        let visible = ((ol.rect.h - 2) / ol.item_h).max(1);
        if count <= visible {
            return;
        }
        let new_top = (top + rows).clamp(0, count - visible);
        if new_top != top {
            unsafe {
                let _ =
                    SendMessageW(list, LB_SETTOPINDEX, Some(WPARAM(new_top as usize)), None);
            }
        }
    }

    /// Drain the queued settings changes (if any).
    pub fn poll_changes(&mut self) -> Vec<SettingsChange> {
        self.poll_tab();
        self.poll_open_lists();
        if let Ok(mut q) = CHANGES.lock() {
            q.drain(..).collect()
        } else {
            Vec::new()
        }
    }

    /// Re-assert the topmost Z-order (kept above the overlay while open).
    pub fn reassert_topmost(&self) {
        if !self.open {
            return;
        }
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

impl Drop for Settings {
    fn drop(&mut self) {
        if let Ok(mut reg) = REGISTRY.lock() {
            *reg = None;
        }
        unsafe {
            if !self.hwnd.is_invalid() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

fn style_titles_with_marker(state: &SettingsState) -> Vec<String> {
    let mut titles = state.style_titles.clone();
    if let Some(i) = state.style_ids.iter().position(|id| id == &state.current_style) {
        if i < titles.len() {
            titles[i] = format!("{} (current)", titles[i]);
        }
    }
    titles
}

fn style_ids_of(state: &SettingsState) -> Vec<String> {
    state.style_ids.clone()
}

/// Pin-listbox rows: "● " prefix marks the pinned styles.
fn pin_titles(state: &SettingsState) -> Vec<String> {
    state
        .style_ids
        .iter()
        .zip(state.style_titles.iter())
        .map(|(id, title)| {
            if state.pinned.iter().any(|p| p == id) {
                format!("● {title}")
            } else {
                title.clone()
            }
        })
        .collect()
}

/// Rebuild a listbox from scratch (LB_RESETCONTENT + rows + no select).
fn rebuild_listbox(list: HWND, rows: &[String], _ids: &[String]) {
    unsafe {
        let _ = SendMessageW(list, LB_RESETCONTENT, None, None);
    }
    for row in rows {
        let rw = wide(row);
        unsafe {
            let _ = SendMessageW(
                list,
                LB_ADDSTRING,
                None,
                Some(LPARAM(rw.as_ptr() as isize)),
            );
        }
    }
    unsafe {
        let _ = SendMessageW(list, LB_SETCURSEL, Some(WPARAM((-1i32) as usize)), None);
    }
}
