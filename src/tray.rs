use super::*;
fn tray_nid(flags: u32, tip: &str) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = PANEL.get();
    nid.uID = 1;
    nid.uFlags = flags;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = ICON.get();
    let t: Vec<u16> = tip.encode_utf16().collect();
    let n = t.len().min(nid.szTip.len() - 1);
    nid.szTip[..n].copy_from_slice(&t[..n]);
    nid
}
pub(super) unsafe fn tray_add() {
    if PANEL.get().is_null() {
        return;
    }
    let nid = tray_nid(NIF_MESSAGE | NIF_ICON | NIF_TIP, "cue.");
    let ok = Shell_NotifyIconW(NIM_ADD, &nid);
    if ok != 0 {
        TRAY_ADDED.set(true);
    }
}
unsafe fn tray_tip(tip: &str) {
    if !TRAY_ADDED.get() {
        return;
    }
    let nid = tray_nid(NIF_TIP, tip);
    let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
}
pub(super) unsafe fn tray_remove() {
    if !TRAY_ADDED.get() {
        return;
    }
    let nid = tray_nid(0, "");
    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    TRAY_ADDED.set(false);
}
pub(super) unsafe fn tray_refresh() {
    if !TRAY_ADDED.get() {
        return;
    }
    let f = FRAME.lock().unwrap().clone();
    let status = match f {
        None => Key::NoObsConnectionAlt.text(),
        Some(f) if f.live && f.rec => Key::LiveRec.text(),
        Some(f) if f.live => Key::Live.text(),
        Some(f) if f.rec => Key::Rec.text(),
        Some(_) => Key::OffAir.text(),
    };
    tray_tip(&format!("cue. · {status}"));
}
pub(super) unsafe fn tray_balloon() {
    if !TRAY_ADDED.get() {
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
pub(super) unsafe fn tray_menu() {
    let mut pt = POINT { x: 0, y: 0 };
    let _ = GetCursorPos(&mut pt);
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let m_open = wide(&format!("{}", Key::Open.text()));
    let m_set = wide(&format!("{}", Key::Settings.text()));
    let m_quit = wide(&format!("{}", Key::QuitCue.text()));
    AppendMenuW(menu, MF_STRING, 1, m_open.as_ptr());
    AppendMenuW(menu, MF_STRING, 2, m_set.as_ptr());
    AppendMenuW(menu, MF_STRING, 3, m_quit.as_ptr());
    let _ = SetForegroundWindow(PANEL.get());
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
        pt.x,
        pt.y,
        0,
        PANEL.get(),
        null(),
    );
    let _ = PostMessageW(PANEL.get(), WM_NULL, 0, 0);
    let _ = DestroyMenu(menu);
    match cmd {
        1 => open_panel(false),
        2 => open_panel(true),
        3 => quit_app(),
        _ => {}
    }
}

// --- автозапуск -------------------------------------------------------------
pub(super) unsafe fn set_autostart_on(on: bool) -> bool {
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
pub(super) static MONITORS: LazyLock<Mutex<Vec<RECT>>> = LazyLock::new(|| Mutex::new(Vec::new()));
