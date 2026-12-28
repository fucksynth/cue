use super::*;
const L: i32 = 24;
const W: i32 = 464;
fn heading(c: &Canvas, y: i32, s: &str) {
    c.label(L, y, W, s, FG, 17)
}
fn note(c: &Canvas, y: i32, s: &str) {
    c.label(L, y, W, s, GREY, 13)
}
fn choices(c: &mut Canvas, y: i32, title: &str, items: &[&str], active: i32, setting: Setting) {
    c.label(L, y, 202, title, FG, 14);
    let x = 236;
    let w = 252;
    c.fill(Area(x, y - 17, w, 34), SUB, 9);
    let count = items.len() as i32;
    for (i, s) in items.iter().enumerate() {
        let i = i as i32;
        let a = Area(
            x + i * w / count,
            y - 17,
            (i + 1) * w / count - i * w / count,
            34,
        );
        c.add(a, Action::Set(setting, i));
        let k = ease(c.dc, a.0, y, if i == active { 1. } else { 0. });
        c.fill(
            Area(a.0 + 3, y - 14, a.2 - 6, 28),
            blend(blend(SUB, BAR, c.hover(a)), HOVER, k),
            7,
        );
        c.center(
            a.0 + 2,
            y,
            a.2 - 4,
            s,
            if i == active { FG } else { GREY },
            13,
        )
    }
}
fn looks(c: &mut Canvas) {
    heading(c, 142, Key::Panel.text());
    choices(
        c,
        182,
        Key::Language.text(),
        &["русский", "english"],
        EN.get() as i32,
        Setting::Lang,
    );
    c.label(L, 226, 194, Key::AccentColor.text(), FG, 14);
    for (i, t) in THEMES.iter().enumerate() {
        let x = 267 + i as i32 * 63;
        let a = Area(x - 22, 207, 44, 38);
        let hover = c.add(a, Action::Set(Setting::Theme, i as i32));
        let selected = i == THEME.get();
        if selected || hover {
            c.fill(
                Area(x - 15, 211, 30, 30),
                if selected { t.2 } else { HOVER },
                15,
            );
            c.fill(Area(x - 13, 213, 26, 26), BG, 13)
        }
        c.fill(Area(x - 10, 216, 20, 20), t.2, 10);
        if selected {
            c.glyph(x, 226, "\u{e73e}", BG, 13)
        }
    }
    let count = DISPLAY_COUNT.load(Relaxed).clamp(1, 8);
    if count <= 4 {
        choices(
            c,
            270,
            Key::Monitor.text(),
            &[Key::Auto.text(), "1", "2", "3", "4"][..count + 1],
            MONITOR.get() + 1,
            Setting::Monitor,
        );
    } else {
        c.label(L, 270, 190, Key::Monitor.text(), FG, 14);
        let num = MONITOR.get() + 1;
        let label = if num == 0 {
            Key::Auto.text().into()
        } else {
            num.to_string()
        };
        c.button(
            Area(236, 253, 252, 34),
            &label,
            false,
            Action::Set(Setting::Monitor, (num + 1) % (count as i32 + 1)),
        )
    }
    choices(
        c,
        314,
        Key::PanelSide.text(),
        &[Key::Left.text(), Key::Right.text()],
        1 - SIDE.get(),
        Setting::Side,
    );
    choices(
        c,
        358,
        Key::Scale.text(),
        &["80%", "90%", "100%", "115%", "130%"],
        SCALES.iter().position(|z| *z == SCALE.get()).unwrap_or(1) as i32,
        Setting::Scale,
    );
    c.line(L, 392, W);
    heading(c, 420, Key::BackgroundAndPreview.text());
    for (y, title, v, limit, unit, slider) in [
        (460, Key::Dimming.text(), DARK.get(), 85, "%", Slider::Dim),
        (
            502,
            Key::Fade.text(),
            MS.get(),
            600,
            Key::Ms.text(),
            Slider::Fade,
        ),
    ] {
        c.label(L, y, 186, title, FG, 14);
        c.track(242, y, 166, v as f32 / limit as f32, slider, false);
        c.right(418, y, 70, &format!("{v}{unit}"), GREY, 14);
    }
    choices(
        c,
        544,
        Key::PreviewRate.text(),
        &[Key::Off.text(), "2 fps", "5 fps"],
        match PREVIEW_FPS.get() {
            0 => 0,
            2 => 1,
            _ => 2,
        },
        Setting::Rate,
    );
    c.line(L, 578, W);
    for (i, (s, on, setting)) in [
        (
            Key::HideFromCapture.text(),
            HIDE_CAPTURE.get(),
            Setting::Capture,
        ),
        (
            Key::StartWithWindows.text(),
            AUTOSTART.get(),
            Setting::Startup,
        ),
        (
            Key::AutomaticUpdates.text(),
            UPDATES.load(Relaxed),
            Setting::Updates,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        c.switch(L, 608 + i as i32 * 42, W, s, on, Action::Set(setting, 0));
    }
}
fn obs(c: &mut Canvas, f: &Frame, connected: bool) {
    heading(c, 142, Key::AudioPresets.text());
    note(c, 168, Key::SaveVolumeAndMuteSettingsFor.text());
    PRESETS.with_borrow(|ps| {
        for (i, p) in ps.iter().take(3).enumerate() {
            let y = 209 + i as i32 * 46;
            let used = !p.inputs.is_empty();
            c.fill(Area(L, y - 14, 28, 28), SUB, 7);
            c.center(L, y, 28, &(i + 1).to_string(), GREY, 13);
            c.label(
                64,
                y,
                190,
                if !used {
                    Key::Empty.text()
                } else if p.scene.is_empty() {
                    Key::Audio.text()
                } else {
                    &p.scene
                },
                if used { FG } else { GREY },
                14,
            );
            if connected {
                if used {
                    c.button(
                        Area(264, y - 16, 106, 32),
                        Key::Replace.text(),
                        false,
                        Action::Save(i),
                    );
                }
                c.button(
                    Area(378, y - 16, 110, 32),
                    if used {
                        Key::Apply.text()
                    } else {
                        Key::Save.text()
                    },
                    used,
                    if used {
                        Action::Apply(i)
                    } else {
                        Action::Save(i)
                    },
                );
            }
        }
    });
    c.line(L, 334, W);
    heading(c, 364, Key::MicFilters.text());
    let pos = page(c, 364, 4, f.filters.len(), Scroll::Filters, &FILTER_OFFSET);
    if f.filters.is_empty() {
        note(
            c,
            405,
            if connected {
                Key::AddFiltersToTheMicIn.text()
            } else {
                Key::ConnectObsToSeeFilters.text()
            },
        )
    }
    for (i, fl) in f.filters.iter().skip(pos).take(4).enumerate() {
        c.switch(
            L,
            405 + i as i32 * 37,
            W,
            &fl.name,
            fl.enabled,
            Action::Filter(f.mic.name.clone(), fl.name.clone(), !fl.enabled),
        );
    }
    c.line(L, 550, W);
    heading(c, 580, Key::ProfileAndScenes.text());
    for (i, (name, value, choices)) in [
        (Key::Profile.text(), &f.profile, &f.profiles),
        (Key::SceneCollection.text(), &f.collection, &f.collections),
    ]
    .into_iter()
    .enumerate()
    {
        let y = 620 + i as i32 * 42;
        c.label(L, y, 170, name, FG, 14);
        if !value.is_empty() && choices.len() > 1 {
            let area = Area(212, y - 17, 276, 34);
            c.add(area, Action::Cycle(i));
            c.fill(area, blend(BAR, HOVER, c.hover(area)), 8);
            c.label(224, y, 218, value, FG, 14);
            c.glyph(467, y, "\u{e76c}", GREY, 13)
        } else {
            c.right(
                204,
                y,
                284,
                if value.is_empty() { "—" } else { value },
                GREY,
                14,
            );
        }
    }
    if f.profiles.len() > 1 || f.collections.len() > 1 {
        note(c, 701, Key::ClickANameToSwitchTo.text())
    }
}
fn page(
    c: &mut Canvas,
    y: i32,
    limit: usize,
    n: usize,
    what: Scroll,
    offset: &'static std::thread::LocalKey<Cell<usize>>,
) -> usize {
    let start = offset.get().min(n.saturating_sub(1) / limit * limit);
    c.pager(488, y, start, n, limit, what);
    start
}
fn live(c: &mut Canvas, f: &Frame, connected: bool) {
    heading(c, 142, Key::Automation.text());
    for (i, (name, on)) in [
        (Key::RecordWhenTheStreamStarts.text(), AUTO_REC.get()),
        (
            Key::StartReplayBufferWithTheStream.text(),
            AUTO_REPLAY.get(),
        ),
        (
            Key::StopRecordingWhenTheStreamEnds.text(),
            AUTO_REC_STOP.get(),
        ),
        (
            Key::LoadAudioPresetsWithScenes.text(),
            PRESET_ON_SCENE.get(),
        ),
        (Key::SwitchScenesByActiveWindow.text(), AUTO_SCENE.get()),
    ]
    .into_iter()
    .enumerate()
    {
        c.switch(
            L,
            181 + i as i32 * 38,
            W,
            name,
            on,
            Action::Set(Setting::Auto, i as i32),
        )
    }
    c.line(L, 362, W);
    heading(c, 390, Key::SceneSources.text());
    let pos = page(c, 390, 6, f.items.len(), Scroll::Sources, &SOURCE_OFFSET);
    if f.items.is_empty() {
        note(
            c,
            433,
            if connected {
                Key::ThisSceneHasNoSources.text()
            } else {
                Key::SourcesAppearWhenObsConnects.text()
            },
        )
    }
    for (i, it) in f.items.iter().skip(pos).take(6).enumerate() {
        let a = Area(L + (i % 2) as i32 * 236, 414 + (i / 2) as i32 * 38, 228, 32);
        c.add(a, Action::Source(f.cur.clone(), it.id, !it.enabled));
        c.fill(a, blend(SUB, HOVER, c.hover(a)), 8);
        c.glyph(
            a.0 + 18,
            a.1 + 16,
            if it.enabled { "\u{e7b3}" } else { "\u{ed1a}" },
            if it.enabled { accent() } else { GREY },
            14,
        );
        c.label(
            a.0 + 35,
            a.1 + 16,
            184,
            &it.name,
            if it.enabled { FG } else { GREY },
            13,
        );
    }
    c.line(L, 538, W);
    heading(c, 566, Key::WindowRules.text());
    let rules = SCENE_RULES.with_borrow(Clone::clone);
    let pos = page(c, 566, 3, rules.len(), Scroll::Rules, &RULE_OFFSET);
    if connected {
        c.button(
            Area(214, 550, 116, 32),
            Key::Add.text(),
            false,
            Action::AddRule,
        )
    }
    if rules.is_empty() {
        note(c, 608, Key::LinkTheActiveWindowToThe.text())
    }
    for (i, (exe, scene)) in rules.iter().skip(pos).take(3).enumerate() {
        let y = 603 + i as i32 * 33;
        c.label(L, y, 198, exe, FG, 13);
        c.glyph(232, y, "\u{e72a}", GREY, 13);
        c.label(256, y, 184, scene, GREY, 13);
        c.icon(470, y, "\u{e711}", GREY, Action::RemoveRule(i + pos));
    }
    if connected {
        note(
            c,
            700,
            &format!(
                "{:.1}% cpu    ·    {:.0} fps    ·    {:.1} {}    ·    {} {}",
                f.cpu,
                f.fps,
                f.render_lag,
                Key::MsAlt.text(),
                Key::Dropped.text(),
                f.skipped
            ),
        )
    }
}
fn keys(c: &mut Canvas) {
    for (i, title) in [
        Key::Controls.text(),
        Key::Audio.text(),
        Key::StreamAndScenes.text(),
    ]
    .into_iter()
    .enumerate()
    {
        heading(c, [142, 232, 458][i], title)
    }
    let order = [0, 1, 2, 3, 4, 5, 6, 7, 8];
    let icons = [
        "\u{e8a7}", "\u{e720}", "\u{e767}", "\u{e74f}", "\u{e7f6}", "\u{e8c6}", "\u{e704}",
        "\u{e7c8}", "\u{e76c}",
    ];
    for (row, i) in order.into_iter().enumerate() {
        let y = [181, 271, 313, 355, 397, 497, 539, 581, 623][row];
        let bind = BIND_TARGET.get() == i as i32;
        let key = hk_get(i as i32);
        let name = hk_rows()[i][EN.get() as usize];
        c.glyph(37, y, icons[i], if bind { accent() } else { GREY }, 16);
        c.label(66, y, 198, name, FG, 14);
        let a = Area(266, y - 17, 222, 34);
        let hover = c.add(a, Action::Bind(i as i32));
        if bind || hover || !key.is_empty() {
            c.fill(
                a,
                if bind {
                    accent_bg()
                } else if hover {
                    HOVER
                } else {
                    SUB
                },
                8,
            );
            let s = if bind {
                Key::PressKeys.text().into()
            } else if key.is_empty() {
                Key::Assign.text().into()
            } else {
                pretty_chord(&key)
            };
            c.center(272, y, 210, &s, if bind { accent() } else { FG }, 14)
        } else {
            c.right(280, y, 196, Key::AssignAlt.text(), MUTED, 13)
        }
    }
    for y in [208, 432, 658] {
        c.line(L, y, W)
    }
    note(c, 690, Key::RightClickToClearAShortcut.text());
}
pub(super) fn draw(c: &mut Canvas, frame: Option<&Frame>) {
    c.label(L, 34, 296, Key::Settings.text(), FG, 23);
    c.right(
        328,
        34,
        114,
        concat!("cue.  ", env!("CARGO_PKG_VERSION")),
        MUTED,
        13,
    );
    c.icon(474, 34, "\u{e711}", GREY, Action::Close);
    c.line(L, 109, W);
    for (i, (g, s)) in [
        ("\u{e790}", Key::Looks.text()),
        ("\u{e9e9}", "OBS"),
        ("\u{e704}", Key::LiveAlt.text()),
        ("\u{e765}", Key::Keys.text()),
    ]
    .into_iter()
    .enumerate()
    {
        let x = L + i as i32 * 116;
        let a = Area(x, 64, 116, 44);
        let active = SET_PAGE.get() == i as i32;
        c.add(a, Action::Tab(i as i32));
        let hover = c.hover(a);
        let col = blend(
            blend(GREY, FG, hover),
            accent(),
            ease(c.dc, x, 85, if active { 1. } else { 0. }),
        );
        c.fill(Area(x + 2, 66, 112, 38), blend(BG, SUB, hover), 8);
        c.glyph(x + 19, 85, g, col, 16);
        c.label(x + 36, 85, 80, s, col, 14);
    }
    let pos = ease(c.dc, L, 108, SET_PAGE.get() as f32);
    c.fill(
        Area(L + 4 + (116. * pos).round() as i32, 108, 108, 3),
        accent(),
        1,
    );
    let blank = Frame::default();
    let f = frame.unwrap_or(&blank);
    match SET_PAGE.get() {
        0 => looks(c),
        1 => obs(c, f, frame.is_some()),
        2 => live(c, f, frame.is_some()),
        _ => keys(c),
    }
}
