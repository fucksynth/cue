//! Only the inline Windows edit control accepts text. The rest of the
//! overlay stays non-activating, including when chat is pinned.
use super::*;
use windows_sys::Win32::UI::Controls::{EM_LIMITTEXT, EM_SETSEL};
thread_local! {
 static INPUT:Cell<HWND>=const{Cell::new(null_mut())};
 static RETURN_TO:Cell<HWND>=const{Cell::new(null_mut())};
 static INVALID:Cell<bool>=const{Cell::new(false)};
}
pub fn typing() -> bool {
    !INPUT.get().is_null()
}
pub unsafe fn focused() -> bool {
    typing() && GetFocus() == INPUT.get()
}
pub unsafe fn key(msg: &MSG) -> bool {
    if !typing() || msg.hwnd != INPUT.get() || msg.message != WM_KEYDOWN {
        return false;
    }
    match msg.wParam as u16 {
        VK_RETURN => submit(),
        VK_ESCAPE => cancel(),
        _ => return false,
    }
    true
}
pub unsafe fn color(h: HWND, dc: HDC) -> Option<isize> {
    if !typing() || INPUT.get() != h {
        return None;
    }
    SetTextColor(dc, FG);
    SetBkColor(dc, SUB);
    SetDCBrushColor(dc, SUB);
    Some(GetStockObject(DC_BRUSH) as isize)
}
pub unsafe fn resize() {
    let h = INPUT.get();
    if h.is_null() {
        return;
    }
    let mut r = RECT::default();
    GetClientRect(GetParent(h), &mut r);
    let x = |n: i32| n * r.right / 336;
    let y = |n: i32| n * r.bottom / 362;
    SendMessageW(h, WM_SETFONT, ui_font(y(16).max(10), "login") as usize, 0);
    MoveWindow(h, x(52), y(150), x(249), y(24), 1);
}
pub unsafe fn edit() {
    let parent = layout::chat_window();
    if !typing() {
        let name = channel_info().0;
        let h = CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            wide(&name).as_ptr(),
            WS_CHILD | ES_AUTOHSCROLL as u32,
            0,
            0,
            0,
            0,
            parent,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if h.is_null() {
            toast_warn("поле ввода недоступно", "input unavailable");
            return;
        }
        INPUT.set(h);
        RETURN_TO.set(GetForegroundWindow());
        BIND_TARGET.set(-1);
        SendMessageW(h, EM_LIMITTEXT, 256, 0);
        resize();
        ShowWindow(h, SW_SHOWNOACTIVATE);
        SendMessageW(h, EM_SETSEL, 0, -1);
    }
    SetForegroundWindow(parent);
    SetFocus(INPUT.get());
    InvalidateRect(parent, null(), 0);
}
pub unsafe fn cancel() {
    let h = INPUT.replace(null_mut());
    if h.is_null() {
        return;
    }
    INVALID.set(false);
    let parent = GetParent(h);
    let previous = RETURN_TO.replace(null_mut());
    DestroyWindow(h);
    if GetForegroundWindow() == parent && IsWindow(previous) != 0 {
        SetForegroundWindow(previous);
    }
    InvalidateRect(parent, null(), 0);
}
pub unsafe fn disconnect() {
    set_channel(String::new());
    CHAT_OFFSET.set(0);
    cancel();
}
pub unsafe fn submit() {
    if !typing() {
        edit();
        return;
    }
    let mut text = [0u16; 257];
    let n = GetWindowTextW(INPUT.get(), text.as_mut_ptr(), text.len() as i32);
    let Some(name) = twitch_login(&String::from_utf16_lossy(&text[..n as usize])) else {
        INVALID.set(true);
        edit();
        return;
    };
    set_channel(name);
    CHAT_OFFSET.set(0);
    cancel();
}
pub(super) fn form(c: &mut Canvas, name: &str) {
    let editing = typing();
    c.label(24, 118, 288, Key::ChannelName.text(), FG, 17);
    let field = Area(24, 139, 288, 42);
    c.add(field, Action::Channel);
    c.fill(
        field,
        if INVALID.get() {
            RED
        } else if editing {
            accent()
        } else {
            blend(LINE, GREY, c.hover(field))
        },
        9,
    );
    c.fill(Area(25, 140, 286, 40), SUB, 8);
    c.label(36, 160, 18, "@", GREY, 15);
    if !editing {
        c.label(54, 160, 246, Key::LoginHint.text(), MUTED, 14);
    }
    let invalid = INVALID.get();
    c.label(
        24,
        199,
        288,
        if invalid {
            Key::InvalidLogin.text()
        } else {
            Key::PublicChat.text()
        },
        if invalid { RED } else { GREY },
        13,
    );
    if editing {
        c.button(
            Area(24, 225, 108, 36),
            Key::Dismiss.text(),
            false,
            Action::CancelChannel,
        );
        c.button(
            Area(140, 225, 172, 36),
            Key::ConnectChat.text(),
            true,
            Action::SubmitChannel,
        );
        if !name.is_empty() {
            c.button(
                Area(24, 275, 288, 34),
                Key::Unlink.text(),
                false,
                Action::Disconnect,
            )
        }
    } else {
        c.button(
            Area(24, 225, 288, 36),
            Key::ConnectChat.text(),
            true,
            Action::Channel,
        )
    }
}

pub unsafe fn changed(parent: HWND) {
    if INVALID.replace(false) {
        InvalidateRect(parent, null(), 0);
    }
}
