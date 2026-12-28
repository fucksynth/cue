//! Window placement and visibility. Locations are thousandths of the usable
//! monitor area, so a saved arrangement survives a change of resolution.
use super::*;
use ui::View;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    pub x: i32,
    pub y: i32,
    pub enabled: bool,
    pub pin: bool,
}
const DEFAULT: [Card; 3] = [
    Card {
        x: 0,
        y: 0,
        enabled: false,
        pin: false,
    },
    Card {
        x: 0,
        y: 1000,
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
thread_local! {
 static CARDS:Cell<[Card;3]>=const{Cell::new(DEFAULT)};
 static WINDOWS:Cell<[HWND;3]>=const{Cell::new([null_mut();3])};
 static EDIT:Cell<bool>=const{Cell::new(false)};
 static WRITABLE:Cell<bool>=const{Cell::new(true)};
 static LAST_HEIGHT:Cell<i32>=const{Cell::new(0)};
 static PANEL_REFRESH:Cell<Option<Instant>>=const{Cell::new(None)};
 static REFRESH:Cell<Option<Instant>>=const{Cell::new(None)};
}
static VISIBLE: AtomicUsize = AtomicUsize::new(0);
pub fn chat_window() -> HWND {
    WINDOWS.get()[0]
}
pub fn chat_active() -> bool {
    VISIBLE.load(Relaxed) & 1 != 0
}
pub fn menu_active() -> bool {
    VISIBLE.load(Relaxed) & 4 != 0
}
pub fn mixer_active() -> bool {
    VISIBLE.load(Relaxed) & 6 != 0
}
pub fn editing() -> bool {
    EDIT.get()
}
pub fn cards() -> [Card; 3] {
    CARDS.get()
}
pub fn menu_pinned() -> bool {
    let c = cards()[2];
    c.enabled && c.pin
}
fn path() -> PathBuf {
    opt().with_file_name("layout.json")
}
fn decode(data: &V) -> [Card; 3] {
    let mut out = DEFAULT;
    for (i, c) in out.iter_mut().enumerate() {
        let v = &data[i];
        c.x = v["x"].as_i64().unwrap_or(c.x as i64).clamp(0, 1000) as i32;
        c.y = v["y"].as_i64().unwrap_or(c.y as i64).clamp(0, 1000) as i32;
        c.enabled = v["enabled"].as_bool().unwrap_or(c.enabled);
        c.pin = c.enabled && v["pin"].as_bool().unwrap_or(false);
    }
    out
}
fn save() {
    if !WRITABLE.get() {
        toast_warn("проверь layout.json", "check layout.json");
        return;
    }
    let data = cards().map(|c| json!({"x":c.x,"y":c.y,"enabled":c.enabled,"pin":c.pin}));
    if let Err(e) = storage::store(&path(), &json!(data)) {
        storage::report(&e)
    }
}
pub unsafe fn init(win: impl Fn(i32, i32, i32, i32, bool) -> HWND) {
    match storage::load(&path(), false) {
        Ok(v) => CARDS.set(decode(&v)),
        Err(_) => {
            WRITABLE.set(false);
            toast_warn("проверь layout.json", "check layout.json")
        }
    }
    WINDOWS.set(std::array::from_fn(|_| win(0, 0, 100, 100, true)));
}
pub unsafe fn capture_mode(mode: u32) {
    for h in WINDOWS.get() {
        if !h.is_null() {
            SetWindowDisplayAffinity(h, mode);
        }
    }
}
pub fn view(h: HWND) -> Option<View> {
    if h.is_null() {
        return None;
    }
    WINDOWS
        .get()
        .iter()
        .position(|&w| h == w)
        .map(|i| [View::Chat, View::Mixer, View::Editor][i])
}
fn location(start: i32, end: i32, length: i32, value: i32) -> i32 {
    let span = (end - start - length).max(0);
    let inset = 16.min(span / 2);
    start + inset + ((span - 2 * inset) * value + 500) / 1000
}
fn relative(start: i32, end: i32, length: i32, at: i32) -> i32 {
    let span = (end - start - length - 32).max(1);
    ((at - start - 16) * 1000 / span).clamp(0, 1000)
}
pub fn scale(m: RECT) -> i32 {
    SCALE
        .get()
        .min(((m.bottom - m.top - 32) * 100 / BH).max(1))
        .min(((m.right - m.left - 32) * 100 / SW).max(1))
}
pub unsafe fn place_all() {
    let m = target_monitor_rect();
    let z = scale(m);
    let c = cards();
    let panel = PANEL.get();
    let height = View::Panel.size().1;
    let (w, h) = (BW * z / 100, height * z / 100);
    LAST_HEIGHT.set(height);
    let docked = c[2].x == 1000 && c[2].y == 500;
    let px = location(
        m.left,
        m.right,
        w,
        if docked && SIDE.get() == 1 { 0 } else { c[2].x },
    );
    let py = location(m.top, m.bottom, h, c[2].y);
    MoveWindow(panel, px, py, w, h, 0);
    round_window(panel, w, h);
    reposition_settings();
    for (i, hw) in WINDOWS.get().into_iter().enumerate() {
        if hw.is_null() {
            continue;
        }
        let v = [View::Chat, View::Mixer, View::Editor][i];
        let (lw, lh) = v.size();
        let (ww, hh) = (lw * z / 100, lh * z / 100);
        let (x, y) = if i == 2 {
            let center = m.left + (m.right - m.left - ww) / 2;
            let x = if center + ww + 12 <= px || center >= px + w + 12 {
                center
            } else if px - m.left >= ww + 28 {
                px - ww - 12
            } else if m.right - px - w >= ww + 28 {
                px + w + 12
            } else {
                center
            };
            (x, m.top + 16)
        } else {
            (
                location(m.left, m.right, ww, c[i].x),
                location(m.top, m.bottom, hh, c[i].y),
            )
        };
        MoveWindow(hw, x, y, ww, hh, 0);
        if i == 0 {
            ui::channel::resize();
        }
        let d = 30 * z / 100;
        let r = CreateRoundRectRgn(0, 0, ww + 1, hh + 1, d, d);
        if !r.is_null() && SetWindowRgn(hw, r, 0) == 0 {
            DeleteObject(r);
        }
    }
}
unsafe fn show(h: HWND, on: bool) {
    if h.is_null() {
        return;
    }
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
        InvalidateRect(h, null(), 0);
    } else {
        ShowWindow(h, SW_HIDE);
    }
}
fn mask(cards: [Card; 3], open: bool) -> usize {
    cards.iter().enumerate().fold(0, |bits, (i, c)| {
        if c.enabled && (open || c.pin) {
            bits | 1 << i
        } else {
            bits
        }
    })
}
pub unsafe fn sync() {
    refresh_all();
    let c = cards();
    let open = OPEN.load(Relaxed);
    if !open {
        EDIT.set(false);
    }
    let active = mask(c, open);
    VISIBLE.store(active, Relaxed);
    if active & 1 == 0 {
        ui::channel::cancel()
    }
    let wins = WINDOWS.get();
    let panel = PANEL.get();
    if open {
        show(panel, c[2].enabled)
    } else if menu_pinned() {
        SetLayeredWindowAttributes(panel, 0, 255, LWA_ALPHA);
        show(panel, true)
    } else if START.get().is_none() && OPACITY.get() == 0. {
        show(panel, false)
    }
    for i in 0..2 {
        ui::motion::show(wins[i], active & (1 << i) != 0);
    }
    ui::motion::show(wins[2], open && (editing() || !c[2].enabled));
    if ui::motion::shown(SET.get()) {
        ui::motion::show(SET.get(), true)
    }
    if !open && active != 0 {
        SetTimer(panel, 4, 40, None);
    } else {
        KillTimer(panel, 4);
    }
    notify_workers();
}
pub unsafe fn edit() {
    if !OPEN.load(Relaxed) {
        toggle();
    }
    ui::motion::show(SET.get(), false);
    BIND_TARGET.set(-1);
    EDIT.set(!editing());
    place_all();
    sync()
}
pub unsafe fn change(i: usize, pin: bool) {
    let mut c = cards();
    if pin {
        c[i].enabled = true;
        c[i].pin = !c[i].pin
    } else {
        c[i].enabled = !c[i].enabled;
        if !c[i].enabled {
            c[i].pin = false
        }
    }
    CARDS.set(c);
    save();
    place_all();
    sync();
}
pub unsafe fn reset() {
    CARDS.set(DEFAULT);
    save();
    place_all();
    sync()
}
pub fn dock() {
    let mut c = cards();
    c[2].x = 1000;
    c[2].y = 500;
    CARDS.set(c);
    save();
}
pub unsafe fn moved(h: HWND, i: usize) {
    let mut r = RECT::default();
    GetWindowRect(h, &mut r);
    let m = target_monitor_rect();
    let mut c = cards();
    c[i].x = relative(m.left, m.right, r.right - r.left, r.left);
    c[i].y = relative(m.top, m.bottom, r.bottom - r.top, r.top);
    CARDS.set(c);
    save();
    place_all();
}
thread_local! {
    static MOTION:Cell<Option<(i32,i32,Instant)>>=const{Cell::new(None)};
}
pub fn refresh_all() {
    MOTION.set(None)
}
// Animate only while a control is changing. Quiet tabs need no 30 fps repaint.
unsafe fn cursor_moving() -> bool {
    let mut p = POINT::default();
    GetCursorPos(&mut p);
    let hw = WindowFromPoint(p);
    if hw != PANEL.get() && hw != SET.get() && view(hw).is_none() {
        p.x = i32::MIN;
        p.y = i32::MIN;
    }
    if let Some((x, y, t)) = MOTION.get() {
        if (x, y) == (p.x, p.y) {
            return t.elapsed() < Duration::from_millis(230);
        }
    }
    MOTION.set(Some((p.x, p.y, Instant::now())));
    true
}
pub fn mark_refreshed() {
    PANEL_REFRESH.set(Some(Instant::now()));
}
pub unsafe fn tick() {
    if LAST_HEIGHT.get() != View::Panel.size().1 && GetCapture().is_null() {
        place_all();
    }
    let due = REFRESH
        .get()
        .is_none_or(|t| t.elapsed() >= Duration::from_millis(240));
    if due {
        REFRESH.set(Some(Instant::now()));
    }
    let moving = cursor_moving() || !GetCapture().is_null();
    if menu_active() {
        if moving
            || PANEL_REFRESH
                .get()
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(245))
        {
            InvalidateRect(PANEL.get(), null(), 0);
            mark_refreshed();
        } else {
            ui::invalidate_meters(PANEL.get(), View::Panel)
        }
    }
    if ui::motion::shown(SET.get()) && (moving || due && matches!(SET_PAGE.get(), 1 | 2)) {
        InvalidateRect(SET.get(), null(), 0);
    }
    for (i, h) in WINDOWS.get().into_iter().enumerate() {
        if h.is_null() || IsWindowVisible(h) == 0 {
            continue;
        }
        if moving || due && i != 2 {
            InvalidateRect(h, null(), 0);
        } else if i == 1 {
            ui::invalidate_meters(h, View::Mixer)
        }
    }
}
pub unsafe fn handle(h: HWND, m: u32, w: usize, l: isize) -> Option<isize> {
    let v = view(h)?;
    match m {
        WM_PAINT => ui::paint(h),
        WM_CTLCOLOREDIT => return ui::channel::color(l as HWND, w as HDC),
        WM_COMMAND if l != 0 && (w >> 16) == 0x300 => ui::channel::changed(h),
        WM_ERASEBKGND => return Some(1),
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP | WM_CAPTURECHANGED
        | WM_CANCELMODE | WM_MOUSEWHEEL => ui::input(h, m, w, l),
        WM_CLOSE => match v {
            View::Chat => change(0, false),
            View::Mixer => change(1, false),
            _ => edit(),
        },
        _ => return None,
    }
    Some(0)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pins_and_legacy_positions() {
        let c = decode(
            &json!([{"x":-3,"enabled":false,"pin":true},{"y":1200,"enabled":true,"pin":true}]),
        );
        assert_eq!(mask(c, false), 2);
        assert_eq!(mask(c, true), 6);
        assert!(!c[0].pin);
        assert_eq!(c[0].x, 0);
        assert_eq!(c[1].y, 1000);
    }
    #[test]
    fn negative_monitor_coordinates() {
        for x in [0, 80, 500, 980, 1000] {
            let p = location(-1920, 0, 400, x);
            assert!((relative(-1920, 0, 400, p) - x).abs() <= 1);
        }
    }
}

#[cfg(test)]
pub fn test_edit(v: bool) {
    EDIT.set(v)
}

#[cfg(test)]
pub fn test_chat_visible(visible: bool) {
    VISIBLE.store(visible as usize, Relaxed);
    notify_workers();
}
