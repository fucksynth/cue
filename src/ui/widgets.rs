use super::*;
fn title(i: usize) -> &'static str {
    match i {
        0 => Key::Chat.text(),
        1 => Key::Mixer.text(),
        _ => Key::Menu.text(),
    }
}
fn editor(c: &mut Canvas) {
    let edit = layout::editing();
    c.glyph(30, 28, "\u{e8a9}", accent(), 17);
    c.label(52, 28, 139, Key::Layout.text(), FG, 17);
    c.button(
        Area(207, 11, 114, 34),
        if edit {
            Key::Done.text()
        } else {
            Key::Edit.text()
        },
        true,
        Action::Edit,
    );
    if !edit {
        return;
    }
    for (i, card) in layout::cards().iter().enumerate() {
        let y = 76 + i as i32 * 36;
        c.switch(18, y, 204, title(i), card.enabled, Action::Visible(i));
        let a = Area(232, y - 15, 92, 30);
        c.add(a, Action::Pin(i));
        c.center(
            a.0,
            y,
            a.2,
            if card.pin {
                Key::Unpin.text()
            } else {
                Key::Pin.text()
            },
            if card.pin || c.over(a) {
                accent()
            } else {
                GREY
            },
            13,
        )
    }
    c.line(16, 170, 304);
    c.label(18, 191, 218, Key::DragWindowsByTheTitle.text(), GREY, 12);
    let a = Area(242, 176, 82, 30);
    c.add(a, Action::Reset);
    c.center(
        242,
        191,
        82,
        Key::Reset.text(),
        if c.over(a) { FG } else { GREY },
        13,
    );
}
fn chat(c: &mut Canvas) {
    let (lines, count, offset) = {
        let log = CHAT.lock().unwrap_or_else(|e| e.into_inner());
        let n = log.len();
        let offset = CHAT_OFFSET.get().min(n.saturating_sub(5));
        let end = n - offset;
        (log[end.saturating_sub(5)..end].to_vec(), n, offset)
    };
    let (name, status) = channel_info();
    let yt = CHAT_CFG
        .lock()
        .is_ok_and(|cfg| !cfg.yt_video.is_empty() && !cfg.yt_key.is_empty());
    if channel::typing() || (name.is_empty() && !yt) {
        return channel::form(c, &name);
    }
    if lines.is_empty() {
        c.glyph(168, 160, "\u{e8bd}", accent(), 26);
        let label = match status {
            TwitchStatus::Connecting if !name.is_empty() => Key::Joining,
            TwitchStatus::Retry if !name.is_empty() => Key::Retrying,
            _ => Key::NoMessagesYet,
        };
        if status == TwitchStatus::Joined && !name.is_empty() {
            c.center(14, 193, 308, Key::ConnectedChat.text(), FG, 16);
            c.center(14, 214, 308, label.text(), GREY, 13);
        } else {
            c.center(14, 202, 308, label.text(), FG, 16);
        }
        c.button(
            Area(78, 230, 180, 36),
            Key::ChannelName.text(),
            false,
            Action::Channel,
        );
        return;
    }
    c.map.scroll.push((Area(0, 51, 336, 308), Scroll::Chat));
    for (idx, l) in lines.iter().enumerate() {
        let y = 72 + idx as i32 * 55;
        let (role, col) = if l.role & ROLE_BROADCASTER != 0 {
            (Key::Host.text(), accent())
        } else if l.role & ROLE_MOD != 0 {
            (Key::Mod.text(), GREEN)
        } else if l.role & ROLE_VIP != 0 {
            ("vip", 0xe7a2fc)
        } else {
            ("", GREY)
        };
        c.label(
            18,
            y,
            170,
            &l.name,
            if l.color == 0 { accent() } else { l.color },
            14,
        );
        c.right(190, y, 128, &format!("{}  {}", role, l.src), col, 12);
        c.label(18, y + 21, 302, &l.text, FG, 14)
    }
    if offset > 0 {
        c.button(
            Area(16, 325, 304, 28),
            Key::BackToLatest.text(),
            true,
            Action::Latest,
        )
    } else if count > 5 {
        c.center(16, 338, 304, Key::ScrollUpForHistory.text(), MUTED, 12)
    }
}
fn mixer(c: &mut Canvas, f: Option<&Frame>) {
    let Some(f) = f else {
        c.center(16, 155, 304, Key::NoObsConnection.text(), GREY, 14);
        return;
    };
    let channels = std::iter::once(&f.mic)
        .chain(&f.other)
        .filter(|i| !i.name.is_empty())
        .collect::<Vec<_>>();
    let n = channels.len();
    let start = AUDIO_OFFSET.get().min(n.saturating_sub(4));
    if n == 0 {
        c.center(16, 155, 304, Key::NoAudioSources.text(), GREY, 14)
    }
    if n > 4 {
        c.right(
            133,
            26,
            108,
            &format!("{}–{} / {}", start + 1, start + 4, n),
            GREY,
            12,
        )
    }
    c.map.scroll.push((Area(0, 52, 336, 208), Scroll::Detached));
    for (i, ch) in channels.into_iter().skip(start).take(4).enumerate() {
        panel::channel(c, 83 + i as i32 * 48, ch, ch.name == f.mic.name)
    }
}
pub(super) fn draw(c: &mut Canvas, v: View, f: Option<&Frame>) {
    if v == View::Editor {
        return editor(c);
    }
    let i = (v == View::Mixer) as usize;
    c.add(
        Area(0, 0, if i == 0 { 209 } else { 245 }, 50),
        Action::Move(i),
    );
    c.glyph(
        29,
        26,
        if i == 0 { "\u{e8bd}" } else { "\u{e9e9}" },
        accent(),
        16,
    );
    if i == 0 {
        let (name, status) = channel_info();
        if name.is_empty() {
            c.label(51, 26, 148, title(0), FG, 17)
        } else {
            c.label(51, 26, 139, &format!("@{name}"), FG, 15);
            c.fill(
                Area(195, 23, 7, 7),
                match status {
                    TwitchStatus::Joined => GREEN,
                    TwitchStatus::Retry => RED,
                    _ => GREY,
                },
                4,
            )
        }
        if channel::typing() {
            c.icon(227, 26, "\u{e73e}", accent(), Action::SubmitChannel)
        } else {
            c.icon(227, 26, "\u{e70f}", GREY, Action::Channel)
        }
    } else {
        c.label(51, 26, 85, title(i), FG, 17);
    }
    c.icon(
        268,
        26,
        "\u{e718}",
        if layout::cards()[i].pin {
            accent()
        } else {
            GREY
        },
        Action::Pin(i),
    );
    c.icon(307, 26, "\u{e711}", GREY, Action::Visible(i));
    c.line(16, 51, 304);
    if i == 0 {
        chat(c)
    } else {
        mixer(c, f)
    }
}
