use super::*;
fn sha(s: &str) -> String {
    B.encode(Sha256::digest(s.as_bytes()))
}
pub(super) fn txt(v: &V) -> String {
    v.as_str().unwrap_or("").into()
}
fn obs_config() -> PathBuf {
    PathBuf::from(env::var_os("APPDATA").unwrap_or_default())
        .join("obs-studio/plugin_config/obs-websocket/config.json")
}
pub(super) enum CallErr {
    Closed,
    Rejected,
}
fn is_timeout(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(io) if io.kind() == std::io::ErrorKind::WouldBlock || io.kind() == std::io::ErrorKind::TimedOut)
}
fn next_json(ws: &mut Sock) -> Result<V, tungstenite::Error> {
    loop {
        match ws.read() {
            Ok(Message::Text(t)) => {
                if let Ok(v) = serde_json::from_str(&t.to_string()) {
                    return Ok(v);
                }
            }
            Ok(Message::Binary(_)) => {}
            Ok(Message::Ping(p)) => {
                let _ = ws.send(Message::Pong(p));
                let _ = ws.flush();
            }
            Ok(Message::Pong(_)) | Ok(Message::Frame(_)) => {}
            Ok(Message::Close(_)) => return Err(tungstenite::Error::ConnectionClosed),
            Err(e) => return Err(e),
        }
    }
}
fn wait_op(ws: &mut Sock, want: i64, timeout: Duration) -> Option<V> {
    let deadline = Instant::now() + timeout;
    loop {
        if Instant::now() > deadline {
            return None;
        }
        match next_json(ws) {
            Ok(v) => {
                if v["op"].as_i64() == Some(want) {
                    return Some(v);
                }
            }
            Err(e) if is_timeout(&e) => continue,
            Err(_) => return None,
        }
    }
}
pub(super) fn connect(mask: u32) -> Result<Sock, ConnErr> {
    let cfg = fs::read_to_string(obs_config()).map_err(|_| ConnErr::NoConfig)?;
    let cfg: V =
        serde_json::from_str(cfg.trim_start_matches('\u{feff}')).map_err(|_| ConnErr::NoConfig)?;
    if cfg["server_enabled"].as_bool() == Some(false) {
        return Err(ConnErr::Disabled);
    }
    let port = cfg["server_port"].as_u64().unwrap_or(4455).clamp(1, 65535) as u16;
    let pw = txt(&cfg["server_password"]);
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_millis(500))
        .map_err(|_| ConnErr::NotRunning)?;
    tcp.set_read_timeout(Some(Duration::from_millis(250)))
        .map_err(|_| ConnErr::Protocol)?;
    tcp.set_write_timeout(Some(Duration::from_millis(1000)))
        .map_err(|_| ConnErr::Protocol)?;
    tcp.set_nodelay(true).map_err(|_| ConnErr::Protocol)?;
    let mut ws = tungstenite::client(format!("ws://127.0.0.1:{port}"), tcp)
        .map_err(|_| ConnErr::Protocol)?
        .0;
    let hello = wait_op(&mut ws, 0, Duration::from_secs(3)).ok_or(ConnErr::Protocol)?;
    let auth = hello["d"]["authentication"].as_object();
    let mut d = json!({"rpcVersion": 1, "eventSubscriptions": mask});
    if let Some(a) = auth {
        let salt = a.get("salt").and_then(|v| v.as_str()).unwrap_or("");
        let challenge = a.get("challenge").and_then(|v| v.as_str()).unwrap_or("");
        let secret = sha(&format!("{}{}", sha(&format!("{pw}{salt}")), challenge));
        d["authentication"] = json!(secret);
    }
    ws.send(Message::Text(json!({"op": 1, "d": d}).to_string().into()))
        .map_err(|_| ConnErr::Auth)?;
    if wait_op(&mut ws, 2, Duration::from_secs(3)).is_none() {
        return Err(ConnErr::Auth);
    }
    Ok(ws)
}
pub(super) fn call(ws: &mut Sock, id: &mut u64, name: &str, args: V) -> Result<V, CallErr> {
    *id += 1;
    let rid = id.to_string();
    let msg = json!({"op": 6, "d": {"requestId": rid, "requestType": name, "requestData": args}});
    ws.send(Message::Text(msg.to_string().into()))
        .map_err(|_| CallErr::Closed)?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if Instant::now() > deadline {
            return Err(CallErr::Closed);
        }
        match next_json(ws) {
            Ok(v) => {
                if v["op"].as_i64() == Some(7) && v["d"]["requestId"].as_str() == Some(rid.as_str())
                {
                    let st = &v["d"]["requestStatus"];
                    if st["result"].as_bool() == Some(true) {
                        return Ok(v["d"]["responseData"].clone());
                    }
                    return Err(CallErr::Rejected);
                }
            }
            Err(e) if is_timeout(&e) => continue,
            Err(_) => return Err(CallErr::Closed),
        }
    }
}
pub(super) fn notify_tip() {
    unsafe {
        let window = NOTIFY_WINDOW.load(Relaxed);
        if !window.is_null() {
            let _ = PostMessageW(window, WM_TIP, 0, 0);
        }
    }
}
fn command_done(name: &str, ok: bool) {
    if ok {
        match name {
            "SaveReplayBuffer" => toast("клип сохранён", "clip saved"),
            "StartReplayBuffer" => toast("буфер клипов включён", "replay buffer on"),
            "SetCurrentProfile" => toast("профиль переключён", "profile switched"),
            "SetCurrentSceneCollection" => {
                toast("коллекция сцен переключена", "scene collection switched")
            }
            _ => {}
        }
    } else {
        match name {
            "SaveReplayBuffer" => toast_warn("не удалось сохранить клип", "couldn't save clip"),
            "StartReplayBuffer" => {
                toast_warn("буфер клипов недоступен", "replay buffer unavailable")
            }
            "SetCurrentProfile" => {
                toast_warn("не удалось сменить профиль", "couldn't switch profile")
            }
            "SetCurrentSceneCollection" => {
                toast_warn("не удалось сменить коллекцию", "couldn't switch collection")
            }
            _ => toast_warn("obs не принял команду", "obs rejected the command"),
        }
    }
}
fn handle_command(ws: &mut Sock, id: &mut u64, name: &'static str, args: V) -> Result<(), CallErr> {
    match call(ws, id, name, args) {
        Ok(_) => {
            command_done(name, true);
            Ok(())
        }
        Err(CallErr::Rejected) => {
            command_done(name, false);
            Ok(())
        }
        Err(CallErr::Closed) => Err(CallErr::Closed),
    }
}
fn drain_commands(ws: &mut Sock, id: &mut u64, rx: &Receiver<Cmd>) -> Result<(), CallErr> {
    let mut vols: Vec<(String, f32)> = Vec::new();
    while let Ok((name, args)) = rx.try_recv() {
        if name == "SetInputVolume" {
            let n = txt(&args["inputName"]);
            let v = args["inputVolumeMul"].as_f64().unwrap_or(0.0) as f32;
            if let Some(e) = vols.iter_mut().find(|e| e.0 == n) {
                e.1 = v;
            } else {
                vols.push((n, v));
            }
        } else {
            handle_command(ws, id, name, args)?;
        }
    }
    for (n, v) in vols {
        handle_command(
            ws,
            id,
            "SetInputVolume",
            json!({"inputName": n, "inputVolumeMul": v}),
        )?;
    }
    Ok(())
}

struct PollCtx {
    prev_bytes: Option<(u64, Instant)>,
    last_kbps: f32,
    next_profiles: Instant,
    next_stats: Instant,
    next_items: Instant,
}
fn poll_state(
    ws: &mut Sock,
    id: &mut u64,
    f: &mut Frame,
    ctx: &mut PollCtx,
) -> Result<(), CallErr> {
    macro_rules! opt {
        ($e:expr) => {
            match $e {
                Ok(v) => v,
                Err(CallErr::Closed) => return Err(CallErr::Closed),
                Err(CallErr::Rejected) => V::Null,
            }
        };
    }
    let scenes = call(ws, id, "GetSceneList", json!({}))?;
    if scenes["currentProgramSceneName"].as_str() != Some(&f.cur) {
        ctx.next_items = Instant::now();
    }
    f.cur = txt(&scenes["currentProgramSceneName"]);
    f.names = scenes["scenes"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|s| txt(&s["sceneName"]))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let inputs = opt!(call(ws, id, "GetInputList", json!({})));
    f.other.clear();
    f.mic = InputInfo {
        name: String::new(),
        mute: false,
        volume: 1.0,
    };
    if let Some(arr) = inputs["inputs"].as_array() {
        for item in arr {
            let n = txt(&item["inputName"]);
            let kind = txt(&item["inputKind"]);
            if n.is_empty() || kind.contains("image_source") || kind.starts_with("text_") {
                continue;
            }
            let arg = json!({"inputName": n});
            let vol = match call(ws, id, "GetInputVolume", arg.clone()) {
                Ok(v) => v,
                Err(CallErr::Closed) => return Err(CallErr::Closed),
                Err(CallErr::Rejected) => continue,
            };
            let Some(mul) = vol["inputVolumeMul"].as_f64() else {
                continue;
            };
            let mutev = opt!(call(ws, id, "GetInputMute", arg));
            let Some(m) = mutev["inputMuted"].as_bool() else {
                continue;
            };
            let info = InputInfo {
                name: n,
                mute: m,
                volume: mul.clamp(0.0, 1.0) as f32,
            };
            if kind == "wasapi_input_capture" && f.mic.name.is_empty() {
                f.mic = info;
            } else {
                f.other.push(info);
            }
        }
    }

    let st = call(ws, id, "GetStreamStatus", json!({}))?;
    f.live = st["outputActive"].as_bool().unwrap_or(false);
    if f.live {
        f.live_ms = st["outputDuration"].as_u64().unwrap_or(0);
        let bytes = st["outputBytes"].as_u64().unwrap_or(0);
        let now = Instant::now();
        if let Some((b0, t0)) = ctx.prev_bytes {
            let dt = now.duration_since(t0).as_secs_f64();
            if dt > 0.05 {
                let inst = bytes.saturating_sub(b0) as f64 * 8.0 / 1000.0 / dt;
                if inst.is_finite() && inst >= 0.0 {
                    ctx.last_kbps = ctx.last_kbps * 0.6 + inst as f32 * 0.4;
                }
            }
        }
        ctx.prev_bytes = Some((bytes, now));
        f.kbps = ctx.last_kbps.round() as u32;
        f.skipped = st["outputSkippedFrames"].as_u64().unwrap_or(0);
        f.total = st["outputTotalFrames"].as_u64().unwrap_or(0);
    } else {
        f.live_ms = 0;
        f.kbps = 0;
        f.skipped = 0;
        f.total = 0;
        ctx.prev_bytes = None;
        ctx.last_kbps = 0.0;
    }

    let rec = call(ws, id, "GetRecordStatus", json!({}))?;
    f.rec = rec["outputActive"].as_bool().unwrap_or(false);
    f.rec_paused = f.rec && rec["outputPaused"].as_bool().unwrap_or(false);
    f.rec_ms = if f.rec {
        rec["outputDuration"].as_u64().unwrap_or(0)
    } else {
        0
    };
    let rep = opt!(call(ws, id, "GetReplayBufferStatus", json!({})));
    f.replay = rep["outputActive"].as_bool().unwrap_or(false);

    if Instant::now() >= ctx.next_profiles {
        let p = opt!(call(ws, id, "GetProfileList", json!({})));
        if let Some(a) = p["profiles"].as_array() {
            f.profiles = a
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect();
        }
        f.profile = txt(&p["currentProfileName"]);
        let sc = opt!(call(ws, id, "GetSceneCollectionList", json!({})));
        if let Some(a) = sc["sceneCollections"].as_array() {
            f.collections = a
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect();
        }
        f.collection = txt(&sc["currentSceneCollectionName"]);
        ctx.next_profiles = Instant::now() + Duration::from_millis(2500);
    }

    let now = Instant::now();
    if now >= ctx.next_stats {
        f.filters.clear();
        if !f.mic.name.is_empty() {
            let fl = opt!(call(
                ws,
                id,
                "GetSourceFilterList",
                json!({"sourceName": f.mic.name})
            ));
            if let Some(a) = fl["filters"].as_array() {
                for x in a.iter().take(128) {
                    let name = txt(&x["filterName"]);
                    if !name.is_empty() {
                        f.filters.push(FilterInfo {
                            name,
                            enabled: x["filterEnabled"].as_bool().unwrap_or(false),
                        });
                    }
                }
            }
        }
        let st = opt!(call(ws, id, "GetStats", json!({})));
        f.cpu = st["cpuUsage"].as_f64().unwrap_or(0.0) as f32;
        f.fps = st["activeFps"].as_f64().unwrap_or(0.0) as f32;
        f.render_lag = st["averageFrameRenderTime"].as_f64().unwrap_or(0.0) as f32;
        f.render_skipped = st["renderSkippedFrames"].as_u64().unwrap_or(0);
        ctx.next_stats = now + Duration::from_millis(1000);
    }
    if now >= ctx.next_items {
        f.items.clear();
        if !f.cur.is_empty() {
            let il = opt!(call(
                ws,
                id,
                "GetSceneItemList",
                json!({"sceneName": f.cur})
            ));
            if let Some(a) = il["sceneItems"].as_array() {
                for x in a {
                    let name = txt(&x["sourceName"]);
                    if name.is_empty() {
                        continue;
                    }
                    f.items.push(SceneItemInfo {
                        id: x["sceneItemId"].as_i64().unwrap_or(0),
                        name,
                        enabled: x["sceneItemEnabled"].as_bool().unwrap_or(false),
                    });
                    if f.items.len() >= 128 {
                        break;
                    }
                }
            }
        }
        ctx.next_items = now + Duration::from_millis(800);
    }

    Ok(())
}

pub(super) fn foreground_exe() -> Option<String> {
    unsafe {
        let h = GetForegroundWindow();
        if h.is_null() {
            return None;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(h, &raw mut pid);
        if pid == 0 || pid == GetCurrentProcessId() {
            return None;
        }
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return None;
        }
        let mut buf = [0u16; 520];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut n);
        CloseHandle(p);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        let base = path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if base.is_empty() || base == "cue.exe" {
            None
        } else {
            Some(base)
        }
    }
}

#[derive(Default)]
struct Automation {
    // Match on focus changes only. A manual scene change stays in effect
    // until the user actually switches applications or edits the rule.
    matched: Option<(String, String)>,
    previous: Option<(bool, bool, String)>,
}
impl Automation {
    fn scene(&mut self, rule: Option<(String, String)>, active: &str) -> Option<String> {
        if self.matched == rule {
            return None;
        }
        self.matched = rule.clone();
        rule.map(|(_, scene)| scene).filter(|s| s != active)
    }
    fn apply(&mut self, f: &Frame, ws: &mut Sock, id: &mut u64) -> Result<(), CallErr> {
        let rule = if AUTO_SCENE_SHARED.load(Relaxed) {
            foreground_exe().and_then(|exe| {
                SCENE_RULES_SHARED
                    .lock()
                    .ok()?
                    .iter()
                    .find(|(e, _)| *e == exe)
                    .cloned()
            })
        } else {
            None
        };
        if let Some(next) = self.scene(rule, &f.cur).filter(|s| f.names.contains(s)) {
            handle_command(ws, id, "SetCurrentProgramScene", json!({"sceneName":next}))?;
        }
        let Some((live, record, scene)) = self.previous.replace((f.live, f.rec, f.cur.clone()))
        else {
            return Ok(());
        };
        if !OPEN.load(Relaxed) {
            if live != f.live {
                if f.live {
                    toast("эфир начался", "stream started")
                } else {
                    toast("эфир остановлен", "stream stopped")
                }
            }
            if record != f.rec {
                if f.rec {
                    toast("запись пошла", "recording started")
                } else {
                    toast("запись остановлена", "recording stopped")
                }
            }
        }
        if !live && f.live {
            if AUTO_REC_SHARED.load(Relaxed) && !f.rec {
                handle_command(ws, id, "StartRecord", json!({}))?;
            }
            if AUTO_REPLAY_SHARED.load(Relaxed) && !f.replay {
                handle_command(ws, id, "StartReplayBuffer", json!({}))?;
            }
        }
        if live && !f.live && AUTO_REC_STOP_SHARED.load(Relaxed) && f.rec {
            handle_command(ws, id, "StopRecord", json!({}))?;
        }
        if scene != f.cur && !f.cur.is_empty() {
            let preset = SCENE_AUDIO.lock().ok().and_then(|list| {
                list.iter()
                    .find(|p| p.scene == f.cur && !p.inputs.is_empty())
                    .cloned()
            });
            if let Some(p) = preset {
                apply_preset(&p);
            }
        }
        Ok(())
    }
}
fn control_session(ws: &mut Sock, rx: &Receiver<Cmd>) {
    let mut id = 0;
    let mut state = Frame::default();
    let mut ctx = PollCtx {
        prev_bytes: None,
        last_kbps: 0.,
        next_profiles: Instant::now(),
        next_stats: Instant::now(),
        next_items: Instant::now(),
    };
    let mut automations = Automation::default();
    let mut last_key = None;
    loop {
        if drain_commands(ws, &mut id, rx).is_err()
            || poll_state(ws, &mut id, &mut state, &mut ctx).is_err()
        {
            break;
        }
        let first = FRAME
            .lock()
            .unwrap()
            .replace(std::sync::Arc::new(state.clone()))
            .is_none();
        if first {
            notify_workers();
        }
        if automations.apply(&state, ws, &mut id).is_err() {
            break;
        }
        let key = (state.live, state.rec, state.replay);
        if last_key != Some(key) {
            last_key = Some(key);
            notify_tip()
        }
        let interval = if OPEN.load(Relaxed) || layout::mixer_active() {
            155
        } else {
            1000
        };
        match rx.recv_timeout(Duration::from_millis(interval)) {
            Ok((name, args)) => {
                if handle_command(ws, &mut id, name, args).is_err() {
                    break;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}
pub(super) fn worker_control(rx: Receiver<Cmd>, launch: bool) {
    let mut backoff = 300u64;
    let mut first = launch;
    loop {
        match connect(0) {
            Ok(mut ws) => {
                *CONN_ERR.lock().unwrap() = None;
                backoff = 300;
                first = false;
                control_session(&mut ws, &rx);
                *FRAME.lock().unwrap() = None;
                *CONN_ERR.lock().unwrap() = None;
                while rx.try_recv().is_ok() {}
                toast_warn("связь с obs потеряна", "lost obs connection");
                notify_tip();
                thread::sleep(Duration::from_millis(250));
            }
            Err(e) => {
                *CONN_ERR.lock().unwrap() = Some(e);
                *FRAME.lock().unwrap() = None;
                notify_tip();
                if first {
                    first = false;
                    if e == ConnErr::NotRunning {
                        thread::spawn(launch_obs_once);
                    }
                }
                let mut dropped = false;
                while rx.try_recv().is_ok() {
                    dropped = true;
                }
                if dropped {
                    toast_warn("нет связи с obs", "no obs connection");
                }
                thread::sleep(Duration::from_millis(backoff));
                backoff = (backoff * 2).min(5000);
            }
        }
    }
}
fn launch_obs_once() {
    use std::os::windows::process::CommandExt;
    let active = std::process::Command::new("tasklist.exe")
        .args(["/FI", "IMAGENAME eq obs64.exe", "/NH"])
        .creation_flags(0x08000000)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("obs64.exe"))
        .unwrap_or(true);
    if !active {
        spawn_obs();
    }
}
fn spawn_obs() {
    use std::os::windows::process::CommandExt;
    let dir =
        PathBuf::from(env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into()))
            .join(r"obs-studio\bin\64bit");
    let result = std::process::Command::new(dir.join("obs64.exe"))
        .current_dir(&dir)
        .arg("--minimize-to-tray")
        .creation_flags(0x08000000)
        .spawn();
    if result.is_err() {
        toast_warn("открой OBS вручную", "open OBS manually");
    } else {
        toast("запускаю OBS", "starting OBS");
    }
}
pub(super) fn launch_obs_now() {
    thread::spawn(launch_obs_once);
}
fn meter_session() {
    let Ok(mut ws) = connect(1 << 16) else {
        return;
    };
    while layout::mixer_active() {
        match next_json(&mut ws) {
            Ok(msg) => {
                let Some(list) = msg["d"]["eventData"]["inputs"].as_array() else {
                    continue;
                };
                let mut map = METERS.lock().unwrap();
                for i in list {
                    let n = txt(&i["inputName"]);
                    let Some(levels) = i["inputLevelsMul"].as_array() else {
                        continue;
                    };
                    let peak = levels
                        .iter()
                        .map(|x| {
                            x[1].as_f64()
                                .unwrap_or_default()
                                .max(x[0].as_f64().unwrap_or_default())
                        })
                        .fold(0., f64::max);
                    let v = (1. + peak.max(0.001).log10() / 3.).clamp(0., 1.);
                    let e = map.entry(n).or_insert((0., Instant::now()));
                    if v >= decay(e.0, e.1) {
                        *e = (v, Instant::now());
                    }
                }
                EVENTS.fetch_add(1, Relaxed);
            }
            Err(e) if is_timeout(&e) => continue,
            Err(_) => break,
        }
    }
}
pub(super) fn worker_meters() {
    loop {
        wait_until(layout::mixer_active);
        while layout::mixer_active() {
            meter_session();
            METERS.lock().unwrap().clear();
            if layout::mixer_active() {
                sleep_wake(600);
            }
        }
        METERS.lock().unwrap().clear();
    }
}

// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "obs_tests.rs"]
mod tests;
