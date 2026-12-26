use super::*;

const WIDTH: i32 = 320;
const HEIGHTS: [i32; 4] = [300, 248, 56, 112];
#[derive(Clone, Copy)]
struct Card {
    x: i32,
    y: i32,
    enabled: bool,
    pin: bool,
}
const DEFAULT: [Card; 3] = [
    Card {
        x: 120,
        y: 120,
        enabled: false,
        pin: false,
    },
    Card {
        x: 510,
        y: 680,
        enabled: false,
        pin: false,
    },
    Card {
        x: 1000,
        y: 500,
        enabled: true,
        pin: false,
    },
];
static mut CARDS: [Card; 3] = DEFAULT;
static mut WINDOWS: [HWND; 4] = [null_mut(); 4];
static mut EDIT: bool = false;
static mut DRAG: Option<(usize, POINT, RECT)> = None;
static mut AUDIO_SCROLL: usize = 0;
static CHAT_PIN: AtomicBool = AtomicBool::new(false);
static MIX_PIN: AtomicBool = AtomicBool::new(false);

pub fn chat_active() -> bool {
    OPEN.load(Relaxed) || CHAT_PIN.load(Relaxed)
}
pub fn mixer_active() -> bool {
    OPEN.load(Relaxed) || MIX_PIN.load(Relaxed)
}
fn path() -> PathBuf {
    opt().with_file_name("layout.json")
}
fn name(i: usize) -> &'static str {
    match i {
        0 => tr("чат", "chat"),
        1 => tr("микшер", "mixer"),
        _ => tr("меню", "menu"),
    }
}
unsafe fn save() {
    let values = CARDS.map(|c| json!({"x":c.x,"y":c.y,"enabled":c.enabled,"pin":c.pin}));
    let _ = fs::write(path(), json!(values).to_string());
}
pub unsafe fn init(win: impl Fn(i32, i32, i32, i32, bool) -> HWND) {
    let data = read(path());
    for (i, c) in CARDS.iter_mut().enumerate() {
        c.x = data[i]["x"].as_i64().unwrap_or(c.x as i64).clamp(0, 1000) as i32;
        c.y = data[i]["y"].as_i64().unwrap_or(c.y as i64).clamp(0, 1000) as i32;
        c.enabled = data[i]["enabled"].as_bool().unwrap_or(c.enabled);
        c.pin = data[i]["pin"].as_bool().unwrap_or(false);
    }
    for (i, window) in WINDOWS.iter_mut().enumerate() {
        *window = win(0, 0, WIDTH, HEIGHTS[i], false);
        if !window.is_null() {
            SetWindowRgn(
                *window,
                CreateRoundRectRgn(0, 0, WIDTH + 1, HEIGHTS[i] + 1, 28, 28),
                0,
            );
        }
    }
}
pub unsafe fn capture_mode(mode: u32) {
    for h in WINDOWS {
        if !h.is_null() {
            SetWindowDisplayAffinity(h, mode);
        }
    }
}
pub unsafe fn menu_pinned() -> bool {
    CARDS[2].enabled && CARDS[2].pin
}
pub unsafe fn menu_enabled() -> bool {
    CARDS[2].enabled
}
unsafe fn bounds() -> RECT {
    target_monitor_rect()
}
pub unsafe fn position_menu() {
    let c = CARDS[2];
    if c.x == 1000 && c.y == 500 {
        return;
    }
    let mut r = std::mem::zeroed();
    GetWindowRect(PANEL, &mut r);
    let m = bounds();
    let w = r.right - r.left;
    let h = r.bottom - r.top;
    MoveWindow(
        PANEL,
        m.left + (m.right - m.left - w - 24).max(0) * c.x / 1000 + 12,
        m.top + (m.bottom - m.top - h - 24).max(0) * c.y / 1000 + 12,
        w,
        h,
        0,
    );
}
unsafe fn place(h: HWND, c: Card, w: i32, hg: i32) {
    let m = bounds();
    MoveWindow(
        h,
        m.left + (m.right - m.left - w - 24).max(0) * c.x / 1000 + 12,
        m.top + (m.bottom - m.top - hg - 24).max(0) * c.y / 1000 + 12,
        w,
        hg,
        0,
    );
}
unsafe fn show(h: HWND, on: bool) {
    if on {
        SetWindowPos(
            h,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    } else {
        ShowWindow(h, SW_HIDE);
    }
}
pub unsafe fn sync() {
    let open = OPEN.load(Relaxed);
    if !open {
        EDIT = false;
    }
    CHAT_PIN.store(CARDS[0].enabled && CARDS[0].pin, Relaxed);
    MIX_PIN.store(CARDS[1].enabled && CARDS[1].pin, Relaxed);
    for i in 0..2 {
        let c = CARDS[i];
        place(WINDOWS[i], c, WIDTH, HEIGHTS[i]);
        show(WINDOWS[i], c.enabled && (open || c.pin));
    }
    position_menu();
    if !open && CARDS.iter().any(|c| c.enabled && c.pin) {
        SetTimer(PANEL, 4, 50, None);
    } else {
        KillTimer(PANEL, 4);
    }
    if open {
        show(PANEL, menu_enabled());
    } else if menu_pinned() {
        SetLayeredWindowAttributes(PANEL, 0, 255, LWA_ALPHA);
        show(PANEL, true);
    }
    let m = bounds();
    MoveWindow(WINDOWS[2], m.right - WIDTH - 16, m.top + 16, WIDTH, 56, 0);
    MoveWindow(
        WINDOWS[3],
        m.right - WIDTH - 16,
        m.top + 80,
        WIDTH,
        HEIGHTS[3],
        0,
    );
    show(WINDOWS[2], open);
    show(WINDOWS[3], open && EDIT);
    tick();
}
thread_local! {
    static REDRAW:std::cell::RefCell<HashMap<usize,(Instant,Instant,i32,i32)>>=Default::default();
}
unsafe fn refresh(h: HWND, delay: u64) -> bool {
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    ScreenToClient(h, &mut pt);
    let mut rc = std::mem::zeroed();
    GetClientRect(h, &mut rc);
    if !hit(pt.x, pt.y, 0, 0, rc.right, rc.bottom) {
        pt.x = -1;
        pt.y = -1;
    }
    REDRAW.with_borrow_mut(|map| {
        let now = Instant::now();
        let entry = map.entry(h as usize).or_insert((now, now, -1, -1));
        if (entry.2, entry.3) != (pt.x, pt.y) {
            entry.1 = now;
            entry.2 = pt.x;
            entry.3 = pt.y;
        }
        let due = entry.1.elapsed() < Duration::from_millis(160)
            || entry.0.elapsed() >= Duration::from_millis(delay);
        if due {
            entry.0 = now;
        }
        due
    })
}
pub unsafe fn refresh_settings(h: HWND) -> bool {
    refresh(h, 250)
}
pub unsafe fn tick() {
    for (i, h) in WINDOWS.iter().copied().enumerate() {
        if !h.is_null()
            && IsWindowVisible(h) != 0
            && (i == 1 || refresh(h, if i == 0 { 120 } else { 500 }))
        {
            InvalidateRect(h, null(), 0);
        }
    }
}
unsafe fn draw(h: HWND, i: usize) {
    let mut ps = std::mem::zeroed();
    let dst = BeginPaint(h, &mut ps);
    if let Some(dc) = buffer(dst, i + 2, WIDTH * 2, HEIGHTS[i] * 2) {
        SetMapMode(dc, 8);
        SetWindowExtEx(dc, WIDTH, HEIGHTS[i], null_mut());
        SetViewportExtEx(dc, WIDTH * 2, HEIGHTS[i] * 2, null_mut());
        rect(dc, 0, 0, WIDTH, HEIGHTS[i], BG, 0);
        let mut cursor = POINT { x: 0, y: 0 };
        GetCursorPos(&mut cursor);
        ScreenToClient(h, &mut cursor);
        let control = |x, y, w, h, label: &str, selected| {
            button(
                dc,
                x,
                y,
                w,
                h,
                label,
                selected,
                hit(cursor.x, cursor.y, x, y, x + w, y + h),
            );
        };
        let label = |x, y, w, s: &str, c| text(dc, x, y, w, s, c, 14, false);
        if i < 2 {
            text(
                dc,
                14,
                24,
                24,
                if i == 0 { "\u{e8bd}" } else { "\u{e9e9}" },
                accent(),
                16,
                true,
            );
            text(dc, 46, 24, 126, name(i), FG, 16, false);
            rect(dc, 16, 47, 288, 1, BAR, 0);
            if EDIT || CARDS[i].pin {
                control(
                    176,
                    10,
                    96,
                    28,
                    if CARDS[i].pin {
                        tr("открепить", "unpin")
                    } else {
                        tr("закрепить", "pin")
                    },
                    CARDS[i].pin,
                );
            }
            control(278, 10, 28, 28, "\u{e711}", false);
            if i == 0 {
                let lines = CHAT.lock().unwrap().clone();
                let start = lines.len().saturating_sub(8);
                if lines.is_empty() {
                    text(dc, 16, 148, 288, "\u{e8bd}", GREY, 24, true);
                    text(
                        dc,
                        16,
                        184,
                        288,
                        tr("пока нет сообщений", "no messages yet"),
                        GREY,
                        14,
                        true,
                    );
                }
                for (idx, line) in lines.iter().skip(start).enumerate() {
                    chat_line(dc, 16, 70 + idx as i32 * 28, 288, line);
                }
            } else if let Some(f) = frame() {
                let inputs = std::iter::once(&f.mic)
                    .chain(f.other.iter())
                    .filter(|a| !a.name.is_empty())
                    .collect::<Vec<_>>();
                AUDIO_SCROLL = AUDIO_SCROLL.min(inputs.len().saturating_sub(4));
                for (row, input) in inputs.iter().skip(AUDIO_SCROLL).take(4).enumerate() {
                    let y = 72 + row as i32 * 44;
                    control(
                        16,
                        y - 14,
                        30,
                        28,
                        if input.mute {
                            "\u{e74f}"
                        } else if input.name == f.mic.name {
                            "\u{e720}"
                        } else {
                            "\u{e767}"
                        },
                        input.mute,
                    );
                    label(
                        56,
                        y - 5,
                        240,
                        &input.name,
                        if input.mute { GREY } else { FG },
                    );
                    if row > 0 {
                        rect(dc, 16, y - 21, 288, 1, BAR, 0);
                    }
                    rect(dc, 56, y + 12, 132, 3, BAR, 3);
                    rect(
                        dc,
                        56,
                        y + 12,
                        (input.volume.clamp(0., 1.) * 132.) as i32,
                        3,
                        accent(),
                        3,
                    );
                    let peak = METERS
                        .lock()
                        .unwrap()
                        .get(&input.name)
                        .map(|&(v, t)| decay(v, t))
                        .unwrap_or(0.);
                    rect(dc, 208, y + 10, 94, 8, BAR, 8);
                    if !input.mute {
                        rect(
                            dc,
                            208,
                            y + 10,
                            (peak.clamp(0., 1.) * 94.) as i32,
                            8,
                            accent(),
                            8,
                        );
                    }
                }
            } else {
                label(
                    16,
                    72,
                    288,
                    tr("нет связи с OBS", "no OBS connection"),
                    GREY,
                );
            }
        } else if i == 2 {
            text(dc, 12, 28, 24, "\u{e8a9}", accent(), 17, true);
            label(44, 28, 96, tr("раскладка", "layout"), FG);
            action_button(
                dc,
                142,
                11,
                162,
                if EDIT { "\u{e73e}" } else { "\u{e70f}" },
                if EDIT {
                    tr("готово", "done")
                } else {
                    tr("изменить", "edit")
                },
                EDIT,
                hit(cursor.x, cursor.y, 142, 11, 304, 45),
            );
        } else {
            text(
                dc,
                16,
                18,
                288,
                tr("окна оверлея", "overlay windows"),
                GREY,
                12,
                false,
            );
            for j in 0..3 {
                let x = 12 + j as i32 * 100;
                action_button(
                    dc,
                    x,
                    32,
                    96,
                    ["\u{e8bd}", "\u{e9e9}", "\u{e8a7}"][j],
                    name(j),
                    CARDS[j].enabled,
                    hit(cursor.x, cursor.y, x, 32, x + 96, 66),
                );
            }
            control(
                12,
                74,
                296,
                30,
                if CARDS[2].pin {
                    tr("открепить меню", "unpin menu")
                } else {
                    tr("закрепить меню", "pin menu")
                },
                CARDS[2].pin,
            );
        }
        SetMapMode(dc, 1);
        SetStretchBltMode(dst, 4);
        SetBrushOrgEx(dst, 0, 0, null_mut());
        StretchBlt(
            dst,
            0,
            0,
            WIDTH,
            HEIGHTS[i],
            dc,
            0,
            0,
            WIDTH * 2,
            HEIGHTS[i] * 2,
            SRCCOPY,
        );
    }
    EndPaint(h, &ps);
}
pub unsafe fn handle(h: HWND, msg: u32, w: usize, l: isize) -> Option<isize> {
    let i = if h == PANEL {
        2
    } else {
        WINDOWS
            .iter()
            .position(|&candidate| candidate == h && !h.is_null())?
    };
    let main = h == PANEL;
    let x = l as i16 as i32;
    let y = (l >> 16) as i16 as i32;
    if main && msg == WM_RBUTTONDOWN && y <= 52 && EDIT {
        CARDS[2].pin = !CARDS[2].pin;
        save();
        sync();
        return Some(0);
    }
    if main && DRAG.is_none() && !(msg == WM_LBUTTONDOWN && EDIT && y < 52 && x < 170) {
        return None;
    }
    match msg {
        WM_PAINT if !main => draw(h, i),
        WM_ERASEBKGND if !main => return Some(1),
        WM_LBUTTONDOWN => {
            if main || (i < 2 && EDIT && y < 47 && x < 176) {
                let mut p = std::mem::zeroed();
                let mut r = std::mem::zeroed();
                GetCursorPos(&mut p);
                GetWindowRect(h, &mut r);
                DRAG = Some((i, p, r));
                SetCapture(h);
            } else if i < 2 && y < 47 {
                if x >= 278 {
                    CARDS[i].enabled = false;
                    CARDS[i].pin = false;
                } else if x >= 176 && (EDIT || CARDS[i].pin) {
                    CARDS[i].pin = !CARDS[i].pin;
                }
                save();
                sync();
                notify_workers();
            } else if i == 1 && y >= 52 {
                if let Some(f) = frame() {
                    let row = (y - 52) / 44;
                    if let Some(input) = std::iter::once(&f.mic)
                        .chain(f.other.iter())
                        .filter(|a| !a.name.is_empty())
                        .nth(AUDIO_SCROLL + row as usize)
                    {
                        if x < 46 {
                            send_cmd("ToggleInputMute", json!({"inputName":input.name}));
                        } else if (56..=188).contains(&x) {
                            send_cmd(
                                "SetInputVolume",
                                json!({"inputName":input.name,"inputVolumeMul":(x-56)as f32/132.}),
                            );
                        }
                    }
                }
            } else if i == 2 && x >= 142 {
                EDIT = !EDIT;
                sync();
            } else if i == 3 && (74..104).contains(&y) {
                CARDS[2].enabled = true;
                CARDS[2].pin = !CARDS[2].pin;
                save();
                sync();
            } else if i == 3 && (32..66).contains(&y) {
                let j = ((x - 12) / 100).clamp(0, 2) as usize;
                CARDS[j].enabled = !CARDS[j].enabled;
                save();
                sync();
                notify_workers();
            }
        }
        WM_MOUSEMOVE => {
            if let Some((_, start, r)) = DRAG {
                let mut p = std::mem::zeroed();
                GetCursorPos(&mut p);
                let m = bounds();
                let width = r.right - r.left;
                let height = r.bottom - r.top;
                MoveWindow(
                    h,
                    (r.left + p.x - start.x).clamp(m.left, (m.right - width).max(m.left)),
                    (r.top + p.y - start.y).clamp(m.top, (m.bottom - height).max(m.top)),
                    width,
                    height,
                    1,
                );
            }
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            if let Some((j, _, _)) = DRAG.take() {
                let mut r = std::mem::zeroed();
                GetWindowRect(h, &mut r);
                let m = bounds();
                CARDS[j].x = ((r.left - m.left - 12) * 1000
                    / (m.right - m.left - (r.right - r.left) - 24).max(1))
                .clamp(0, 1000);
                CARDS[j].y = ((r.top - m.top - 12) * 1000
                    / (m.bottom - m.top - (r.bottom - r.top) - 24).max(1))
                .clamp(0, 1000);
                save();
            }
            if msg == WM_LBUTTONUP && GetCapture() == h {
                ReleaseCapture();
            }
        }
        WM_MOUSEWHEEL if i == 1 => {
            AUDIO_SCROLL = if (w >> 16) as i16 > 0 {
                AUDIO_SCROLL.saturating_sub(1)
            } else {
                AUDIO_SCROLL + 1
            };
            InvalidateRect(h, null(), 0);
        }
        WM_CLOSE if !main => show(h, false),
        _ => return None,
    }
    Some(0)
}
