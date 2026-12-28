#![windows_subsystem = "windows"]

use base64::{engine::general_purpose::STANDARD as B, Engine};
use serde_json::{json, Value as V};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    env,
    ffi::c_void,
    fs,
    net::{SocketAddr, TcpStream},
    path::PathBuf,
    ptr::*,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        mpsc::*,
        Condvar, LazyLock, Mutex,
    },
    thread,
    time::*,
};
use tungstenite::{Message, WebSocket};
use windows::core::Interface;
use windows::Win32::{Media::Audio::*, System::Com::*};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    Networking::WinHttp::*,
    System::{LibraryLoader::*, Registry::*, Threading::*},
    UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};

type Sock = WebSocket<TcpStream>;
type Cmd = (&'static str, V);

// ---------------------------------------------------------------------------
// настройки
// ---------------------------------------------------------------------------

#[derive(Clone, Default)]
struct Macro {
    label: String,
    scene: String,
    mute: bool,
    steps: Vec<V>,
}
#[derive(Clone, Default)]
struct PresetInput {
    name: String,
    volume: f32,
    mute: bool,
}
#[derive(Clone, Default)]
struct AudioPreset {
    scene: String,
    inputs: Vec<PresetInput>,
}
#[derive(Clone, Default)]
struct ChatCfg {
    twitch: String,
    yt_video: String,
    yt_key: String,
}
const ROLE_BROADCASTER: u8 = 1;
const ROLE_MOD: u8 = 2;
const ROLE_VIP: u8 = 4;
#[derive(Clone, Default)]
struct ChatLine {
    src: &'static str,
    login: String,
    name: String,
    text: String,
    color: u32,
    role: u8,
    id: String,
}
#[derive(Clone, Copy, PartialEq)]
enum ConnErr {
    NotRunning,
    NoConfig,
    Disabled,
    Auth,
    Protocol,
}
static CONN_ERR: Mutex<Option<ConnErr>> = Mutex::new(None);
static CHAT_CFG: LazyLock<Mutex<ChatCfg>> = LazyLock::new(Default::default);
static CHAT: LazyLock<Mutex<Vec<ChatLine>>> = LazyLock::new(Default::default);
fn conn_err_text(e: Option<ConnErr>) -> (&'static str, &'static str) {
    match e {
        Some(ConnErr::NotRunning) => ("obs не запущен", "obs isn't running"),
        Some(ConnErr::NoConfig) => ("нет конфига obs-websocket", "no obs-websocket config"),
        Some(ConnErr::Disabled) => ("websocket в obs выключен", "obs websocket is off"),
        Some(ConnErr::Auth) => ("obs не принял пароль", "obs rejected the password"),
        Some(ConnErr::Protocol) => ("obs не ответил", "obs didn't answer"),
        None => ("подключаюсь к obs…", "connecting to obs…"),
    }
}

#[derive(Clone)]
struct Hotkeys {
    toggle: String,
    mute_mic: String,
    ptt: String,
    ptm: String,
    solo_mic: String,
    replay: String,
    stream: String,
    record: String,
    next_scene: String,
}

// 0 — справа, 1 — слева

// -1 — авто, 0.. — индекс

static PREVIEW_FPS_SHARED: AtomicUsize = AtomicUsize::new(5);
static AUTO_SCENE_SHARED: AtomicBool = AtomicBool::new(false);
static AUTO_REC_SHARED: AtomicBool = AtomicBool::new(false);
static AUTO_REPLAY_SHARED: AtomicBool = AtomicBool::new(false);
static AUTO_REC_STOP_SHARED: AtomicBool = AtomicBool::new(false);
static SCENE_AUDIO: Mutex<Vec<AudioPreset>> = Mutex::new(Vec::new());
static EN_SHARED: AtomicBool = AtomicBool::new(false);
static SCENE_RULES_SHARED: LazyLock<Mutex<Vec<(String, String)>>> = LazyLock::new(Default::default);

mod state;
use state::*;
mod audio;
mod i18n;
mod layout;
mod storage;
mod ui;
use i18n::{tr, Key};
use std::cell::{Cell, RefCell};
static NOTIFY_WINDOW: std::sync::atomic::AtomicPtr<c_void> =
    std::sync::atomic::AtomicPtr::new(null_mut());
mod update;
static UPDATES: AtomicBool = AtomicBool::new(true);
mod config;
use config::*;
// ---------------------------------------------------------------------------
// темы, toast, метры
// ---------------------------------------------------------------------------

const BG: u32 = 0x181615;
const FG: u32 = 0xf9f7f6;
const GREY: u32 = 0xb6aea9;
const BAR: u32 = 0x302c29;
const HOVER: u32 = 0x413b37;
const WARN: u32 = 0x6bb8ff;
// (ru, en, accent, accent_bg)
const THEMES: [(&str, &str, u32, u32); 4] = [
    ("синяя", "blue", 0xffce88, 0x473521),
    ("оранжевая", "orange", 0x4d9bff, 0x122a4d),
    ("фиолетовая", "violet", 0xff8cb1, 0x4d212e),
    ("зелёная", "green", 0xb8e882, 0x333e22),
];
fn accent() -> u32 {
    THEMES[THEME.get() % THEMES.len()].2
}
fn accent_bg() -> u32 {
    THEMES[THEME.get() % THEMES.len()].3
}

struct ToastMsg {
    ru: String,
    en: String,
    until: Instant,
    warn: bool,
}
static TOAST: LazyLock<Mutex<Option<ToastMsg>>> = LazyLock::new(|| Mutex::new(None));
fn post_balloon() {
    unsafe {
        let window = NOTIFY_WINDOW.load(Relaxed);
        if !window.is_null() && !OPEN.load(Relaxed) {
            let _ = PostMessageW(window, WM_BALLOON, 0, 0);
        }
    }
}
fn toast(ru: &str, en: &str) {
    *TOAST.lock().unwrap() = Some(ToastMsg {
        ru: ru.into(),
        en: en.into(),
        until: Instant::now() + Duration::from_millis(2300),
        warn: false,
    });
    post_balloon();
}
fn toast_warn(ru: &str, en: &str) {
    *TOAST.lock().unwrap() = Some(ToastMsg {
        ru: ru.into(),
        en: en.into(),
        until: Instant::now() + Duration::from_millis(2800),
        warn: true,
    });
    post_balloon();
}
fn toast_text() -> Option<(String, bool)> {
    let mut g = TOAST.lock().unwrap();
    if let Some(t) = g.as_ref() {
        if t.until > Instant::now() {
            return Some((
                if EN_SHARED.load(Relaxed) {
                    t.en.clone()
                } else {
                    t.ru.clone()
                },
                t.warn,
            ));
        }
    }
    *g = None;
    None
}
fn take_toast() -> Option<(String, bool)> {
    let mut g = TOAST.lock().unwrap();
    if let Some(t) = g.as_ref() {
        if t.until > Instant::now() {
            let out = (
                if EN_SHARED.load(Relaxed) {
                    t.en.clone()
                } else {
                    t.ru.clone()
                },
                t.warn,
            );
            *g = None;
            return Some(out);
        }
    }
    *g = None;
    None
}

#[derive(Clone, Default)]
struct InputInfo {
    name: String,
    mute: bool,
    volume: f32,
}
#[derive(Clone, Default)]
struct FilterInfo {
    name: String,
    enabled: bool,
}
#[derive(Clone, Default)]
struct SceneItemInfo {
    id: i64,
    name: String,
    enabled: bool,
}
#[derive(Clone, Default)]
struct Frame {
    other: Vec<InputInfo>,
    names: Vec<String>,
    cur: String,
    mic: InputInfo,
    live: bool,
    rec: bool,
    rec_paused: bool,
    replay: bool,
    live_ms: u64,
    rec_ms: u64,
    kbps: u32,
    skipped: u64,
    total: u64,
    cpu: f32,
    fps: f32,
    render_lag: f32,
    render_skipped: u64,
    filters: Vec<FilterInfo>,
    items: Vec<SceneItemInfo>,
    profiles: Vec<String>,
    profile: String,
    collections: Vec<String>,
    collection: String,
}
static FRAME: Mutex<Option<std::sync::Arc<Frame>>> = Mutex::new(None);
static OPEN: AtomicBool = AtomicBool::new(false);
static TX: Mutex<Option<SyncSender<Cmd>>> = Mutex::new(None);
static METERS: LazyLock<Mutex<HashMap<String, (f64, Instant)>>> = LazyLock::new(Default::default);
static EVENTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static WAKE: LazyLock<(Mutex<u64>, Condvar)> = LazyLock::new(|| (Mutex::new(0), Condvar::new()));

fn decay(v: f64, t: Instant) -> f64 {
    (v - (t.elapsed().as_secs_f64() - 0.065).max(0.) * 1.65).max(0.)
}
fn snapshot() -> Option<std::sync::Arc<Frame>> {
    FRAME.lock().ok()?.clone()
}
fn frame() -> Option<Frame> {
    snapshot().as_deref().cloned()
}
fn notify_workers() {
    let (m, c) = &*WAKE;
    let _g = m.lock().unwrap();
    c.notify_all();
}
fn wait_until(active: fn() -> bool) {
    let (m, c) = &*WAKE;
    let mut g = m.lock().unwrap();
    while !active() {
        g = c.wait(g).unwrap();
    }
}
fn sleep_wake(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    let (m, c) = &*WAKE;
    let mut g = m.lock().unwrap();
    while Instant::now() < end && (layout::chat_active() || layout::mixer_active()) {
        let (ng, _) = c
            .wait_timeout(g, end.saturating_duration_since(Instant::now()))
            .unwrap();
        g = ng;
    }
}

// ---------------------------------------------------------------------------
// obs-websocket v5
// ---------------------------------------------------------------------------

mod obs;
mod preview;
use obs::*;
// чат twitch / youtube (только чтение)
// ---------------------------------------------------------------------------
mod chat;
use chat::*;
const BW: i32 = 400;
const SW: i32 = 512;
const BH: i32 = 728;
const WM_OPEN: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
const WM_BIND: u32 = WM_APP + 3;
const WM_ESC: u32 = WM_APP + 4;
const WM_HOTKEY_ACTION: u32 = WM_APP + 5;
const WM_TIP: u32 = WM_APP + 6;
const WM_BALLOON: u32 = WM_APP + 7;
const WM_PREVIEW: u32 = WM_APP + 8;

static PENDING: LazyLock<Mutex<String>> = LazyLock::new(|| Mutex::new(String::new()));

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
unsafe fn apply_capture() {
    layout::capture_mode(if HIDE_CAPTURE.get() { 17 } else { 0 });
    let mode = if HIDE_CAPTURE.get() { 17 } else { 0 };
    for h in [DIM.get(), PANEL.get(), SET.get()] {
        if !h.is_null() && SetWindowDisplayAffinity(h, mode) == 0 && mode != 0 {
            toast_warn(
                "захват может показать панель",
                "panel may appear in capture",
            );
        }
    }
}
fn has_macros() -> bool {
    !MACROS.with_borrow(Vec::is_empty)
}
fn scene_list(f: &Frame) -> Vec<String> {
    let pins = PINS.with_borrow(Clone::clone);
    let mut v: Vec<String> = Vec::new();
    for p in &pins {
        if f.names.iter().any(|n| n == p) && !v.contains(p) {
            v.push(p.clone());
        }
    }
    for n in &f.names {
        if !v.contains(n) {
            v.push(n.clone());
        }
    }
    v
}

// --- хорды клавиш -----------------------------------------------------------
mod keys;
use keys::*;
// --- трей -------------------------------------------------------------------
mod tray;
use tray::*;
unsafe extern "system" fn enum_mon_real(h: HMONITOR, _: HDC, rect: *mut RECT, _: LPARAM) -> i32 {
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    let r = if GetMonitorInfoW(h, &mut mi) != 0 {
        mi.rcMonitor
    } else {
        *rect
    };
    MONITORS.lock().unwrap().push(r);
    1
}
fn monitor_list() -> Vec<RECT> {
    MONITORS.lock().unwrap().clear();
    unsafe {
        EnumDisplayMonitors(null_mut(), null(), Some(enum_mon_real), 0);
    }
    MONITORS.lock().unwrap().clone()
}
fn target_monitor_rect() -> RECT {
    unsafe {
        let mon = MONITOR.get();
        if mon >= 0 {
            let list = monitor_list();
            if let Some(r) = list.get(mon as usize) {
                return *r;
            }
        }
        let fg = GetForegroundWindow();
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(fg, &raw mut pid);
        let my = GetCurrentProcessId();
        let hmon = if !fg.is_null() && pid != my {
            MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST)
        } else {
            MonitorFromWindow(GetDesktopWindow(), MONITOR_DEFAULTTOPRIMARY)
        };
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if !hmon.is_null() && GetMonitorInfoW(hmon, &mut mi) != 0 {
            return mi.rcMonitor;
        }
        RECT {
            left: 0,
            top: 0,
            right: GetSystemMetrics(0),
            bottom: GetSystemMetrics(1),
        }
    }
}
static DISPLAY_COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
unsafe fn layout_windows() {
    DISPLAY_COUNT.store(monitor_list().len(), Relaxed);
    let mon = target_monitor_rect();
    MoveWindow(
        DIM.get(),
        mon.left,
        mon.top,
        mon.right - mon.left,
        mon.bottom - mon.top,
        1,
    );
    layout::place_all();
    let _ = InvalidateRect(PANEL.get(), null(), 0);
    let _ = InvalidateRect(SET.get(), null(), 0);
}

// ---------------------------------------------------------------------------
// отрисовка и действия
// ---------------------------------------------------------------------------
unsafe fn round_window(h: HWND, w: i32, height: i32) {
    let d = (36 * w / if h == PANEL.get() { BW } else { SW }).max(12);
    let r = CreateRoundRectRgn(0, 0, w + 1, height + 1, d, d);
    if !r.is_null() && SetWindowRgn(h, r, 0) == 0 {
        DeleteObject(r);
    }
}
unsafe fn reposition_settings() {
    let m = target_monitor_rect();
    let mut r = RECT::default();
    GetWindowRect(PANEL.get(), &mut r);
    let z = layout::scale(m);
    let h = BH * z / 100;
    let w = SW * z / 100;
    let x = if r.left - m.left >= w + 24 {
        r.left - w - 12
    } else if m.right - r.right >= w + 24 {
        r.right + 12
    } else {
        m.left + (m.right - m.left - w) / 2
    };
    let y = ((r.top + r.bottom - h) / 2).clamp(m.top + 12, (m.bottom - h - 12).max(m.top + 12));
    MoveWindow(SET.get(), x, y, w, h, 0);
    round_window(SET.get(), w, h);
}

mod render;
use render::*;
fn fmt_dur(ms: u64) -> String {
    let s = ms / 1000;
    format!("{:02}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
}
mod actions;
use actions::*;
unsafe fn sync_prev_state() {
    let g = FRAME.lock().unwrap();
    if let Some(f) = g.as_ref() {
        PREV_CONN.set(true);
        PREV_LIVE.set(f.live);
        PREV_REC.set(f.rec);
        PREV_MIC.set(f.mic.mute);
    } else {
        PREV_CONN.set(false);
        PREV_LIVE.set(false);
        PREV_REC.set(false);
        PREV_MIC.set(false);
    }
}
unsafe fn on_ui_tick() {
    ui::tick_hold();
    let f = snapshot();
    let conn = f.is_some();
    if PREV_CONN.get() && !conn {
        toast_warn("связь с obs потеряна", "lost obs connection");
    }
    if let Some(f) = f.as_ref() {
        if PREV_CONN.get() {
            if !PREV_LIVE.get() && f.live {
                toast("эфир начался", "stream started");
            }
            if PREV_LIVE.get() && !f.live {
                toast("эфир остановлен", "stream stopped");
            }
            if !PREV_REC.get() && f.rec {
                toast("запись пошла", "recording started");
            }
            if PREV_REC.get() && !f.rec {
                toast("запись остановлена", "recording stopped");
            }
            let suppressed = PTT_HELD.get()
                || PTM_HELD.get()
                || MIC_SUPPRESS
                    .get()
                    .map(|t| Instant::now() < t)
                    .unwrap_or(false);
            if !suppressed && !PREV_MIC.get() && f.mic.mute && !f.mic.name.is_empty() {
                if f.live {
                    toast_warn("микрофон выключен", "microphone muted");
                } else {
                    toast("микрофон выключен", "microphone muted");
                }
            }
            let skipped = f.render_skipped.saturating_sub(PREV_RENDER_SKIP.get());
            let lag = (f.fps > 0.0 && f.fps < 20.0) || f.render_lag > 25.0;
            let cool = LAST_LAG_WARN
                .get()
                .map(|t| t.elapsed() > Duration::from_secs(20))
                .unwrap_or(true);
            if (f.live || f.rec) && (skipped > 0 || lag) && cool {
                LAST_LAG_WARN.set(Some(Instant::now()));
                let (ru, en) = if skipped > 0 {
                    ("obs пропускает кадры", "obs is dropping frames")
                } else {
                    (
                        "obs не успевает: рендер лагает",
                        "obs is lagging: render is slow",
                    )
                };
                toast_warn(ru, en);
            }
        }
        PREV_RENDER_SKIP.set(f.render_skipped);
        PREV_CONN.set(true);
        PREV_LIVE.set(f.live);
        PREV_REC.set(f.rec);
        PREV_MIC.set(f.mic.mute);
        let max_mix = f.other.len().saturating_sub(3);
        if MIX.get() > max_mix {
            MIX.set(max_mix);
        }
    } else {
        PREV_CONN.set(false);
        PREV_LIVE.set(false);
        PREV_REC.set(false);
        PREV_MIC.set(false);

        PREV_RENDER_SKIP.set(0);
    }
    let en = EN.get();
    let live = f.as_ref().map(|x| x.live).unwrap_or(false);
    let rec = f.as_ref().map(|x| x.rec).unwrap_or(false);
    let key = format!("{}|{}|{}|{}", en as u8, conn as u8, live as u8, rec as u8);
    if key != TRAY_KEY.with_borrow(Clone::clone) {
        TRAY_KEY.set(key);
        tray_refresh();
    }
}
unsafe fn toggle() {
    ui::channel::cancel();
    let now_open = !OPEN.fetch_xor(true, Relaxed);
    if now_open {
        layout::refresh_all();
    }
    ui::motion::show(SET.get(), false);
    BIND_TARGET.set(-1);
    if now_open {
        INDEX.set(0);
        layout_windows();
        audio::follow();
        for h in [DIM.get(), PANEL.get()] {
            if START.get().is_none() {
                SetLayeredWindowAttributes(h, 0, 0, LWA_ALPHA);
            }
            ShowWindow(h, SW_SHOWNOACTIVATE);
            BringWindowToTop(h);
        }
        SetWindowPos(
            PANEL.get(),
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        SetTimer(PANEL.get(), 2, 32, None);
        sync_prev_state();
    } else {
        ui::cancel_drag();
        if PTT_HELD.get() {
            ptt(false);
        }
        if PTM_HELD.get() {
            ptm(false);
        }
        if !layout::cards()[0].pin {
            CHAT.lock().unwrap().clear();
        }
    }
    layout::sync();
    FROM.set(OPACITY.get());
    START.set(Some(Instant::now()));
    SetTimer(PANEL.get(), 1, 15, None);
    notify_workers();
}
unsafe fn open_panel(show_settings: bool) {
    if !OPEN.load(Relaxed) {
        toggle();
    }
    if show_settings {
        reposition_settings();
        BIND_TARGET.set(-1);
        ui::motion::show(SET.get(), true);
    }
}
unsafe fn quit_app() {
    ui::cancel_drag();
    flush_cfg();
    tray_remove();
    BIND_TARGET.set(-1);
    if !PANEL.get().is_null() {
        KillTimer(PANEL.get(), 1);
        KillTimer(PANEL.get(), 2);
    }

    PostQuitMessage(0);
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: usize, l: isize) -> isize {
    if TASKBAR_MSG.get() != 0 && m == TASKBAR_MSG.get() {
        TRAY_ADDED.set(false);
        tray_add();
        tray_refresh();
        return 0;
    }
    if let Some(result) = layout::handle(h, m, w, l) {
        return result;
    }
    match m {
        WM_ERASEBKGND if h != DIM.get() => return 1,
        WM_APP => toggle(),
        WM_OPEN => open_panel(false),
        WM_ESC => {
            if ui::motion::shown(SET.get()) {
                ui::motion::show(SET.get(), false);
                BIND_TARGET.set(-1);
            } else if layout::editing() {
                layout::edit();
            } else if OPEN.load(Relaxed) {
                toggle();
            }
        }
        WM_HOTKEY_ACTION => do_action(w as i32),
        WM_TIP => tray_refresh(),
        WM_PREVIEW => {
            if layout::menu_active() {
                InvalidateRect(h, null(), 0);
                layout::mark_refreshed();
            }
        }
        WM_BALLOON => tray_balloon(),
        WM_BIND => {
            let target = BIND_TARGET.get();
            let s = PENDING.lock().unwrap().clone();
            BIND_TARGET.set(-1);
            if target >= 0 && !s.is_empty() {
                if conflict(target, &s) {
                    toast_warn("сочетание уже занято", "shortcut already in use");
                } else {
                    hk_set(target, s);
                }
                save_cfg();
            }
            InvalidateRect(SET.get(), null(), 0);
        }
        WM_TRAY => {
            let ev = (l as u32) & 0xFFFF;
            if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
                tray_menu();
            } else if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                open_panel(false);
            }
        }
        WM_TIMER if w == 1 => {
            let Some(start) = START.get() else {
                KillTimer(PANEL.get(), 1);
                return 0;
            };
            let a = (start.elapsed().as_secs_f32() * 1000.
                / (MS.get().max(1) as f32 * if OPEN.load(Relaxed) { 1.0 } else { 0.78 }))
            .min(1.);
            let on = OPEN.load(Relaxed);
            let k = if on {
                1. - (1. - a).powi(3)
            } else {
                a * a * (3. - 2. * a)
            };
            let v = FROM.get() + ((if on { 1. } else { 0. }) - FROM.get()) * k;
            OPACITY.set(v);
            SetLayeredWindowAttributes(
                DIM.get(),
                0,
                (v * DARK.get() as f32 * 2.55) as u8,
                LWA_ALPHA,
            );
            SetLayeredWindowAttributes(
                PANEL.get(),
                0,
                if layout::menu_pinned() {
                    255
                } else {
                    (v * 255.) as u8
                },
                LWA_ALPHA,
            );
            if a >= 1. {
                START.set(None);
                KillTimer(PANEL.get(), 1);
                if !on {
                    if !layout::menu_pinned() {
                        ShowWindow(PANEL.get(), SW_HIDE);
                    }
                    ShowWindow(DIM.get(), SW_HIDE);
                    ui::motion::show(SET.get(), false);
                    KillTimer(PANEL.get(), 2);
                }
            }
        }
        WM_TIMER if w == 5 => ui::motion::tick(),
        WM_TIMER if w == 3 => {
            KillTimer(PANEL.get(), 3);
            flush_cfg();
        }
        WM_TIMER if w == 4 => {
            layout::tick();
            if layout::menu_pinned() {
                ui::tick_hold();
            }
        }
        WM_TIMER if w == 2 => {
            layout::tick();
            if OPEN.load(Relaxed) {
                on_ui_tick();
            }
        }
        WM_PAINT if h != DIM.get() => ui::paint(h),
        WM_LBUTTONDOWN if h == DIM.get() => toggle(),
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP | WM_CAPTURECHANGED
        | WM_CANCELMODE | WM_MOUSEWHEEL
            if h == PANEL.get() || h == SET.get() =>
        {
            ui::input(h, m, w, l)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED if h == PANEL.get() => {
            layout_windows();
            layout::sync()
        }
        WM_CLOSE if h == SET.get() => {
            ShowWindow(h, SW_HIDE);
            BIND_TARGET.set(-1);
        }
        WM_CLOSE => quit_app(),
        _ => return DefWindowProcW(h, m, w, l),
    }
    0
}

fn main() {
    unsafe {
        SetLastError(0);
        let _mutex = CreateMutexW(null(), 0, wide("Local\\cue.").as_ptr());
        if !_mutex.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
            let cls = wide("CueWindow");
            let hwnd = FindWindowW(cls.as_ptr(), null());
            if !hwnd.is_null() {
                let _ = PostMessageW(hwnd, WM_OPEN, 0, 0);
            }
            return;
        }
        load_cfg();
        if !cfg!(debug_assertions) {
            thread::spawn(update::worker);
        }
        audio::start();
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 {
            SetProcessDPIAware();
        }
        let inst = GetModuleHandleW(null());
        let class = wide("CueWindow");
        ICON.set(LoadImageW(
            inst,
            1usize as *const u16,
            IMAGE_ICON,
            32,
            32,
            LR_SHARED,
        ));
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.hInstance = inst;
        wc.hIcon = ICON.get();
        wc.lpfnWndProc = Some(proc);
        wc.lpszClassName = class.as_ptr();
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.hbrBackground = GetStockObject(BLACK_BRUSH);
        RegisterClassW(&wc);
        let win = |x, y, w, h, layer| {
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | if layer { WS_EX_LAYERED } else { 0 },
                class.as_ptr(),
                wide("cue.").as_ptr(),
                WS_POPUP | WS_CLIPCHILDREN,
                x,
                y,
                w,
                h,
                null_mut(),
                null_mut(),
                inst,
                null(),
            );
            SetWindowDisplayAffinity(hwnd, if HIDE_CAPTURE.get() { 17 } else { 0 });
            hwnd
        };
        DIM.set(win(0, 0, 100, 100, true));
        PANEL.set(win(100, 100, BW, BH, true));
        SET.set(win(0, 0, BW, BH, true));
        if DIM.get().is_null() || SET.get().is_null() || PANEL.get().is_null() {
            return;
        }
        NOTIFY_WINDOW.store(PANEL.get(), Relaxed);
        layout::init(win);
        apply_capture();
        layout_windows();
        let (tx, rx) = sync_channel::<Cmd>(64);
        *TX.lock().unwrap() = Some(tx);
        let launch = !env::args_os().any(|a| a == "--no-launch");
        thread::spawn(move || worker_control(rx, launch));
        thread::spawn(worker_meters);
        thread::spawn(preview::worker);
        thread::spawn(worker_twitch);
        thread::spawn(worker_youtube);

        TASKBAR_MSG.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
        tray_add();
        tray_refresh();
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key), inst, 0);
        if hook.is_null() {
            toast_warn(
                "клавиши недоступны · открой через трей",
                "shortcuts unavailable · use the tray",
            );
        }
        toggle();
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if ui::channel::key(&msg) {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if !hook.is_null() {
            UnhookWindowsHookEx(hook);
        }
        tray_remove();

        NOTIFY_WINDOW.store(null_mut(), Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chord_roundtrip() {
        let c = parse_chord("Alt+CapsLock").unwrap();
        assert!(c.alt && !c.ctrl && !c.shift && !c.win && c.vk == 0x14);
        assert_eq!(
            chord_from(c.ctrl, c.alt, c.shift, c.win, c.vk),
            "Alt+CapsLock"
        );
        let c = parse_chord("ctrl+shift+m").unwrap();
        assert!(c.ctrl && c.shift && c.vk == 'M' as u32);
        assert_eq!(pretty_chord("Alt+CapsLock"), "Alt + CapsLock");
        assert_eq!(chord_from(false, false, false, false, 0x70), "F1");
        assert!(parse_chord("").is_none());
        assert!(parse_chord("Alt").is_none());
        assert!(parse_chord("Alt+Nope").is_none());
        assert_eq!(parse_vk("F12"), Some(0x7B));
        assert_eq!(parse_vk("0x2E"), Some(0x2E));
    }
    #[test]
    fn vk_names_roundtrip() {
        for vk in [
            0x08, 0x09, 0x0D, 0x14, 0x1B, 0x20, 0x21, 0x2E, 0x30, 0x41, 0x5A, 0x70, 0x87,
        ] {
            assert_eq!(parse_vk(&vk_token(vk)), Some(vk));
        }
    }
    #[test]
    fn duration_format() {
        assert_eq!(fmt_dur(0), "00:00:00");
        assert_eq!(fmt_dur(3_723_000), "01:02:03");
    }
    #[test]
    fn twitch_tags() {
        let l = parse_twitch_privmsg(
            "@badges=broadcaster/1;color=#FF0000;display-name=Fuck\\sSynth;id=abc;mod=0 :fucksynth!fucksynth@fucksynth.tmi.twitch.tv PRIVMSG #fucksynth :hi",
        )
        .unwrap();
        assert_eq!(l.name, "Fuck Synth");
        assert_eq!(l.role, ROLE_BROADCASTER);
        assert_eq!(l.id, "abc");
        assert_eq!(l.color, parse_twitch_color("#FF0000").unwrap());
        let l = parse_twitch_privmsg(
            "@badges=moderator/1;color=;display-name=moddy :moddy!moddy@moddy.tmi.twitch.tv PRIVMSG #fucksynth :\u{1}ACTION waves\u{1}",
        )
        .unwrap();
        assert_eq!(l.role, ROLE_MOD);
        assert_eq!(l.text, "waves");
        assert_eq!(l.color, 0);
        let l =
            parse_twitch_privmsg("@badges=vip/1 :vip!vip@vip.tmi.twitch.tv PRIVMSG #fucksynth :yo")
                .unwrap();
        assert_eq!(l.role, ROLE_VIP);
        assert_eq!(l.name, "vip");
        let l = parse_twitch_privmsg(":plain!plain@plain.tmi.twitch.tv PRIVMSG #fucksynth :hello")
            .unwrap();
        assert_eq!(l.role, 0);
        assert_eq!(l.name, "plain");
    }
}
