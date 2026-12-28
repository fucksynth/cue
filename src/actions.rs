use super::*;
pub(super) fn send_cmd(name: &'static str, args: V) {
    if snapshot().is_none() {
        toast_warn("нет связи с OBS", "no OBS connection");
        return;
    }
    let res = {
        let g = TX.lock().unwrap();
        match g.as_ref() {
            Some(tx) => tx.try_send((name, args)),
            None => return,
        }
    };
    match res {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => toast_warn("очередь OBS заполнена", "OBS queue full"),
        Err(TrySendError::Disconnected(_)) => toast_warn("нет связи с obs", "no obs connection"),
    }
}
unsafe fn toggle_mic_hk() {
    let Some(f) = frame() else {
        toast_warn("нет связи с obs", "no obs connection");
        return;
    };
    if f.mic.name.is_empty() {
        toast_warn("нет микрофона", "no microphone");
        return;
    }
    send_cmd("ToggleInputMute", json!({"inputName": f.mic.name}));
}
pub(super) unsafe fn ptt(on: bool) {
    PTT_HELD.set(on);
    if !on {
        MIC_SUPPRESS.set(Some(Instant::now() + Duration::from_millis(700)));
    }
    let Some(f) = frame() else { return };
    if f.mic.name.is_empty() {
        if on {
            toast_warn("нет микрофона", "no microphone");
        }
        return;
    }
    send_cmd(
        "SetInputMute",
        json!({"inputName": f.mic.name, "inputMuted": !on}),
    );
}
pub(super) unsafe fn ptm(on: bool) {
    PTM_HELD.set(on);
    if !on {
        MIC_SUPPRESS.set(Some(Instant::now() + Duration::from_millis(700)));
    }
    let Some(f) = frame() else { return };
    if f.mic.name.is_empty() {
        if on {
            toast_warn("нет микрофона", "no microphone");
        }
        return;
    }
    send_cmd(
        "SetInputMute",
        json!({"inputName": f.mic.name, "inputMuted": on}),
    );
}
thread_local! {static SOLO:RefCell<Option<Vec<(String,bool)>>>=const{RefCell::new(None)};}
unsafe fn solo_mic_action() {
    let Some(f) = frame() else {
        toast_warn("нет связи с obs", "no obs connection");
        return;
    };
    if let Some(old) = SOLO.take() {
        for (name, mute) in old {
            send_cmd("SetInputMute", json!({"inputName":name,"inputMuted":mute}));
        }
        toast("звук восстановлен", "mix restored");
        return;
    }
    if f.mic.name.is_empty() {
        toast_warn("нет микрофона", "no microphone");
        return;
    }
    let mut prev = Vec::new();
    for input in std::iter::once(&f.mic).chain(&f.other) {
        let mute = input.name != f.mic.name;
        if input.mute != mute {
            prev.push((input.name.clone(), input.mute));
            send_cmd(
                "SetInputMute",
                json!({"inputName":input.name,"inputMuted":mute}),
            );
        }
    }
    SOLO.set(Some(prev));
    toast("соло микрофона", "mic solo");
}
pub(super) unsafe fn replay_action() {
    let Some(f) = frame() else {
        toast_warn("нет связи с obs", "no obs connection");
        return;
    };
    if f.replay {
        send_cmd("SaveReplayBuffer", json!({}));
    } else {
        send_cmd("StartReplayBuffer", json!({}));
    }
}
unsafe fn next_scene_action() {
    let Some(f) = frame() else {
        toast_warn("нет связи с obs", "no obs connection");
        return;
    };
    if f.names.is_empty() {
        return;
    }
    let cur = f.names.iter().position(|n| n == &f.cur).unwrap_or(0);
    let next = f.names[(cur + 1) % f.names.len()].clone();
    send_cmd("SetCurrentProgramScene", json!({"sceneName": next}));
}
pub(super) unsafe fn do_action(id: i32) {
    match id {
        10 => toggle(),
        11 => toggle_mic_hk(),
        12 => ptt(true),
        13 => ptm(true),
        14 => solo_mic_action(),
        15 => replay_action(),
        16 => send_cmd("ToggleStream", json!({})),
        17 => send_cmd("ToggleRecord", json!({})),
        18 => next_scene_action(),
        19 => ptt(false),
        20 => ptm(false),
        _ => {}
    }
}
pub(super) fn apply_preset(p: &AudioPreset) {
    for i in &p.inputs {
        send_cmd(
            "SetInputMute",
            json!({"inputName": i.name, "inputMuted": i.mute}),
        );
        send_cmd(
            "SetInputVolume",
            json!({"inputName": i.name, "inputVolumeMul": i.volume}),
        );
    }
}
pub(super) unsafe fn save_preset(i: usize) {
    let Some(f) = frame() else {
        toast_warn("нет связи с obs", "no obs connection");
        return;
    };
    let mut inputs = Vec::new();
    if !f.mic.name.is_empty() {
        inputs.push(PresetInput {
            name: f.mic.name.clone(),
            volume: f.mic.volume,
            mute: f.mic.mute,
        });
    }
    for o in &f.other {
        inputs.push(PresetInput {
            name: o.name.clone(),
            volume: o.volume,
            mute: o.mute,
        });
    }
    if inputs.is_empty() {
        toast_warn("нет источников звука", "no audio sources");
        return;
    }
    PRESETS.with_borrow_mut(|p| {
        p[i] = AudioPreset {
            scene: f.cur,
            inputs,
        }
    });
    save_cfg();
    toast("пресет сохранён", "preset saved");
}
pub(super) unsafe fn apply_preset_slot(i: usize) {
    let p = PRESETS.with_borrow(Clone::clone)[i].clone();
    if p.inputs.is_empty() {
        toast_warn("пресет пуст", "preset is empty");
        return;
    }
    apply_preset(&p);
    toast("пресет применён", "preset applied");
}
pub(super) unsafe fn run_macro(m: &Macro) {
    if !m.scene.is_empty() {
        send_cmd("SetCurrentProgramScene", json!({"sceneName": m.scene}));
    }
    if m.mute {
        if let Some(f) = frame() {
            if !f.mic.name.is_empty() {
                send_cmd(
                    "SetInputMute",
                    json!({"inputName": f.mic.name, "inputMuted": true}),
                );
            }
        }
    }
    for st in &m.steps {
        if let Some(scene) = st["scene"].as_str().filter(|s| !s.is_empty()) {
            send_cmd("SetCurrentProgramScene", json!({"sceneName": scene}));
        } else if let Some(src) = st["mute"].as_str().filter(|s| !s.is_empty()) {
            let muted = st["muted"].as_bool().unwrap_or(true);
            send_cmd(
                "SetInputMute",
                json!({"inputName": src, "inputMuted": muted}),
            );
        } else if let Some(src) = st["volume"].as_str().filter(|s| !s.is_empty()) {
            if let Some(v) = st["value"].as_f64() {
                send_cmd(
                    "SetInputVolume",
                    json!({"inputName": src, "inputVolumeMul": v.clamp(0.0, 1.0)}),
                );
            }
        } else if let Some(flt) = st["filter"].as_str().filter(|s| !s.is_empty()) {
            if let Some(src) = st["source"].as_str().filter(|s| !s.is_empty()) {
                let on = st["enabled"].as_bool().unwrap_or(true);
                send_cmd(
                    "SetSourceFilterEnabled",
                    json!({"sourceName": src, "filterName": flt, "filterEnabled": on}),
                );
            }
        } else if let Some(act) = st["action"].as_str() {
            let cmd: Option<&'static str> = match act {
                "ToggleStream" => Some("ToggleStream"),
                "ToggleRecord" => Some("ToggleRecord"),
                "ToggleRecordPause" => Some("ToggleRecordPause"),
                "SaveReplayBuffer" => Some("SaveReplayBuffer"),
                "StartReplayBuffer" => Some("StartReplayBuffer"),
                "StopReplayBuffer" => Some("StopReplayBuffer"),
                _ => None,
            };
            if let Some(c) = cmd {
                send_cmd(c, json!({}));
            }
        }
    }
}
pub(super) unsafe fn add_scene_rule() {
    let Some(exe) = foreground_exe() else {
        toast_warn("нет активного окна", "no foreground window");
        return;
    };
    let Some(f) = frame() else {
        toast_warn("нет связи с obs", "no obs connection");
        return;
    };
    if f.cur.is_empty() {
        return;
    }
    if SCENE_RULES
        .with_borrow(Clone::clone)
        .iter()
        .any(|(e, _)| *e == exe)
    {
        toast("правило уже есть", "rule already exists");
        return;
    }
    if SCENE_RULES.with_borrow(Clone::clone).len() >= 8 {
        toast_warn("слишком много правил", "too many rules");
        return;
    }
    SCENE_RULES.with_borrow_mut(|r| r.push((exe, f.cur.clone())));
    save_cfg();
    toast("правило добавлено", "rule added");
}
pub(super) unsafe fn cycle_obs_profile() {
    let Some(f) = frame() else {
        toast_warn("нет связи с obs", "no obs connection");
        return;
    };
    if f.profiles.is_empty() {
        toast_warn("профили obs недоступны", "obs profiles unavailable");
        return;
    }
    let cur = f.profiles.iter().position(|p| p == &f.profile).unwrap_or(0);
    let next = f.profiles[(cur + 1) % f.profiles.len()].clone();
    send_cmd("SetCurrentProfile", json!({"profileName": next}));
}
pub(super) unsafe fn cycle_obs_collection() {
    let Some(f) = frame() else {
        toast_warn("нет связи с obs", "no obs connection");
        return;
    };
    if f.collections.is_empty() {
        toast_warn("коллекции сцен недоступны", "scene collections unavailable");
        return;
    }
    let cur = f
        .collections
        .iter()
        .position(|p| p == &f.collection)
        .unwrap_or(0);
    let next = f.collections[(cur + 1) % f.collections.len()].clone();
    send_cmd(
        "SetCurrentSceneCollection",
        json!({"sceneCollectionName": next}),
    );
}
