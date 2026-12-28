//! Read-only Twitch chat. The socket belongs to one worker. WinRT callbacks
//! enqueue complete messages, so a quiet channel cannot block a switch.
use super::*;
use windows::{
    Foundation::{TypedEventHandler, Uri},
    Networking::Sockets::{
        MessageWebSocket, MessageWebSocketMessageReceivedEventArgs, SocketMessageType,
    },
    Storage::Streams::DataWriter,
    Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED},
};

pub(crate) fn twitch_login(input: &str) -> Option<String> {
    let text = input.trim().to_ascii_lowercase();
    let url = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
        .unwrap_or(&text);
    let name = if let Some(path) = ["twitch.tv/", "www.twitch.tv/", "m.twitch.tv/"]
        .iter()
        .find_map(|prefix| url.strip_prefix(prefix))
    {
        path.split(['?', '#']).next()?.trim_end_matches('/')
    } else {
        text.strip_prefix(['@', '#']).unwrap_or(&text)
    };
    (!name.is_empty()
        && name.len() <= 25
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
    .then(|| name.into())
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TwitchStatus {
    Connecting,
    Joined,
    Retry,
}
static STATUS: Mutex<TwitchStatus> = Mutex::new(TwitchStatus::Connecting);
pub(crate) fn channel_info() -> (String, TwitchStatus) {
    let cfg = CHAT_CFG.lock().unwrap();
    (cfg.twitch.clone(), *STATUS.lock().unwrap())
}
pub(crate) fn set_channel(name: String) {
    {
        let mut cfg = CHAT_CFG.lock().unwrap();
        if cfg.twitch == name {
            return;
        }
        cfg.twitch = name;
        *STATUS.lock().unwrap() = TwitchStatus::Connecting;
        CHAT.lock().unwrap().retain(|l| l.src != "tw");
    }
    save_cfg();
    notify_workers();
}
fn current(name: &str) -> bool {
    layout::chat_active() && CHAT_CFG.lock().unwrap().twitch == name
}
fn handle_irc(raw: &str, name: &str) -> bool {
    let (tags, body) = raw
        .strip_prefix('@')
        .and_then(|r| r.split_once(' '))
        .unwrap_or(("", raw));
    let tail = if body.starts_with(':') {
        body.split_once(' ').map_or("", |p| p.1)
    } else {
        body
    };
    let mut args = tail.split_whitespace();
    let command = args.next().unwrap_or("");
    if command == "RECONNECT" {
        return false;
    }
    if !args
        .next()
        .is_some_and(|v| v.strip_prefix('#') == Some(name))
    {
        return true;
    }
    let cfg = CHAT_CFG.lock().unwrap();
    if cfg.twitch != name || !layout::chat_active() {
        return false;
    }
    match command {
        "ROOMSTATE" | "JOIN" | "USERSTATE" => *STATUS.lock().unwrap() = TwitchStatus::Joined,
        "PRIVMSG" => {
            if let Some(m) = parse_twitch_privmsg(raw) {
                *STATUS.lock().unwrap() = TwitchStatus::Joined;
                chat_push(m)
            }
        }
        "CLEARMSG" => {
            if let Some(id) = tag_val(tags, "target-msg-id").filter(|id| !id.is_empty()) {
                CHAT.lock().unwrap().retain(|l| l.src != "tw" || l.id != id);
            }
        }
        "CLEARCHAT" => {
            let user = tail.split_once(" :").map_or("", |(_, u)| u.trim());
            CHAT.lock().unwrap().retain(|l| {
                l.src != "tw" || (!user.is_empty() && !l.login.eq_ignore_ascii_case(user))
            });
        }
        "NOTICE"
            if matches!(
                tag_val(tags, "msg-id"),
                Some("msg_channel_suspended" | "msg_banned" | "no_permission")
            ) =>
        {
            return false
        }
        _ => {}
    }
    true
}
struct Session(MessageWebSocket);
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}
fn run(
    name: &str,
    active: impl Fn() -> bool,
    mut handle: impl FnMut(&str) -> bool,
) -> windows::core::Result<()> {
    let socket = Session(MessageWebSocket::new()?);
    let ws = &socket.0;
    let control = ws.Control()?;
    control.SetMessageType(SocketMessageType::Utf8)?;
    control.SetMaxMessageSize(65536)?;
    let (tx, rx) = sync_channel::<Option<String>>(128);
    let closed = tx.clone();
    ws.Closed(&TypedEventHandler::new(move |_, _| {
        let _ = closed.try_send(None);
        Ok(())
    }))?;
    ws.MessageReceived(&TypedEventHandler::<
        MessageWebSocket,
        MessageWebSocketMessageReceivedEventArgs,
    >::new(move |_, args| {
        let reader = args.ok()?.GetDataReader()?;
        let text = reader.ReadString(reader.UnconsumedBufferLength()?)?;
        let _ = tx.try_send(Some(text.to_string_lossy()));
        Ok(())
    }))?;
    // Keep cancellation local to the socket owner, even during connect/write.
    macro_rules! finish {
        ($op:expr) => {{
            let op = $op;
            let start = Instant::now();
            while op.Status()?.0 == 0 {
                if !active() || start.elapsed() > Duration::from_secs(8) {
                    let _ = op.Cancel();
                    return Ok(());
                }
                thread::sleep(Duration::from_millis(25))
            }
            op.GetResults()?
        }};
    }
    finish!(ws.ConnectAsync(&Uri::CreateUri(&"wss://irc-ws.chat.twitch.tv:443/".into())?)?);
    let writer = DataWriter::CreateDataWriter(&ws.OutputStream()?)?;
    let hello = format!(
        "CAP REQ :twitch.tv/tags twitch.tv/commands\r\nNICK justinfan{}\r\nJOIN #{}\r\n",
        100000 + std::process::id() % 80000,
        name
    );
    writer.WriteBytes(hello.as_bytes())?;
    finish!(writer.StoreAsync()?);
    let mut last = Instant::now();
    let mut joined = false;
    while active() && last.elapsed() < Duration::from_secs(if joined { 390 } else { 14 }) {
        match rx.recv_timeout(Duration::from_millis(110)) {
            Ok(Some(packet)) => {
                for line in packet.lines() {
                    if let Some(data) = line.strip_prefix("PING ") {
                        writer.WriteBytes(format!("PONG {data}\r\n").as_bytes())?;
                        finish!(writer.StoreAsync()?);
                    } else if !handle(line) {
                        return Ok(());
                    }
                    joined |= line.contains(" ROOMSTATE #")
                        || line.contains(" JOIN #")
                        || line.contains(" PRIVMSG #");
                }
                if joined {
                    last = Instant::now()
                }
            }
            Err(RecvTimeoutError::Timeout) => continue,
            _ => break,
        }
    }
    Ok(())
}
pub(crate) fn worker_twitch() {
    let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
    loop {
        wait_until(|| layout::chat_active() && !CHAT_CFG.lock().unwrap().twitch.is_empty());
        let name = CHAT_CFG.lock().unwrap().twitch.clone();
        if name.is_empty() {
            continue;
        }
        *STATUS.lock().unwrap() = TwitchStatus::Connecting;
        if initialized {
            let _ = run(&name, || current(&name), |msg| handle_irc(msg, &name));
        }
        if current(&name) {
            *STATUS.lock().unwrap() = TwitchStatus::Retry;
            let (m, cv) = &*WAKE;
            let _wait = cv.wait_timeout_while(m.lock().unwrap(), Duration::from_secs(4), |_| {
                current(&name)
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn login_forms() {
        for s in [
            "  Cue_1 ",
            "@Cue_1",
            "#cuE_1",
            "https://www.twitch.tv/Cue_1/?ref=home",
            "twitch.tv/cue_1",
        ] {
            assert_eq!(twitch_login(s).as_deref(), Some("cue_1"))
        }
        for s in [
            "",
            "@",
            "login name",
            "foo\r\nJOIN #bar",
            "twitch.tv/",
            "https://other.site/name",
            "twitch.tv/a/b",
            "логин",
            "abcdefghijklmnopqrstuvwxyz",
        ] {
            assert!(twitch_login(s).is_none(), "{s}")
        }
    }
    #[test]
    #[ignore = "live public chat, read only"]
    fn twitch_public_join() {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.unwrap();
        let mut joined = false;
        let start = Instant::now();
        run(
            "twitch",
            || start.elapsed() < Duration::from_secs(12),
            |line| {
                joined = line.contains(" ROOMSTATE #twitch") || line.contains(" JOIN #twitch");
                !joined
            },
        )
        .unwrap();
        assert!(joined, "no JOIN or ROOMSTATE");
    }
}
