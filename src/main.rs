#![windows_subsystem = "windows"]
#![allow(non_snake_case, static_mut_refs, unused_must_use, dead_code)]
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

static mut EN: bool = false;
static mut DARK: i32 = 48;
static mut MS: i32 = 220;
static mut HIDE_CAPTURE: bool = true;
static mut THEME: usize = 0;
static mut SIDE: i32 = 0; // 0 — справа, 1 — слева
static mut SCALE: i32 = 100;
static mut MONITOR: i32 = -1; // -1 — авто, 0.. — индекс
static mut AUTOSTART: bool = false;
static mut PREVIEW_FPS: i32 = 5;
static mut AUTO_REC: bool = false;
static mut AUTO_REPLAY: bool = false;
static mut AUTO_REC_STOP: bool = false;
static mut PRESET_ON_SCENE: bool = false;
static mut AUTO_SCENE: bool = false;
static mut PRESETS: Vec<AudioPreset> = Vec::new();
static mut SCENE_RULES: Vec<(String, String)> = Vec::new();
static PREVIEW_FPS_SHARED: AtomicUsize = AtomicUsize::new(5);
static AUTO_SCENE_SHARED: AtomicBool = AtomicBool::new(false);
static AUTO_REC_SHARED: AtomicBool = AtomicBool::new(false);
static AUTO_REPLAY_SHARED: AtomicBool = AtomicBool::new(false);
static AUTO_REC_STOP_SHARED: AtomicBool = AtomicBool::new(false);
static EN_SHARED: AtomicBool = AtomicBool::new(false);
static SCENE_RULES_SHARED: LazyLock<Mutex<Vec<(String, String)>>> = LazyLock::new(Default::default);
static mut HK: Hotkeys = Hotkeys {
    toggle: String::new(),
    mute_mic: String::new(),
    ptt: String::new(),
    ptm: String::new(),
    solo_mic: String::new(),
    replay: String::new(),
    stream: String::new(),
    record: String::new(),
    next_scene: String::new(),
};
static mut PINS: Vec<String> = Vec::new();
static mut MACROS: Vec<Macro> = Vec::new();

mod layout;
mod update;
static UPDATES: AtomicBool = AtomicBool::new(true);
fn opt() -> PathBuf {
    env::current_exe()
        .map(|p| p.with_file_name("settings.json"))
        .unwrap_or_else(|_| PathBuf::from("settings.json"))
}
fn read(path: PathBuf) -> V {
    serde_json::from_str(
        fs::read_to_string(path)
            .unwrap_or_default()
            .trim_start_matches('\u{feff}'),
    )
    .unwrap_or_default()
}
fn hkstr(o: &V, key: &str, def: &str) -> String {
    o["hotkeys"][key].as_str().unwrap_or(def).trim().to_string()
}
fn load_cfg() {
    let o = read(opt());
    unsafe {
        EN = o["en"].as_bool().unwrap_or(false);
        DARK = o["dim"].as_i64().unwrap_or(48).clamp(0, 85) as i32;
        MS = o["ms"].as_i64().unwrap_or(220).clamp(0, 600) as i32;
        HIDE_CAPTURE = o["hide_capture"].as_bool().unwrap_or(true);
        THEME = o["theme"]
            .as_u64()
            .unwrap_or(0)
            .min(THEMES.len() as u64 - 1) as usize;
        SIDE = if o["side"].as_str() == Some("left") {
            1
        } else {
            0
        };
        SCALE = match o["scale"].as_i64().unwrap_or(100) {
            115 => 115,
            130 => 130,
            _ => 100,
        };
        MONITOR = o["monitor"].as_i64().unwrap_or(-1).clamp(-1, 7) as i32;
        AUTOSTART = o["autostart"].as_bool().unwrap_or(false);
        UPDATES.store(o["auto_update"].as_bool().unwrap_or(true), Relaxed);
        PREVIEW_FPS = match o["preview_fps"].as_i64().unwrap_or(5) {
            0 => 0,
            2 => 2,
            _ => 5,
        };
        AUTO_REC = o["auto_rec"].as_bool().unwrap_or(false);
        AUTO_REPLAY = o["auto_replay"].as_bool().unwrap_or(false);
        AUTO_REC_STOP = o["auto_rec_stop"].as_bool().unwrap_or(false);
        PRESET_ON_SCENE = o["presets_on_scene"].as_bool().unwrap_or(false);
        AUTO_SCENE = o["auto_scene"].as_bool().unwrap_or(false);
        HK = Hotkeys {
            toggle: hkstr(&o, "toggle", "Alt+CapsLock"),
            mute_mic: hkstr(&o, "mute_mic", ""),
            ptt: hkstr(&o, "ptt", ""),
            ptm: hkstr(&o, "ptm", ""),
            solo_mic: hkstr(&o, "solo_mic", ""),
            replay: hkstr(&o, "replay", ""),
            stream: hkstr(&o, "stream", ""),
            record: hkstr(&o, "record", ""),
            next_scene: hkstr(&o, "next_scene", ""),
        };
        PINS = o["pins"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        MACROS = o["macros"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|m| Macro {
                        label: txt(&m["label"]),
                        scene: txt(&m["scene"]),
                        mute: m["mute"].as_bool().unwrap_or(false),
                        steps: m["steps"].as_array().cloned().unwrap_or_default(),
                    })
                    .filter(|m| !m.label.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let mut presets: Vec<AudioPreset> = Vec::new();
        if let Some(arr) = o["presets"].as_array() {
            for p in arr.iter().take(3) {
                let inputs = p["inputs"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|i| {
                                let name = txt(&i["name"]);
                                if name.is_empty() {
                                    return None;
                                }
                                Some(PresetInput {
                                    name,
                                    volume: i["volume"].as_f64().unwrap_or(1.0).clamp(0.0, 1.0)
                                        as f32,
                                    mute: i["mute"].as_bool().unwrap_or(false),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                presets.push(AudioPreset {
                    scene: txt(&p["scene"]),
                    inputs,
                });
            }
        }
        while presets.len() < 3 {
            presets.push(AudioPreset::default());
        }
        PRESETS = presets;
        SCENE_RULES = o["scene_rules"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|r| {
                        let exe = txt(&r["exe"]).trim().to_ascii_lowercase();
                        let scene = txt(&r["scene"]);
                        if exe.is_empty() || scene.is_empty() {
                            None
                        } else {
                            Some((exe, scene))
                        }
                    })
                    .take(8)
                    .collect()
            })
            .unwrap_or_default();
        *CHAT_CFG.lock().unwrap() = ChatCfg {
            twitch: txt(&o["twitch_channel"]).trim().to_string(),
            yt_video: txt(&o["youtube_video"]).trim().to_string(),
            yt_key: txt(&o["youtube_api_key"]).trim().to_string(),
        };
        sync_shared_cfg();
    }
}
fn sync_shared_cfg() {
    unsafe {
        PREVIEW_FPS_SHARED.store(PREVIEW_FPS as usize, Relaxed);
        AUTO_SCENE_SHARED.store(AUTO_SCENE, Relaxed);
        AUTO_REC_SHARED.store(AUTO_REC, Relaxed);
        AUTO_REPLAY_SHARED.store(AUTO_REPLAY, Relaxed);
        AUTO_REC_STOP_SHARED.store(AUTO_REC_STOP, Relaxed);
        EN_SHARED.store(EN, Relaxed);
        *SCENE_RULES_SHARED.lock().unwrap() = SCENE_RULES.clone();
    }
}
fn save_cfg() {
    unsafe {
        sync_shared_cfg();
        let hk = &HK;
        let macros: Vec<V> = MACROS
            .iter()
            .map(|m| {
                json!({
                    "label": m.label, "scene": m.scene, "mute": m.mute,
                    "steps": m.steps
                })
            })
            .collect();
        let presets: Vec<V> = PRESETS
            .iter()
            .map(|p| {
                let inputs: Vec<V> = p
                    .inputs
                    .iter()
                    .map(|i| json!({"name": i.name, "volume": i.volume, "mute": i.mute}))
                    .collect();
                json!({"scene": p.scene, "inputs": inputs})
            })
            .collect();
        let rules: Vec<V> = SCENE_RULES
            .iter()
            .map(|(exe, scene)| json!({"exe": exe, "scene": scene}))
            .collect();
        let chat = CHAT_CFG.lock().unwrap().clone();
        let data = json!({
            "en": EN,
            "ms": MS,
            "dim": DARK,
            "hide_capture": HIDE_CAPTURE,
            "theme": THEME,
            "side": if SIDE == 0 { "right" } else { "left" },
            "scale": SCALE,
            "monitor": MONITOR,
            "autostart": AUTOSTART,
            "auto_update": UPDATES.load(Relaxed),
            "preview_fps": PREVIEW_FPS,
            "auto_rec": AUTO_REC,
            "auto_replay": AUTO_REPLAY,
            "auto_rec_stop": AUTO_REC_STOP,
            "presets_on_scene": PRESET_ON_SCENE,
            "auto_scene": AUTO_SCENE,
            "hotkeys": {
                "toggle": hk.toggle, "mute_mic": hk.mute_mic, "ptt": hk.ptt,
                "ptm": hk.ptm, "solo_mic": hk.solo_mic,
                "replay": hk.replay, "stream": hk.stream, "record": hk.record,
                "next_scene": hk.next_scene
            },
            "pins": PINS,
            "macros": macros,
            "presets": presets,
            "scene_rules": rules,
            "twitch_channel": chat.twitch,
            "youtube_video": chat.yt_video,
            "youtube_api_key": chat.yt_key
        });
        let path = opt();
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, data.to_string()).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }
}
fn tr<'a>(r: &'a str, e: &'a str) -> &'a str {
    if unsafe { EN } {
        e
    } else {
        r
    }
}

// ---------------------------------------------------------------------------
// темы, toast, метры
// ---------------------------------------------------------------------------

const BG: u32 = 0x181410;
const FG: u32 = 0xfbf7f4;
const GREY: u32 = 0xc0b2aa;
const BAR: u32 = 0x302923;
const HOVER: u32 = 0x473c32;
const WARN: u32 = 0x6bb8ff;
// (ru, en, accent, accent_bg)
const THEMES: [(&str, &str, u32, u32); 4] = [
    ("синяя", "blue", 0xffba91, 0x54351e),
    ("оранжевая", "orange", 0x4d9bff, 0x122a4d),
    ("фиолетовая", "violet", 0xff8cb1, 0x4d212e),
    ("зелёная", "green", 0x87e77e, 0x2b3a1e),
];
fn accent() -> u32 {
    THEMES[unsafe { THEME } % THEMES.len()].2
}
fn accent_bg() -> u32 {
    THEMES[unsafe { THEME } % THEMES.len()].3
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
        if !PANEL.is_null() && !OPEN.load(Relaxed) {
            let _ = PostMessageW(PANEL, WM_BALLOON, 0, 0);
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
    img: std::sync::Arc<[u8]>,
}
static FRAME: Mutex<Option<Frame>> = Mutex::new(None);
static OPEN: AtomicBool = AtomicBool::new(false);
static TX: Mutex<Option<SyncSender<Cmd>>> = Mutex::new(None);
static METERS: LazyLock<Mutex<HashMap<String, (f64, Instant)>>> = LazyLock::new(Default::default);
static EVENTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static WAKE: LazyLock<(Mutex<u64>, Condvar)> = LazyLock::new(|| (Mutex::new(0), Condvar::new()));

fn decay(v: f64, t: Instant) -> f64 {
    (v - (t.elapsed().as_secs_f64() - 0.065).max(0.) * 1.65).max(0.)
}
fn frame() -> Option<Frame> {
    FRAME.lock().unwrap().clone()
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
        let (ng, _) = c.wait_timeout(g, Duration::from_millis(25)).unwrap();
        g = ng;
    }
}

// ---------------------------------------------------------------------------
// obs-websocket v5
// ---------------------------------------------------------------------------

fn sha(s: &str) -> String {
    B.encode(Sha256::digest(s.as_bytes()))
}
fn txt(v: &V) -> String {
    v.as_str().unwrap_or("").into()
}
fn obs_config() -> PathBuf {
    PathBuf::from(env::var_os("APPDATA").unwrap_or_default())
        .join("obs-studio/plugin_config/obs-websocket/config.json")
}
enum CallErr {
    Closed,
    Rejected(String),
}
fn is_timeout(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(io) if io.kind() == std::io::ErrorKind::WouldBlock || io.kind() == std::io::ErrorKind::TimedOut)
}
fn next_json(ws: &mut Sock) -> Result<V, tungstenite::Error> {
    loop {
        match ws.read() {
            Ok(Message::Text(t)) => {
                if let Ok(v) = serde_json::from_str(&t.to_string()) {
                    return Ok(v);
                }
            }
            Ok(Message::Binary(_)) => {}
            Ok(Message::Ping(p)) => {
                let _ = ws.send(Message::Pong(p));
                let _ = ws.flush();
            }
            Ok(Message::Pong(_)) | Ok(Message::Frame(_)) => {}
            Ok(Message::Close(_)) => return Err(tungstenite::Error::ConnectionClosed),
            Err(e) => return Err(e),
        }
    }
}
fn wait_op(ws: &mut Sock, want: i64, timeout: Duration) -> Option<V> {
    let deadline = Instant::now() + timeout;
    loop {
        if Instant::now() > deadline {
            return None;
        }
        match next_json(ws) {
            Ok(v) => {
                if v["op"].as_i64() == Some(want) {
                    return Some(v);
                }
            }
            Err(e) if is_timeout(&e) => continue,
            Err(_) => return None,
        }
    }
}
fn connect(mask: u32) -> Result<Sock, ConnErr> {
    let cfg = fs::read_to_string(obs_config()).map_err(|_| ConnErr::NoConfig)?;
    let cfg: V =
        serde_json::from_str(cfg.trim_start_matches('\u{feff}')).map_err(|_| ConnErr::NoConfig)?;
    if cfg["server_enabled"].as_bool() == Some(false) {
        return Err(ConnErr::Disabled);
    }
    let port = cfg["server_port"].as_u64().unwrap_or(4455).clamp(1, 65535) as u16;
    let pw = txt(&cfg["server_password"]);
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_millis(500))
        .map_err(|_| ConnErr::NotRunning)?;
    tcp.set_read_timeout(Some(Duration::from_millis(250)))
        .map_err(|_| ConnErr::Protocol)?;
    tcp.set_write_timeout(Some(Duration::from_millis(1000)))
        .map_err(|_| ConnErr::Protocol)?;
    tcp.set_nodelay(true).map_err(|_| ConnErr::Protocol)?;
    let mut ws = tungstenite::client(format!("ws://127.0.0.1:{port}"), tcp)
        .map_err(|_| ConnErr::Protocol)?
        .0;
    let hello = wait_op(&mut ws, 0, Duration::from_secs(3)).ok_or(ConnErr::Protocol)?;
    let auth = hello["d"]["authentication"].as_object();
    let mut d = json!({"rpcVersion": 1, "eventSubscriptions": mask});
    if let Some(a) = auth {
        let salt = a.get("salt").and_then(|v| v.as_str()).unwrap_or("");
        let challenge = a.get("challenge").and_then(|v| v.as_str()).unwrap_or("");
        let secret = sha(&format!("{}{}", sha(&format!("{pw}{salt}")), challenge));
        d["authentication"] = json!(secret);
    }
    ws.send(Message::Text(json!({"op": 1, "d": d}).to_string().into()))
        .map_err(|_| ConnErr::Auth)?;
    if wait_op(&mut ws, 2, Duration::from_secs(3)).is_none() {
        return Err(ConnErr::Auth);
    }
    Ok(ws)
}
fn call(ws: &mut Sock, id: &mut u64, name: &str, args: V) -> Result<V, CallErr> {
    *id += 1;
    let rid = id.to_string();
    let msg = json!({"op": 6, "d": {"requestId": rid, "requestType": name, "requestData": args}});
    ws.send(Message::Text(msg.to_string().into()))
        .map_err(|_| CallErr::Closed)?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if Instant::now() > deadline {
            return Err(CallErr::Closed);
        }
        match next_json(ws) {
            Ok(v) => {
                if v["op"].as_i64() == Some(7) && v["d"]["requestId"].as_str() == Some(rid.as_str())
                {
                    let st = &v["d"]["requestStatus"];
                    if st["result"].as_bool() == Some(true) {
                        return Ok(v["d"]["responseData"].clone());
                    }
                    return Err(CallErr::Rejected(txt(&st["comment"])));
                }
            }
            Err(e) if is_timeout(&e) => continue,
            Err(_) => return Err(CallErr::Closed),
        }
    }
}
fn notify_tip() {
    unsafe {
        if !PANEL.is_null() {
            let _ = PostMessageW(PANEL, WM_TIP, 0, 0);
        }
    }
}
fn command_done(name: &str, ok: bool) {
    if ok {
        match name {
            "SaveReplayBuffer" => toast("клип сохранён", "clip saved"),
            "StartReplayBuffer" => toast("буфер клипов включён", "replay buffer on"),
            "SetCurrentProfile" => toast("профиль переключён", "profile switched"),
            "SetCurrentSceneCollection" => {
                toast("коллекция сцен переключена", "scene collection switched")
            }
            _ => {}
        }
    } else {
        match name {
            "SaveReplayBuffer" => toast_warn("не удалось сохранить клип", "couldn't save clip"),
            "StartReplayBuffer" => {
                toast_warn("буфер клипов недоступен", "replay buffer unavailable")
            }
            "SetCurrentProfile" => {
                toast_warn("не удалось сменить профиль", "couldn't switch profile")
            }
            "SetCurrentSceneCollection" => {
                toast_warn("не удалось сменить коллекцию", "couldn't switch collection")
            }
            _ => toast_warn("obs не принял команду", "obs rejected the command"),
        }
    }
}
fn handle_command(ws: &mut Sock, id: &mut u64, name: &'static str, args: V) -> Result<(), CallErr> {
    match call(ws, id, name, args) {
        Ok(_) => {
            command_done(name, true);
            Ok(())
        }
        Err(CallErr::Rejected(_)) => {
            command_done(name, false);
            Ok(())
        }
        Err(CallErr::Closed) => Err(CallErr::Closed),
    }
}
fn drain_commands(ws: &mut Sock, id: &mut u64, rx: &Receiver<Cmd>) -> Result<(), CallErr> {
    let mut vols: Vec<(String, f32)> = Vec::new();
    while let Ok((name, args)) = rx.try_recv() {
        if name == "SetInputVolume" {
            let n = txt(&args["inputName"]);
            let v = args["inputVolumeMul"].as_f64().unwrap_or(0.0) as f32;
            if let Some(e) = vols.iter_mut().find(|e| e.0 == n) {
                e.1 = v;
            } else {
                vols.push((n, v));
            }
        } else {
            handle_command(ws, id, name, args)?;
        }
    }
    for (n, v) in vols {
        handle_command(
            ws,
            id,
            "SetInputVolume",
            json!({"inputName": n, "inputVolumeMul": v}),
        )?;
    }
    Ok(())
}

struct PollCtx {
    prev_bytes: Option<(u64, Instant)>,
    last_kbps: f32,
    next_profiles: Instant,
    next_stats: Instant,
    next_items: Instant,
    next_shot: Instant,
}
fn poll_state(
    ws: &mut Sock,
    id: &mut u64,
    f: &mut Frame,
    visible: bool,
    ctx: &mut PollCtx,
) -> Result<(), CallErr> {
    macro_rules! opt {
        ($e:expr) => {
            match $e {
                Ok(v) => v,
                Err(CallErr::Closed) => return Err(CallErr::Closed),
                Err(CallErr::Rejected(_)) => V::Null,
            }
        };
    }
    let scenes = call(ws, id, "GetSceneList", json!({}))?;
    f.cur = txt(&scenes["currentProgramSceneName"]);
    f.names = scenes["scenes"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|s| txt(&s["sceneName"]))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let inputs = opt!(call(ws, id, "GetInputList", json!({})));
    f.other.clear();
    f.mic = InputInfo {
        name: String::new(),
        mute: false,
        volume: 1.0,
    };
    if let Some(arr) = inputs["inputs"].as_array() {
        for item in arr {
            let n = txt(&item["inputName"]);
            let kind = txt(&item["inputKind"]);
            if n.is_empty() || kind.contains("image_source") || kind.starts_with("text_") {
                continue;
            }
            let arg = json!({"inputName": n});
            let vol = match call(ws, id, "GetInputVolume", arg.clone()) {
                Ok(v) => v,
                Err(CallErr::Closed) => return Err(CallErr::Closed),
                Err(CallErr::Rejected(_)) => continue,
            };
            let Some(mul) = vol["inputVolumeMul"].as_f64() else {
                continue;
            };
            let mutev = opt!(call(ws, id, "GetInputMute", arg));
            let Some(m) = mutev["inputMuted"].as_bool() else {
                continue;
            };
            let info = InputInfo {
                name: n,
                mute: m,
                volume: mul.clamp(0.0, 1.0) as f32,
            };
            if kind == "wasapi_input_capture" && f.mic.name.is_empty() {
                f.mic = info;
            } else {
                f.other.push(info);
            }
        }
    }

    let st = opt!(call(ws, id, "GetStreamStatus", json!({})));
    f.live = st["outputActive"].as_bool().unwrap_or(false);
    if f.live {
        f.live_ms = st["outputDuration"].as_u64().unwrap_or(0);
        let bytes = st["outputBytes"].as_u64().unwrap_or(0);
        let now = Instant::now();
        if let Some((b0, t0)) = ctx.prev_bytes {
            let dt = now.duration_since(t0).as_secs_f64();
            if dt > 0.05 {
                let inst = bytes.saturating_sub(b0) as f64 * 8.0 / 1000.0 / dt;
                if inst.is_finite() && inst >= 0.0 {
                    ctx.last_kbps = ctx.last_kbps * 0.6 + inst as f32 * 0.4;
                }
            }
        }
        ctx.prev_bytes = Some((bytes, now));
        f.kbps = ctx.last_kbps.round() as u32;
        f.skipped = st["outputSkippedFrames"].as_u64().unwrap_or(0);
        f.total = st["outputTotalFrames"].as_u64().unwrap_or(0);
    } else {
        f.live_ms = 0;
        f.kbps = 0;
        f.skipped = 0;
        f.total = 0;
        ctx.prev_bytes = None;
        ctx.last_kbps = 0.0;
    }

    let rec = opt!(call(ws, id, "GetRecordStatus", json!({})));
    f.rec = rec["outputActive"].as_bool().unwrap_or(false);
    f.rec_paused = f.rec && rec["outputPaused"].as_bool().unwrap_or(false);
    f.rec_ms = if f.rec {
        rec["outputDuration"].as_u64().unwrap_or(0)
    } else {
        0
    };
    let rep = opt!(call(ws, id, "GetReplayBufferStatus", json!({})));
    f.replay = rep["outputActive"].as_bool().unwrap_or(false);

    if Instant::now() >= ctx.next_profiles {
        let p = opt!(call(ws, id, "GetProfileList", json!({})));
        if let Some(a) = p["profiles"].as_array() {
            f.profiles = a
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect();
        }
        f.profile = txt(&p["currentProfileName"]);
        let sc = opt!(call(ws, id, "GetSceneCollectionList", json!({})));
        if let Some(a) = sc["sceneCollections"].as_array() {
            f.collections = a
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect();
        }
        f.collection = txt(&sc["currentSceneCollectionName"]);
        ctx.next_profiles = Instant::now() + Duration::from_millis(2500);
    }

    let now = Instant::now();
    if now >= ctx.next_stats {
        f.filters.clear();
        if !f.mic.name.is_empty() {
            let fl = opt!(call(
                ws,
                id,
                "GetSourceFilterList",
                json!({"sourceName": f.mic.name})
            ));
            if let Some(a) = fl["filters"].as_array() {
                for x in a.iter().take(8) {
                    let name = txt(&x["filterName"]);
                    if !name.is_empty() {
                        f.filters.push(FilterInfo {
                            name,
                            enabled: x["filterEnabled"].as_bool().unwrap_or(false),
                        });
                    }
                }
            }
        }
        let st = opt!(call(ws, id, "GetStats", json!({})));
        f.cpu = st["cpuUsage"].as_f64().unwrap_or(0.0) as f32;
        f.fps = st["activeFps"].as_f64().unwrap_or(0.0) as f32;
        f.render_lag = st["averageFrameRenderTime"].as_f64().unwrap_or(0.0) as f32;
        f.render_skipped = st["renderSkippedFrames"].as_u64().unwrap_or(0);
        ctx.next_stats = now + Duration::from_millis(1000);
    }
    if now >= ctx.next_items {
        f.items.clear();
        if !f.cur.is_empty() {
            let il = opt!(call(
                ws,
                id,
                "GetSceneItemList",
                json!({"sceneName": f.cur})
            ));
            if let Some(a) = il["sceneItems"].as_array() {
                for x in a {
                    let name = txt(&x["sourceName"]);
                    if name.is_empty() {
                        continue;
                    }
                    f.items.push(SceneItemInfo {
                        id: x["sceneItemId"].as_i64().unwrap_or(0),
                        name,
                        enabled: x["sceneItemEnabled"].as_bool().unwrap_or(false),
                    });
                    if f.items.len() >= 8 {
                        break;
                    }
                }
            }
        }
        ctx.next_items = now + Duration::from_millis(800);
    }

    let fps = PREVIEW_FPS_SHARED.load(Relaxed);
    if visible && fps == 0 {
        f.img = Default::default();
    }
    if visible && fps > 0 && !f.cur.is_empty() && Instant::now() >= ctx.next_shot {
        ctx.next_shot = Instant::now() + Duration::from_millis((1000 / fps.max(1)) as u64);
        let arg = json!({
            "sourceName": f.cur, "imageFormat": "jpg",
            "imageWidth": 336, "imageCompressionQuality": 75
        });
        match call(ws, id, "GetSourceScreenshot", arg) {
            Ok(s) => {
                if let Some((_, b)) = s["imageData"].as_str().and_then(|v| v.split_once(',')) {
                    if let Ok(bytes) = B.decode(b) {
                        if let Ok(img) = image::load_from_memory(&bytes) {
                            let img =
                                img.resize_exact(336, 189, image::imageops::FilterType::Nearest);
                            let mut rgba = img.to_rgba8().into_raw();
                            for pix in rgba.chunks_exact_mut(4) {
                                pix.swap(0, 2);
                            }
                            f.img = rgba.into();
                        }
                    }
                }
            }
            Err(CallErr::Closed) => return Err(CallErr::Closed),
            Err(CallErr::Rejected(_)) => {}
        }
    }
    Ok(())
}

fn foreground_exe() -> Option<String> {
    unsafe {
        let h = GetForegroundWindow();
        if h.is_null() {
            return None;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(h, &raw mut pid);
        if pid == 0 || pid == GetCurrentProcessId() {
            return None;
        }
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return None;
        }
        let mut buf = [0u16; 520];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut n);
        CloseHandle(p);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        let base = path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if base.is_empty() || base == "cue.exe" {
            None
        } else {
            Some(base)
        }
    }
}
fn auto_scene_and_actions(
    ws: &mut Sock,
    id: &mut u64,
    f: &Frame,
    prev_live: bool,
    _prev_rec: bool,
) {
    if AUTO_SCENE_SHARED.load(Relaxed) && !f.cur.is_empty() {
        if let Some(exe) = foreground_exe() {
            let rules = SCENE_RULES_SHARED.lock().unwrap().clone();
            if let Some((_, scene)) = rules.iter().find(|(e, _)| *e == exe) {
                if scene != &f.cur {
                    let _ = handle_command(
                        ws,
                        id,
                        "SetCurrentProgramScene",
                        json!({"sceneName": scene}),
                    );
                }
            }
        }
    }
    if !prev_live && f.live {
        if AUTO_REC_SHARED.load(Relaxed) && !f.rec {
            let _ = handle_command(ws, id, "ToggleRecord", json!({}));
        }
        if AUTO_REPLAY_SHARED.load(Relaxed) && !f.replay {
            let _ = handle_command(ws, id, "StartReplayBuffer", json!({}));
        }
    }
    if prev_live && !f.live && AUTO_REC_STOP_SHARED.load(Relaxed) && f.rec {
        let _ = handle_command(ws, id, "ToggleRecord", json!({}));
    }
}
fn control_session(ws: &mut Sock, rx: &Receiver<Cmd>) {
    let mut id = 0u64;
    let mut state = Frame::default();
    let mut ctx = PollCtx {
        prev_bytes: None,
        last_kbps: 0.0,
        next_profiles: Instant::now(),
        next_stats: Instant::now(),
        next_items: Instant::now(),
        next_shot: Instant::now(),
    };
    let mut last_key = String::from("x");
    let mut next_hidden_poll = Instant::now();
    let mut prev_live = false;
    let mut prev_rec = false;
    let mut primed = false;
    loop {
        let visible = OPEN.load(Relaxed);
        if visible {
            if drain_commands(ws, &mut id, rx).is_err() {
                return;
            }
            if poll_state(ws, &mut id, &mut state, true, &mut ctx).is_err() {
                return;
            }
            if primed {
                auto_scene_and_actions(ws, &mut id, &state, prev_live, prev_rec);
            }
            prev_live = state.live;
            prev_rec = state.rec;
            primed = true;
            *FRAME.lock().unwrap() = Some(state.clone());
            let key = format!(
                "{}{}{}",
                state.live as u8, state.rec as u8, state.replay as u8
            );
            if key != last_key {
                last_key = key;
                notify_tip();
            }
            thread::sleep(Duration::from_millis(155));
        } else {
            let now = Instant::now();
            if now >= next_hidden_poll {
                if poll_state(ws, &mut id, &mut state, false, &mut ctx).is_err() {
                    return;
                }
                *FRAME.lock().unwrap() = Some(state.clone());
                if primed {
                    if !prev_live && state.live {
                        toast("эфир начался", "stream started");
                    }
                    if prev_live && !state.live {
                        toast("эфир остановлен", "stream stopped");
                    }
                    if !prev_rec && state.rec {
                        toast("запись пошла", "recording started");
                    }
                    if prev_rec && !state.rec {
                        toast("запись остановлена", "recording stopped");
                    }
                    auto_scene_and_actions(ws, &mut id, &state, prev_live, prev_rec);
                }
                prev_live = state.live;
                prev_rec = state.rec;
                primed = true;
                let key = format!(
                    "{}{}{}",
                    state.live as u8, state.rec as u8, state.replay as u8
                );
                if key != last_key {
                    last_key = key;
                    notify_tip();
                }
                next_hidden_poll = Instant::now() + Duration::from_millis(1000);
                continue;
            }
            let wait = next_hidden_poll
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(100));
            match rx.recv_timeout(wait) {
                Ok((name, args)) => {
                    if handle_command(ws, &mut id, name, args).is_err() {
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    thread::sleep(Duration::from_secs(3600));
                }
            }
        }
    }
}
fn worker_control(rx: Receiver<Cmd>) {
    let mut backoff = 300u64;
    let mut first = true;
    loop {
        match connect(0) {
            Ok(mut ws) => {
                *CONN_ERR.lock().unwrap() = None;
                backoff = 300;
                control_session(&mut ws, &rx);
                *FRAME.lock().unwrap() = None;
                *CONN_ERR.lock().unwrap() = None;
                toast_warn("связь с obs потеряна", "lost obs connection");
                notify_tip();
                thread::sleep(Duration::from_millis(250));
            }
            Err(e) => {
                *CONN_ERR.lock().unwrap() = Some(e);
                *FRAME.lock().unwrap() = None;
                notify_tip();
                if first {
                    first = false;
                    if e == ConnErr::NotRunning {
                        launch_obs_once();
                    }
                }
                let mut dropped = false;
                while rx.try_recv().is_ok() {
                    dropped = true;
                }
                if dropped {
                    toast_warn("нет связи с obs", "no obs connection");
                }
                thread::sleep(Duration::from_millis(backoff));
                backoff = (backoff * 2).min(5000);
            }
        }
    }
}
fn launch_obs_once() {
    use std::os::windows::process::CommandExt;
    let active = std::process::Command::new("tasklist.exe")
        .args(["/FI", "IMAGENAME eq obs64.exe", "/NH"])
        .creation_flags(0x08000000)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("obs64.exe"))
        .unwrap_or(true);
    if !active {
        spawn_obs();
    }
}
fn spawn_obs() {
    use std::os::windows::process::CommandExt;
    let dir = PathBuf::from(r"C:\Program Files\obs-studio\bin\64bit");
    let _ = std::process::Command::new(dir.join("obs64.exe"))
        .current_dir(&dir)
        .arg("--minimize-to-tray")
        .creation_flags(0x08000000)
        .spawn();
}
fn launch_obs_now() {
    spawn_obs();
    toast("запускаю obs", "starting obs");
}
fn meter_session() {
    let Ok(mut ws) = connect(1 << 16) else {
        return;
    };
    while layout::mixer_active() {
        match next_json(&mut ws) {
            Ok(msg) => {
                let Some(list) = msg["d"]["eventData"]["inputs"].as_array() else {
                    continue;
                };
                let mut map = METERS.lock().unwrap();
                for i in list {
                    let n = txt(&i["inputName"]);
                    let Some(levels) = i["inputLevelsMul"].as_array() else {
                        continue;
                    };
                    let peak = levels
                        .iter()
                        .map(|x| {
                            x[1].as_f64()
                                .unwrap_or_default()
                                .max(x[0].as_f64().unwrap_or_default())
                        })
                        .fold(0., f64::max);
                    let v = (1. + peak.max(0.001).log10() / 3.).clamp(0., 1.);
                    let e = map.entry(n).or_insert((0., Instant::now()));
                    if v >= decay(e.0, e.1) {
                        *e = (v, Instant::now());
                    }
                }
                EVENTS.fetch_add(1, Relaxed);
            }
            Err(e) if is_timeout(&e) => continue,
            Err(_) => break,
        }
    }
}
fn worker_meters() {
    loop {
        wait_until(layout::mixer_active);
        while layout::mixer_active() {
            meter_session();
            METERS.lock().unwrap().clear();
            if layout::mixer_active() {
                sleep_wake(600);
            }
        }
        METERS.lock().unwrap().clear();
    }
}

// ---------------------------------------------------------------------------
// чат twitch / youtube (только чтение)
// ---------------------------------------------------------------------------
fn chat_push(line: ChatLine) {
    let mut g = CHAT.lock().unwrap();
    g.push(line);
    let n = g.len();
    if n > 60 {
        g.drain(0..n - 60);
    }
}
fn tag_val<'a>(tags: &'a str, key: &str) -> Option<&'a str> {
    tags.split(';').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then_some(v)
    })
}
fn tag_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('s') => out.push(' '),
            Some(':') => out.push(';'),
            Some('r') => out.push('\r'),
            Some('n') => out.push('\n'),
            Some(o) => out.push(o),
            None => break,
        }
    }
    out
}
fn parse_twitch_color(hex: &str) -> Option<u32> {
    let h = hex.strip_prefix('#')?;
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()? as u32;
    let g = u8::from_str_radix(&h[2..4], 16).ok()? as u32;
    let b = u8::from_str_radix(&h[4..6], 16).ok()? as u32;
    let luma = (r * 299 + g * 587 + b * 114) / 1000;
    let lift = |c: u32| -> u32 {
        if luma >= 90 {
            c
        } else {
            c + (255 - c) * (90 - luma) * 3 / 400
        }
    };
    Some((lift(b) << 16) | (lift(g) << 8) | lift(r))
}
fn cut_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max).collect();
        out.push('…');
        out
    }
}
fn url_parts(url: &str) -> Option<(String, u16, String, bool)> {
    let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return None;
    };
    let (hp, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hp.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok()?),
        None => (hp, if secure { 443 } else { 80 }),
    };
    if host.is_empty() {
        return None;
    }
    Some((host.to_string(), port, path.to_string(), secure))
}
unsafe fn http_open(host: &str, port: u16) -> Option<(*mut c_void, *mut c_void)> {
    let agent = wide("cue.");
    let s = WinHttpOpen(
        agent.as_ptr(),
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        null(),
        null(),
        0,
    );
    if s.is_null() {
        return None;
    }
    WinHttpSetTimeouts(s, 3000, 3000, 5000, 10000);
    let h = wide(host);
    let c = WinHttpConnect(s, h.as_ptr(), port, 0);
    if c.is_null() {
        WinHttpCloseHandle(s);
        return None;
    }
    Some((s, c))
}
unsafe fn http_get(url: &str) -> Option<String> {
    Some(String::from_utf8_lossy(&http_bytes(url, 2_000_000)?).into_owned())
}
unsafe fn http_bytes(url: &str, limit: usize) -> Option<Vec<u8>> {
    let (host, port, path, secure) = url_parts(url)?;
    let (s, c) = http_open(&host, port)?;
    let verb = wide("GET");
    let obj = wide(&path);
    let req = WinHttpOpenRequest(
        c,
        verb.as_ptr(),
        obj.as_ptr(),
        null(),
        null(),
        null(),
        if secure { WINHTTP_FLAG_SECURE } else { 0 },
    );
    if req.is_null() {
        WinHttpCloseHandle(c);
        WinHttpCloseHandle(s);
        return None;
    }
    let ok = WinHttpSendRequest(req, null(), 0, null(), 0, 0, 0) != 0
        && WinHttpReceiveResponse(req, null_mut()) != 0;
    if !ok {
        WinHttpCloseHandle(req);
        WinHttpCloseHandle(c);
        WinHttpCloseHandle(s);
        return None;
    }
    let mut status: u32 = 0;
    let mut slen: u32 = 4;
    WinHttpQueryHeaders(
        req,
        WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
        null(),
        (&raw mut status).cast(),
        &mut slen,
        null_mut(),
    );
    let mut body: Vec<u8> = Vec::new();
    if status == 200 {
        loop {
            let mut avail: u32 = 0;
            if WinHttpQueryDataAvailable(req, &mut avail) == 0 || avail == 0 {
                break;
            }
            if avail as usize > limit - body.len() {
                body.clear();
                break;
            }
            let mut buf = vec![0u8; avail as usize];
            let mut got: u32 = 0;
            if WinHttpReadData(req, buf.as_mut_ptr().cast(), avail, &mut got) == 0 || got == 0 {
                break;
            }
            body.extend_from_slice(&buf[..got as usize]);
        }
    }
    WinHttpCloseHandle(req);
    WinHttpCloseHandle(c);
    WinHttpCloseHandle(s);
    if status != 200 {
        return None;
    }
    Some(body)
}
fn parse_twitch_privmsg(raw: &str) -> Option<ChatLine> {
    let (tags, line) = if let Some(rest) = raw.strip_prefix('@') {
        rest.split_once(' ')?
    } else {
        ("", raw)
    };
    let rest = line.strip_prefix(':')?;
    let (nick, rest) = rest.split_once('!')?;
    let idx = rest.find(" PRIVMSG ")?;
    let after = &rest[idx + 9..];
    let (_, msg) = after.split_once(" :")?;
    let mut msg = msg.trim();
    if let Some(inner) = msg
        .strip_prefix('\u{1}')
        .and_then(|s| s.strip_suffix('\u{1}'))
    {
        msg = inner.strip_prefix("ACTION ").unwrap_or(inner).trim_end();
    }
    if msg.is_empty() {
        return None;
    }
    let badges = tag_val(tags, "badges").unwrap_or("");
    let has_badge = |b: &str| badges.split(',').any(|x| x == b);
    let mut role = 0u8;
    if has_badge("broadcaster/1") {
        role |= ROLE_BROADCASTER;
    }
    if has_badge("moderator/1") || tag_val(tags, "mod") == Some("1") {
        role |= ROLE_MOD;
    }
    if has_badge("vip/1") {
        role |= ROLE_VIP;
    }
    let name = tag_val(tags, "display-name")
        .map(tag_unescape)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| nick.to_string());
    Some(ChatLine {
        src: "tw",
        login: nick.to_ascii_lowercase(),
        name,
        text: cut_chars(msg, 180),
        color: tag_val(tags, "color")
            .and_then(parse_twitch_color)
            .unwrap_or(0),
        role,
        id: tag_val(tags, "id").unwrap_or("").to_string(),
    })
}
fn twitch_runner(channel: &str) {
    let chan = channel.trim().trim_start_matches('#').to_ascii_lowercase();
    if chan.is_empty() {
        return;
    }
    unsafe {
        let Some((s, c)) = http_open("irc-ws.chat.twitch.tv", 443) else {
            return;
        };
        let verb = wide("GET");
        let obj = wide("/");
        let req = WinHttpOpenRequest(
            c,
            verb.as_ptr(),
            obj.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        );
        if req.is_null() {
            WinHttpCloseHandle(c);
            WinHttpCloseHandle(s);
            return;
        }
        if WinHttpSetOption(req, WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET, null(), 0) == 0
            || WinHttpSendRequest(req, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(req, null_mut()) == 0
        {
            WinHttpCloseHandle(req);
            WinHttpCloseHandle(c);
            WinHttpCloseHandle(s);
            return;
        }
        let ws = WinHttpWebSocketCompleteUpgrade(req, 0);
        WinHttpCloseHandle(req);
        if ws.is_null() {
            WinHttpCloseHandle(c);
            WinHttpCloseHandle(s);
            return;
        }
        let send = |text: &str| {
            let b = text.as_bytes();
            WinHttpWebSocketSend(
                ws,
                WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE,
                b.as_ptr().cast(),
                b.len() as u32,
            );
        };
        send("CAP REQ :twitch.tv/tags twitch.tv/commands\r\n");
        send(&format!(
            "NICK justinfan{}\r\n",
            100000 + std::process::id() % 80000
        ));
        send(&format!("JOIN #{}\r\n", chan));
        let mut pending: Vec<u8> = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let cur = CHAT_CFG
                .lock()
                .unwrap()
                .twitch
                .trim()
                .trim_start_matches('#')
                .to_ascii_lowercase();
            if cur != chan || !layout::chat_active() {
                break;
            }
            let mut read: u32 = 0;
            let mut bt: i32 = 0;
            let err = WinHttpWebSocketReceive(
                ws,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut read,
                &mut bt,
            );
            if err != 0 || bt == WINHTTP_WEB_SOCKET_CLOSE_BUFFER_TYPE {
                break;
            }
            if read == 0 {
                continue;
            }
            pending.extend_from_slice(&buf[..read as usize]);
            while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
                let line = String::from_utf8_lossy(&pending[..pos])
                    .trim()
                    .trim_end_matches('\r')
                    .to_string();
                pending.drain(..=pos);
                if line.is_empty() {
                    continue;
                }
                if line.starts_with("PING") {
                    send(&format!("PONG{}\r\n", &line[4..]));
                } else if line.contains(" PRIVMSG ") {
                    if layout::chat_active() {
                        if let Some(m) = parse_twitch_privmsg(&line) {
                            chat_push(m);
                        }
                    }
                } else if line.contains(" CLEARMSG ") {
                    let tags = line
                        .strip_prefix('@')
                        .and_then(|r| r.split_once(' '))
                        .map(|(t, _)| t)
                        .unwrap_or("");
                    let id = tag_val(tags, "target-msg-id").unwrap_or("");
                    if !id.is_empty() {
                        CHAT.lock().unwrap().retain(|l| l.id != id);
                    }
                } else if let Some((_, after)) = line.split_once(" CLEARCHAT ") {
                    let user = after
                        .split_once(" :")
                        .map(|(_, u)| u.trim().to_ascii_lowercase())
                        .unwrap_or_default();
                    if user.is_empty() {
                        CHAT.lock().unwrap().retain(|l| l.src != "tw");
                    } else {
                        CHAT.lock()
                            .unwrap()
                            .retain(|l| l.src != "tw" || l.login != user);
                    }
                }
            }
            if pending.len() > 65536 {
                pending.clear();
            }
        }
        WinHttpCloseHandle(ws);
        WinHttpCloseHandle(c);
        WinHttpCloseHandle(s);
    }
}
fn worker_twitch() {
    loop {
        wait_until(layout::chat_active);
        while layout::chat_active() {
            let chan = CHAT_CFG
                .lock()
                .unwrap()
                .twitch
                .trim()
                .trim_start_matches('#')
                .to_string();
            if chan.is_empty() {
                sleep_wake(400);
                continue;
            }
            twitch_runner(&chan);
            if !layout::chat_active() {
                break;
            }
            sleep_wake(3000);
        }
    }
}
fn worker_youtube() {
    let mut cur_video = String::new();
    let mut cur_key = String::new();
    let mut chat_id = String::new();
    let mut page = String::new();
    loop {
        wait_until(layout::chat_active);
        chat_id.clear();
        page.clear();
        while layout::chat_active() {
            let (video, key) = {
                let c = CHAT_CFG.lock().unwrap();
                (c.yt_video.clone(), c.yt_key.clone())
            };
            if video != cur_video || key != cur_key {
                cur_video = video.clone();
                cur_key = key.clone();
                chat_id.clear();
                page.clear();
            }
            if video.is_empty() || key.is_empty() {
                sleep_wake(500);
                continue;
            }
            if chat_id.is_empty() {
                let url = format!(
                    "https://www.googleapis.com/youtube/v3/videos?part=liveStreamingDetails&id={}&key={}",
                    video, key
                );
                chat_id = unsafe { http_get(&url) }
                    .and_then(|b| serde_json::from_str::<V>(&b).ok())
                    .map(|v| txt(&v["items"][0]["liveStreamingDetails"]["activeLiveChatId"]))
                    .unwrap_or_default();
                page.clear();
                if chat_id.is_empty() {
                    sleep_wake(5000);
                    continue;
                }
            }
            let mut url = format!(
                "https://www.googleapis.com/youtube/v3/liveChat/messages?liveChatId={}&part=snippet,authorDetails&key={}&maxResults=50",
                chat_id, key
            );
            if !page.is_empty() {
                url.push_str("&pageToken=");
                url.push_str(&page);
            }
            let Some(v) =
                unsafe { http_get(&url) }.and_then(|b| serde_json::from_str::<V>(&b).ok())
            else {
                sleep_wake(3000);
                continue;
            };
            if let Some(items) = v["items"].as_array() {
                for it in items {
                    let msg = txt(&it["snippet"]["displayMessage"]);
                    if msg.is_empty() {
                        continue;
                    }
                    let name = txt(&it["authorDetails"]["displayName"]);
                    let who = if name.is_empty() { "youtube" } else { &name };
                    chat_push(ChatLine {
                        src: "yt",
                        login: String::new(),
                        name: who.to_string(),
                        text: cut_chars(&msg, 180),
                        color: 0,
                        role: 0,
                        id: String::new(),
                    });
                }
            }
            let next = txt(&v["nextPageToken"]);
            if !next.is_empty() {
                page = next;
            }
            if v["offlineAt"].is_string() {
                chat_id.clear();
            }
            let interval = v["pollingIntervalMillis"]
                .as_u64()
                .unwrap_or(3000)
                .clamp(1000, 10000);
            sleep_wake(interval);
        }
        chat_id.clear();
        page.clear();
    }
}

// ---------------------------------------------------------------------------
// звук приложения
// ---------------------------------------------------------------------------
static mut VOL: Vec<ISimpleAudioVolume> = vec![];
static mut PID: u32 = 0;
unsafe fn audio() -> windows::core::Result<()> {
    VOL.clear();
    GetWindowThreadProcessId(GetForegroundWindow(), &raw mut PID);
    let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let dev = en.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
    let mgr: IAudioSessionManager2 = dev.Activate(CLSCTX_ALL, None)?;
    let list = mgr.GetSessionEnumerator()?;
    for i in 0..list.GetCount()? {
        let s = list.GetSession(i)?;
        if s.cast::<IAudioSessionControl2>()?.GetProcessId()? == PID {
            VOL.push(s.cast()?);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// окна, трей, хоткеи
// ---------------------------------------------------------------------------
const BW: i32 = 368;
const BH: i32 = 668;
const WM_OPEN: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
const WM_BIND: u32 = WM_APP + 3;
const WM_ESC: u32 = WM_APP + 4;
const WM_HOTKEY_ACTION: u32 = WM_APP + 5;
const WM_TIP: u32 = WM_APP + 6;
const WM_BALLOON: u32 = WM_APP + 7;

static mut PANEL: HWND = null_mut();
static mut DIM: HWND = null_mut();
static mut SET: HWND = null_mut();
static mut ICON: HICON = null_mut();
static mut OPACITY: f32 = 0.;
static mut FROM: f32 = 0.;
static mut START: Option<Instant> = None;
static mut MIX: usize = 0;
static mut INDEX: usize = 0;
static mut SET_PAGE: i32 = 0;
static mut TRAY_ADDED: bool = false;
static mut TASKBAR_MSG: u32 = 0;
static mut BIND_TARGET: i32 = -1;
static mut HELD_ACTION: i32 = 0;
static mut HELD_VK: u32 = 0;
static mut ESC_HELD: bool = false;
static mut PTT_HELD: bool = false;
static mut MIC_SUPPRESS: Option<Instant> = None;
static mut PREV_CONN: bool = false;
static mut PREV_LIVE: bool = false;
static mut PREV_REC: bool = false;
static mut PREV_MIC: bool = false;
static mut PREV_SCENE: String = String::new();
static mut PREV_RENDER_SKIP: u64 = 0;
static mut LAST_LAG_WARN: Option<Instant> = None;
static mut STOP_HOLD: Option<(i32, Instant)> = None;
static mut PTM_HELD: bool = false;
static PENDING: LazyLock<Mutex<String>> = LazyLock::new(|| Mutex::new(String::new()));

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
unsafe fn apply_capture() {
    layout::capture_mode(if HIDE_CAPTURE { 17 } else { 0 });
    let mode = if HIDE_CAPTURE { 17 } else { 0 };
    for h in [DIM, PANEL, SET] {
        if !h.is_null() {
            SetWindowDisplayAffinity(h, mode);
        }
    }
}
fn has_macros() -> bool {
    unsafe { !MACROS.is_empty() }
}
fn rows_y0() -> i32 {
    if has_macros() {
        376
    } else {
        340
    }
}
fn audio_cy(row: i32) -> i32 {
    rows_y0() + 22 + row * 44
}
fn app_vol_y() -> i32 {
    rows_y0() + 202
}
fn app_slider_y() -> i32 {
    rows_y0() + 224
}
fn scene_list(f: &Frame) -> Vec<String> {
    let pins = unsafe { PINS.clone() };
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
#[derive(Clone, Copy)]
struct Chord {
    ctrl: bool,
    alt: bool,
    shift: bool,
    win: bool,
    vk: u32,
}
fn is_modifier_vk(vk: u32) -> bool {
    matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}
fn vk_token(vk: u32) -> String {
    match vk {
        0x08 => "Backspace".into(),
        0x09 => "Tab".into(),
        0x0D => "Enter".into(),
        0x14 => "CapsLock".into(),
        0x1B => "Esc".into(),
        0x20 => "Space".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x23 => "End".into(),
        0x24 => "Home".into(),
        0x25 => "Left".into(),
        0x26 => "Up".into(),
        0x27 => "Right".into(),
        0x28 => "Down".into(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk).unwrap_or('?').to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        _ => format!("0x{:02X}", vk),
    }
}
fn parse_vk(s: &str) -> Option<u32> {
    let u = s.trim().to_ascii_uppercase();
    let special = match u.as_str() {
        "BACKSPACE" => Some(0x08),
        "TAB" => Some(0x09),
        "ENTER" => Some(0x0D),
        "CAPSLOCK" => Some(0x14),
        "ESC" | "ESCAPE" => Some(0x1B),
        "SPACE" => Some(0x20),
        "PAGEUP" => Some(0x21),
        "PAGEDOWN" => Some(0x22),
        "END" => Some(0x23),
        "HOME" => Some(0x24),
        "LEFT" => Some(0x25),
        "UP" => Some(0x26),
        "RIGHT" => Some(0x27),
        "DOWN" => Some(0x28),
        "INSERT" => Some(0x2D),
        "DELETE" => Some(0x2E),
        _ => None,
    };
    if special.is_some() {
        return special;
    }
    if u.len() == 1 {
        let b = u.as_bytes()[0];
        if b.is_ascii_alphanumeric() {
            return Some(b as u32);
        }
    }
    if let Some(n) = u.strip_prefix('F').and_then(|x| x.parse::<u32>().ok()) {
        if (1..=24).contains(&n) {
            return Some(0x70 + n - 1);
        }
    }
    if let Some(hex) = u.strip_prefix("0X") {
        if let Ok(v) = u32::from_str_radix(hex, 16) {
            if (1..=254).contains(&v) && !is_modifier_vk(v) {
                return Some(v);
            }
        }
    }
    None
}
fn chord_from(ctrl: bool, alt: bool, shift: bool, win: bool, vk: u32) -> String {
    let mut p: Vec<String> = Vec::new();
    if ctrl {
        p.push("Ctrl".into());
    }
    if alt {
        p.push("Alt".into());
    }
    if shift {
        p.push("Shift".into());
    }
    if win {
        p.push("Win".into());
    }
    p.push(vk_token(vk));
    p.join("+")
}
fn parse_chord(s: &str) -> Option<Chord> {
    let mut c = Chord {
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
        vk: 0,
    };
    let mut vk: Option<u32> = None;
    let mut any = false;
    for part in s.split('+') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        any = true;
        match p.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => c.ctrl = true,
            "alt" => c.alt = true,
            "shift" => c.shift = true,
            "win" | "windows" | "super" => c.win = true,
            _ => {
                if vk.is_some() {
                    return None;
                }
                vk = Some(parse_vk(p)?);
            }
        }
    }
    if !any {
        return None;
    }
    Some(Chord { vk: vk?, ..c })
}
fn pretty_chord(s: &str) -> String {
    let parts: Vec<&str> = s
        .split('+')
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .collect();
    parts.join(" + ")
}
fn hk_get(idx: i32) -> String {
    unsafe {
        match idx {
            0 => HK.toggle.clone(),
            1 => HK.mute_mic.clone(),
            2 => HK.ptt.clone(),
            3 => HK.ptm.clone(),
            4 => HK.solo_mic.clone(),
            5 => HK.replay.clone(),
            6 => HK.stream.clone(),
            7 => HK.record.clone(),
            8 => HK.next_scene.clone(),
            _ => String::new(),
        }
    }
}
fn hk_set(idx: i32, v: String) {
    unsafe {
        match idx {
            0 => HK.toggle = v,
            1 => HK.mute_mic = v,
            2 => HK.ptt = v,
            3 => HK.ptm = v,
            4 => HK.solo_mic = v,
            5 => HK.replay = v,
            6 => HK.stream = v,
            7 => HK.record = v,
            8 => HK.next_scene = v,
            _ => {}
        }
    }
}
const HK_ROWS: usize = 9;
fn hk_rows() -> [[&'static str; 2]; HK_ROWS] {
    [
        ["открыть панель", "open panel"],
        ["микрофон", "microphone"],
        ["push-to-talk", "push-to-talk"],
        ["push-to-mute", "push-to-mute"],
        ["соло микрофона", "mic solo"],
        ["сохранить клип", "save clip"],
        ["эфир", "stream"],
        ["запись", "record"],
        ["следующая сцена", "next scene"],
    ]
}
fn match_action(ctrl: bool, alt: bool, shift: bool, win: bool, vk: u32) -> Option<i32> {
    for idx in 0..HK_ROWS as i32 {
        let s = hk_get(idx);
        if s.is_empty() {
            continue;
        }
        if let Some(c) = parse_chord(&s) {
            if c.vk == vk && c.ctrl == ctrl && c.alt == alt && c.shift == shift && c.win == win {
                return Some(idx);
            }
        }
    }
    None
}
unsafe fn current_mods(k: &KBDLLHOOKSTRUCT) -> (bool, bool, bool, bool) {
    let down = |vk: u16| (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0;
    (
        down(VK_LCONTROL) || down(VK_RCONTROL) || down(VK_CONTROL),
        down(VK_LMENU) || down(VK_RMENU) || down(VK_MENU) || (k.flags & LLKHF_ALTDOWN) != 0,
        down(VK_LSHIFT) || down(VK_RSHIFT) || down(VK_SHIFT),
        down(VK_LWIN) || down(VK_RWIN),
    )
}
unsafe extern "system" fn key(code: i32, w: usize, l: isize) -> isize {
    if code == 0 {
        let k = &*(l as *const KBDLLHOOKSTRUCT);
        let vk = k.vkCode;
        let up = (k.flags & LLKHF_UP) != 0;
        if BIND_TARGET >= 0 && !is_modifier_vk(vk) {
            if !up {
                let (ctrl, alt, shift, win) = current_mods(k);
                if vk == VK_ESCAPE as u32 && !(ctrl || alt || shift || win) {
                    *PENDING.lock().unwrap() = String::new();
                } else {
                    *PENDING.lock().unwrap() = chord_from(ctrl, alt, shift, win, vk);
                }
                PostMessageW(PANEL, WM_BIND, 0, 0);
            }
            return 1;
        }
        if vk == VK_ESCAPE as u32 {
            if up {
                if ESC_HELD {
                    ESC_HELD = false;
                    return 1;
                }
            } else if OPEN.load(Relaxed) {
                if !ESC_HELD {
                    ESC_HELD = true;
                    PostMessageW(PANEL, WM_ESC, 0, 0);
                }
                return 1;
            }
            return CallNextHookEx(null_mut(), code, w, l);
        }
        if is_modifier_vk(vk) {
            return CallNextHookEx(null_mut(), code, w, l);
        }
        if up {
            if HELD_ACTION != 0 && HELD_VK == vk {
                let act = HELD_ACTION;
                HELD_ACTION = 0;
                HELD_VK = 0;
                if act == 12 {
                    PostMessageW(PANEL, WM_HOTKEY_ACTION, 19, 0);
                } else if act == 13 {
                    PostMessageW(PANEL, WM_HOTKEY_ACTION, 20, 0);
                }
                return 1;
            }
            return CallNextHookEx(null_mut(), code, w, l);
        }
        if HELD_ACTION != 0 && HELD_VK == vk {
            return 1;
        }
        let (ctrl, alt, shift, win) = current_mods(k);
        if let Some(idx) = match_action(ctrl, alt, shift, win, vk) {
            HELD_ACTION = idx + 10;
            HELD_VK = vk;
            PostMessageW(PANEL, WM_HOTKEY_ACTION, (idx + 10) as usize, 0);
            return 1;
        }
    }
    CallNextHookEx(null_mut(), code, w, l)
}

// --- трей -------------------------------------------------------------------
fn tray_nid(flags: u32, tip: &str) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = unsafe { PANEL };
    nid.uID = 1;
    nid.uFlags = flags;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = unsafe { ICON };
    let t: Vec<u16> = tip.encode_utf16().collect();
    let n = t.len().min(nid.szTip.len() - 1);
    nid.szTip[..n].copy_from_slice(&t[..n]);
    nid
}
unsafe fn tray_add() {
    if PANEL.is_null() {
        return;
    }
    let nid = tray_nid(NIF_MESSAGE | NIF_ICON | NIF_TIP, "cue.");
    let ok = Shell_NotifyIconW(NIM_ADD, &nid);
    if ok != 0 {
        TRAY_ADDED = true;
    }
}
unsafe fn tray_tip(tip: &str) {
    if !TRAY_ADDED {
        return;
    }
    let nid = tray_nid(NIF_TIP, tip);
    let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
}
unsafe fn tray_remove() {
    if !TRAY_ADDED {
        return;
    }
    let nid = tray_nid(0, "");
    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    TRAY_ADDED = false;
}
unsafe fn tray_refresh() {
    if !TRAY_ADDED {
        return;
    }
    let f = FRAME.lock().unwrap().clone();
    let status = match f {
        None => tr("нет связи с obs", "no obs connection"),
        Some(f) if f.live && f.rec => tr("в эфире · запись", "live · rec"),
        Some(f) if f.live => tr("в эфире", "live"),
        Some(f) if f.rec => tr("запись", "rec"),
        Some(_) => tr("вне эфира", "off air"),
    };
    tray_tip(&format!("cue. · {status}"));
}
unsafe fn tray_balloon() {
    if !TRAY_ADDED {
        return;
    }
    let Some((msg, warn)) = take_toast() else {
        return;
    };
    let mut nid = tray_nid(NIF_INFO, "");
    let u: Vec<u16> = msg.encode_utf16().collect();
    let n = u.len().min(nid.szInfo.len() - 1);
    nid.szInfo[..n].copy_from_slice(&u[..n]);
    let title: Vec<u16> = "cue.".encode_utf16().collect();
    nid.szInfoTitle[..title.len()].copy_from_slice(&title);
    nid.dwInfoFlags = if warn { NIIF_WARNING } else { NIIF_INFO };
    nid.Anonymous.uTimeout = 5000;
    let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
}
unsafe fn tray_menu() {
    let mut pt = POINT { x: 0, y: 0 };
    let _ = GetCursorPos(&mut pt);
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let m_open = wide(&format!("{}", tr("открыть", "open")));
    let m_set = wide(&format!("{}", tr("настройки", "settings")));
    let m_quit = wide(&format!("{}", tr("выход", "quit cue.")));
    AppendMenuW(menu, MF_STRING, 1, m_open.as_ptr());
    AppendMenuW(menu, MF_STRING, 2, m_set.as_ptr());
    AppendMenuW(menu, MF_STRING, 3, m_quit.as_ptr());
    let _ = SetForegroundWindow(PANEL);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
        pt.x,
        pt.y,
        0,
        PANEL,
        null(),
    );
    let _ = PostMessageW(PANEL, WM_NULL, 0, 0);
    let _ = DestroyMenu(menu);
    match cmd {
        1 => open_panel(false),
        2 => open_panel(true),
        3 => quit_app(),
        _ => {}
    }
}

// --- автозапуск -------------------------------------------------------------
unsafe fn set_autostart_on(on: bool) -> bool {
    let sub = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let name = wide("cue");
    let mut key: HKEY = null_mut();
    if RegCreateKeyExW(
        HKEY_CURRENT_USER,
        sub.as_ptr(),
        0,
        null(),
        0,
        KEY_SET_VALUE,
        null(),
        &mut key,
        null_mut(),
    ) != 0
    {
        return false;
    }
    let res = if on {
        let exe = env::current_exe()
            .map(|p| format!("\"{}\"", p.display()))
            .unwrap_or_default();
        let data: Vec<u16> = exe.encode_utf16().chain([0]).collect();
        RegSetValueExW(
            key,
            name.as_ptr(),
            0,
            REG_SZ,
            data.as_ptr() as *const u8,
            (data.len() * 2) as u32,
        )
    } else {
        let r = RegDeleteValueW(key, name.as_ptr());
        if r == 0 || r == 2 {
            0
        } else {
            r
        }
    };
    RegCloseKey(key);
    res == 0
}

// --- мониторы и раскладка ---------------------------------------------------
static MONITORS: LazyLock<Mutex<Vec<RECT>>> = LazyLock::new(|| Mutex::new(Vec::new()));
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
        let mon = MONITOR;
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
fn panel_size() -> (i32, i32) {
    let s = unsafe { SCALE }.max(50);
    (BW * s / 100, BH * s / 100)
}
unsafe fn layout_windows() {
    DISPLAY_COUNT.store(monitor_list().len(), Relaxed);
    let mon = target_monitor_rect();
    let (mut w, mut h) = panel_size();
    let limit = (mon.bottom - mon.top - 24).max(1);
    if h > limit {
        w = w * limit / h;
        h = limit;
    }
    let margin = 24 * SCALE / 100;
    let px = if SIDE == 0 {
        mon.right - w - margin
    } else {
        mon.left + margin
    };
    let py = mon.top + ((mon.bottom - mon.top) - h) / 2;
    MoveWindow(
        DIM,
        mon.left,
        mon.top,
        mon.right - mon.left,
        mon.bottom - mon.top,
        1,
    );
    MoveWindow(PANEL, px, py, w, h, 0);
    let mut sx = if SIDE == 0 { px - w - 8 } else { px + w + 8 };
    if sx < mon.left {
        sx = mon.left;
    }
    if sx + w > mon.right {
        sx = mon.right - w;
    }
    MoveWindow(SET, sx, py, w, h, 0);
    let d = (48 * w / BW).max(12);
    for hw in [PANEL, SET] {
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, d, d);
        SetWindowRgn(hw, rgn, 0);
    }
    layout::position_menu();
    let _ = InvalidateRect(PANEL, null(), 0);
    let _ = InvalidateRect(SET, null(), 0);
}

// ---------------------------------------------------------------------------
// отрисовка и действия
// ---------------------------------------------------------------------------
static mut TRAY_KEY: String = String::new();
unsafe fn rect(dc: HDC, x: i32, y: i32, w: i32, h: i32, col: u32, r: i32) {
    if w <= 0 || h <= 0 {
        return;
    }
    let b = GetStockObject(DC_BRUSH);
    SetDCBrushColor(dc, col);
    let a = SelectObject(dc, b);
    let pen = SelectObject(dc, GetStockObject(NULL_PEN));
    RoundRect(dc, x, y, x + w + 1, y + h + 1, r, r);
    SelectObject(dc, pen);
    SelectObject(dc, a);
}
struct BackBuffer {
    dc: HDC,
    bitmap: HBITMAP,
    original: HGDIOBJ,
}
impl Drop for BackBuffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.original);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
#[derive(Default)]
struct UiResources {
    buffers: [Option<BackBuffer>; 6],
    fonts: HashMap<(i32, bool), HFONT>,
    transitions: HashMap<(usize, i32, i32), (Instant, f32)>,
}
impl Drop for UiResources {
    fn drop(&mut self) {
        for (_, font) in self.fonts.drain() {
            unsafe {
                DeleteObject(font);
            }
        }
    }
}
thread_local! {
    static UI_RES:std::cell::RefCell<UiResources>=Default::default();
}
unsafe fn buffer(dst: HDC, slot_id: usize, width: i32, height: i32) -> Option<HDC> {
    UI_RES.with_borrow_mut(|res| {
        let slot = &mut res.buffers[slot_id];
        if let Some(b) = slot {
            return Some(b.dc);
        }
        let dc = CreateCompatibleDC(dst);
        if dc.is_null() {
            return None;
        }
        let bitmap = CreateCompatibleBitmap(dst, width, height);
        if bitmap.is_null() {
            DeleteDC(dc);
            return None;
        }
        let original = SelectObject(dc, bitmap);
        if original.is_null() {
            DeleteObject(bitmap);
            DeleteDC(dc);
            return None;
        }
        *slot = Some(BackBuffer {
            dc,
            bitmap,
            original,
        });
        Some(dc)
    })
}
fn ease(dc: HDC, x: i32, y: i32, goal: f32) -> f32 {
    UI_RES.with_borrow_mut(|res| {
        let now = Instant::now();
        let (last, v) = res
            .transitions
            .entry((dc as usize, x, y))
            .or_insert((now, goal));
        let dt = now.duration_since(*last).as_secs_f32();
        *last = now;
        *v += (goal - *v) * (1.0 - (-dt * 21.0).exp());
        if (goal - *v).abs() < 0.002 {
            *v = goal
        }
        *v
    })
}
fn blend(a: u32, b: u32, t: f32) -> u32 {
    let ch = |v: u32, k: u32| ((v >> k) & 255) as f32;
    [0, 8, 16].into_iter().fold(0, |v, k| {
        v | (((ch(a, k) * (1. - t) + ch(b, k) * t).round() as u32) << k)
    })
}
unsafe fn ui_font(size: i32, s: &str) -> HFONT {
    let glyph = s.starts_with(|c: char| (0xe000..=0xf8ff).contains(&(c as u32)));
    UI_RES.with_borrow_mut(|res| {
        *res.fonts
            .entry((size, glyph))
            .or_insert_with(|| make_font(size, s))
    })
}
unsafe fn make_font(size: i32, s: &str) -> HFONT {
    CreateFontW(
        -size,
        0,
        0,
        0,
        400,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        wide(
            if s.starts_with(|c: char| (0xe000..=0xf8ff).contains(&(c as u32))) {
                "Segoe MDL2 Assets"
            } else if size > 14 {
                "Segoe UI Variable Display"
            } else {
                "Segoe UI Variable Text"
            },
        )
        .as_ptr(),
    )
}
unsafe fn text(dc: HDC, x: i32, y: i32, w: i32, s: &str, col: u32, size: i32, center: bool) {
    let font = ui_font(size, s);
    let old = SelectObject(dc, font);
    SetTextColor(dc, col);
    SetBkMode(dc, 1);
    DrawTextW(
        dc,
        wide(s).as_ptr(),
        -1,
        &mut RECT {
            left: x,
            top: y - 14,
            right: x + w,
            bottom: y + 14,
        },
        DT_SINGLELINE
            | DT_VCENTER
            | DT_END_ELLIPSIS
            | DT_NOPREFIX
            | if center { DT_CENTER } else { 0 },
    );
    SelectObject(dc, old);
}
fn chat_role_col(role: u8) -> u32 {
    if role & ROLE_BROADCASTER != 0 {
        accent()
    } else if role & ROLE_MOD != 0 {
        0x7ee787
    } else if role & ROLE_VIP != 0 {
        0xd97aff
    } else {
        0
    }
}
fn chat_role_bg(role: u8) -> Option<u32> {
    if role & ROLE_BROADCASTER != 0 {
        Some(accent_bg())
    } else if role & ROLE_MOD != 0 {
        Some(0x1f2e1c)
    } else if role & ROLE_VIP != 0 {
        Some(0x2c1c2e)
    } else {
        None
    }
}
unsafe fn chat_line(dc: HDC, x: i32, y: i32, w: i32, l: &ChatLine) {
    if let Some(bg) = chat_role_bg(l.role) {
        rect(dc, x - 6, y - 12, w + 12, 24, bg, 4);
    }
    let rc = chat_role_col(l.role);
    let nick_col = if l.color != 0 {
        l.color
    } else if rc != 0 {
        rc
    } else {
        FG
    };
    let mark = if l.role & ROLE_BROADCASTER != 0 {
        "broadcaster"
    } else if l.role & ROLE_MOD != 0 {
        "mod"
    } else if l.role & ROLE_VIP != 0 {
        "vip"
    } else {
        ""
    };
    let mut segs: Vec<(String, u32)> = Vec::with_capacity(4);
    segs.push((format!("{} · ", l.src), GREY));
    if !mark.is_empty() {
        segs.push((format!("[{}] ", mark), rc));
    }
    segs.push((format!("{}: ", l.name), nick_col));
    segs.push((l.text.clone(), FG));
    let font = ui_font(12, "a");
    let old = SelectObject(dc, font);
    SetBkMode(dc, 1);
    let mut cx = x;
    let mut rem = w;
    for (s, col) in &segs {
        if rem <= 4 {
            break;
        }
        SetTextColor(dc, *col);
        let wtxt = wide(s);
        let mut sz = SIZE { cx: 0, cy: 0 };
        GetTextExtentPoint32W(
            dc,
            wtxt.as_ptr(),
            wtxt.len().saturating_sub(1) as i32,
            &mut sz,
        );
        let adv = sz.cx.clamp(0, rem);
        DrawTextW(
            dc,
            wtxt.as_ptr(),
            -1,
            &mut RECT {
                left: cx,
                top: y - 14,
                right: cx + rem,
                bottom: y + 14,
            },
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        cx += adv;
        rem -= adv;
    }
    SelectObject(dc, old);
}
unsafe fn slide(dc: HDC, y: i32, n: i32, v: i32) {
    let acc = accent();
    rect(dc, 20, y, n, 4, BAR, 4);
    let k = (v.clamp(0, 100) * n / 100).max(0);
    rect(dc, 20, y, k, 4, acc, 4);
    rect(dc, 14 + k, y - 4, 12, 12, FG, 12);
}
unsafe fn button(dc: HDC, x: i32, y: i32, w: i32, h: i32, label: &str, active: bool, hover: bool) {
    let acc = accent();
    let v = ease(dc, x, y, hover as u8 as f32);
    let bg = if active {
        blend(accent_bg(), acc, v * 0.15)
    } else {
        blend(BAR, HOVER, v)
    };
    rect(dc, x, y, w, h, bg, 16);
    let col = if active { acc } else { FG };
    let size = if w <= 32 { 15 } else { 13 };
    let inset = if w > 72 { 6 } else { 0 };
    text(
        dc,
        x + inset,
        y + h / 2,
        w - 2 * inset,
        label,
        col,
        size,
        true,
    );
}
unsafe fn action_button(
    dc: HDC,
    x: i32,
    y: i32,
    w: i32,
    glyph: &str,
    label: &str,
    selected: bool,
    hover: bool,
) {
    button(dc, x, y, w, 34, "", selected, hover);
    let color = if selected { accent() } else { FG };
    text(dc, x + 8, y + 17, 22, glyph, color, 15, true);
    text(dc, x + 32, y + 17, w - 38, label, color, 13, true);
}
fn hit(x: i32, y: i32, x0: i32, y0: i32, x1: i32, y1: i32) -> bool {
    (x0..=x1).contains(&x) && (y0..=y1).contains(&y)
}
fn hit_circle(x: i32, y: i32, cx: i32, cy: i32, r: i32) -> bool {
    (x - cx).pow(2) + (y - cy).pow(2) <= r * r
}
const COL: i32 = 176;
fn profile_y(filters: usize) -> i32 {
    336 + (filters.clamp(1, 5) as i32) * 36
}
fn seg(i: i32, n: i32) -> (i32, i32) {
    let slot = (348 - COL + 4) / n;
    let x = COL + i * slot;
    (x, if i == n - 1 { 348 - x } else { slot - 4 })
}
fn segment_at(x: i32, n: i32) -> Option<i32> {
    (0..n).find(|&i| {
        let (left, width) = seg(i, n);
        (left..left + width).contains(&x)
    })
}
#[test]
fn aligned_options() {
    for n in 2..=4 {
        for i in 0..n {
            let (x, w) = seg(i, n);
            assert_eq!(segment_at(x + w / 2, n), Some(i));
            assert_eq!(segment_at(x + w, n), None);
            if i == n - 1 {
                assert_eq!(x + w, 348);
            }
        }
    }
}
fn tab_x(i: i32) -> i32 {
    16 + i * 85
}
fn tab_label(i: i32) -> &'static str {
    match i {
        0 => tr("вид", "looks"),
        1 => "OBS",
        2 => tr("эфир", "live"),
        3 => tr("клавиши", "keys"),
        _ => "",
    }
}
unsafe fn meter(dc: HDC, y: i32, n: &str, m: bool) {
    let v = if m {
        0.
    } else {
        METERS
            .lock()
            .unwrap()
            .get(n)
            .map(|&(v, t)| decay(v, t))
            .unwrap_or_default()
    };
    let acc = accent();
    let v = ease(dc, 232, y, v as f32) as f64;
    for i in 0..24 {
        let c = if i as f64 >= v * 24. {
            BAR
        } else if i >= 22 {
            0x8083ff
        } else if i >= 18 {
            0x79caff
        } else {
            acc
        };
        rect(dc, 232 + 5 * i, y - 5, 3, 10, c, 3);
    }
}
fn fmt_dur(ms: u64) -> String {
    let s = ms / 1000;
    format!("{:02}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
}
fn send_cmd(name: &'static str, args: V) {
    let res = {
        let g = TX.lock().unwrap();
        match g.as_ref() {
            Some(tx) => tx.try_send((name, args)),
            None => return,
        }
    };
    match res {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => {}
        Err(TrySendError::Disconnected(_)) => toast_warn("нет связи с obs", "no obs connection"),
    }
}
unsafe fn toggle_mic_hk() {
    let Some(f) = frame() else {
        toast_warn("нет связи с obs", "no obs connection");
        return;
    };
    if f.mic.name.is_empty() {
        toast_warn("нет микрофона", "no microphone");
        return;
    }
    send_cmd("ToggleInputMute", json!({"inputName": f.mic.name}));
}
unsafe fn ptt(on: bool) {
    PTT_HELD = on;
    if !on {
        MIC_SUPPRESS = Some(Instant::now() + Duration::from_millis(700));
    }
    let Some(f) = frame() else { return };
    if f.mic.name.is_empty() {
        if on {
            toast_warn("нет микрофона", "no microphone");
        }
        return;
    }
    send_cmd(
        "SetInputMute",
        json!({"inputName": f.mic.name, "inputMuted": !on}),
    );
}
unsafe fn ptm(on: bool) {
    PTM_HELD = on;
    if !on {
        MIC_SUPPRESS = Some(Instant::now() + Duration::from_millis(700));
    }
    let Some(f) = frame() else { return };
    if f.mic.name.is_empty() {
        if on {
            toast_warn("нет микрофона", "no microphone");
        }
        return;
    }
    send_cmd(
        "SetInputMute",
        json!({"inputName": f.mic.name, "inputMuted": on}),
    );
}
unsafe fn solo_mic_action() {
    let Some(f) = frame() else {
        toast_warn("нет связи с obs", "no obs connection");
        return;
    };
    for i in &f.other {
        send_cmd(
            "SetInputMute",
            json!({"inputName": i.name, "inputMuted": true}),
        );
    }
    if !f.mic.name.is_empty() && f.mic.mute {
        send_cmd(
            "SetInputMute",
            json!({"inputName": f.mic.name, "inputMuted": false}),
        );
    }
    toast("соло микрофона", "mic solo");
}
unsafe fn replay_action() {
    let Some(f) = frame() else {
        toast_warn("нет связи с obs", "no obs connection");
        return;
    };
    if f.replay {
        send_cmd("SaveReplayBuffer", json!({}));
    } else {
        send_cmd("StartReplayBuffer", json!({}));
    }
}
unsafe fn next_scene_action() {
    let Some(f) = frame() else {
        toast_warn("нет связи с obs", "no obs connection");
        return;
    };
    if f.names.is_empty() {
        return;
    }
    let cur = f.names.iter().position(|n| n == &f.cur).unwrap_or(0);
    let next = f.names[(cur + 1) % f.names.len()].clone();
    send_cmd("SetCurrentProgramScene", json!({"sceneName": next}));
}
unsafe fn do_action(id: i32) {
    match id {
        10 => toggle(),
        11 => toggle_mic_hk(),
        12 => ptt(true),
        13 => ptm(true),
        14 => solo_mic_action(),
        15 => replay_action(),
        16 => send_cmd("ToggleStream", json!({})),
        17 => send_cmd("ToggleRecord", json!({})),
        18 => next_scene_action(),
        19 => ptt(false),
        20 => ptm(false),
        _ => {}
    }
}
fn apply_preset(p: &AudioPreset) {
    for i in &p.inputs {
        send_cmd(
            "SetInputMute",
            json!({"inputName": i.name, "inputMuted": i.mute}),
        );
        send_cmd(
            "SetInputVolume",
            json!({"inputName": i.name, "inputVolumeMul": i.volume}),
        );
    }
}
unsafe fn save_preset(i: usize) {
    let Some(f) = frame() else {
        toast_warn("нет связи с obs", "no obs connection");
        return;
    };
    let mut inputs = Vec::new();
    if !f.mic.name.is_empty() {
        inputs.push(PresetInput {
            name: f.mic.name.clone(),
            volume: f.mic.volume,
            mute: f.mic.mute,
        });
    }
    for o in &f.other {
        inputs.push(PresetInput {
            name: o.name.clone(),
            volume: o.volume,
            mute: o.mute,
        });
    }
    if inputs.is_empty() {
        toast_warn("нет источников звука", "no audio sources");
        return;
    }
    PRESETS[i] = AudioPreset {
        scene: f.cur,
        inputs,
    };
    save_cfg();
    toast("пресет сохранён", "preset saved");
}
unsafe fn apply_preset_slot(i: usize) {
    let p = PRESETS[i].clone();
    if p.inputs.is_empty() {
        toast_warn("пресет пуст", "preset is empty");
        return;
    }
    apply_preset(&p);
    toast("пресет применён", "preset applied");
}
unsafe fn run_macro(m: &Macro) {
    if !m.scene.is_empty() {
        send_cmd("SetCurrentProgramScene", json!({"sceneName": m.scene}));
    }
    if m.mute {
        if let Some(f) = frame() {
            if !f.mic.name.is_empty() {
                send_cmd(
                    "SetInputMute",
                    json!({"inputName": f.mic.name, "inputMuted": true}),
                );
            }
        }
    }
    for st in &m.steps {
        if let Some(scene) = st["scene"].as_str().filter(|s| !s.is_empty()) {
            send_cmd("SetCurrentProgramScene", json!({"sceneName": scene}));
        } else if let Some(src) = st["mute"].as_str().filter(|s| !s.is_empty()) {
            let muted = st["muted"].as_bool().unwrap_or(true);
            send_cmd(
                "SetInputMute",
                json!({"inputName": src, "inputMuted": muted}),
            );
        } else if let Some(src) = st["volume"].as_str().filter(|s| !s.is_empty()) {
            if let Some(v) = st["value"].as_f64() {
                send_cmd(
                    "SetInputVolume",
                    json!({"inputName": src, "inputVolumeMul": v.clamp(0.0, 1.0)}),
                );
            }
        } else if let Some(flt) = st["filter"].as_str().filter(|s| !s.is_empty()) {
            if let Some(src) = st["source"].as_str().filter(|s| !s.is_empty()) {
                let on = st["enabled"].as_bool().unwrap_or(true);
                send_cmd(
                    "SetSourceFilterEnabled",
                    json!({"sourceName": src, "filterName": flt, "filterEnabled": on}),
                );
            }
        } else if let Some(act) = st["action"].as_str() {
            let cmd: Option<&'static str> = match act {
                "ToggleStream" => Some("ToggleStream"),
                "ToggleRecord" => Some("ToggleRecord"),
                "ToggleRecordPause" => Some("ToggleRecordPause"),
                "SaveReplayBuffer" => Some("SaveReplayBuffer"),
                "StartReplayBuffer" => Some("StartReplayBuffer"),
                "StopReplayBuffer" => Some("StopReplayBuffer"),
                _ => None,
            };
            if let Some(c) = cmd {
                send_cmd(c, json!({}));
            }
        }
    }
}
unsafe fn add_scene_rule() {
    let Some(exe) = foreground_exe() else {
        toast_warn("нет активного окна", "no foreground window");
        return;
    };
    let Some(f) = frame() else {
        toast_warn("нет связи с obs", "no obs connection");
        return;
    };
    if f.cur.is_empty() {
        return;
    }
    if SCENE_RULES.iter().any(|(e, _)| *e == exe) {
        toast("правило уже есть", "rule already exists");
        return;
    }
    if SCENE_RULES.len() >= 8 {
        toast_warn("слишком много правил", "too many rules");
        return;
    }
    SCENE_RULES.push((exe, f.cur.clone()));
    save_cfg();
    toast("правило добавлено", "rule added");
}
unsafe fn cycle_obs_profile() {
    let Some(f) = frame() else {
        toast_warn("нет связи с obs", "no obs connection");
        return;
    };
    if f.profiles.is_empty() {
        toast_warn("профили obs недоступны", "obs profiles unavailable");
        return;
    }
    let cur = f.profiles.iter().position(|p| p == &f.profile).unwrap_or(0);
    let next = f.profiles[(cur + 1) % f.profiles.len()].clone();
    send_cmd("SetCurrentProfile", json!({"profileName": next}));
    if let Some(fr) = FRAME.lock().unwrap().as_mut() {
        fr.profile = next;
    }
}
unsafe fn cycle_obs_collection() {
    let Some(f) = frame() else {
        toast_warn("нет связи с obs", "no obs connection");
        return;
    };
    if f.collections.is_empty() {
        toast_warn("коллекции сцен недоступны", "scene collections unavailable");
        return;
    }
    let cur = f
        .collections
        .iter()
        .position(|p| p == &f.collection)
        .unwrap_or(0);
    let next = f.collections[(cur + 1) % f.collections.len()].clone();
    send_cmd(
        "SetCurrentSceneCollection",
        json!({"sceneCollectionName": next}),
    );
    if let Some(fr) = FRAME.lock().unwrap().as_mut() {
        fr.collection = next;
    }
}
unsafe fn sync_prev_state() {
    let g = FRAME.lock().unwrap();
    if let Some(f) = g.as_ref() {
        PREV_CONN = true;
        PREV_LIVE = f.live;
        PREV_REC = f.rec;
        PREV_MIC = f.mic.mute;
    } else {
        PREV_CONN = false;
        PREV_LIVE = false;
        PREV_REC = false;
        PREV_MIC = false;
    }
}
unsafe fn process_stop_hold() {
    let Some((which, t0)) = STOP_HOLD else {
        return;
    };
    let down = (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0;
    if !down {
        STOP_HOLD = None;
        if which == 2 && t0.elapsed() < Duration::from_millis(800) {
            if frame().map(|f| f.rec).unwrap_or(false) {
                send_cmd("ToggleRecordPause", json!({}));
            }
        }
    } else if t0.elapsed() >= Duration::from_millis(800) {
        STOP_HOLD = None;
        send_cmd(
            if which == 1 {
                "ToggleStream"
            } else {
                "ToggleRecord"
            },
            json!({}),
        );
    }
}
unsafe fn on_ui_tick() {
    process_stop_hold();
    let f = frame();
    let conn = f.is_some();
    if PREV_CONN && !conn {
        toast_warn("связь с obs потеряна", "lost obs connection");
    }
    if let Some(f) = f.as_ref() {
        if PREV_CONN {
            if !PREV_LIVE && f.live {
                toast("эфир начался", "stream started");
            }
            if PREV_LIVE && !f.live {
                toast("эфир остановлен", "stream stopped");
            }
            if !PREV_REC && f.rec {
                toast("запись пошла", "recording started");
            }
            if PREV_REC && !f.rec {
                toast("запись остановлена", "recording stopped");
            }
            let suppressed =
                PTT_HELD || PTM_HELD || MIC_SUPPRESS.map(|t| Instant::now() < t).unwrap_or(false);
            if !suppressed && !PREV_MIC && f.mic.mute && !f.mic.name.is_empty() {
                if f.live {
                    toast_warn("микрофон выключен", "microphone muted");
                } else {
                    toast("микрофон выключен", "microphone muted");
                }
            }
            if f.cur != PREV_SCENE && !f.cur.is_empty() {
                if PRESET_ON_SCENE {
                    if let Some(p) = PRESETS
                        .iter()
                        .find(|p| p.scene == f.cur && !p.inputs.is_empty())
                    {
                        apply_preset(p);
                    }
                }
                PREV_SCENE = f.cur.clone();
            }
            let skipped = f.render_skipped.saturating_sub(PREV_RENDER_SKIP);
            let lag = (f.fps > 0.0 && f.fps < 20.0) || f.render_lag > 25.0;
            let cool = LAST_LAG_WARN
                .map(|t| t.elapsed() > Duration::from_secs(20))
                .unwrap_or(true);
            if (f.live || f.rec) && (skipped > 0 || lag) && cool {
                LAST_LAG_WARN = Some(Instant::now());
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
        } else {
            PREV_SCENE = f.cur.clone();
        }
        PREV_RENDER_SKIP = f.render_skipped;
        PREV_CONN = true;
        PREV_LIVE = f.live;
        PREV_REC = f.rec;
        PREV_MIC = f.mic.mute;
        let max_mix = f.other.len().saturating_sub(3);
        if MIX > max_mix {
            MIX = max_mix;
        }
    } else {
        PREV_CONN = false;
        PREV_LIVE = false;
        PREV_REC = false;
        PREV_MIC = false;
        PREV_SCENE.clear();
        PREV_RENDER_SKIP = 0;
    }
    let en = EN;
    let live = f.as_ref().map(|x| x.live).unwrap_or(false);
    let rec = f.as_ref().map(|x| x.rec).unwrap_or(false);
    let key = format!("{}|{}|{}|{}", en as u8, conn as u8, live as u8, rec as u8);
    if key != TRAY_KEY {
        TRAY_KEY = key;
        tray_refresh();
    }
}
unsafe fn toggle() {
    let now_open = !OPEN.fetch_xor(true, Relaxed);
    ShowWindow(SET, SW_HIDE);
    BIND_TARGET = -1;
    if now_open {
        INDEX = 0;
        layout_windows();
        audio();
        for h in [DIM, PANEL] {
            if START.is_none() {
                SetLayeredWindowAttributes(h, 0, 0, LWA_ALPHA);
            }
            ShowWindow(h, SW_SHOWNOACTIVATE);
            BringWindowToTop(h);
        }
        SetWindowPos(
            PANEL,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        SetTimer(PANEL, 2, 32, None);
        sync_prev_state();
    } else {
        STOP_HOLD = None;
        if PTT_HELD {
            ptt(false);
        }
        if PTM_HELD {
            ptm(false);
        }
        if !layout::chat_active() {
            CHAT.lock().unwrap().clear();
        }
    }
    layout::sync();
    FROM = OPACITY;
    START = Some(Instant::now());
    SetTimer(PANEL, 1, 15, None);
    notify_workers();
}
unsafe fn open_panel(show_settings: bool) {
    if !OPEN.load(Relaxed) {
        toggle();
    }
    if show_settings {
        SET_PAGE = 0;
        BIND_TARGET = -1;
        SetWindowPos(
            SET,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        InvalidateRect(SET, null(), 0);
    }
}
unsafe fn quit_app() {
    save_cfg();
    tray_remove();
    BIND_TARGET = -1;
    if !PANEL.is_null() {
        KillTimer(PANEL, 1);
        KillTimer(PANEL, 2);
    }
    VOL.clear();
    PostQuitMessage(0);
}

unsafe fn draw_audio_row(
    dc: HDC,
    lx: i32,
    ly: i32,
    cy: i32,
    name: &str,
    mute: bool,
    vol: f32,
    glyph: &str,
    is_mic: bool,
) {
    let hover = hit_circle(lx, ly, 34, cy, 18);
    let v = ease(dc, 14, cy, hover as u8 as f32);
    let bg = if mute {
        blend(0x362354, 0x4b3c91, v)
    } else {
        blend(BAR, HOVER, v)
    };
    rect(dc, 16, cy - 18, 36, 36, bg, 36);
    text(
        dc,
        if is_mic { 24 } else { 22 },
        cy + 1,
        24,
        glyph,
        if mute { 0xaba1ff } else { FG },
        17,
        true,
    );
    if mute {
        let pen = CreatePen(0, 2, 0xaba1ff);
        let old = SelectObject(dc, pen);
        MoveToEx(dc, 25, cy - 9, null_mut());
        LineTo(dc, 43, cy + 9);
        SelectObject(dc, old);
        DeleteObject(pen);
    }
    text(
        dc,
        60,
        cy - 8,
        164,
        name,
        if mute { GREY } else { FG },
        13,
        false,
    );
    if mute {
        text(
            dc,
            232,
            cy,
            120,
            tr("звук выкл", "muted"),
            0xaba1ff,
            12,
            true,
        );
    }
    rect(dc, 60, cy + 10, 150, 4, BAR, 4);
    let k = (ease(dc, 60, cy, vol.clamp(0.0, 1.0)) * 150.).round() as i32;
    rect(dc, 60, cy + 10, k, 4, accent(), 4);
    rect(dc, 54 + k, cy + 6, 12, 12, FG, 12);
    if !mute {
        meter(dc, cy, name, false);
    }
}
unsafe fn draw_toast(dc: HDC, y: i32) {
    if let Some((msg, warn)) = toast_text() {
        let bg = if warn { 0x1f1f4d } else { accent_bg() };
        rect(dc, 28, y, 312, 32, bg, 32);
        text(dc, 28, y + 16, 312, &msg, FG, 12, true);
    }
}
unsafe fn paint(h: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dst = BeginPaint(h, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    let _ = GetClientRect(h, &mut rc);
    let cw = (rc.right - rc.left).max(1);
    let ch = (rc.bottom - rc.top).max(1);
    let Some(dc) = buffer(dst, (h == SET) as usize, BW * 2, BH * 2) else {
        EndPaint(h, &ps);
        return;
    };
    SetMapMode(dc, 8);
    SetWindowExtEx(dc, BW, BH, null_mut());
    SetViewportExtEx(dc, BW * 2, BH * 2, null_mut());

    rect(dc, 0, 0, BW, BH, BG, 0);
    let mut pt = POINT { x: 0, y: 0 };
    let _ = GetCursorPos(&mut pt);
    let _ = ScreenToClient(h, &mut pt);
    let lx = pt.x * BW / cw;
    let ly = pt.y * BH / ch;
    let acc = accent();
    let t = |x, y, w, s: &str, col| text(dc, x, y, w, s, col, 13, false);
    let icon = |x, y, g: &str, col| text(dc, x, y, 24, g, col, 17, true);
    macro_rules! btn {
        ($x:expr, $y:expr, $w:expr, $h:expr, $s:expr, $on:expr) => {{
            let hover = hit(lx, ly, $x, $y, $x + $w, $y + $h);
            button(dc, $x, $y, $w, $h, $s, $on, hover);
        }};
    }
    macro_rules! toggle_draw {
        ($x:expr, $y:expr, $on:expr) => {{
            rect(dc, $x, $y, 44, 24, if $on { acc } else { HOVER }, 24);
            rect(
                dc,
                if $on { $x + 24 } else { $x + 4 },
                $y + 4,
                16,
                16,
                if $on { BG } else { GREY },
                16,
            );
        }};
    }
    if h == SET {
        icon(16, 27, "\u{e713}", acc);
        text(dc, 48, 27, 220, tr("настройки", "settings"), FG, 18, false);
        icon(328, 27, "\u{e711}", FG);
        for (i, glyph) in ["\u{e790}", "\u{e9e9}", "\u{e704}", "\u{e765}"]
            .iter()
            .enumerate()
        {
            let i = i as i32;
            let x = tab_x(i);
            let selected = SET_PAGE == i;
            let hover = hit(lx, ly, x, 50, x + 81, 94);
            if hover {
                rect(dc, x, 49, 81, 44, BAR, 18);
            }
            if selected {
                rect(dc, x + 26, 94, 29, 3, acc, 3);
            }
            let color = if selected {
                acc
            } else if hover {
                FG
            } else {
                GREY
            };
            text(dc, x, 63, 81, glyph, color, 16, true);
            text(dc, x, 82, 81, tab_label(i), color, 12, true);
        }
        let f_opt = frame();
        let blank = Frame::default();
        let f = f_opt.as_ref().unwrap_or(&blank);
        let group = |top, bottom| rect(dc, 8, top, 352, bottom - top, blend(BG, BAR, 0.48), 24);
        match SET_PAGE {
            0 => {
                group(103, 310);
                group(318, 436);
                group(445, 590);
            }
            1 => {
                group(104, 251);
                let y = profile_y(f.filters.len());
                group(260, y - 36);
                group(y - 28, y + 72);
            }
            2 => {
                group(104, 312);
                group(319, 438);
                group(446, if SCENE_RULES.is_empty() { 520 } else { 636 });
            }
            _ => group(106, 574),
        }
        if SET_PAGE == 0 {
            let row = |cy, label: &str| t(20, cy, 152, label, FG);
            let choose = |cy: i32, labels: &[&str], active: i32| {
                rect(dc, COL, cy - 15, 348 - COL, 30, BG, 17);
                for (i, label) in labels.iter().enumerate() {
                    let (x, w) = seg(i as i32, labels.len() as i32);
                    let selected = i as i32 == active;
                    let hover = hit(lx, ly, x, cy - 15, x + w - 1, cy + 14);
                    if selected || hover {
                        rect(
                            dc,
                            x + 2,
                            cy - 13,
                            w - 4,
                            26,
                            if selected { blend(BAR, acc, 0.19) } else { BAR },
                            14,
                        );
                    }
                    text(
                        dc,
                        x,
                        cy,
                        w,
                        label,
                        if selected || hover { FG } else { GREY },
                        12,
                        true,
                    );
                }
            };
            row(126, tr("язык", "language"));
            choose(126, &["RU", "EN"], EN as i32);
            row(162, tr("цвет", "accent"));
            for (i, theme) in THEMES.iter().enumerate() {
                let (x, w) = seg(i as i32, 4);
                let cx = x + w / 2;
                if i == THEME {
                    rect(dc, cx - 13, 149, 26, 26, acc, 26);
                    rect(dc, cx - 11, 151, 22, 22, BG, 22);
                }
                rect(dc, cx - 9, 153, 18, 18, theme.2, 18);
            }
            row(204, tr("экран", "display"));
            let count = DISPLAY_COUNT.load(Relaxed).clamp(1, 3) as usize;
            choose(
                204,
                &[tr("авто", "auto"), "1", "2", "3"][..count + 1],
                MONITOR + 1,
            );
            row(246, tr("сторона панели", "panel side"));
            choose(246, &[tr("слева", "left"), tr("справа", "right")], 1 - SIDE);
            row(288, tr("масштаб", "scale"));
            choose(288, &["100%", "115%", "130%"], (SCALE - 100) / 15);
            row(338, tr("затемнение фона", "background dimming"));
            row(394, tr("время перехода", "fade duration"));
            for (cy, value) in [
                (338, format!("{}%", DARK)),
                (394, format!("{} {}", MS, tr("мс", "ms"))),
            ] {
                let mut bounds = RECT {
                    left: 196,
                    top: cy - 14,
                    right: 348,
                    bottom: cy + 14,
                };
                let old = SelectObject(dc, ui_font(13, &value));
                SetTextColor(dc, GREY);
                SetBkMode(dc, 1);
                DrawTextW(
                    dc,
                    wide(&value).as_ptr(),
                    -1,
                    &mut bounds,
                    DT_SINGLELINE | DT_RIGHT | DT_VCENTER,
                );
                SelectObject(dc, old);
            }
            slide(dc, 358, 328, DARK * 100 / 85);
            slide(dc, 414, 328, MS / 6);
            row(466, tr("превью, кадр/с", "preview fps"));
            choose(
                466,
                &[tr("выкл", "off"), "2", "5"],
                match PREVIEW_FPS {
                    0 => 0,
                    2 => 1,
                    _ => 2,
                },
            );
            t(
                20,
                504,
                268,
                tr("скрывать в захвате", "hide from capture"),
                FG,
            );
            toggle_draw!(304, 492, HIDE_CAPTURE);
            t(
                20,
                536,
                268,
                tr("запуск с Windows", "start with Windows"),
                FG,
            );
            toggle_draw!(304, 524, AUTOSTART);
            t(20, 568, 268, tr("автообновления", "automatic updates"), FG);
            toggle_draw!(304, 556, UPDATES.load(Relaxed));
            text(
                dc,
                20,
                620,
                328,
                concat!("cue.  ", env!("CARGO_PKG_VERSION")),
                GREY,
                12,
                true,
            );
        } else if SET_PAGE == 1 {
            text(
                dc,
                20,
                116,
                220,
                tr("пресеты звука", "audio presets"),
                FG,
                14,
                false,
            );
            for i in 0..3 {
                let y = 152 + i as i32 * 38;
                t(20, y, 24, &format!("{}", i + 1), GREY);
                btn!(
                    144,
                    y - 15,
                    if PRESETS[i].inputs.is_empty() {
                        204
                    } else {
                        100
                    },
                    30,
                    tr("сохранить", "save"),
                    false
                );
                if !PRESETS[i].inputs.is_empty() {
                    btn!(248, y - 15, 100, 30, tr("применить", "apply"), false);
                }
                let sc = &PRESETS[i].scene;
                text(
                    dc,
                    44,
                    y,
                    94,
                    if PRESETS[i].inputs.is_empty() {
                        tr("свободно", "empty")
                    } else if sc.is_empty() {
                        tr("звук", "audio")
                    } else {
                        sc.as_str()
                    },
                    GREY,
                    11,
                    false,
                );
            }
            text(
                dc,
                20,
                276,
                220,
                tr("фильтры микрофона", "mic filters"),
                FG,
                14,
                false,
            );
            if f.filters.is_empty() {
                text(
                    dc,
                    20,
                    304,
                    328,
                    tr("нет фильтров", "no filters"),
                    GREY,
                    12,
                    false,
                );
            } else {
                for (i, fl) in f.filters.iter().take(5).enumerate() {
                    let y = 292 + i as i32 * 36;
                    btn!(16, y, 336, 30, &fl.name, fl.enabled);
                }
            }
            let profile_top = profile_y(f.filters.len());
            for (i, (label, value)) in [
                (tr("профиль", "profile"), &f.profile),
                (tr("коллекция сцен", "scene collection"), &f.collection),
            ]
            .iter()
            .enumerate()
            {
                let cy = profile_top + i as i32 * 44;
                t(20, cy, 156, label, FG);
                btn!(
                    176,
                    cy - 15,
                    172,
                    30,
                    if value.is_empty() {
                        "—"
                    } else {
                        value.as_str()
                    },
                    false
                );
            }
            t(
                20,
                profile_top + 92,
                328,
                tr(
                    "нажми на название, чтобы выбрать следующее",
                    "click a name to switch to the next one",
                ),
                GREY,
            );
        } else if SET_PAGE == 2 {
            text(
                dc,
                20,
                116,
                200,
                tr("obs сейчас", "obs right now"),
                FG,
                14,
                false,
            );
            let stats = if f_opt.is_none() {
                tr("нет связи с obs", "no obs connection").to_string()
            } else {
                format!(
                    "cpu {:.0}% · {:.0} fps · {:.1} {} · {} {}",
                    f.cpu,
                    f.fps,
                    f.render_lag,
                    tr("мс", "ms"),
                    tr("пропущено", "skipped"),
                    f.render_skipped
                )
            };
            text(dc, 20, 138, 332, &stats, GREY, 11, false);
            let rows: [(&str, &str, bool); 5] = [
                ("эфир → запись", "stream → record", AUTO_REC),
                ("эфир → клип", "stream → clip", AUTO_REPLAY),
                (
                    "стоп эфира → стоп записи",
                    "stream off → stop rec",
                    AUTO_REC_STOP,
                ),
                ("пресеты по сценам", "presets per scene", PRESET_ON_SCENE),
                ("сцена по окну", "scene by window", AUTO_SCENE),
            ];
            for (i, (ru, en, on)) in rows.iter().enumerate() {
                let y = 158 + i as i32 * 32;
                t(20, y + 12, 260, tr(ru, en), FG);
                toggle_draw!(304, y, *on);
            }
            text(
                dc,
                20,
                330,
                200,
                tr("источники сцены", "scene sources"),
                FG,
                14,
                false,
            );
            if f.items.is_empty() {
                text(
                    dc,
                    20,
                    360,
                    328,
                    tr("нет источников", "no sources"),
                    GREY,
                    12,
                    false,
                );
            }
            for (i, it) in f.items.iter().take(6).enumerate() {
                let col = i as i32 % 2;
                let row = i as i32 / 2;
                let x = 16 + col * 172;
                let y = 344 + row * 32;
                btn!(x, y, 164, 28, &it.name, it.enabled);
            }
            t(20, 462, 200, tr("сцена по окну", "scene by window"), FG);
            btn!(236, 448, 116, 28, tr("добавить", "add"), false);
            if SCENE_RULES.is_empty() {
                text(
                    dc,
                    20,
                    500,
                    328,
                    tr(
                        "правило: активное окно → текущая сцена",
                        "rule: foreground app → current scene",
                    ),
                    GREY,
                    11,
                    false,
                );
            } else {
                for (i, (exe, sc)) in SCENE_RULES.iter().take(5).enumerate() {
                    let y = 494 + i as i32 * 22;
                    text(dc, 20, y, 328, &format!("{exe} → {sc}"), GREY, 11, false);
                }
                if SCENE_RULES.len() > 5 {
                    text(
                        dc,
                        20,
                        604,
                        328,
                        &format!("+{}", SCENE_RULES.len() - 5),
                        GREY,
                        11,
                        false,
                    );
                }
            }
        } else if SET_PAGE == 3 {
            let rows = hk_rows();
            for i in 0..HK_ROWS as i32 {
                let cy = 132 + i * 52;
                if i > 0 {
                    rect(dc, 20, cy - 26, 328, 1, BAR, 0);
                }
                t(20, cy, 160, rows[i as usize][if EN { 1 } else { 0 }], FG);
                let s = if BIND_TARGET == i {
                    tr("нажми клавиши", "press keys").to_string()
                } else {
                    let v = hk_get(i);
                    if v.is_empty() {
                        tr("+ назначить", "+ assign").to_string()
                    } else {
                        pretty_chord(&v)
                    }
                };
                if BIND_TARGET != i
                    && hk_get(i).is_empty()
                    && !hit(lx, ly, 176, cy - 14, 348, cy + 14)
                {
                    text(dc, 176, cy, 172, &s, GREY, 13, true);
                } else {
                    btn!(176, cy - 14, 172, 28, &s, BIND_TARGET == i);
                }
            }
            text(
                dc,
                20,
                594,
                328,
                tr(
                    "клик — назначить, пкм — сбросить",
                    "click to set, right-click to clear",
                ),
                GREY,
                11,
                false,
            );
            text(
                dc,
                20,
                616,
                328,
                tr(
                    "push-to-talk / push-to-mute: держи клавишу",
                    "push-to-talk / push-to-mute: hold the key",
                ),
                GREY,
                11,
                false,
            );
        }
        draw_toast(dc, 630);
    } else {
        DrawIconEx(dc, 16, 12, ICON, 32, 32, 0, null_mut(), DI_NORMAL);
        text(dc, 56, 28, 56, "cue.", FG, 18, false);
        icon(284, 28, "", FG);
        icon(328, 28, "", FG);
        let guard = frame();
        let blank = Frame::default();
        let f = guard.as_ref().unwrap_or(&blank);
        let connected = guard.is_some();
        let conn_err = *CONN_ERR.lock().unwrap();
        let status_col;
        let status: String = if !connected {
            status_col = if conn_err == Some(ConnErr::NotRunning) {
                GREY
            } else {
                WARN
            };
            let (ru, en) = conn_err_text(conn_err);
            tr(ru, en).into()
        } else if f.live && !f.mic.name.is_empty() && f.mic.mute {
            status_col = WARN;
            tr("в эфире · микрофон выкл", "live · mic muted").into()
        } else if f.live {
            status_col = acc;
            if f.rec && f.rec_paused {
                tr("в эфире · пауза", "live · paused").into()
            } else if f.rec {
                tr("в эфире · запись", "live · rec").into()
            } else {
                tr("в эфире", "live").into()
            }
        } else if f.rec {
            status_col = acc;
            if f.rec_paused {
                tr("запись на паузе", "recording paused").into()
            } else {
                tr("запись", "recording").into()
            }
        } else if f.mic.name.is_empty() || (!f.mic.mute && f.mic.volume > 0.05) {
            status_col = acc;
            tr("готов к эфиру", "ready to stream").into()
        } else {
            status_col = WARN;
            if f.mic.mute {
                tr("не готов: микрофон выкл", "not ready: mic muted").into()
            } else {
                tr("не готов: громкость 0", "not ready: mic volume 0").into()
            }
        };
        let status_y = if f.live || f.rec { 20 } else { 28 };
        rect(dc, 104, status_y - 3, 6, 6, status_col, 6);
        text(dc, 118, status_y, 162, &status, status_col, 12, false);
        if connected && (f.live || f.rec) {
            let (line, col) = if f.live {
                let mut s = format!(
                    "{} · {} {}",
                    fmt_dur(f.live_ms),
                    f.kbps,
                    tr("кбит/с", "kbps")
                );
                let mut c = GREY;
                if f.total > 0 && f.skipped > 0 {
                    let pct = f.skipped as f64 * 100.0 / f.total as f64;
                    s.push_str(&format!(" · {:.1}%", pct));
                    if pct >= 1.0 {
                        c = WARN;
                    }
                }
                (s, c)
            } else {
                (
                    format!(
                        "{} {}",
                        if f.rec_paused {
                            tr("пауза", "paused")
                        } else {
                            tr("запись", "rec")
                        },
                        fmt_dur(f.rec_ms)
                    ),
                    if f.rec_paused { WARN } else { GREY },
                )
            };
            text(dc, 116, 40, 164, &line, col, 10, false);
        }
        rect(dc, 16, 56, 336, 189, 0x100e0d, 16);
        if !f.img.is_empty() {
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = 40;
            info.bmiHeader.biWidth = 336;
            info.bmiHeader.biHeight = -189;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let clip = CreateRoundRectRgn(32, 112, 705, 491, 32, 32);
            SelectClipRgn(dc, clip);
            StretchDIBits(
                dc,
                16,
                56,
                336,
                189,
                0,
                0,
                336,
                189,
                f.img.as_ptr().cast(),
                &info,
                0,
                SRCCOPY,
            );
            SelectClipRgn(dc, null_mut());
            DeleteObject(clip);
        } else if !connected && conn_err == Some(ConnErr::NotRunning) {
            let hover = hit(lx, ly, 112, 152, 256, 186);
            button(
                dc,
                112,
                152,
                144,
                34,
                tr("запустить obs", "launch obs"),
                false,
                hover,
            );
        } else {
            text(dc, 16, 136, 336, "\u{e7f4}", GREY, 24, true);
            text(
                dc,
                16,
                166,
                336,
                tr("нет превью", "no preview"),
                GREY,
                13,
                true,
            );
        }
        let hold = STOP_HOLD;
        let hold_which = hold.map(|(w, _)| w).unwrap_or(0);
        let stream_label = if hold_which == 1 {
            tr("держи…", "hold…")
        } else {
            tr("эфир", "stream")
        };
        let rec_label = if hold_which == 2 {
            tr("держи…", "hold…")
        } else if f.rec && f.rec_paused {
            tr("пауза", "paused")
        } else {
            tr("запись", "record")
        };
        for (i, (glyph, label, on)) in [
            ("\u{e704}", stream_label, f.live),
            ("\u{e7c8}", rec_label, f.rec),
            ("\u{e8c6}", tr("клип", "clip"), f.replay),
        ]
        .into_iter()
        .enumerate()
        {
            let x = 16 + i as i32 * 114;
            action_button(
                dc,
                x,
                252,
                106,
                glyph,
                label,
                on,
                hit(lx, ly, x, 252, x + 106, 286),
            );
        }
        if let Some((w, t0)) = hold {
            let p = (t0.elapsed().as_millis() as f32 / 800.).clamp(0., 1.);
            let bx = if w == 1 { 16 } else { 130 };
            rect(dc, bx + 2, 280, ((102.0 * p) as i32).max(2), 3, accent(), 2);
        }
        let macros = &MACROS;
        if !macros.is_empty() {
            for (i, m) in macros.iter().take(3).enumerate() {
                btn!(16 + i as i32 * 114, 332, 106, 34, &m.label, false);
            }
        }
        let scenes = scene_list(f);
        let idx = INDEX.min(scenes.len().saturating_sub(2));
        for i in 0..2 {
            if let Some(n) = scenes.get(idx + i) {
                let x = 16 + i as i32 * 172;
                let selected = n == &f.cur;
                action_button(
                    dc,
                    x,
                    292,
                    164,
                    if selected { "\u{e73e}" } else { "\u{e7f4}" },
                    n,
                    selected,
                    hit(lx, ly, x, 292, x + 164, 326),
                );
            }
        }
        for r in 0..4 {
            let cy = audio_cy(r);
            if r == 0 {
                if f.mic.name.is_empty() {
                    text(
                        dc,
                        60,
                        cy,
                        180,
                        tr("нет микрофона", "no microphone"),
                        GREY,
                        13,
                        false,
                    );
                } else {
                    draw_audio_row(
                        dc,
                        lx,
                        ly,
                        cy,
                        &f.mic.name,
                        f.mic.mute,
                        f.mic.volume,
                        "",
                        true,
                    );
                }
            } else if let Some(info) = f.other.get(MIX + (r - 1) as usize) {
                draw_audio_row(
                    dc,
                    lx,
                    ly,
                    cy,
                    &info.name,
                    info.mute,
                    info.volume,
                    if info.mute { "" } else { "" },
                    false,
                );
            }
        }
        if f.other.len() > 3 {
            let y0 = rows_y0() + 10;
            rect(dc, 359, y0, 3, 132, BAR, 2);
            let th = (132 * 3 / f.other.len()) as i32;
            let top = y0 + (MIX * 132 / f.other.len()) as i32;
            rect(dc, 359, top, 3, th.max(8), acc, 2);
        }
        let ay = app_vol_y();
        let sy = app_slider_y();
        rect(
            dc,
            16,
            ay - 20,
            336,
            if VOL.is_empty() { 40 } else { 58 },
            blend(BG, BAR, 0.48),
            20,
        );
        icon(20, ay, "", GREY);
        let v = VOL
            .first()
            .and_then(|s| s.GetMasterVolume().ok())
            .map(|v| (v * 100.).round() as i32);
        t(
            48,
            ay,
            244,
            if v.is_some() {
                tr("громкость приложения", "app volume")
            } else {
                tr("у приложения нет звука", "no app audio")
            },
            FG,
        );
        if let Some(k) = v {
            t(306, ay, 58, &format!("{k}%"), GREY);
            slide(dc, sy, 328, k);
        }
        let hint = pretty_chord(&hk_get(0));
        rect(dc, 20, 633, 328, 1, BAR, 0);
        text(
            dc,
            0,
            652,
            368,
            if hint.is_empty() { "—" } else { &hint },
            GREY,
            11,
            true,
        );
        draw_toast(dc, 608);
    }
    SetMapMode(dc, 1);
    SetStretchBltMode(dst, 4);
    SetBrushOrgEx(dst, 0, 0, null_mut());
    StretchBlt(dst, 0, 0, cw, ch, dc, 0, 0, BW * 2, BH * 2, SRCCOPY);

    EndPaint(h, &ps);
}

unsafe fn click(h: HWND, mx: i32, my: i32, drag: bool) {
    if h == DIM {
        if !drag {
            toggle();
        }
        return;
    }
    let mut rc: RECT = std::mem::zeroed();
    let _ = GetClientRect(h, &mut rc);
    let cw = (rc.right - rc.left).max(1);
    let ch = (rc.bottom - rc.top).max(1);
    let x = mx * BW / cw;
    let y = my * BH / ch;
    if h == SET {
        if !drag && y < 52 && x > 312 {
            ShowWindow(SET, SW_HIDE);
            BIND_TARGET = -1;
            return;
        }
        if !drag {
            for i in 0..4 {
                if hit(x, y, tab_x(i), 49, tab_x(i) + 81, 95) {
                    SET_PAGE = i;
                    BIND_TARGET = -1;
                    InvalidateRect(SET, null(), 0);
                    return;
                }
            }
        }
        match SET_PAGE {
            0 => {
                if hit(x, y, 12, 348, 356, 372) || hit(x, y, 12, 404, 356, 428) {
                    let pos = (x - 20).clamp(0, 328);
                    if y < 380 {
                        DARK = (pos * 85 + 164) / 328;
                        SetLayeredWindowAttributes(
                            DIM,
                            0,
                            (OPACITY * DARK as f32 * 2.55) as u8,
                            LWA_ALPHA,
                        );
                    } else {
                        MS = ((pos * 60 + 164) / 328) * 10;
                    }
                    SetTimer(PANEL, 3, 300, None);
                    InvalidateRect(SET, null(), 0);
                    return;
                }
                if drag {
                    return;
                }
                let count = DISPLAY_COUNT.load(Relaxed).clamp(1, 3) as i32;
                let choice = |n| segment_at(x, n);
                if (105..135).contains(&y) {
                    if let Some(i) = choice(2) {
                        EN = i == 1;
                        tray_refresh();
                        save_cfg();
                    }
                } else if (147..177).contains(&y) {
                    if let Some(i) = choice(4) {
                        THEME = i as usize;
                        save_cfg();
                    }
                } else if (189..219).contains(&y) {
                    if let Some(i) = choice(count + 1) {
                        MONITOR = i - 1;
                        layout_windows();
                        save_cfg();
                    }
                } else if (231..261).contains(&y) {
                    if let Some(i) = choice(2) {
                        SIDE = 1 - i;
                        layout_windows();
                        save_cfg();
                    }
                } else if (273..303).contains(&y) {
                    if let Some(i) = choice(3) {
                        SCALE = 100 + 15 * i;
                        layout_windows();
                        save_cfg();
                    }
                } else if (451..481).contains(&y) {
                    if let Some(i) = choice(3) {
                        PREVIEW_FPS = [0, 2, 5][i as usize];
                        save_cfg();
                    }
                } else if hit(x, y, 296, 490, 352, 518) {
                    HIDE_CAPTURE = !HIDE_CAPTURE;
                    apply_capture();
                    save_cfg();
                } else if hit(x, y, 296, 554, 352, 582) {
                    UPDATES.fetch_xor(true, Relaxed);
                    save_cfg();
                } else if hit(x, y, 296, 522, 352, 550) {
                    AUTOSTART = !AUTOSTART;
                    if !set_autostart_on(AUTOSTART) {
                        AUTOSTART = !AUTOSTART;
                        toast_warn(
                            "не удалось изменить автозапуск",
                            "couldn't change autostart",
                        );
                    } else if AUTOSTART {
                        toast("добавлено в автозапуск", "added to startup");
                    } else {
                        toast("убрано из автозапуска", "removed from startup");
                    }
                    save_cfg();
                }
            }
            1 => {
                if drag {
                    return;
                }
                let top = profile_y(frame().map_or(0, |f| f.filters.len()));
                if hit(x, y, 176, top - 15, 348, top + 15) {
                    cycle_obs_profile();
                    InvalidateRect(SET, null(), 0);
                } else if hit(x, y, 176, top + 29, 348, top + 59) {
                    cycle_obs_collection();
                    InvalidateRect(SET, null(), 0);
                }
                for i in 0..3 {
                    if preset_hit(
                        x,
                        y,
                        i,
                        144,
                        if PRESETS[i as usize].inputs.is_empty() {
                            348
                        } else {
                            244
                        },
                    ) {
                        save_preset(i as usize);
                        return;
                    }
                    if preset_hit(x, y, i, 248, 348) {
                        if !PRESETS[i as usize].inputs.is_empty() {
                            apply_preset_slot(i as usize);
                        }
                        return;
                    }
                }
                if let Some(f) = frame() {
                    for (i, fl) in f.filters.iter().take(5).enumerate() {
                        let yy = 292 + i as i32 * 36;
                        if hit(x, y, 16, yy, 352, yy + 30) && !f.mic.name.is_empty() {
                            send_cmd(
                                "SetSourceFilterEnabled",
                                json!({
                                    "sourceName": f.mic.name,
                                    "filterName": fl.name,
                                    "filterEnabled": !fl.enabled
                                }),
                            );
                            return;
                        }
                    }
                }
            }
            2 => {
                if drag {
                    return;
                }
                for i in 0..5 {
                    if switch_hit(x, y, i) {
                        match i {
                            0 => AUTO_REC = !AUTO_REC,
                            1 => AUTO_REPLAY = !AUTO_REPLAY,
                            2 => AUTO_REC_STOP = !AUTO_REC_STOP,
                            3 => PRESET_ON_SCENE = !PRESET_ON_SCENE,
                            _ => AUTO_SCENE = !AUTO_SCENE,
                        }
                        save_cfg();
                        return;
                    }
                }
                if let Some(f) = frame() {
                    for (i, it) in f.items.iter().take(6).enumerate() {
                        let col = i as i32 % 2;
                        let row = i as i32 / 2;
                        let x0 = 16 + col * 172;
                        let yy = 344 + row * 32;
                        if hit(x, y, x0, yy, x0 + 164, yy + 28) {
                            send_cmd(
                                "SetSceneItemEnabled",
                                json!({
                                    "sceneName": f.cur,
                                    "sceneItemId": it.id,
                                    "sceneItemEnabled": !it.enabled
                                }),
                            );
                            return;
                        }
                    }
                }
                if hit(x, y, 236, 448, 352, 476) {
                    add_scene_rule();
                    return;
                }
            }
            3 => {
                if drag {
                    return;
                }
                for i in 0..HK_ROWS as i32 {
                    let cy = 132 + i * 52;
                    if hit(x, y, 176, cy - 14, 348, cy + 14) {
                        BIND_TARGET = if BIND_TARGET == i { -1 } else { i };
                        InvalidateRect(SET, null(), 0);
                        return;
                    }
                }
            }
            _ => {}
        }
        InvalidateRect(SET, null(), 0);
        InvalidateRect(PANEL, null(), 0);
    } else if h == PANEL {
        click_panel(x, y, drag);
        InvalidateRect(PANEL, null(), 0);
    }
}
unsafe fn click_panel(x: i32, y: i32, drag: bool) {
    if !drag && y < 52 {
        if x >= 318 {
            toggle();
            return;
        }
        if x >= 274 && x < 318 {
            SET_PAGE = 0;
            BIND_TARGET = -1;
            SetWindowPos(
                SET,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            InvalidateRect(SET, null(), 0);
            return;
        }
    }
    if !drag && hit(x, y, 112, 152, 256, 186) {
        let can = frame().is_none() && *CONN_ERR.lock().unwrap() == Some(ConnErr::NotRunning);
        if can {
            launch_obs_now();
        }
        return;
    }
    let r0 = rows_y0();
    let sy = app_slider_y();
    if hit(x, y, 16, sy - 12, 352, sy + 18) {
        let v = ((x - 20) as f32 / 328.).clamp(0., 1.);
        for s in &VOL {
            let _ = s.SetMasterVolume(v, null());
        }
        return;
    }
    if y >= r0 && y < r0 + 176 && x >= 54 && x <= 218 {
        let row = (y - r0) / 44;
        let cy = r0 + 22 + row * 44;
        if y >= cy + 2 && y <= cy + 20 {
            let v = ((x - 60) as f32 / 150.).clamp(0., 1.);
            let target = frame().and_then(|f| {
                if row == 0 {
                    if f.mic.name.is_empty() {
                        None
                    } else {
                        Some(f.mic.name)
                    }
                } else {
                    f.other.get(MIX + row as usize - 1).map(|i| i.name.clone())
                }
            });
            if let Some(name) = target {
                send_cmd(
                    "SetInputVolume",
                    json!({"inputName": name, "inputVolumeMul": v}),
                );
            }
            return;
        }
    }
    if drag {
        return;
    }
    if y >= 252 && y <= 286 {
        if hit(x, y, 16, 252, 122, 286) {
            if frame().map(|f| f.live).unwrap_or(false) {
                STOP_HOLD = Some((1, Instant::now()));
            } else {
                send_cmd("ToggleStream", json!({}));
            }
            return;
        }
        if hit(x, y, 130, 252, 236, 286) {
            if frame().map(|f| f.rec).unwrap_or(false) {
                STOP_HOLD = Some((2, Instant::now()));
            } else {
                send_cmd("ToggleRecord", json!({}));
            }
            return;
        }
        if hit(x, y, 244, 252, 350, 286) {
            replay_action();
            return;
        }
    }
    if has_macros() && hit(x, y, 16, 332, 350, 366) {
        let idx = if x < 128 {
            0
        } else if x < 242 {
            1
        } else {
            2
        };
        if let Some(m) = MACROS.get(idx) {
            run_macro(m);
        }
        return;
    }
    if hit(x, y, 16, 292, 352, 326) {
        if let Some(f) = frame() {
            let list = scene_list(&f);
            let idx = INDEX.min(list.len().saturating_sub(2)) + if x >= 184 { 1 } else { 0 };
            if let Some(n) = list.get(idx) {
                send_cmd("SetCurrentProgramScene", json!({"sceneName": n}));
            }
        }
        return;
    }
    if y >= r0 && y < r0 + 176 {
        let row = (y - r0) / 44;
        let cy = r0 + 22 + row * 44;
        if hit_circle(x, y, 34, cy, 18) {
            let target = frame().and_then(|f| {
                if row == 0 {
                    if f.mic.name.is_empty() {
                        None
                    } else {
                        Some(f.mic.name)
                    }
                } else {
                    f.other.get(MIX + row as usize - 1).map(|i| i.name.clone())
                }
            });
            if let Some(n) = target {
                send_cmd("ToggleInputMute", json!({"inputName": n}));
            }
        }
    }
}
unsafe fn right_click(h: HWND, mx: i32, my: i32) {
    if h == DIM {
        return;
    }
    let mut rc: RECT = std::mem::zeroed();
    let _ = GetClientRect(h, &mut rc);
    let cw = (rc.right - rc.left).max(1);
    let ch = (rc.bottom - rc.top).max(1);
    let x = mx * BW / cw;
    let y = my * BH / ch;
    if h == SET && SET_PAGE == 3 {
        for i in 0..HK_ROWS as i32 {
            let cy = 132 + i * 52;
            if hit(x, y, 176, cy - 14, 348, cy + 14) {
                hk_set(i, String::new());
                BIND_TARGET = -1;
                save_cfg();
                InvalidateRect(SET, null(), 0);
                return;
            }
        }
    } else if h == SET && SET_PAGE == 2 {
        for i in 0..SCENE_RULES.len().min(5) {
            let yc = 494 + i as i32 * 22;
            if hit(x, y, 16, yc - 10, 352, yc + 10) {
                SCENE_RULES.remove(i);
                save_cfg();
                toast("правило убрано", "rule removed");
                InvalidateRect(SET, null(), 0);
                return;
            }
        }
    } else if h == PANEL && hit(x, y, 16, 292, 352, 326) {
        let Some(f) = frame() else { return };
        let list = scene_list(&f);
        let idx = INDEX.min(list.len().saturating_sub(2)) + if x >= 184 { 1 } else { 0 };
        if let Some(name) = list.get(idx) {
            let mut pins = PINS.clone();
            if let Some(pos) = pins.iter().position(|p| p == name) {
                pins.remove(pos);
                toast("откреплено", "unpinned");
            } else {
                pins.push(name.clone());
                toast("закреплено", "pinned");
            }
            PINS = pins;
            save_cfg();
            InvalidateRect(PANEL, null(), 0);
        }
    }
}
unsafe fn panel_wheel(lparam: isize, wparam: usize) {
    let mut pt = POINT {
        x: lparam as i16 as i32,
        y: (lparam >> 16) as i16 as i32,
    };
    let _ = ScreenToClient(PANEL, &mut pt);
    let mut rc: RECT = std::mem::zeroed();
    let _ = GetClientRect(PANEL, &mut rc);
    let cw = (rc.right - rc.left).max(1);
    let ch = (rc.bottom - rc.top).max(1);
    let x = pt.x * BW / cw;
    let y = pt.y * BH / ch;
    let up = ((wparam >> 16) as i16) > 0;
    let r0 = rows_y0();
    let sy = app_slider_y();
    if y >= r0 && y < r0 + 176 {
        if let Some(f) = frame() {
            let max = f.other.len().saturating_sub(3);
            MIX = if up {
                MIX.saturating_sub(1)
            } else {
                (MIX + 1).min(max)
            };
            MIX = MIX.min(max);
        }
    } else if hit(x, y, 16, sy - 20, 352, sy + 24) {
        for s in &VOL {
            if let Ok(v) = s.GetMasterVolume() {
                let _ =
                    s.SetMasterVolume((v + if up { 0.02 } else { -0.02 }).clamp(0., 1.), null());
            }
        }
    } else if let Some(f) = frame() {
        let len = if hit(x, y, 16, 292, 352, 326) {
            scene_list(&f).len()
        } else {
            f.names.len()
        };
        let max = len.saturating_sub(2);
        INDEX = if up {
            INDEX.saturating_sub(1)
        } else {
            (INDEX + 1).min(max)
        };
        INDEX = INDEX.min(max);
    }
    InvalidateRect(PANEL, null(), 0);
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: usize, l: isize) -> isize {
    if TASKBAR_MSG != 0 && m == TASKBAR_MSG {
        TRAY_ADDED = false;
        tray_add();
        tray_refresh();
        return 0;
    }
    if let Some(result) = layout::handle(h, m, w, l) {
        return result;
    }
    match m {
        WM_ERASEBKGND if h != DIM => return 1,
        WM_APP => toggle(),
        WM_OPEN => open_panel(false),
        WM_ESC => {
            if IsWindowVisible(SET) != 0 {
                ShowWindow(SET, SW_HIDE);
                BIND_TARGET = -1;
            } else if OPEN.load(Relaxed) {
                toggle();
            }
        }
        WM_HOTKEY_ACTION => do_action(w as i32),
        WM_TIP => tray_refresh(),
        WM_BALLOON => tray_balloon(),
        WM_BIND => {
            let target = BIND_TARGET;
            let s = PENDING.lock().unwrap().clone();
            BIND_TARGET = -1;
            if target >= 0 && !s.is_empty() {
                hk_set(target, s);
                save_cfg();
            }
            InvalidateRect(SET, null(), 0);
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
            let Some(start) = START else {
                KillTimer(PANEL, 1);
                return 0;
            };
            let a = (start.elapsed().as_secs_f32() * 1000.
                / (MS.max(1) as f32 * if OPEN.load(Relaxed) { 1.0 } else { 0.78 }))
            .min(1.);
            let on = OPEN.load(Relaxed);
            let k = if on {
                1. - (1. - a).powi(3)
            } else {
                a * a * (3. - 2. * a)
            };
            let v = FROM + ((if on { 1. } else { 0. }) - FROM) * k;
            OPACITY = v;
            SetLayeredWindowAttributes(DIM, 0, (v * DARK as f32 * 2.55) as u8, LWA_ALPHA);
            SetLayeredWindowAttributes(
                PANEL,
                0,
                if layout::menu_pinned() {
                    255
                } else {
                    (v * 255.) as u8
                },
                LWA_ALPHA,
            );
            if a >= 1. {
                START = None;
                KillTimer(PANEL, 1);
                if !on {
                    if !layout::menu_pinned() {
                        ShowWindow(PANEL, SW_HIDE);
                    }
                    ShowWindow(DIM, SW_HIDE);
                    ShowWindow(SET, SW_HIDE);
                    KillTimer(PANEL, 2);
                }
            }
        }
        WM_TIMER if w == 3 => {
            KillTimer(PANEL, 3);
            save_cfg();
        }
        WM_TIMER if w == 4 => {
            layout::tick();
            if layout::menu_pinned() {
                InvalidateRect(PANEL, null(), 0);
            }
        }
        WM_TIMER if w == 2 => {
            layout::tick();
            if !OPEN.load(Relaxed) && layout::menu_pinned() {
                InvalidateRect(PANEL, null(), 0);
            }
            if OPEN.load(Relaxed) {
                on_ui_tick();
                InvalidateRect(PANEL, null(), 0);
                if IsWindowVisible(SET) != 0 && layout::refresh_settings(SET) {
                    InvalidateRect(SET, null(), 0);
                }
            }
        }
        WM_PAINT if h != DIM => paint(h),
        WM_LBUTTONDOWN => click(h, l as i16 as i32, (l >> 16) as i16 as i32, false),
        WM_MOUSEMOVE if (w & 1) != 0 => click(h, l as i16 as i32, (l >> 16) as i16 as i32, true),
        WM_RBUTTONDOWN => right_click(h, l as i16 as i32, (l >> 16) as i16 as i32),
        WM_MOUSEWHEEL if h == PANEL => panel_wheel(l, w),
        WM_CLOSE => quit_app(),
        _ => return DefWindowProcW(h, m, w, l),
    }
    0
}

fn preset_hit(x: i32, y: i32, i: i32, left: i32, right: i32) -> bool {
    let cy = 152 + i * 38;
    hit(x, y, left, cy - 15, right, cy + 15)
}
fn switch_hit(x: i32, y: i32, i: i32) -> bool {
    let top = 158 + i * 32;
    hit(x, y, 280, top, 352, top + 24)
}
#[test]
fn distinct_settings_rows() {
    for i in 0..5 {
        for j in 0..5 {
            assert_eq!(switch_hit(312, 170 + i * 32, j), i == j);
        }
    }
    for i in 0..3 {
        for j in 0..3 {
            assert_eq!(preset_hit(280, 152 + i * 38, j, 248, 348), i == j);
        }
    }
    assert!(!switch_hit(312, 187, 0));
    assert!(!preset_hit(170, 172, 0, 144, 244));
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
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok();
        SetProcessDPIAware();
        let inst = GetModuleHandleW(null());
        let class = wide("CueWindow");
        let bytes = include_bytes!("../Panel.ico");
        let off = u32::from_le_bytes(bytes[50..54].try_into().unwrap()) as usize;
        ICON = CreateIconFromResourceEx(
            bytes[off..].as_ptr(),
            (bytes.len() - off) as u32,
            1,
            0x30000,
            32,
            32,
            0,
        );
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.hInstance = inst;
        wc.hIcon = ICON;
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
                WS_POPUP,
                x,
                y,
                w,
                h,
                null_mut(),
                null_mut(),
                inst,
                null(),
            );
            SetWindowDisplayAffinity(hwnd, if HIDE_CAPTURE { 17 } else { 0 });
            hwnd
        };
        DIM = win(0, 0, 100, 100, true);
        PANEL = win(100, 100, BW, BH, true);
        SET = win(0, 0, BW, BH, false);
        layout::init(win);
        apply_capture();
        layout_windows();
        let (tx, rx) = sync_channel::<Cmd>(64);
        *TX.lock().unwrap() = Some(tx);
        thread::spawn(move || worker_control(rx));
        thread::spawn(worker_meters);
        thread::spawn(worker_twitch);
        thread::spawn(worker_youtube);
        if AUTOSTART {
            let _ = set_autostart_on(true);
        }
        TASKBAR_MSG = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        tray_add();
        tray_refresh();
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key), inst, 0);
        if hook.is_null() {
            return;
        }
        toggle();
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        UnhookWindowsHookEx(hook);
        tray_remove();
        VOL.clear();
        let _ = CoUninitialize();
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
