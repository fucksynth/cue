//! UI-thread state. Copy values before dispatch so callbacks can safely reenter.
//! Only worker snapshots and the notification handle cross threads.
use super::*;
thread_local! {
pub(super) static EN:Cell<bool>=const{Cell::new(false)};
pub(super) static DARK:Cell<i32>=const{Cell::new(48)};
pub(super) static MS:Cell<i32>=const{Cell::new(220)};
pub(super) static HIDE_CAPTURE:Cell<bool>=const{Cell::new(true)};
pub(super) static THEME:Cell<usize>=const{Cell::new(0)};
pub(super) static SIDE:Cell<i32>=const{Cell::new(0)};
pub(super) static SCALE:Cell<i32>=const{Cell::new(90)};
pub(super) static MONITOR:Cell<i32>=const{Cell::new(-1)};
pub(super) static AUTOSTART:Cell<bool>=const{Cell::new(false)};
pub(super) static PREVIEW_FPS:Cell<i32>=const{Cell::new(5)};
pub(super) static AUTO_REC:Cell<bool>=const{Cell::new(false)};
pub(super) static AUTO_REPLAY:Cell<bool>=const{Cell::new(false)};
pub(super) static AUTO_REC_STOP:Cell<bool>=const{Cell::new(false)};
pub(super) static PRESET_ON_SCENE:Cell<bool>=const{Cell::new(false)};
pub(super) static AUTO_SCENE:Cell<bool>=const{Cell::new(false)};
pub(super) static PRESETS:RefCell<Vec<AudioPreset>>=const{RefCell::new(Vec::new())};
pub(super) static SCENE_RULES:RefCell<Vec<(String, String)>>=const{RefCell::new(Vec::new())};
pub(super) static HK:RefCell<Hotkeys>=const{RefCell::new(Hotkeys {
    toggle: String::new(),
    mute_mic: String::new(),
    ptt: String::new(),
    ptm: String::new(),
    solo_mic: String::new(),
    replay: String::new(),
    stream: String::new(),
    record: String::new(),
    next_scene: String::new(),
})};
pub(super) static PINS:RefCell<Vec<String>>=const{RefCell::new(Vec::new())};
pub(super) static MACROS:RefCell<Vec<Macro>>=const{RefCell::new(Vec::new())};
pub(super) static PANEL:Cell<HWND>=const{Cell::new(null_mut())};
pub(super) static DIM:Cell<HWND>=const{Cell::new(null_mut())};
pub(super) static SET:Cell<HWND>=const{Cell::new(null_mut())};
pub(super) static ICON:Cell<HICON>=const{Cell::new(null_mut())};
pub(super) static OPACITY:Cell<f32>=const{Cell::new(0.)};
pub(super) static FROM:Cell<f32>=const{Cell::new(0.)};
pub(super) static START:Cell<Option<Instant>>=const{Cell::new(None)};
pub(super) static MIX:Cell<usize>=const{Cell::new(0)};
pub(super) static INDEX:Cell<usize>=const{Cell::new(0)};
pub(super) static SET_PAGE:Cell<i32>=const{Cell::new(0)};
pub(super) static TRAY_ADDED:Cell<bool>=const{Cell::new(false)};
pub(super) static TASKBAR_MSG:Cell<u32>=const{Cell::new(0)};
pub(super) static BIND_TARGET:Cell<i32>=const{Cell::new(-1)};
pub(super) static PTT_HELD:Cell<bool>=const{Cell::new(false)};
pub(super) static MIC_SUPPRESS:Cell<Option<Instant>>=const{Cell::new(None)};
pub(super) static PREV_CONN:Cell<bool>=const{Cell::new(false)};
pub(super) static PREV_LIVE:Cell<bool>=const{Cell::new(false)};
pub(super) static PREV_REC:Cell<bool>=const{Cell::new(false)};
pub(super) static PREV_MIC:Cell<bool>=const{Cell::new(false)};
pub(super) static PREV_RENDER_SKIP:Cell<u64>=const{Cell::new(0)};
pub(super) static LAST_LAG_WARN:Cell<Option<Instant>>=const{Cell::new(None)};
pub(super) static PTM_HELD:Cell<bool>=const{Cell::new(false)};
pub(super) static TRAY_KEY:RefCell<String>=const{RefCell::new(String::new())};
}
