use super::*;
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Setting {
    Lang,
    Theme,
    Monitor,
    Side,
    Scale,
    Rate,
    Capture,
    Startup,
    Updates,
    Auto,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Scroll {
    Scenes,
    Mix,
    Detached,
    Chat,
    Rules,
    Sources,
    Filters,
}
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Slider {
    Dim,
    Fade,
    Gain(String),
    App,
}
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    Close,
    Launch,
    Settings,
    Edit,
    Move(usize),
    Pin(usize),
    Visible(usize),
    Reset,
    Latest,
    Channel,
    SubmitChannel,
    CancelChannel,
    Disconnect,
    Tab(i32),
    Set(Setting, i32),
    Slide(Slider, i32, i32),
    Page(Scroll, bool),
    Scene(String),
    Macro(usize),
    Transport(bool, bool),
    Pause(bool),
    Replay(bool),
    Mute(String),
    Save(usize),
    Apply(usize),
    Filter(String, String, bool),
    Source(String, i64, bool),
    Cycle(usize),
    AddRule,
    RemoveRule(usize),
    Bind(i32),
}
#[derive(Clone)]
struct Press {
    hwnd: HWND,
    hit: Hit,
    time: Instant,
    at: POINT,
    rect: RECT,
}
thread_local! {
 static PRESS:RefCell<Option<Press>>=const{RefCell::new(None)};
 static RECENT:RefCell<Option<(Slider,f32,Instant)>>=const{RefCell::new(None)};
}
fn advance(start: usize, n: usize, step: usize, capacity: usize, back: bool) -> usize {
    let last = n.saturating_sub(capacity) / step;
    let end = if step == capacity {
        n.saturating_sub(1) / step * step
    } else {
        last * step
    };
    let pos = start.min(end);
    if back {
        pos.saturating_sub(step)
    } else {
        (pos + step).min(end)
    }
}
fn scroll(what: Scroll, back: bool) {
    let state = frame();
    let f = state.as_ref();
    let (offset, n, step, limit) = match what {
        Scroll::Mix => (&MIX, f.map_or(0, |f| f.other.len()), 1, 3),
        Scroll::Detached => (
            &AUDIO_OFFSET,
            f.map_or(0, |f| f.other.len() + (!f.mic.name.is_empty()) as usize),
            1,
            4,
        ),
        Scroll::Scenes => (&INDEX, f.map_or(0, |f| f.names.len()), 2, 2),
        Scroll::Chat => (&CHAT_OFFSET, CHAT.lock().map_or(0, |v| v.len()), 1, 5),
        Scroll::Rules => (&RULE_OFFSET, SCENE_RULES.with_borrow(Vec::len), 3, 3),
        Scroll::Sources => (&SOURCE_OFFSET, f.map_or(0, |f| f.items.len()), 6, 6),
        Scroll::Filters => (&FILTER_OFFSET, f.map_or(0, |f| f.filters.len()), 4, 4),
    };
    offset.set(advance(
        offset.get(),
        n,
        step,
        limit,
        if what == Scroll::Chat { !back } else { back },
    ));
}
pub(super) fn moving(kind: &Slider) -> bool {
    PRESS.with_borrow(
        |p| matches!(p.as_ref().map(|p|&p.hit.action),Some(Action::Slide(k,_,_)) if k==kind),
    )
}
pub(super) fn display(kind: &Slider, v: f32) -> f32 {
    RECENT.with_borrow(|val| match val {
        Some((s, x, t))
            if kind == s && (t.elapsed() < Duration::from_millis(330) || moving(kind)) =>
        {
            *x
        }
        _ => v,
    })
}
fn level(x: i32, origin: i32, width: i32) -> f32 {
    ((x - origin) as f32 / width.max(1) as f32).clamp(0., 1.)
}
unsafe fn slide(kind: &Slider, v: f32) {
    RECENT.set(Some((kind.clone(), v, Instant::now())));
    match kind {
        Slider::Dim => {
            DARK.set((v * 85.).round() as i32);
            SetLayeredWindowAttributes(
                DIM.get(),
                0,
                (OPACITY.get() * DARK.get() as f32 * 2.55) as u8,
                LWA_ALPHA,
            );
            save_cfg();
        }
        Slider::Fade => {
            MS.set((v * 60.).round() as i32 * 10);
            save_cfg();
        }
        Slider::App => audio::set(v),
        Slider::Gain(name) => send_cmd(
            "SetInputVolume",
            json!({"inputName":name,"inputVolumeMul":v}),
        ),
    }
}
unsafe fn preference(s: Setting, i: i32) {
    match s {
        Setting::Lang => {
            EN.set(i == 1);
            tray_refresh();
        }
        Setting::Theme => THEME.set(i as usize),
        Setting::Monitor => MONITOR.set(i - 1),
        Setting::Side => {
            SIDE.set(1 - i);
            layout::dock();
        }
        Setting::Scale => SCALE.set(SCALES[i as usize]),
        Setting::Rate => PREVIEW_FPS.set([0, 2, 5][i as usize]),
        Setting::Capture => {
            HIDE_CAPTURE.set(!HIDE_CAPTURE.get());
            apply_capture();
        }
        Setting::Startup => {
            if set_autostart_on(!AUTOSTART.get()) {
                AUTOSTART.set(!AUTOSTART.get())
            } else {
                toast_warn("не удалось изменить автозапуск", "couldn't change startup");
                return;
            }
        }
        Setting::Updates => {
            UPDATES.fetch_xor(true, Relaxed);
        }
        Setting::Auto => {
            let field = [
                &AUTO_REC,
                &AUTO_REPLAY,
                &AUTO_REC_STOP,
                &PRESET_ON_SCENE,
                &AUTO_SCENE,
            ][i as usize];
            field.set(!field.get())
        }
    }
    if matches!(
        s,
        Setting::Monitor | Setting::Side | Setting::Scale | Setting::Rate
    ) {
        layout_windows();
        layout::sync()
    }
    save_cfg();
}
fn stream_action(record: bool, stop: bool) -> &'static str {
    match (record, stop) {
        (true, true) => "StopRecord",
        (true, false) => "StartRecord",
        (false, true) => "StopStream",
        (false, false) => "StartStream",
    }
}
fn matches_stream(f: &Frame, record: bool, was_running: bool) -> bool {
    (if record { f.rec } else { f.live }) == was_running
}
unsafe fn dispatch(view: View, action: Action, right: bool) {
    use Action::*;
    if right {
        match action {
            Scene(n) => {
                let pinned = PINS.with_borrow_mut(|pins| {
                    if let Some(i) = pins.iter().position(|p| p == &n) {
                        pins.remove(i);
                        false
                    } else {
                        pins.push(n);
                        true
                    }
                });
                INDEX.set(0);
                save_cfg();
                if pinned {
                    toast("сцена закреплена", "scene pinned")
                } else {
                    toast("сцена откреплена", "scene unpinned")
                }
            }
            Bind(i) => {
                hk_set(i, String::new());
                BIND_TARGET.set(-1);
                save_cfg()
            }
            RemoveRule(_) => dispatch(view, action, false),
            _ => {}
        }
        return;
    }
    match action {
        Close if view == View::Settings => {
            ui::motion::show(SET.get(), false);
            BIND_TARGET.set(-1);
        }
        Close => {
            if OPEN.load(Relaxed) {
                toggle()
            } else {
                layout::change(2, true)
            }
        }
        Settings => {
            if ui::motion::shown(SET.get()) {
                ui::motion::show(SET.get(), false);
                BIND_TARGET.set(-1);
            } else {
                if layout::editing() {
                    layout::edit();
                }
                open_panel(true)
            }
        }
        Edit => layout::edit(),
        Pin(i) => layout::change(i, true),
        Visible(i) => layout::change(i, false),
        Reset => layout::reset(),
        Latest => CHAT_OFFSET.set(0),
        Channel => channel::edit(),
        SubmitChannel => channel::submit(),
        CancelChannel => channel::cancel(),
        Disconnect => channel::disconnect(),
        Launch => launch_obs_now(),
        Tab(i) => {
            SET_PAGE.set(i);
            BIND_TARGET.set(-1);
        }
        Set(s, i) => preference(s, i),
        Page(what, back) => scroll(what, back),
        Scene(name) => send_cmd("SetCurrentProgramScene", json!({"sceneName":name})),
        Macro(i) => {
            if let Some(m) = MACROS.with_borrow(|ms| ms.get(i).cloned()) {
                run_macro(&m)
            }
        }
        Transport(rec, false) => {
            if frame().is_some_and(|f| matches_stream(&f, rec, false)) {
                send_cmd(stream_action(rec, false), json!({}))
            }
        }
        Transport(_, true) => toast("держи 0,8 с для остановки", "hold for 0.8 s to stop"),
        Replay(buffer) => send_cmd(
            if buffer {
                "SaveReplayBuffer"
            } else {
                "StartReplayBuffer"
            },
            json!({}),
        ),
        Pause(paused) => send_cmd(
            if paused {
                "ResumeRecord"
            } else {
                "PauseRecord"
            },
            json!({}),
        ),
        Mute(name) => send_cmd("ToggleInputMute", json!({"inputName":name})),
        Save(i) => save_preset(i),
        Apply(i) => apply_preset_slot(i),
        Filter(src, name, enabled) => send_cmd(
            "SetSourceFilterEnabled",
            json!({"sourceName":src,"filterName":name,"filterEnabled":enabled}),
        ),
        Source(scene, id, enabled) => send_cmd(
            "SetSceneItemEnabled",
            json!({"sceneName":scene,"sceneItemId":id,"sceneItemEnabled":enabled}),
        ),
        Cycle(0) => cycle_obs_profile(),
        Cycle(_) => cycle_obs_collection(),
        AddRule => add_scene_rule(),
        RemoveRule(i) => {
            SCENE_RULES.with_borrow_mut(|r| {
                if i < r.len() {
                    r.remove(i);
                }
            });
            save_cfg();
        }
        Bind(i) => {
            BIND_TARGET.set(if BIND_TARGET.get() == i { -1 } else { i });
        }
        Slide(..) | Move(_) => {}
    }
}
fn pressed() -> Option<Press> {
    PRESS.with_borrow(Clone::clone)
}
pub(super) fn progress(a: Area) -> f32 {
    pressed()
        .filter(|p| p.hit.area == a && matches!(p.hit.action, Action::Transport(_, true)))
        .map_or(0., |p| (p.time.elapsed().as_secs_f32() / 0.8).min(1.))
}
pub unsafe fn cancel_drag() {
    if let Some(p) = PRESS.take() {
        if GetCapture() == p.hwnd {
            ReleaseCapture();
        }
    }
}
unsafe fn logical(h: HWND, view: View, p: POINT) -> (i32, i32) {
    let mut rc = RECT::default();
    GetClientRect(h, &mut rc);
    MAPS.with_borrow(|maps| {
        let a = &maps[view as usize];
        (p.x * a.w / rc.right.max(1), p.y * a.h / rc.bottom.max(1))
    })
}
pub unsafe fn tick_hold() {
    let Some(p) = pressed() else { return };
    let Action::Transport(record, true) = p.hit.action else {
        return;
    };
    let mut point = POINT::default();
    if GetCapture() != p.hwnd
        || GetCursorPos(&mut point) == 0
        || ScreenToClient(p.hwnd, &mut point) == 0
        || GetAsyncKeyState(VK_LBUTTON as i32) >= 0
    {
        cancel_drag();
        return;
    }
    let (x, y) = logical(p.hwnd, View::Panel, point);
    if !p.hit.area.contains(x, y) {
        cancel_drag();
        return;
    }
    if p.time.elapsed() >= Duration::from_millis(800) {
        cancel_drag();
        if frame().is_some_and(|f| matches_stream(&f, record, true)) {
            send_cmd(stream_action(record, true), json!({}));
        }
    }
}
pub unsafe fn input(h: HWND, m: u32, w: usize, l: isize) {
    let view = View::for_window(h);
    if matches!(m, WM_CANCELMODE | WM_CAPTURECHANGED) {
        if pressed().is_some_and(|p| p.hwnd == h) {
            cancel_drag()
        }
        return;
    }
    let mut pt = POINT {
        x: l as i16 as i32,
        y: (l >> 16) as i16 as i32,
    };
    if m == WM_MOUSEWHEEL {
        ScreenToClient(h, &mut pt);
    }
    let (x, y) = logical(h, view, pt);
    let target = || {
        MAPS.with_borrow(|maps| {
            maps[view as usize]
                .hits
                .iter()
                .rev()
                .find(|t| t.area.contains(x, y))
                .cloned()
        })
    };
    match m {
        WM_MOUSEWHEEL => {
            let what = MAPS.with_borrow(|maps| {
                maps[view as usize]
                    .scroll
                    .iter()
                    .find(|t| t.0.contains(x, y))
                    .map(|t| t.1)
            });
            let back = (w >> 16) as i16 > 0;
            if let Some(kind) = what {
                scroll(kind, back)
            } else if view == View::Panel && y > view.size().1 - 100 {
                if let Some(v) = audio::value() {
                    audio::set(v + if back { 0.03 } else { -0.03 })
                }
            }
        }
        WM_RBUTTONDOWN => {
            if let Some(hit) = target() {
                dispatch(view, hit.action, true)
            }
        }
        WM_LBUTTONDOWN => {
            let Some(hit) = target() else { return };
            let mut at = POINT::default();
            GetCursorPos(&mut at);
            let mut rect = RECT::default();
            GetWindowRect(h, &mut rect);
            SetCapture(h);
            PRESS.set(Some(Press {
                hwnd: h,
                hit: hit.clone(),
                time: Instant::now(),
                at,
                rect,
            }));
            if let Action::Slide(kind, start, width) = hit.action {
                slide(&kind, level(x, start, width))
            }
        }
        WM_MOUSEMOVE => {
            let Some(p) = pressed().filter(|p| p.hwnd == h) else {
                motion::animate(h);
                if target().is_some() {
                    SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                }
                return;
            };
            match p.hit.action {
                Action::Move(_) => {
                    let mut cursor = POINT::default();
                    GetCursorPos(&mut cursor);
                    let r = p.rect;
                    let mon = target_monitor_rect();
                    let (ww, hh) = (r.right - r.left, r.bottom - r.top);
                    let nx = (r.left + cursor.x - p.at.x)
                        .clamp(mon.left, (mon.right - ww).max(mon.left));
                    let ny =
                        (r.top + cursor.y - p.at.y).clamp(mon.top, (mon.bottom - hh).max(mon.top));
                    MoveWindow(h, nx, ny, ww, hh, 1);
                }
                Action::Slide(kind, start, width) => slide(&kind, level(x, start, width)),
                Action::Transport(_, true) if !p.hit.area.contains(x, y) => cancel_drag(),
                _ => return,
            }
        }
        WM_LBUTTONUP => {
            let Some(p) = PRESS.take() else { return };
            if GetCapture() == p.hwnd {
                ReleaseCapture();
            }
            if p.hwnd != h {
                return;
            }
            match p.hit.action {
                Action::Move(i) => layout::moved(h, i),
                Action::Slide(kind, start, width) => slide(&kind, level(x, start, width)),
                a if target().is_some_and(|v| v.action == a && v.area == p.hit.area) => {
                    dispatch(view, a, false)
                }
                _ => {}
            }
        }
        _ => return,
    }
    if m != WM_MOUSEMOVE {
        motion::animate(h);
    }
    InvalidateRect(h, null(), 0);
    if h != PANEL.get() {
        InvalidateRect(PANEL.get(), null(), 0);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_end() {
        assert_eq!(advance(0, 3, 2, 2, false), 2);
        assert_eq!(advance(2, 3, 2, 2, true), 0);
        assert_eq!(advance(4, 4, 1, 3, false), 1);
        assert_eq!(advance(2, 0, 1, 4, false), 0);
    }
    #[test]
    fn volume_edges() {
        assert_eq!(level(-20, 64, 100), 0.);
        assert_eq!(level(114, 64, 100), 0.5);
        assert_eq!(level(999, 64, 100), 1.);
    }
    #[test]
    fn explicit_stop_never_starts() {
        assert_eq!(stream_action(false, true), "StopStream");
        assert_eq!(stream_action(true, true), "StopRecord");
        assert!(!matches_stream(&Frame::default(), true, true));
    }
}
