//! A loopback-only WebSocket pair with the OBS op 6/7 request/response format.
//! Never connects to the installed OBS instance.
use super::*;
use std::net::TcpListener;
use tungstenite::protocol::Role;

#[test]
fn focus_rule_does_not_override_manual_scene() {
    let mut a = Automation::default();
    let matched = Some(("game.exe".to_owned(), "game".to_owned()));
    assert_eq!(a.scene(matched.clone(), "studio").as_deref(), Some("game"));
    assert_eq!(a.scene(matched.clone(), "studio"), None);
    assert_eq!(a.scene(None, "studio"), None);
    assert_eq!(a.scene(matched, "studio").as_deref(), Some("game"));
}
#[test]
fn obs_state_and_coalesced_volume() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let server = listener.accept().unwrap().0;
    for stream in [&client, &server] {
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        stream.set_nodelay(true).unwrap();
    }
    let mock = thread::spawn(move || {
        let mut ws = WebSocket::from_raw_socket(server, Role::Server, None);
        let mut gains = vec![];
        while let Ok(Message::Text(text)) = ws.read() {
            let msg: V = serde_json::from_str(&text).unwrap();
            assert_eq!(msg["op"], 6);
            let d = &msg["d"];
            let response = match d["requestType"].as_str().unwrap() {
                "GetSceneList" => {
                    json!({"currentProgramSceneName":"test","scenes":[{"sceneName":"test"}]})
                }
                "GetInputList" => {
                    json!({"inputs":[{"inputName":"test mic","inputKind":"wasapi_input_capture"}]})
                }
                "GetInputVolume" => json!({"inputVolumeMul":0.25}),
                "GetInputMute" => json!({"inputMuted":false}),
                "GetStreamStatus" => json!({"outputActive":false}),
                "GetRecordStatus" => json!({"outputActive":true,"outputPaused":true}),
                "GetReplayBufferStatus" => json!({"outputActive":true}),
                "SetInputVolume" => {
                    gains.push(d["requestData"]["inputVolumeMul"].as_f64().unwrap());
                    json!({})
                }
                name => panic!("unexpected OBS request {name}"),
            };
            ws.send(Message::Text(json!({"op":7,"d":{"requestId":d["requestId"],"requestStatus":{"result":true},"responseData":response}}).to_string().into())).unwrap();
        }
        gains
    });
    let mut ws = WebSocket::from_raw_socket(client, Role::Client, None);
    let later = Instant::now() + Duration::from_secs(20);
    let mut ctx = PollCtx {
        prev_bytes: None,
        last_kbps: 0.,
        next_stats: later,
        next_items: later,
        next_profiles: later,
    };
    let mut state = Frame {
        cur: "test".into(),
        ..Default::default()
    };
    let mut id = 0;
    assert!(poll_state(&mut ws, &mut id, &mut state, &mut ctx).is_ok());
    assert_eq!(state.mic.name, "test mic");
    assert_eq!(state.mic.volume, 0.25);
    assert!(state.rec && state.rec_paused && state.replay && !state.live);
    let (tx, rx) = sync_channel(4);
    for gain in [0.2, 0.6, 0.75] {
        tx.send((
            "SetInputVolume",
            json!({"inputName":"test mic","inputVolumeMul":gain}),
        ))
        .unwrap();
    }
    assert!(drain_commands(&mut ws, &mut id, &rx).is_ok());
    drop(ws);
    assert_eq!(mock.join().unwrap(), [0.75]);
}
