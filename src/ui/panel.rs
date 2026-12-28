use super::*;
pub const OFFLINE: i32 = 320;
fn transport_y() -> i32 {
    if PREVIEW_FPS.get() == 0 {
        60
    } else {
        272
    }
}
fn row_count(f: &Frame) -> usize {
    (f.other.len() + 1).min(4)
}
fn mixer_y() -> i32 {
    transport_y() + if has_macros() { 190 } else { 150 }
}
pub fn height(f: &Frame) -> i32 {
    mixer_y() + 122 + row_count(f) as i32 * 46
}

fn header(c: &mut Canvas, f: Option<&Frame>) {
    let edit = layout::editing();
    let (s, col) = match f {
        _ if edit => (Key::DragToMove.text(), accent()),
        None => (Key::Offline.text(), MUTED),
        Some(f) if f.live && f.mic.mute && !f.mic.name.is_empty() => {
            (Key::LiveMicMuted.text(), WARN)
        }
        Some(f) if f.live => (Key::Live.text(), RED),
        Some(f) if f.rec_paused => (Key::Paused.text(), WARN),
        Some(f) if f.rec => (Key::Recording.text(), RED),
        Some(_) => (Key::ObsConnected.text(), GREEN),
    };
    if edit {
        c.add(Area(0, 0, 245, 52), Action::Move(2));
    }
    if !ICON.get().is_null() {
        unsafe {
            DrawIconEx(c.dc, 18, 16, ICON.get(), 26, 26, 0, null_mut(), DI_NORMAL);
        }
    }
    c.label(49, 28, 52, "cue.", FG, 21);
    c.fill(Area(105, 26, 7, 7), col, 4);
    if let Some(frame) = f
        .filter(|f| !edit && (f.live || f.rec) && !(f.live && f.mic.mute && !f.mic.name.is_empty()))
    {
        c.label(
            120,
            29,
            119,
            &format!(
                "{}   {}",
                if frame.live {
                    Key::LiveAlt.text()
                } else if frame.rec_paused {
                    Key::PausedAlt.text()
                } else {
                    Key::Rec.text()
                },
                fmt_dur(if frame.live {
                    frame.live_ms
                } else {
                    frame.rec_ms
                })
            ),
            col,
            13,
        );
    } else {
        c.label(120, 29, 126, s, if col == GREEN { GREY } else { col }, 12);
    }
    c.icon(
        262,
        29,
        "\u{e718}",
        if layout::menu_pinned() {
            accent()
        } else {
            GREY
        },
        Action::Pin(2),
    );
    c.icon(
        299,
        29,
        "\u{e8a9}",
        if edit { accent() } else { GREY },
        Action::Edit,
    );
    c.icon(336, 29, "\u{e713}", GREY, Action::Settings);
    c.icon(373, 29, "\u{e711}", GREY, Action::Close);
}
fn offline(c: &mut Canvas) {
    let err = *CONN_ERR.lock().unwrap_or_else(|e| e.into_inner());
    let (ru, en) = conn_err_text(err);
    c.fill(Area(20, 62, 360, 144), SUB, 12);
    c.glyph(49, 90, "\u{e7f4}", accent(), 19);
    c.label(70, 90, 286, tr(ru, en), FG, 17);
    let (ru, en) = match err {
        Some(ConnErr::NotRunning) => (
            "открой OBS, чтобы увидеть сцены и звук",
            "open OBS to see scenes and audio",
        ),
        Some(ConnErr::Auth) => (
            "проверь пароль WebSocket в OBS",
            "check the WebSocket password in OBS",
        ),
        Some(ConnErr::Disabled | ConnErr::NoConfig) => (
            "включи WebSocket в меню «сервис» в OBS",
            "enable WebSocket in OBS under tools",
        ),
        _ => (
            "cue. подключится автоматически",
            "cue. will reconnect automatically",
        ),
    };
    c.label(38, 122, 324, tr(ru, en), GREY, 14);
    if err == Some(ConnErr::NotRunning) {
        c.button(
            Area(38, 150, 152, 36),
            Key::LaunchObs.text(),
            true,
            Action::Launch,
        );
    } else {
        c.button(
            Area(38, 150, 152, 36),
            Key::Settings.text(),
            false,
            Action::Settings,
        );
    }
    app_volume(c, 234);
}
fn preview(c: &Canvas, f: &Frame) {
    let dc = c.dc;
    if let Some(pixels) = preview::latest(&f.cur) {
        // SAFETY: the source is exactly 336x189 top-down BGRA with no row padding.
        unsafe {
            let mut b = BITMAPINFO::default();
            b.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            b.bmiHeader.biWidth = 336;
            b.bmiHeader.biHeight = -189;
            b.bmiHeader.biPlanes = 1;
            b.bmiHeader.biBitCount = 32;
            let clip = CreateRoundRectRgn(40, 116, 761, 521, 40, 40);
            SelectClipRgn(dc, clip);
            StretchDIBits(
                dc,
                20,
                58,
                360,
                202,
                0,
                0,
                336,
                189,
                pixels.as_ptr().cast(),
                &b,
                0,
                SRCCOPY,
            );
            SelectClipRgn(dc, null_mut());
            DeleteObject(clip);
        }
    } else {
        c.fill(Area(20, 58, 360, 202), 0x11100f, 10);
        c.glyph(200, 143, "\u{e7f4}", MUTED, 24);
        c.center(34, 176, 332, Key::NoFrameFromObs.text(), GREY, 13);
    }
    if f.live && f.rec {
        c.fill(Area(32, 70, 112, 26), BG, 6);
        c.glyph(
            46,
            83,
            if f.rec_paused { "\u{e769}" } else { "\u{e7c8}" },
            if f.rec_paused { WARN } else { RED },
            13,
        );
        c.label(63, 83, 77, &fmt_dur(f.rec_ms), FG, 14);
    }
}
fn transport(c: &mut Canvas, f: &Frame) {
    let y = transport_y();
    let record = if f.rec { 78 } else { 122 };
    for (a, g, s, on, act) in [
        (
            Area(20, y, 122, 40),
            "\u{e704}",
            if f.live {
                Key::EndStream.text()
            } else {
                Key::GoLive.text()
            },
            f.live,
            Action::Transport(false, f.live),
        ),
        (
            Area(150, y, record, 40),
            if f.rec { "\u{e71a}" } else { "\u{e7c8}" },
            if f.rec {
                Key::Stop.text()
            } else {
                Key::Record.text()
            },
            f.rec,
            Action::Transport(true, f.rec),
        ),
        (
            Area(280, y, 100, 40),
            "\u{e8c6}",
            if f.replay {
                Key::Clip.text()
            } else {
                Key::Buffer.text()
            },
            false,
            Action::Replay(f.replay),
        ),
    ] {
        let hover = c.add(a, act);
        let tone = if on { RED } else { FG };
        c.fill(
            a,
            blend(if on { 0x2a233e } else { BAR }, HOVER, c.hover(a)),
            9,
        );
        c.glyph(a.0 + 20, y + 20, g, if on { RED } else { GREY }, 15);
        c.center(a.0 + 31, y + 20, a.2 - 39, s, tone, 14);
        if on {
            let held = input::progress(a);
            if held > 0. {
                c.fill(
                    Area(a.0 + 6, y + 35, ((a.2 - 12) as f32 * held) as i32, 3),
                    RED,
                    1,
                );
            }
            if hover {
                c.center(20, c.map.h - 21, 360, Key::HoldFor08STo.text(), WARN, 13);
            }
        }
    }
    if f.rec {
        let a = Area(234, y, 38, 40);
        c.add(a, Action::Pause(f.rec_paused));
        c.fill(a, blend(BAR, HOVER, c.hover(a)), 9);
        c.glyph(
            253,
            y + 20,
            if f.rec_paused { "\u{e768}" } else { "\u{e769}" },
            if f.rec_paused { WARN } else { FG },
            15,
        );
    }
}
fn scenes(c: &mut Canvas, f: &Frame) {
    let y = transport_y() + 66;
    let scenes = scene_list(f);
    let start = INDEX.get().min(scenes.len().saturating_sub(1) / 2 * 2);
    c.label(20, y, 160, Key::Scenes.text(), FG, 16);
    c.pager(380, y, start, scenes.len(), 2, Scroll::Scenes);
    c.map
        .scroll
        .push((Area(20, y - 16, 360, 76), Scroll::Scenes));
    if scenes.is_empty() {
        c.label(20, y + 39, 360, Key::NoScenesInObs.text(), GREY, 14)
    }
    for (i, n) in scenes.iter().skip(start).take(2).enumerate() {
        let x = 20 + i as i32 * 184;
        let a = Area(x, y + 20, if scenes.len() == 1 { 360 } else { 176 }, 38);
        let active = n == &f.cur;
        let pin = PINS.with_borrow(|p| p.contains(n));
        c.add(a, Action::Scene(n.clone()));
        c.fill(
            a,
            blend(
                if active { accent_bg() } else { SUB },
                HOVER,
                c.hover(a) * 0.7,
            ),
            8,
        );
        let col = if active { accent() } else { GREY };
        c.glyph(
            x + 19,
            y + 39,
            if pin {
                "\u{e718}"
            } else if active {
                "\u{e73e}"
            } else {
                "\u{e7f4}"
            },
            col,
            14,
        );
        c.label(
            x + 36,
            y + 39,
            a.2 - 46,
            n,
            if active { accent() } else { FG },
            14,
        );
    }
    MACROS.with_borrow(|ms| {
        let n = ms.len().min(3) as i32;
        for (i, m) in ms.iter().take(3).enumerate() {
            let w = 368 / n;
            c.button(
                Area(20 + i as i32 * w, y + 65, w - 8, 32),
                &m.label,
                false,
                Action::Macro(i),
            )
        }
    });
}
pub(super) fn channel(c: &mut Canvas, y: i32, i: &InputInfo, mic: bool) {
    let w = c.map.w;
    let a = Area(18, y - 17, 34, 34);
    let color = if i.mute { RED } else { FG };
    c.add(a, Action::Mute(i.name.clone()));
    c.fill(
        a,
        blend(if i.mute { 0x2a233e } else { BAR }, HOVER, c.hover(a)),
        17,
    );
    c.glyph(
        35,
        y,
        if i.mute {
            "\u{e74f}"
        } else if mic {
            "\u{e720}"
        } else {
            "\u{e767}"
        },
        color,
        16,
    );
    c.label(
        64,
        y - 9,
        w - 152,
        &i.name,
        if i.mute { GREY } else { FG },
        14,
    );
    let kind = Slider::Gain(i.name.clone());
    let displayed = input::display(&kind, i.volume);
    let val = if i.mute {
        Key::Muted.text().into()
    } else {
        format!("{:.0}%", displayed * 100.)
    };
    c.right(w - 80, y - 9, 60, &val, if i.mute { RED } else { GREY }, 12);
    c.track(64, y + 10, w - 204, i.volume, kind, i.mute);
    let meter = Meter::new(y, i);
    meter.draw(c.dc, w);
    c.map.meters.push(meter);
}

pub(super) struct Meter {
    pub(super) y: i32,
    name: String,
    muted: bool,
    lit: i32,
}
impl Meter {
    fn new(y: i32, input: &InputInfo) -> Self {
        let mut meter = Self {
            y,
            name: input.name.clone(),
            muted: input.mute,
            lit: 0,
        };
        meter.changed();
        meter
    }
    pub(super) fn changed(&mut self) -> bool {
        let value = if self.muted {
            0.
        } else {
            METERS
                .lock()
                .ok()
                .and_then(|m| m.get(&self.name).map(|&(v, t)| decay(v, t)))
                .unwrap_or(0.)
        };
        let lit = (value * 24.).round().clamp(0., 24.) as i32;
        let changed = lit != self.lit;
        self.lit = lit;
        changed
    }
    pub(super) fn draw(&self, dc: HDC, w: i32) {
        // SAFETY: the paint pass owns this memory DC and has set its logical extent.
        unsafe {
            rect(dc, w - 115, self.y + 5, 98, 10, BG, 0);
            for j in 0..24 {
                let col = if j >= self.lit {
                    LINE
                } else if j >= 22 {
                    RED
                } else if j >= 18 {
                    WARN
                } else {
                    GREEN
                };
                rect(dc, w - 114 + j * 4, self.y + 6, 2, 8, col, 2);
            }
        }
    }
}
fn app_volume(c: &mut Canvas, y: i32) {
    c.glyph(34, y, "\u{e767}", GREY, 16);
    if let Some(v) = audio::value() {
        c.label(56, y, 232, Key::AppVolume.text(), FG, 14);
        c.right(300, y, 80, &format!("{:.0}%", v * 100.), GREY, 13);
        c.track(24, y + 22, 352, v, Slider::App, false)
    } else {
        c.label(56, y, 310, Key::NoAudioFromThisApp.text(), GREY, 14);
    }
}
pub(super) fn draw(c: &mut Canvas, frame: Option<&Frame>) {
    header(c, frame);
    let h = c.map.h;
    let msg = toast_text();
    let hint = pretty_chord(&hk_get(0));
    let on_stop = frame.is_some_and(|f| {
        (f.live && c.over(Area(20, transport_y(), 122, 40)))
            || (f.rec && c.over(Area(150, transport_y(), 78, 40)))
    });
    let hover = if c.over(Area(246, 13, 32, 32)) {
        Some(if layout::menu_pinned() {
            Key::UnpinMenu.text()
        } else {
            Key::PinMenuAboveOtherWindows.text()
        })
    } else if c.over(Area(283, 13, 32, 32)) {
        Some(Key::EditLayout.text())
    } else if c.over(Area(320, 13, 32, 32)) {
        Some(Key::Settings.text())
    } else if let Some(f) = frame {
        if c.over(Area(234, transport_y(), 38, 40)) && f.rec {
            Some(if f.rec_paused {
                Key::ResumeRecording.text()
            } else {
                Key::PauseRecording.text()
            })
        } else if c.over(Area(280, transport_y(), 100, 40)) {
            Some(if f.replay {
                Key::SaveClip.text()
            } else {
                Key::StartReplayBuffer.text()
            })
        } else if c.over(Area(20, transport_y() + 86, 360, 38)) && !f.names.is_empty() {
            Some(Key::RightClickToPinOrUnpin.text())
        } else {
            None
        }
    } else {
        None
    };
    if !on_stop {
        if let Some((s, warn)) = msg {
            c.center(16, h - 21, 368, &s, if warn { WARN } else { accent() }, 13)
        } else if let Some(tip) = hover {
            c.center(16, h - 21, 368, tip, accent(), 13)
        } else {
            if let Some(f) = frame {
                let status = if f.live {
                    format!("{} kbps  ·  {:.0} fps", f.kbps, f.fps)
                } else {
                    format!("{:.0} fps  ·  {:.1}% cpu", f.fps, f.cpu)
                };
                c.label(20, h - 21, 190, &status, GREY, 12);
            } else {
                c.label(20, h - 21, 180, Key::ShowOrHide.text(), MUTED, 13)
            }
            c.right(206, h - 21, 174, &hint, GREY, 12)
        }
    }
    let Some(f) = frame else {
        offline(c);
        return;
    };
    if PREVIEW_FPS.get() > 0 {
        preview(c, f)
    }
    transport(c, f);
    scenes(c, f);
    let y = mixer_y();
    c.label(20, y, 175, Key::Mixer.text(), FG, 16);
    let n = f.other.len();
    let start = MIX.get().min(n.saturating_sub(3));
    if n > 3 {
        c.right(
            185,
            y,
            123,
            &format!("{}–{} / {}", start + 1, start + 3, n),
            GREY,
            12,
        );
        c.icon(330, y, "\u{e70e}", GREY, Action::Page(Scroll::Mix, true));
        c.icon(364, y, "\u{e70d}", GREY, Action::Page(Scroll::Mix, false));
    }
    c.map.scroll.push((
        Area(18, y - 16, 364, row_count(f) as i32 * 46 + 32),
        Scroll::Mix,
    ));
    if f.mic.name.is_empty() {
        c.label(20, y + 43, 325, Key::NoMicrophone.text(), GREY, 14)
    } else {
        channel(c, y + 43, &f.mic, true);
    }
    for (idx, input) in f.other.iter().skip(start).take(3).enumerate() {
        channel(c, y + 89 + idx as i32 * 46, input, false);
    }
    c.line(20, h - 94, 360);
    app_volume(c, h - 70);
}
