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
// Parse only the command and its middle parameters. Twitch can echo
// rejected requests (including "JOIN #...") in the trailing text of CAP NAK.
#[derive(Debug, PartialEq)]
enum Reply<'a> {
    Welcome,
    Ping(&'a str),
    Rejected,
    Channel {
        command: &'a str,
        tags: &'a str,
        text: &'a str,
    },
    Other,
}
fn parse_reply<'a>(raw: &'a str, name: &str, nick: &str) -> Reply<'a> {
    let (tags, body) = raw
        .strip_prefix('@')
        .and_then(|s| s.split_once(' '))
        .unwrap_or(("", raw));
    let (prefix, tail) = body
        .strip_prefix(':')
        .and_then(|s| s.split_once(' '))
        .unwrap_or(("", body));
    let (head, text) = tail.split_once(" :").unwrap_or((tail, ""));
    let mut words = head.split_ascii_whitespace();
    let cmd = words.next().unwrap_or("");
    let first = words.next().unwrap_or("");
    match cmd {
        "PING" => return Reply::Ping(if text.is_empty() { first } else { text }),
        "001" if first == nick => return Reply::Welcome,
        "CAP" if words.next() == Some("NAK") => return Reply::Rejected,
        "RECONNECT" | "ERROR" | "464" | "432" | "433" => return Reply::Rejected,
        "NOTICE" if first == "*" => return Reply::Rejected,
        "JOIN" if prefix.split('!').next() != Some(nick) => return Reply::Other,
        _ => {}
    }
    let target = if cmd == "366" && first == nick {
        words.next().unwrap_or("")
    } else {
        first
    };
    if target.strip_prefix('#') != Some(name) {
        return Reply::Other;
    }
    Reply::Channel {
        command: cmd,
        tags,
        text,
    }
}
fn confirms_join(command: &str) -> bool {
    matches!(
        command,
        "ROOMSTATE" | "JOIN" | "366" | "USERSTATE" | "PRIVMSG"
    )
}
fn handle_irc(raw: &str, name: &str, command: &str, tags: &str, text: &str) -> bool {
    let cfg = CHAT_CFG.lock().unwrap();
    if cfg.twitch != name || !layout::chat_active() {
        return false;
    }
    if confirms_join(command) {
        *STATUS.lock().unwrap() = TwitchStatus::Joined;
    }
    match command {
        "PRIVMSG" => {
            if let Some(m) = parse_twitch_privmsg(raw) {
                chat_push(m)
            }
        }
        "CLEARMSG" => {
            if let Some(id) = tag_val(tags, "target-msg-id").filter(|id| !id.is_empty()) {
                CHAT.lock().unwrap().retain(|l| l.src != "tw" || l.id != id);
            }
        }
        "CLEARCHAT" => {
            let user = text.trim();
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
    mut handle: impl FnMut(&str, &str, &str, &str) -> bool,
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
    // Every StoreAsync sends one WebSocket text frame. Twitch treats the
    // entire CAP frame as a capability list, even across CRLF boundaries.
    macro_rules! send {
        ($line:expr) => {{
            writer.WriteBytes($line.as_bytes())?;
            finish!(writer.StoreAsync()?);
        }};
    }
    let nick = format!("justinfan{}", 100000 + std::process::id() % 80000);
    send!("CAP REQ :twitch.tv/tags twitch.tv/commands");
    send!(format!("NICK {nick}"));
    let mut requested = false;
    let mut last = Instant::now();
    let mut joined = false;
    while active() && last.elapsed() < Duration::from_secs(if joined { 390 } else { 14 }) {
        match rx.recv_timeout(Duration::from_millis(110)) {
            Ok(Some(packet)) => {
                for line in packet.lines() {
                    match parse_reply(line, name, &nick) {
                        Reply::Welcome if !requested => {
                            send!(format!("JOIN #{name}"));
                            requested = true;
                        }
                        Reply::Ping(data) => send!(format!("PONG :{data}")),
                        Reply::Rejected => return Ok(()),
                        Reply::Channel {
                            command,
                            tags,
                            text,
                        } if requested => {
                            joined |= confirms_join(command);
                            if !handle(line, command, tags, text) {
                                return Ok(());
                            }
                        }
                        _ => {}
                    }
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
            let _ = run(
                &name,
                || current(&name),
                |msg, command, tags, text| handle_irc(msg, &name, command, tags, text),
            );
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
    fn no_false_join_from_echo_or_wrong_channel() {
        let parse = |line| parse_reply(line, "cue", "justinfan123");
        assert_eq!(
            parse(":tmi.twitch.tv CAP * NAK :NICK justinfan123 JOIN #cue"),
            Reply::Rejected
        );
        assert_eq!(
            parse(":tmi.twitch.tv CAP * ACK :twitch.tv/tags twitch.tv/commands"),
            Reply::Other
        );
        assert_eq!(
            parse(":tmi.twitch.tv 001 justinfan123 :Welcome, GLHF!"),
            Reply::Welcome
        );
        assert_eq!(parse(":tmi.twitch.tv 001 someone :hi"), Reply::Other);
        assert_eq!(parse(":other!other@irc JOIN #cue"), Reply::Other);
        assert_eq!(parse(":tmi.twitch.tv ROOMSTATE #other"), Reply::Other);
        assert_eq!(parse("PING :tmi.twitch.tv"), Reply::Ping("tmi.twitch.tv"));
        assert!(!confirms_join("NOTICE"));
    }
    #[test]
    fn quiet_channel_confirms_before_first_message() {
        for line in [
            ":justinfan123!user@host JOIN #cue",
            ":host 366 justinfan123 #cue :End of /NAMES list",
            "@room-id=1 :tmi.twitch.tv ROOMSTATE #cue",
        ] {
            let Reply::Channel { command, .. } = parse_reply(line, "cue", "justinfan123") else {
                panic!("{line}")
            };
            assert!(confirms_join(command));
        }
    }
    #[test]
    #[ignore = "live public chat, read only"]
    fn twitch_public_join() {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.unwrap();
        let name = std::env::var("CUE_TEST_CHANNEL")
            .ok()
            .map(|n| twitch_login(&n).unwrap())
            .unwrap_or_else(|| "twitch".into());
        let mut ready = false;
        let start = Instant::now();
        run(
            &name,
            || start.elapsed() < Duration::from_secs(18),
            |_, cmd, tags, _| {
                ready = cmd == "ROOMSTATE"
                    && confirms_join(cmd)
                    && tag_val(tags, "room-id")
                        .is_some_and(|id| id.parse::<u64>().is_ok_and(|n| n > 0));
                !ready
            },
        )
        .unwrap();
        assert!(ready, "no confirmed ROOMSTATE for #{name}");
        eprintln!("#{name} ROOMSTATE after {} ms", start.elapsed().as_millis());
    }
}
