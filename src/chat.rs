use super::*;
fn chat_push(line: ChatLine) {
    let mut g = CHAT.lock().unwrap();
    g.push(line);
    let n = g.len();
    if n > 60 {
        g.drain(0..n - 60);
    }
}
pub(super) fn tag_val<'a>(tags: &'a str, key: &str) -> Option<&'a str> {
    tags.split(';').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then_some(v)
    })
}
pub(super) fn tag_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('s') => out.push(' '),
            Some(':') => out.push(';'),
            Some('r') => out.push('\r'),
            Some('n') => out.push('\n'),
            Some(o) => out.push(o),
            None => break,
        }
    }
    out
}
pub(super) fn parse_twitch_color(hex: &str) -> Option<u32> {
    let h = hex.strip_prefix('#')?;
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()? as u32;
    let g = u8::from_str_radix(&h[2..4], 16).ok()? as u32;
    let b = u8::from_str_radix(&h[4..6], 16).ok()? as u32;
    let luma = (r * 299 + g * 587 + b * 114) / 1000;
    let lift = |c: u32| -> u32 {
        if luma >= 90 {
            c
        } else {
            c + (255 - c) * (90 - luma) * 3 / 400
        }
    };
    Some((lift(b) << 16) | (lift(g) << 8) | lift(r))
}
pub(super) fn cut_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max).collect();
        out.push('…');
        out
    }
}
fn url_parts(url: &str) -> Option<(String, u16, String, bool)> {
    let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return None;
    };
    let (hp, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hp.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok()?),
        None => (hp, if secure { 443 } else { 80 }),
    };
    if host.is_empty() {
        return None;
    }
    Some((host.to_string(), port, path.to_string(), secure))
}
unsafe fn http_open(host: &str, port: u16) -> Option<(*mut c_void, *mut c_void)> {
    let agent = wide("cue.");
    let s = WinHttpOpen(
        agent.as_ptr(),
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        null(),
        null(),
        0,
    );
    if s.is_null() {
        return None;
    }
    WinHttpSetTimeouts(s, 3000, 3000, 5000, 10000);
    let h = wide(host);
    let c = WinHttpConnect(s, h.as_ptr(), port, 0);
    if c.is_null() {
        WinHttpCloseHandle(s);
        return None;
    }
    Some((s, c))
}
unsafe fn http_get(url: &str) -> Option<String> {
    Some(String::from_utf8_lossy(&http_bytes(url, 2_000_000)?).into_owned())
}
pub(super) unsafe fn http_bytes(url: &str, limit: usize) -> Option<Vec<u8>> {
    let (host, port, path, secure) = url_parts(url)?;
    let (s, c) = http_open(&host, port)?;
    let verb = wide("GET");
    let obj = wide(&path);
    let req = WinHttpOpenRequest(
        c,
        verb.as_ptr(),
        obj.as_ptr(),
        null(),
        null(),
        null(),
        if secure { WINHTTP_FLAG_SECURE } else { 0 },
    );
    if req.is_null() {
        WinHttpCloseHandle(c);
        WinHttpCloseHandle(s);
        return None;
    }
    let ok = WinHttpSendRequest(req, null(), 0, null(), 0, 0, 0) != 0
        && WinHttpReceiveResponse(req, null_mut()) != 0;
    if !ok {
        WinHttpCloseHandle(req);
        WinHttpCloseHandle(c);
        WinHttpCloseHandle(s);
        return None;
    }
    let mut status: u32 = 0;
    let mut slen: u32 = 4;
    WinHttpQueryHeaders(
        req,
        WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
        null(),
        (&raw mut status).cast(),
        &mut slen,
        null_mut(),
    );
    let mut body: Vec<u8> = Vec::new();
    if status == 200 {
        loop {
            let mut avail: u32 = 0;
            if WinHttpQueryDataAvailable(req, &mut avail) == 0 || avail == 0 {
                break;
            }
            if avail as usize > limit - body.len() {
                body.clear();
                break;
            }
            let mut buf = vec![0u8; avail as usize];
            let mut got: u32 = 0;
            if WinHttpReadData(req, buf.as_mut_ptr().cast(), avail, &mut got) == 0 || got == 0 {
                break;
            }
            body.extend_from_slice(&buf[..got as usize]);
        }
    }
    WinHttpCloseHandle(req);
    WinHttpCloseHandle(c);
    WinHttpCloseHandle(s);
    if status != 200 {
        return None;
    }
    Some(body)
}
pub(super) fn parse_twitch_privmsg(raw: &str) -> Option<ChatLine> {
    let (tags, line) = if let Some(rest) = raw.strip_prefix('@') {
        rest.split_once(' ')?
    } else {
        ("", raw)
    };
    let rest = line.strip_prefix(':')?;
    let (nick, rest) = rest.split_once('!')?;
    let idx = rest.find(" PRIVMSG ")?;
    let after = &rest[idx + 9..];
    let (_, msg) = after.split_once(" :")?;
    let mut msg = msg.trim();
    if let Some(inner) = msg
        .strip_prefix('\u{1}')
        .and_then(|s| s.strip_suffix('\u{1}'))
    {
        msg = inner.strip_prefix("ACTION ").unwrap_or(inner).trim_end();
    }
    if msg.is_empty() {
        return None;
    }
    let badges = tag_val(tags, "badges").unwrap_or("");
    let has_badge = |b: &str| badges.split(',').any(|x| x == b);
    let mut role = 0u8;
    if has_badge("broadcaster/1") {
        role |= ROLE_BROADCASTER;
    }
    if has_badge("moderator/1") || tag_val(tags, "mod") == Some("1") {
        role |= ROLE_MOD;
    }
    if has_badge("vip/1") {
        role |= ROLE_VIP;
    }
    let name = tag_val(tags, "display-name")
        .map(tag_unescape)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| nick.to_string());
    Some(ChatLine {
        src: "tw",
        login: nick.to_ascii_lowercase(),
        name,
        text: cut_chars(msg, 180),
        color: tag_val(tags, "color")
            .and_then(parse_twitch_color)
            .unwrap_or(0),
        role,
        id: tag_val(tags, "id").unwrap_or("").to_string(),
    })
}
mod twitch;
pub(super) use twitch::*;
pub(super) fn worker_youtube() {
    let mut cur_video = String::new();
    let mut cur_key = String::new();
    let mut chat_id = String::new();
    let mut page = String::new();
    loop {
        wait_until(layout::chat_active);
        chat_id.clear();
        page.clear();
        while layout::chat_active() {
            let (video, key) = {
                let c = CHAT_CFG.lock().unwrap();
                (c.yt_video.clone(), c.yt_key.clone())
            };
            if video != cur_video || key != cur_key {
                cur_video = video.clone();
                cur_key = key.clone();
                chat_id.clear();
                page.clear();
            }
            if video.is_empty() || key.is_empty() {
                sleep_wake(500);
                continue;
            }
            if chat_id.is_empty() {
                let url = format!(
                    "https://www.googleapis.com/youtube/v3/videos?part=liveStreamingDetails&id={}&key={}",
                    video, key
                );
                chat_id = unsafe { http_get(&url) }
                    .and_then(|b| serde_json::from_str::<V>(&b).ok())
                    .map(|v| txt(&v["items"][0]["liveStreamingDetails"]["activeLiveChatId"]))
                    .unwrap_or_default();
                page.clear();
                if chat_id.is_empty() {
                    sleep_wake(5000);
                    continue;
                }
            }
            let mut url = format!(
                "https://www.googleapis.com/youtube/v3/liveChat/messages?liveChatId={}&part=snippet,authorDetails&key={}&maxResults=50",
                chat_id, key
            );
            if !page.is_empty() {
                url.push_str("&pageToken=");
                url.push_str(&page);
            }
            let Some(v) =
                unsafe { http_get(&url) }.and_then(|b| serde_json::from_str::<V>(&b).ok())
            else {
                sleep_wake(3000);
                continue;
            };
            if let Some(items) = v["items"].as_array() {
                for it in items {
                    let msg = txt(&it["snippet"]["displayMessage"]);
                    if msg.is_empty() {
                        continue;
                    }
                    let name = txt(&it["authorDetails"]["displayName"]);
                    let who = if name.is_empty() { "youtube" } else { &name };
                    chat_push(ChatLine {
                        src: "yt",
                        login: String::new(),
                        name: who.to_string(),
                        text: cut_chars(&msg, 180),
                        color: 0,
                        role: 0,
                        id: String::new(),
                    });
                }
            }
            let next = txt(&v["nextPageToken"]);
            if !next.is_empty() {
                page = next;
            }
            if v["offlineAt"].is_string() {
                chat_id.clear();
            }
            let interval = v["pollingIntervalMillis"]
                .as_u64()
                .unwrap_or(3000)
                .clamp(1000, 10000);
            sleep_wake(interval);
        }
        chat_id.clear();
        page.clear();
    }
}

// ---------------------------------------------------------------------------
// звук приложения
// ---------------------------------------------------------------------------
