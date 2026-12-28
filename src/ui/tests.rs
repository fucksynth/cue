//! Render from local fixtures only. No settings, screen contents, hotkeys or sockets.
use super::*;
fn fixture() -> Frame {
    let ch = |name: &str, gain, mute| InputInfo {
        name: name.to_string(),
        volume: gain,
        mute,
    };
    let names = vec![
        "studio".to_owned(),
        "desktop".to_owned(),
        "camera".to_owned(),
    ];
    Frame {
        mic: ch("microphone", 0.78, false),
        other: vec![
            ch("desktop audio", 0.56, false),
            ch("music", 0.31, true),
            ch("discord", 0.48, false),
        ],
        cur: names[0].clone(),
        names,
        live: true,
        live_ms: 745_200,
        rec: true,
        rec_ms: 324_000,
        replay: true,
        profile: "stream".into(),
        collection: "main".into(),
        kbps: 5850,
        fps: 60.,
        cpu: 2.1,
        render_lag: 2.4,
        filters: ["noise gate", "compressor", "limiter"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| FilterInfo {
                name: name.into(),
                enabled: i != 1,
            })
            .collect(),
        items: [
            "game", "camera", "browser", "alerts", "chat", "desktop", "monitor",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, name)| SceneItemInfo {
            id: i as i64,
            name: name.into(),
            enabled: i % 3 != 2,
        })
        .collect(),
        ..Default::default()
    }
}
fn validate(map: &Map) {
    for (i, h) in map.hits.iter().enumerate() {
        let Area(x, y, w, b) = h.area;
        assert!(
            x >= 0 && y >= 0 && x + w <= map.w && y + b <= map.h,
            "{h:?}"
        );
        for other in &map.hits[i + 1..] {
            let Area(l, t, a, c) = other.area;
            assert!(
                x + w <= l || x >= l + a || y + b <= t || y >= t + c,
                "overlap {h:?} / {other:?}"
            );
        }
    }
}
unsafe fn surface(view: View, name: &str) {
    let (w, h) = view.size();
    let ref_dc = GetDC(null_mut());
    let dc = buffer(ref_dc, view as usize, w * 2, h * 2).unwrap();
    ReleaseDC(null_mut(), ref_dc);
    let map = draw(dc, view, (w, h), (-1, -1));
    validate(&map);
    if let Some(dir) = env::var_os("CUE_RENDER_DIR") {
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = 40;
        info.bmiHeader.biWidth = w * 2;
        info.bmiHeader.biHeight = -h * 2;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut pixels = vec![0u8; (w * h * 16) as usize];
        let bitmap = GetCurrentObject(dc, OBJ_BITMAP as u32);
        let placeholder = CreateCompatibleBitmap(dc, 1, 1);
        SelectObject(dc, placeholder);
        let lines = GetDIBits(
            dc,
            bitmap,
            0,
            (h * 2) as u32,
            pixels.as_mut_ptr().cast(),
            &mut info,
            0,
        );
        SelectObject(dc, bitmap);
        DeleteObject(placeholder);
        assert_eq!(lines, h * 2);
        for p in pixels.chunks_exact_mut(4) {
            p.swap(0, 2);
            p[3] = 255;
        }
        let img = image::RgbaImage::from_raw(w as u32 * 2, h as u32 * 2, pixels).unwrap();
        let img = image::imageops::resize(
            &img,
            w as u32,
            h as u32,
            image::imageops::FilterType::Triangle,
        );
        let path = PathBuf::from(dir);
        fs::create_dir_all(&path).unwrap();
        img.save(path.join(format!("{name}-{}.png", tr("ru", "en"))))
            .unwrap();
    }
}
#[test]
fn surfaces_and_targets() {
    unsafe {
        ICON.set(LoadImageW(
            GetModuleHandleW(null()),
            1usize as *const u16,
            IMAGE_ICON,
            32,
            32,
            LR_SHARED,
        ));
        assert!(!ICON.get().is_null());
        for en in [false, true] {
            apply_settings(
                json!({"en":en,"dim":90,"ms":-1,"auto_rec":true,"presets_on_scene":true,"hotkeys":{"mute_mic":"Ctrl+M","replay":"Alt+F9"},"presets":[{"scene":"studio","inputs":[{"name":"microphone","volume":0.74}]}]}),
            );
            assert_eq!(DARK.get(), 85);
            assert_eq!(MS.get(), 0);
            DARK.set(48);
            MS.set(0);
            assert_eq!(settings_value()["presets"][0]["scene"], "studio");
            *FRAME.lock().unwrap() = None;
            *CONN_ERR.lock().unwrap() = Some(ConnErr::NotRunning);
            surface(View::Panel, "offline");
            let mut f = fixture();
            for i in std::iter::once(&f.mic).chain(&f.other) {
                METERS
                    .lock()
                    .unwrap()
                    .insert(i.name.clone(), (i.volume as f64, Instant::now()));
            }
            *FRAME.lock().unwrap() = Some(f.clone().into());
            PREVIEW_FPS.set(0);
            surface(View::Panel, "screen");
            PREVIEW_FPS.set(5);
            for (i, name) in ["view", "obs", "stream", "keys"].iter().enumerate() {
                SET_PAGE.set(i as i32);
                surface(View::Settings, name)
            }
            surface(View::Chat, "chat");
            surface(View::Mixer, "mixer");
            layout::test_edit(true);
            surface(View::Editor, "editor");
            surface(View::Panel, "move");
            layout::test_edit(false);
            f.live = false;
            f.rec = false;
            f.other.push(f.mic.clone());
            f.filters.extend(f.filters.clone());
            *FRAME.lock().unwrap() = Some(f.into());
            SCENE_RULES.set(vec![("app".into(), "studio".into()); 8]);
            SET_PAGE.set(2);
            surface(View::Settings, "rules");
            SET_PAGE.set(1);
            surface(View::Settings, "filters");
            surface(View::Panel, "preview");
            *FRAME.lock().unwrap() = None;
        }
    }
}

// Run separately from the fixture tests. No desktop window or OBS commands.
#[test]
#[ignore = "live Twitch worker, read only"]
fn twitch_status_in_chat_view() {
    let channel = env::var("CUE_TEST_CHANNEL").unwrap_or_else(|_| "twitch".into());
    let name = twitch_login(&channel).unwrap();
    CHAT_CFG.lock().unwrap().twitch = name.clone();
    thread::spawn(worker_twitch);
    layout::test_chat_visible(true);
    let start = Instant::now();
    while channel_info().1 != TwitchStatus::Joined && start.elapsed() < Duration::from_secs(14) {
        thread::sleep(Duration::from_millis(75));
    }
    let status = channel_info();
    layout::test_chat_visible(false);
    assert_eq!(status, (name, TwitchStatus::Joined));
    // Only render the empty connected view, never persist viewer messages.
    CHAT.lock().unwrap().clear();
    EN.set(true);
    unsafe {
        surface(View::Chat, "connected");
    }
    eprintln!("view connected after {} ms", start.elapsed().as_millis());
}
