use super::*;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Chord {
    pub(super) ctrl: bool,
    pub(super) alt: bool,
    pub(super) shift: bool,
    pub(super) win: bool,
    pub(super) vk: u32,
}
fn is_modifier_vk(vk: u32) -> bool {
    matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}
pub(super) fn vk_token(vk: u32) -> String {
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
pub(super) fn parse_vk(s: &str) -> Option<u32> {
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
pub(super) fn chord_from(ctrl: bool, alt: bool, shift: bool, win: bool, vk: u32) -> String {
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
pub(super) fn parse_chord(s: &str) -> Option<Chord> {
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
pub(super) fn pretty_chord(s: &str) -> String {
    let parts: Vec<&str> = s
        .split('+')
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .collect();
    parts.join(" + ")
}
pub(super) fn hk_get(idx: i32) -> String {
    HK.with_borrow(|hk| match idx {
        0 => hk.toggle.clone(),
        1 => hk.mute_mic.clone(),
        2 => hk.ptt.clone(),
        3 => hk.ptm.clone(),
        4 => hk.solo_mic.clone(),
        5 => hk.replay.clone(),
        6 => hk.stream.clone(),
        7 => hk.record.clone(),
        8 => hk.next_scene.clone(),
        _ => String::new(),
    })
}
pub(super) fn hk_set(idx: i32, v: String) {
    HK.with_borrow_mut(|hk| match idx {
        0 => hk.toggle = v,
        1 => hk.mute_mic = v,
        2 => hk.ptt = v,
        3 => hk.ptm = v,
        4 => hk.solo_mic = v,
        5 => hk.replay = v,
        6 => hk.stream = v,
        7 => hk.record = v,
        8 => hk.next_scene = v,
        _ => {}
    });
    rebuild_bindings();
}
pub(super) const HK_ROWS: usize = 9;
pub(super) fn hk_rows() -> [[&'static str; 2]; HK_ROWS] {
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
thread_local! {
 static BINDINGS:Cell<[Option<Chord>;HK_ROWS]>=const{Cell::new([None;HK_ROWS])};
 // Only entries corresponding to captured shortcuts are used. A second
 // shortcut must not overwrite the release target of a held microphone key.
 static HELD:RefCell<[u8;256]>=const{RefCell::new([0;256])};
}
pub(super) fn rebuild_bindings() {
    BINDINGS.set(std::array::from_fn(|i| parse_chord(&hk_get(i as i32))))
}
pub(super) fn conflict(target: i32, s: &str) -> bool {
    let Some(chord) = parse_chord(s) else {
        return true;
    };
    BINDINGS
        .get()
        .iter()
        .enumerate()
        .any(|(i, c)| i as i32 != target && *c == Some(chord))
}
fn match_action(ctrl: bool, alt: bool, shift: bool, win: bool, vk: u32) -> Option<u8> {
    let chord = Chord {
        ctrl,
        alt,
        shift,
        win,
        vk,
    };
    BINDINGS
        .get()
        .iter()
        .position(|v| *v == Some(chord))
        .map(|i| i as u8 + 10)
}
fn take_held(vk: u32, up: bool) -> u8 {
    HELD.with_borrow_mut(|held| {
        let Some(slot) = held.get_mut(vk as usize) else {
            return 0;
        };
        if up {
            std::mem::take(slot)
        } else {
            *slot
        }
    })
}
fn remember(vk: u32, action: u8) {
    HELD.with_borrow_mut(|held| {
        if let Some(slot) = held.get_mut(vk as usize) {
            *slot = action
        }
    })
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
pub(super) unsafe extern "system" fn key(code: i32, w: usize, l: isize) -> isize {
    if code == 0 {
        let k = &*(l as *const KBDLLHOOKSTRUCT);
        let vk = k.vkCode;
        let up = (k.flags & LLKHF_UP) != 0;
        let act = take_held(vk, up);
        if act != 0 {
            if up && matches!(act, 12 | 13) {
                PostMessageW(
                    PANEL.get(),
                    WM_HOTKEY_ACTION,
                    if act == 12 { 19 } else { 20 },
                    0,
                );
            }
            return 1;
        }
        if up || is_modifier_vk(vk) || vk > 255 {
            return CallNextHookEx(null_mut(), code, w, l);
        }
        if ui::channel::focused() {
            let (ctrl, alt, shift, win) = current_mods(k);
            if match_action(ctrl, alt, shift, win, vk) != Some(10) {
                return CallNextHookEx(null_mut(), code, w, l);
            }
        }
        if BIND_TARGET.get() >= 0 {
            let (ctrl, alt, shift, win) = current_mods(k);
            let name = if vk == VK_ESCAPE as u32 {
                String::new()
            } else {
                chord_from(ctrl, alt, shift, win, vk)
            };
            *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = name;
            remember(vk, 255);
            PostMessageW(PANEL.get(), WM_BIND, 0, 0);
            return 1;
        }
        if vk == VK_ESCAPE as u32 && OPEN.load(Relaxed) {
            remember(vk, 255);
            PostMessageW(PANEL.get(), WM_ESC, 0, 0);
            return 1;
        }
        let (ctrl, alt, shift, win) = current_mods(k);
        if let Some(action) = match_action(ctrl, alt, shift, win, vk) {
            remember(vk, action);
            PostMessageW(PANEL.get(), WM_HOTKEY_ACTION, action as usize, 0);
            return 1;
        }
    }
    CallNextHookEx(null_mut(), code, w, l)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overlapping_shortcuts_release_independently() {
        remember(65, 12);
        remember(66, 10);
        assert_eq!(take_held(65, false), 12);
        assert_eq!(take_held(66, true), 10);
        assert_eq!(take_held(65, true), 12);
        assert_eq!(take_held(65, true), 0);
    }
    #[test]
    fn normalized_shortcuts() {
        hk_set(3, "Ctrl+Alt+K".into());
        assert_eq!(match_action(true, true, false, false, 75), Some(13));
        assert!(conflict(1, "alt+CTRL+k"));
        assert!(!conflict(3, "alt+CTRL+k"));
        hk_set(3, String::new());
        assert!(!conflict(1, "Ctrl+Alt+K"));
    }
}
