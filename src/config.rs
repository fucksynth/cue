use super::*;
pub(super) fn opt() -> PathBuf {
    env::current_exe()
        .map(|p| p.with_file_name("settings.json"))
        .unwrap_or_else(|_| PathBuf::from("settings.json"))
}
thread_local! {
 static ORIGINAL:RefCell<Option<V>>=const{RefCell::new(None)};
 static DIRTY:Cell<bool>=const{Cell::new(false)};
}
fn hkstr(o: &V, key: &str, def: &str) -> String {
    o["hotkeys"][key].as_str().unwrap_or(def).trim().to_string()
}
pub(super) fn load_cfg() {
    let o = match storage::load(&opt(), true) {
        Ok(v) => {
            ORIGINAL.set(Some(v.clone()));
            v
        }
        Err(_) => {
            toast_warn(
                "проверь settings.json · запись отключена",
                "check settings.json · saving disabled",
            );
            json!({})
        }
    };
    apply_settings(o)
}
pub(super) fn apply_settings(o: V) {
    {
        EN.set(o["en"].as_bool().unwrap_or(false));
        DARK.set(o["dim"].as_i64().unwrap_or(48).clamp(0, 85) as i32);
        MS.set(o["ms"].as_i64().unwrap_or(220).clamp(0, 600) as i32);
        HIDE_CAPTURE.set(o["hide_capture"].as_bool().unwrap_or(true));
        THEME.set(
            o["theme"]
                .as_u64()
                .unwrap_or(0)
                .min(THEMES.len() as u64 - 1) as usize,
        );
        SIDE.set(if o["side"].as_str() == Some("left") {
            1
        } else {
            0
        });
        SCALE.set(ui_scale(&o));
        MONITOR.set(o["monitor"].as_i64().unwrap_or(-1).clamp(-1, 7) as i32);
        AUTOSTART.set(o["autostart"].as_bool().unwrap_or(false));
        UPDATES.store(o["auto_update"].as_bool().unwrap_or(true), Relaxed);
        PREVIEW_FPS.set(match o["preview_fps"].as_i64().unwrap_or(5) {
            0 => 0,
            2 => 2,
            _ => 5,
        });
        AUTO_REC.set(o["auto_rec"].as_bool().unwrap_or(false));
        AUTO_REPLAY.set(o["auto_replay"].as_bool().unwrap_or(false));
        AUTO_REC_STOP.set(o["auto_rec_stop"].as_bool().unwrap_or(false));
        PRESET_ON_SCENE.set(o["presets_on_scene"].as_bool().unwrap_or(false));
        AUTO_SCENE.set(o["auto_scene"].as_bool().unwrap_or(false));
        HK.set(Hotkeys {
            toggle: hkstr(&o, "toggle", "Alt+CapsLock"),
            mute_mic: hkstr(&o, "mute_mic", ""),
            ptt: hkstr(&o, "ptt", ""),
            ptm: hkstr(&o, "ptm", ""),
            solo_mic: hkstr(&o, "solo_mic", ""),
            replay: hkstr(&o, "replay", ""),
            stream: hkstr(&o, "stream", ""),
            record: hkstr(&o, "record", ""),
            next_scene: hkstr(&o, "next_scene", ""),
        });
        PINS.set(
            o["pins"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
        );
        MACROS.set(
            o["macros"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|m| Macro {
                            label: txt(&m["label"]),
                            scene: txt(&m["scene"]),
                            mute: m["mute"].as_bool().unwrap_or(false),
                            steps: m["steps"].as_array().cloned().unwrap_or_default(),
                        })
                        .filter(|m| !m.label.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
        );
        let mut presets: Vec<AudioPreset> = Vec::new();
        if let Some(arr) = o["presets"].as_array() {
            for p in arr.iter().take(3) {
                let inputs = p["inputs"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|i| {
                                let name = txt(&i["name"]);
                                if name.is_empty() {
                                    return None;
                                }
                                Some(PresetInput {
                                    name,
                                    volume: i["volume"].as_f64().unwrap_or(1.0).clamp(0.0, 1.0)
                                        as f32,
                                    mute: i["mute"].as_bool().unwrap_or(false),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                presets.push(AudioPreset {
                    scene: txt(&p["scene"]),
                    inputs,
                });
            }
        }
        while presets.len() < 3 {
            presets.push(AudioPreset::default());
        }
        PRESETS.set(presets);
        SCENE_RULES.set(
            o["scene_rules"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|r| {
                            let exe = txt(&r["exe"]).trim().to_ascii_lowercase();
                            let scene = txt(&r["scene"]);
                            if exe.is_empty() || scene.is_empty() {
                                None
                            } else {
                                Some((exe, scene))
                            }
                        })
                        .take(8)
                        .collect()
                })
                .unwrap_or_default(),
        );
        *CHAT_CFG.lock().unwrap() = ChatCfg {
            twitch: twitch_login(&txt(&o["twitch_channel"])).unwrap_or_default(),
            yt_video: txt(&o["youtube_video"]).trim().to_string(),
            yt_key: txt(&o["youtube_api_key"]).trim().to_string(),
        };
        rebuild_bindings();
        sync_shared_cfg();
    }
}
pub(super) fn sync_shared_cfg() {
    {
        PREVIEW_FPS_SHARED.store(PREVIEW_FPS.get() as usize, Relaxed);
        AUTO_SCENE_SHARED.store(AUTO_SCENE.get(), Relaxed);
        AUTO_REC_SHARED.store(AUTO_REC.get(), Relaxed);
        AUTO_REPLAY_SHARED.store(AUTO_REPLAY.get(), Relaxed);
        AUTO_REC_STOP_SHARED.store(AUTO_REC_STOP.get(), Relaxed);
        EN_SHARED.store(EN.get(), Relaxed);
        *SCENE_AUDIO.lock().unwrap() = if PRESET_ON_SCENE.get() {
            PRESETS.with_borrow(Clone::clone)
        } else {
            vec![]
        };
        *SCENE_RULES_SHARED.lock().unwrap() = SCENE_RULES.with_borrow(Clone::clone);
    }
}
pub(super) fn save_cfg() {
    sync_shared_cfg();
    DIRTY.set(true);
    // SAFETY: the panel owns the debounce timer on the UI thread.
    if unsafe { SetTimer(PANEL.get(), 3, 300, None) } == 0 {
        flush_cfg()
    }
}
pub(super) fn flush_cfg() {
    if !DIRTY.replace(false) {
        return;
    }
    let Some(mut data) = ORIGINAL.with_borrow(Clone::clone) else {
        return;
    };
    data["schema"] = storage::SCHEMA.into();
    if let (Some(a), V::Object(b)) = (data.as_object_mut(), settings_value()) {
        a.extend(b);
    }
    if let Err(e) = storage::store(&opt(), &data) {
        DIRTY.set(true);
        storage::report(&e)
    }
}
pub(super) fn settings_value() -> V {
    {
        let hk = HK.with_borrow(Clone::clone);
        let macros: Vec<V> = MACROS
            .with_borrow(Clone::clone)
            .iter()
            .map(|m| {
                json!({
                    "label": m.label, "scene": m.scene, "mute": m.mute,
                    "steps": m.steps
                })
            })
            .collect();
        let presets: Vec<V> = PRESETS
            .with_borrow(Clone::clone)
            .iter()
            .map(|p| {
                let inputs: Vec<V> = p
                    .inputs
                    .iter()
                    .map(|i| json!({"name": i.name, "volume": i.volume, "mute": i.mute}))
                    .collect();
                json!({"scene": p.scene, "inputs": inputs})
            })
            .collect();
        let rules: Vec<V> = SCENE_RULES
            .with_borrow(Clone::clone)
            .iter()
            .map(|(exe, scene)| json!({"exe": exe, "scene": scene}))
            .collect();
        let chat = CHAT_CFG.lock().unwrap().clone();
        let data = json!({
            "en": EN.get(),
            "ms": MS.get(),
            "dim": DARK.get(),
            "hide_capture": HIDE_CAPTURE.get(),
            "theme": THEME.get(),
            "side": if SIDE.get() == 0 { "right" } else { "left" },
            "scale": SCALE.get(),
            "compact_scale": true,
            "monitor": MONITOR.get(),
            "autostart": AUTOSTART.get(),
            "auto_update": UPDATES.load(Relaxed),
            "preview_fps": PREVIEW_FPS.get(),
            "auto_rec": AUTO_REC.get(),
            "auto_replay": AUTO_REPLAY.get(),
            "auto_rec_stop": AUTO_REC_STOP.get(),
            "presets_on_scene": PRESET_ON_SCENE.get(),
            "auto_scene": AUTO_SCENE.get(),
            "hotkeys": {
                "toggle": hk.toggle, "mute_mic": hk.mute_mic, "ptt": hk.ptt,
                "ptm": hk.ptm, "solo_mic": hk.solo_mic,
                "replay": hk.replay, "stream": hk.stream, "record": hk.record,
                "next_scene": hk.next_scene
            },
            "pins": PINS.with_borrow(Clone::clone),
            "macros": macros,
            "presets": presets,
            "scene_rules": rules,
            "twitch_channel": chat.twitch,
            "youtube_video": chat.yt_video,
            "youtube_api_key": chat.yt_key
        });
        data
    }
}

pub(super) const SCALES: [i32; 5] = [80, 90, 100, 115, 130];
fn ui_scale(v: &V) -> i32 {
    let z = v["scale"].as_i64().unwrap_or(90);
    match z {
        100 if v["compact_scale"] != true => 90,
        80 | 90 | 100 | 115 | 130 => z as i32,
        _ => 90,
    }
}
#[test]
fn compact_scale_migration() {
    assert_eq!(ui_scale(&json!({"scale":100})), 90);
    for z in SCALES {
        assert_eq!(ui_scale(&json!({"scale":z,"compact_scale":true})), z);
    }
    assert_eq!(ui_scale(&json!({"scale":115})), 115);
}
