use serde_json::{json, Value};
use std::fs::File;
use std::io::{Read, Write};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

pub const APP_ID: &str = "1570658635996991589";
pub const INVITE: &str = "discord.gg/whatbrowser";
pub const INVITE_URL: &str = "https://discord.gg/whatbrowser";
const MIN_GAP: Duration = Duration::from_secs(4);
const RETRY: Duration = Duration::from_secs(15);

pub enum Msg {
    Set(Option<Value>),
}

pub fn activity(game: Option<&str>, since: Option<u64>) -> Value {
    let details = match game {
        Some(g) => format!("Playing {}", clip(g, 110)),
        None => "In the launcher".to_string(),
    };
    let mut act = json!({
        "details": details,
        "state": INVITE,
        "assets": { "large_image": "logo", "large_text": "styletrap — made by d4rp",
                    "small_image": "roblox", "small_text": "Roblox" },
        "buttons": [{ "label": "Join Discord", "url": INVITE_URL }],
    });
    if let Some(s) = since {
        act["timestamps"] = json!({ "start": s });
    }
    act
}

fn frame(op: u32, v: &Value) -> Vec<u8> {
    let body = v.to_string().into_bytes();
    let mut out = Vec::with_capacity(body.len() + 8);
    out.extend_from_slice(&op.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

fn read_frame(f: &mut File) -> std::io::Result<(u32, Value)> {
    let mut head = [0u8; 8];
    f.read_exact(&mut head)?;
    let op = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    if len > 1 << 20 {
        return Err(std::io::Error::other("frame"));
    }
    let mut body = vec![0u8; len];
    f.read_exact(&mut body)?;
    Ok((op, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

fn connect() -> Option<File> {
    for i in 0..10 {
        let path = format!(r"\\.\pipe\discord-ipc-{i}");
        let Ok(mut f) = std::fs::OpenOptions::new().read(true).write(true).open(&path) else {
            continue;
        };
        if f.write_all(&frame(0, &json!({ "v": 1, "client_id": APP_ID }))).is_err() {
            continue;
        }
        match read_frame(&mut f) {
            Ok((1, v)) if v["evt"] == "READY" => return Some(f),
            _ => continue,
        }
    }
    None
}

fn clip(s: &str, max: usize) -> String {
    let t: String = s.chars().filter(|c| !c.is_control()).collect();
    t.trim().chars().take(max).collect()
}

pub fn start() -> Sender<Msg> {
    let (tx, rx) = channel::<Msg>();
    std::thread::spawn(move || {
        let pid = std::process::id();
        let mut pipe: Option<File> = None;
        let mut want: Option<Value> = None;
        let mut sent: Option<Option<Value>> = None;
        let mut last_send: Option<Instant> = None;
        let mut retry_at = Instant::now();
        let mut nonce = 0u64;
        loop {
            match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(Msg::Set(v)) => want = v,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if sent.as_ref() == Some(&want) {
                continue;
            }
            let now = Instant::now();
            if pipe.is_none() {
                if want.is_none() {
                    sent = Some(None);
                    continue;
                }
                if now < retry_at {
                    continue;
                }
                pipe = connect();
                if pipe.is_none() {
                    retry_at = now + RETRY;
                    continue;
                }
                sent = None;
            }
            if last_send.is_some_and(|t| now < t + MIN_GAP) {
                continue;
            }
            nonce += 1;
            let payload = json!({
                "cmd": "SET_ACTIVITY",
                "args": { "pid": pid, "activity": want.clone().unwrap_or(Value::Null) },
                "nonce": format!("st-{pid}-{nonce}"),
            });
            let ok = pipe.as_mut().is_some_and(|f| f.write_all(&frame(1, &payload)).is_ok() && read_frame(f).is_ok());
            if !ok {
                pipe = None;
                sent = None;
                retry_at = now + Duration::from_secs(5);
                continue;
            }
            sent = Some(want.clone());
            last_send = Some(now);
        }
    });
    tx
}
