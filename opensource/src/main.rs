#![windows_subsystem = "windows"]

#[cfg(not(windows))]
compile_error!("styletrap only builds on Windows (WebView2).");

mod accounts;
mod antiafk;
mod discord;
mod fastflags;
mod gamefont;
mod launcher;
mod mods;
mod multi;
mod protocol;
mod sessions;
mod tray;
mod wicon;
mod settings;
mod shortcut;

use fastflags::{Flags, Player};
use http::{Request, Response};
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tao::{
    dpi::{LogicalPosition, LogicalSize},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::{Icon, ResizeDirection, Theme, Window, WindowBuilder},
};
use wry::{WebContext, WebViewBuilder};

const UI_DEFLATE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ui.deflate"));
fn ui_html() -> &'static [u8] {
    use std::sync::OnceLock;
    static UI: OnceLock<Vec<u8>> = OnceLock::new();
    UI.get_or_init(|| miniz_oxide::inflate::decompress_to_vec(UI_DEFLATE).expect("ui.html"))
}
const LOGO_PNG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/logo.png"));
const ICON64: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icon64.rgba"));
const APP_URL: &str = "http://st.localhost/";
const CHUNK: u64 = 4 * 1024 * 1024;
const BG_EXTS: [&str; 12] = ["png", "jpg", "jpeg", "webp", "gif", "bmp", "avif", "mp4", "webm", "mov", "m4v", "mkv"];

enum Ev {
    Ui(String),
    Js(String),
    Bg(Result<String, String>),
    Import(Result<Flags, String>),
    Running(usize),
    Link(String),
    TrayOpen,
    Quit,
}

struct St {
    cfg: settings::Settings,
    players: Vec<Player>,
    running: bool,
    multi: Option<multi::Lock>,
    closing: std::collections::HashSet<u32>,
    rpc: std::sync::mpsc::Sender<discord::Msg>,
    now_playing: Option<String>,
    play_start: Option<u64>,
    afk: antiafk::AntiAfk,
    tray: Option<tray::Tray>,
}

type Shared = Arc<Mutex<St>>;

impl St {
    fn snapshot(&self) -> Value {
        let p = self.players.first();
        json!({
            "theme": self.cfg.theme,
            "font": self.cfg.font,
            "game_font": self.game_font_name(),
            "cursor": self.cfg.cursor,
            "death_sound": if self.cfg.death_sound.is_empty() { String::new() } else { self.cfg.death_sound_label.clone() },
            "bg": !self.cfg.bg_path.is_empty(),
            "bg_video": is_video(&self.cfg.bg_path),
            "bg_blur": self.cfg.bg_blur,
            "bg_dim": self.cfg.bg_dim,
            "write_flags": self.cfg.write_flags,
            "launch_method": self.cfg.launch_method,
            "close_on_launch": self.cfg.close_on_launch,
            "multi_instance": self.cfg.multi_instance,
            "protocol": self.cfg.protocol,
            "last_place": self.cfg.last_place,
            "flags": self.cfg.flags,
            "installs": self.players.iter().map(|p| json!({
                "version": p.version(), "source": p.source, "path": p.file().display().to_string()
            })).collect::<Vec<_>>(),
            "version": p.map(|p| p.version()),
            "source": p.map(|p| p.source),
            "straps": fastflags::strap_targets().iter().map(|s| s.0).collect::<Vec<_>>(),
            "running": self.running,
            "sync_fps_cap": self.cfg.sync_fps_cap,
            "combat_fx": self.cfg.combat_fx,
            "game_cap": fastflags::read_cap(),
            "discord_rpc": self.cfg.discord_rpc,
            "minimize_to_tray": self.cfg.minimize_to_tray,
            "auto_reconnect": self.cfg.auto_reconnect,
            "start_with_windows": self.cfg.start_with_windows,
            "antiafk": self.cfg.antiafk,
            "antiafk_mins": self.cfg.antiafk_mins,
            "profiles": self.cfg.profiles.keys().collect::<Vec<_>>(),
        })
    }

    fn apply_assets(&self) {
        if !self.cfg.game_font.is_empty() {
            let _ = gamefont::apply(Path::new(&self.cfg.game_font), &self.players);
        }
        if !self.cfg.cursor.is_null() {
            if let Ok(png) = fs::read(settings::dir().join("cursor.png")) {
                let _ = mods::apply_cursor(&png, self.cfg.cursor["target"].as_str().unwrap_or("both"), &self.players);
            }
        }
        if !self.cfg.death_sound.is_empty() {
            if let Ok(snd) = fs::read(&self.cfg.death_sound) {
                let _ = mods::apply(&mods::DEATH, &snd, &self.players);
            }
        }
    }

    fn game_font_name(&self) -> String {
        if self.cfg.game_font.is_empty() { String::new() } else { self.cfg.game_font_label.clone() }
    }

    fn apply_afk(&self) {
        self.afk.on.store(self.cfg.antiafk, std::sync::atomic::Ordering::Relaxed);
        self.afk.mins.store(self.cfg.antiafk_mins.clamp(1, 60), std::sync::atomic::Ordering::Relaxed);
    }

    fn push_rpc(&self) {
        let act = if !self.cfg.discord_rpc {
            None
        } else if self.running {
            Some(discord::activity(self.now_playing.as_deref(), self.play_start))
        } else {
            Some(discord::activity(None, None))
        };
        let _ = self.rpc.send(discord::Msg::Set(act));
    }

    fn sync_game(&mut self) -> Result<(), String> {
        if !self.cfg.write_flags || self.running {
            return Ok(());
        }
        let mut edits: Vec<fastflags::GameSetting> = Vec::new();

        if self.cfg.sync_fps_cap {
            let flag = self.cfg.flags.get(fastflags::FPS_FLAG).and_then(|v| v.trim().parse::<i64>().ok());
            let want = match flag {
                Some(v) if v > 0 => {
                    if self.cfg.orig_fps_cap.is_none() {
                        self.cfg.orig_fps_cap = Some(fastflags::read_cap().unwrap_or(-1));
                    }
                    Some(v)
                }
                _ => self.cfg.orig_fps_cap.take(),
            };
            if let Some(cap) = want {
                edits.push(("int", "FramerateCap", cap.to_string()));
            }
        }

        let restore: Option<[String; 3]> = match fastflags::quality_for(&self.cfg.combat_fx) {
            Some(target) => {
                if self.cfg.orig_quality.is_none() {
                    let cur = |i: usize, dflt: &str| {
                        let (kind, name) = fastflags::QUALITY_KEYS[i];
                        fastflags::read_game(kind, name).unwrap_or_else(|| dflt.to_string())
                    };
                    self.cfg.orig_quality = Some([cur(0, "0"), cur(1, "21"), cur(2, "false")]);
                }
                Some(target.map(String::from))
            }
            None => self.cfg.orig_quality.take(),
        };
        if let Some(values) = restore {
            for ((kind, name), value) in fastflags::QUALITY_KEYS.into_iter().zip(values) {
                edits.push((kind, name, value));
            }
        }

        if edits.is_empty() {
            return Ok(());
        }
        fastflags::write_game(&edits)
    }

    fn commit_flags(&mut self) -> Value {
        if !self.cfg.write_flags {
            settings::save(&self.cfg);
            return json!({ "ok": true, "n": 0, "off": true });
        }
        let cap = self.sync_game();
        settings::save(&self.cfg);
        let mut v = match fastflags::write_all(&self.players, &self.cfg.flags) {
            Ok(w) => json!({ "ok": true, "n": w.installs, "straps": w.straps }),
            Err(e) => json!({ "ok": false, "err": e }),
        };
        v["running"] = json!(self.running);
        v["game_cap"] = json!(fastflags::read_cap());
        if let Err(e) = cap {
            v["cap_err"] = json!(e);
        }
        v
    }
}

fn js(px: &EventLoopProxy<Ev>, code: String) {
    let _ = px.send_event(Ev::Js(code));
}

fn toast(px: &EventLoopProxy<Ev>, msg: &str) {
    js(px, format!("ST.toast({})", json!(msg)));
}

fn is_video(p: &str) -> bool {
    let l = p.to_ascii_lowercase();
    [".mp4", ".webm", ".mov", ".m4v", ".mkv"].iter().any(|e| l.ends_with(e))
}

fn mime_for(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "avif" => "image/avif",
        "mp4" | "mov" | "m4v" => "video/mp4",
        "webm" | "mkv" => "video/webm",
        _ => "application/octet-stream",
    }
}

fn reply(status: u16, mime: &str, body: Cow<'static, [u8]>) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("Cache-Control", "no-store")
        .body(body)
        .unwrap()
}

fn not_found() -> Response<Cow<'static, [u8]>> {
    reply(404, "text/plain", Cow::Borrowed(b"not found"))
}

fn parse_range(r: &str, len: u64) -> Option<(u64, u64)> {
    let (a, b) = r.trim().strip_prefix("bytes=")?.split_once('-')?;
    if len == 0 {
        return None;
    }
    let (s, e) = if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        (len.saturating_sub(n), len - 1)
    } else {
        let s: u64 = a.parse().ok()?;
        let e = if b.is_empty() { len - 1 } else { b.parse::<u64>().ok()?.min(len - 1) };
        (s, e)
    };
    (s <= e && s < len).then_some((s, e))
}

fn serve_file(p: &Path, range: Option<&str>) -> Response<Cow<'static, [u8]>> {
    let Ok(mut f) = fs::File::open(p) else { return not_found() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mime = mime_for(p);
    let Some((start, end)) = range.and_then(|r| parse_range(r, len)) else {
        let mut buf = Vec::new();
        if f.read_to_end(&mut buf).is_err() {
            return not_found();
        }
        let mut r = reply(200, mime, Cow::Owned(buf));
        r.headers_mut().insert("Accept-Ranges", "bytes".parse().unwrap());
        return r;
    };
    let end = end.min(start + CHUNK - 1);
    let mut buf = vec![0; (end - start + 1) as usize];
    if f.seek(SeekFrom::Start(start)).is_err() || f.read_exact(&mut buf).is_err() {
        return not_found();
    }
    let mut r = reply(206, mime, Cow::Owned(buf));
    let h = r.headers_mut();
    h.insert("Accept-Ranges", "bytes".parse().unwrap());
    h.insert("Content-Range", format!("bytes {start}-{end}/{len}").parse().unwrap());
    r
}

fn serve(st: &Shared, req: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    match req.uri().path() {
        "/" | "/index.html" => reply(200, "text/html; charset=utf-8", Cow::Borrowed(ui_html())),
        "/logo.png" => reply(200, "image/png", Cow::Borrowed(LOGO_PNG)),
        "/bg" => {
            let p = st.lock().unwrap().cfg.bg_path.clone();
            if p.is_empty() {
                return not_found();
            }
            let range = req.headers().get("range").and_then(|v| v.to_str().ok());
            serve_file(Path::new(&p), range)
        }
        _ => not_found(),
    }
}

fn copy_bg(src: &Path) -> Result<String, String> {
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .filter(|e| BG_EXTS.contains(&e.as_str()))
        .ok_or("Unsupported file type")?;
    let dir = settings::dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for e in BG_EXTS {
        let _ = fs::remove_file(dir.join(format!("bg.{e}")));
    }
    let dest = dir.join(format!("bg.{ext}"));
    fs::copy(src, &dest).map_err(|e| e.to_string())?;
    Ok(dest.display().to_string())
}

fn resize_dir(d: &str) -> Option<ResizeDirection> {
    Some(match d {
        "n" => ResizeDirection::North,
        "s" => ResizeDirection::South,
        "e" => ResizeDirection::East,
        "w" => ResizeDirection::West,
        "ne" => ResizeDirection::NorthEast,
        "nw" => ResizeDirection::NorthWest,
        "se" => ResizeDirection::SouthEast,
        "sw" => ResizeDirection::SouthWest,
        _ => return None,
    })
}

fn edit_flags(st: &Shared, px: &EventLoopProxy<Ev>, f: impl FnOnce(&mut Flags)) {
    let mut g = st.lock().unwrap();
    f(&mut g.cfg.flags);
    let status = g.commit_flags();
    let flags = serde_json::to_string(&g.cfg.flags).unwrap_or_else(|_| "{}".into());
    drop(g);
    js(px, format!("ST.flags({flags},{status})"));
}

fn launch(st: &Shared, px: &EventLoopProxy<Ev>, place: Option<String>) {
    let mut g = st.lock().unwrap();
    g.players = fastflags::detect();
    if let Some(p) = &place {
        g.cfg.last_place = p.clone();
    }
    let exe = next_install(&g.players);
    g.players = fastflags::detect();
    let status = g.commit_flags();
    g.apply_assets();
    let direct = g.cfg.launch_method != "uri";
    let close = g.cfg.close_on_launch && !g.cfg.multi_instance;
    let snap = g.snapshot();
    let flags = serde_json::to_string(&g.cfg.flags).unwrap_or_else(|_| "{}".into());
    drop(g);
    js(px, format!("ST.installs({snap})"));
    js(px, format!("ST.flags({flags},{status})"));
    if status["ok"] == false {
        toast(px, &format!("Flags not written: {}", status["err"].as_str().unwrap_or("?")));
    }

    let uri = place.map(|id| format!("roblox://experiences/start?placeId={id}"));
    let ok = (direct && exe.as_deref().is_some_and(|e| launcher::launch_player(e, uri.as_deref())))
        || launcher::open_uri(uri.as_deref().unwrap_or("roblox://"));
    js(px, format!("ST.launched({ok})"));
    if ok && close {
        let px = px.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(1500));
            let _ = px.send_event(Ev::Quit);
        });
    }
}

fn next_install(players: &[Player]) -> Option<std::path::PathBuf> {
    let src = players.iter().find(|p| p.source != "styletrap")?;
    let slot = sessions::pids().len() % 8 + 1;
    let dir = fastflags::mirror(&src.dir, slot).unwrap_or_else(|| src.dir.clone());
    Some(dir.join("RobloxPlayerBeta.exe")).filter(|e| e.exists())
}

fn wait_roblox_gone() {
    for _ in 0..30 {
        if !launcher::roblox_running() {
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    thread::sleep(Duration::from_millis(800));
}

fn start_client(st: &Shared, px: &EventLoopProxy<Ev>, args: &[String]) -> bool {
    let multi = st.lock().unwrap().cfg.multi_instance;
    if !multi && launcher::roblox_running() {
        st.lock().unwrap().closing.extend(sessions::pids());
        launcher::kill_roblox();
        wait_roblox_gone();
    }

    let mut g = st.lock().unwrap();
    g.players = fastflags::detect();
    g.running = launcher::roblox_running();
    let exe = next_install(&g.players);
    g.players = fastflags::detect();
    let status = g.commit_flags();
    g.apply_assets();
    let child = exe.as_deref().and_then(|e| launcher::spawn_player(e, args));
    let ok = child.is_some() || (exe.is_none() && launcher::open_uri("roblox://"));
    let snap = g.snapshot();
    let flags = serde_json::to_string(&g.cfg.flags).unwrap_or_else(|_| "{}".into());
    drop(g);
    js(px, format!("ST.installs({snap})"));
    js(px, format!("ST.flags({flags},{status})"));
    js(px, format!("ST.launched({ok})"));
    ok
}

fn join(st: Shared, px: EventLoopProxy<Ev>, place: String, job: Option<String>) {
    thread::spawn(move || {
        let mut link = format!("roblox://experiences/start?placeId={place}");
        if let Some(j) = &job {
            link.push_str(&format!("&gameInstanceId={j}"));
        }
        st.lock().unwrap().cfg.last_place = place.clone();
        if start_client(&st, &px, &[link]) {
            note_playing(&st, Some(place));
        }
    });
}

fn handle_link(st: Shared, px: EventLoopProxy<Ev>, uri: String) {
    thread::spawn(move || {
        let place = protocol::place_of(&uri);
        if start_client(&st, &px, &[protocol::without_inapp(&uri)]) {
            note_playing(&st, place);
        }
    });
}

fn note_playing(st: &Shared, place: Option<String>) {
    let name = place.as_deref().and_then(accounts::game_name);
    let mut g = st.lock().unwrap();
    g.now_playing = name.or_else(|| place.map(|p| format!("game {p}")));
    g.play_start = Some(now_secs());
    g.running = true;
    g.push_rpc();
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn exe_path() -> String {
    std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()
}

fn inbox() -> std::path::PathBuf {
    settings::dir().join("inbox")
}

fn push_link(link: &str) {
    let dir = inbox();
    let _ = fs::create_dir_all(&dir);
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let tmp = dir.join(format!("{n}.tmp"));
    if fs::write(&tmp, link).is_ok() {
        let _ = fs::rename(&tmp, dir.join(format!("{n}.link")));
    }
}

fn on_ui(st: &Shared, px: &EventLoopProxy<Ev>, w: &Window, body: &str) {
    let Ok(v) = serde_json::from_str::<Value>(body) else { return };
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    match v["t"].as_str().unwrap_or("") {
        "join_server" => {
            let Some(place) = launcher::place_id(&s("place")) else {
                toast(px, "Enter a place ID or game link");
                js(px, "ST.launched(false)".into());
                return;
            };
            let job = s("job");
            let job = (!job.trim().is_empty()).then(|| job.trim().to_string());
            join(st.clone(), px.clone(), place, job);
        }
        "rejoin" => {
            let Some((place, job)) = launcher::last_session() else {
                toast(px, "No recent server found in Roblox logs");
                return;
            };
            toast(px, "Rejoining last server");
            join(st.clone(), px.clone(), place, Some(job));
        }
        "session_close" => {
            if let Some(pid) = v["pid"].as_u64() {
                st.lock().unwrap().closing.insert(pid as u32);
                thread::spawn(move || sessions::kill(pid as u32));
            }
        }
        "profile_save" => {
            let name = s("name");
            let name = name.trim();
            if name.is_empty() {
                toast(px, "Name the profile first");
                return;
            }
            let mut g = st.lock().unwrap();
            let flags = g.cfg.flags.clone();
            g.cfg.profiles.insert(name.to_string(), flags);
            settings::save(&g.cfg);
            let names = serde_json::to_string(&g.cfg.profiles.keys().collect::<Vec<_>>()).unwrap_or_default();
            drop(g);
            js(px, format!("ST.profiles({names})"));
            toast(px, &format!("Saved profile {name}"));
        }
        "profile_load" => {
            let name = s("name");
            let flags = st.lock().unwrap().cfg.profiles.get(&name).cloned();
            if let Some(flags) = flags {
                edit_flags(st, px, |f| *f = flags);
                toast(px, &format!("Loaded {name}"));
            }
        }
        "profile_delete" => {
            let name = s("name");
            let mut g = st.lock().unwrap();
            g.cfg.profiles.remove(&name);
            settings::save(&g.cfg);
            let names = serde_json::to_string(&g.cfg.profiles.keys().collect::<Vec<_>>()).unwrap_or_default();
            drop(g);
            js(px, format!("ST.profiles({names})"));
        }
        "init" => {
            let snap = st.lock().unwrap().snapshot();
            js(px, format!("ST.init({snap})"));
            js(px, format!("ST.wstate({})", w.is_maximized()));
        }
        "drag" => {
            let _ = w.drag_window();
        }
        "resize" => {
            if let Some(d) = resize_dir(&s("d")).filter(|_| !w.is_maximized()) {
                let _ = w.drag_resize_window(d);
            }
        }
        "min" => w.set_minimized(true),
        "max" => w.set_maximized(!w.is_maximized()),
        "close" => {
            let g = st.lock().unwrap();
            match g.tray.filter(|_| g.cfg.minimize_to_tray) {
                Some(tray) => tray.hide_to_tray(),
                None => {
                    let _ = px.send_event(Ev::Quit);
                }
            }
        }
        "theme" => {
            let id = s("id");
            if settings::theme_ok(&id) {
                let mut g = st.lock().unwrap();
                g.cfg.theme = id;
                settings::save(&g.cfg);
            }
        }
        "font" => {
            let mut g = st.lock().unwrap();
            g.cfg.font = s("id");
            settings::save(&g.cfg);
        }
        "pick_game_font" => {
            let (st, px) = (st.clone(), px.clone());
            thread::spawn(move || {
                let Some(src) = rfd::FileDialog::new().add_filter("Font", &["ttf", "otf"]).pick_file() else { return };
                let Some(ext) = gamefont::ext_of(&src) else {
                    toast(&px, "Pick a .ttf or .otf font");
                    return;
                };
                let kept = settings::dir().join(format!("gamefont.{ext}"));
                let _ = fs::create_dir_all(settings::dir());
                if let Err(e) = fs::copy(&src, &kept) {
                    toast(&px, &format!("Could not read the font: {e}"));
                    return;
                }
                let label = src.file_stem().and_then(|n| n.to_str()).unwrap_or("Custom").to_string();
                let mut g = st.lock().unwrap();
                g.players = fastflags::detect();
                let r = gamefont::apply(&kept, &g.players);
                g.cfg.game_font = kept.display().to_string();
                g.cfg.game_font_label = label.clone();
                settings::save(&g.cfg);
                drop(g);
                match r {
                    Ok(_) => toast(&px, &format!("Roblox font set to {label} — restart Roblox")),
                    Err(e) => toast(&px, &format!("Saved {label}; {e}")),
                }
                js(&px, format!("ST.gfont({})", json!(label)));
            });
        }
        "clear_game_font" => {
            let mut g = st.lock().unwrap();
            g.players = fastflags::detect();
            gamefont::restore(&g.players);
            let _ = fs::remove_file(&g.cfg.game_font);
            g.cfg.game_font.clear();
            g.cfg.game_font_label.clear();
            settings::save(&g.cfg);
            drop(g);
            toast(px, "Roblox fonts restored");
            js(px, "ST.gfont('')".into());
        }
        "cursor_set" => {
            let data = s("png");
            let png = data
                .split_once("base64,")
                .and_then(|(_, b)| base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b).ok())
                .filter(|b| b.starts_with(&[0x89, b'P', b'N', b'G']) && b.len() < 2_000_000);
            let Some(png) = png else {
                toast(px, "Could not read that image");
                return;
            };
            let _ = fs::create_dir_all(settings::dir());
            if let Err(e) = fs::write(settings::dir().join("cursor.png"), &png) {
                toast(px, &format!("Could not save the cursor: {e}"));
                return;
            }
            let mut g = st.lock().unwrap();
            g.players = fastflags::detect();
            let r = mods::apply_cursor(&png, v["cfg"]["target"].as_str().unwrap_or("both"), &g.players);
            g.cfg.cursor = v["cfg"].clone();
            settings::save(&g.cfg);
            drop(g);
            match r {
                Ok(_) => toast(px, "Cursor applied — restart Roblox to see it"),
                Err(e) => toast(px, &format!("Cursor saved; {e}")),
            }
        }
        "cursor_reset" => {
            let mut g = st.lock().unwrap();
            g.players = fastflags::detect();
            mods::restore(&mods::CURSOR, &g.players);
            let _ = fs::remove_file(settings::dir().join("cursor.png"));
            g.cfg.cursor = Value::Null;
            settings::save(&g.cfg);
            drop(g);
            toast(px, "Roblox cursor restored");
        }
        "pick_death_sound" => {
            let (st, px) = (st.clone(), px.clone());
            thread::spawn(move || {
                let Some(src) = rfd::FileDialog::new().add_filter("Sound", &["ogg", "mp3", "wav"]).pick_file() else { return };
                let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("ogg").to_ascii_lowercase();
                let kept = settings::dir().join(format!("deathsound.{ext}"));
                let _ = fs::create_dir_all(settings::dir());
                let snd = match fs::read(&src) {
                    Ok(b) if !b.is_empty() && b.len() < 20_000_000 => b,
                    _ => {
                        toast(&px, "Could not read that sound");
                        return;
                    }
                };
                for old in ["ogg", "mp3", "wav"] {
                    let _ = fs::remove_file(settings::dir().join(format!("deathsound.{old}")));
                }
                if fs::write(&kept, &snd).is_err() {
                    toast(&px, "Could not save the sound");
                    return;
                }
                let label = src.file_stem().and_then(|n| n.to_str()).unwrap_or("Custom").to_string();
                let mut g = st.lock().unwrap();
                g.players = fastflags::detect();
                let r = mods::apply(&mods::DEATH, &snd, &g.players);
                g.cfg.death_sound = kept.display().to_string();
                g.cfg.death_sound_label = label.clone();
                settings::save(&g.cfg);
                drop(g);
                match r {
                    Ok(_) => toast(&px, &format!("Death sound set to {label} — restart Roblox")),
                    Err(e) => toast(&px, &format!("Saved {label}; {e}")),
                }
                js(&px, format!("ST.dsound({})", json!(label)));
            });
        }
        "clear_death_sound" => {
            let mut g = st.lock().unwrap();
            g.players = fastflags::detect();
            mods::restore(&mods::DEATH, &g.players);
            let _ = fs::remove_file(&g.cfg.death_sound);
            g.cfg.death_sound.clear();
            g.cfg.death_sound_label.clear();
            settings::save(&g.cfg);
            drop(g);
            toast(px, "Roblox death sound restored");
            js(px, "ST.dsound('')".into());
        }
        "bg_blur" | "bg_dim" => {
            let n = v["v"].as_u64().unwrap_or(0) as u32;
            let mut g = st.lock().unwrap();
            if v["t"] == "bg_blur" {
                g.cfg.bg_blur = n.min(40);
            } else {
                g.cfg.bg_dim = n.min(90);
            }
            settings::save(&g.cfg);
        }
        "pick_bg" => {
            let px = px.clone();
            thread::spawn(move || {
                let Some(p) = rfd::FileDialog::new().add_filter("Image / Video", &BG_EXTS).pick_file() else { return };
                let _ = px.send_event(Ev::Bg(copy_bg(&p)));
            });
        }
        "clear_bg" => {
            let mut g = st.lock().unwrap();
            let _ = fs::remove_file(&g.cfg.bg_path);
            g.cfg.bg_path.clear();
            settings::save(&g.cfg);
        }
        "opt" => {
            let mut g = st.lock().unwrap();
            match s("key").as_str() {
                "write_flags" => g.cfg.write_flags = v["value"].as_bool().unwrap_or(true),
                "close_on_launch" => g.cfg.close_on_launch = v["value"].as_bool().unwrap_or(false),
                "discord_rpc" => {
                    g.cfg.discord_rpc = v["value"].as_bool().unwrap_or(true);
                    g.push_rpc();
                }
                "minimize_to_tray" => g.cfg.minimize_to_tray = v["value"].as_bool().unwrap_or(false),
                "auto_reconnect" => g.cfg.auto_reconnect = v["value"].as_bool().unwrap_or(false),
                "antiafk" => {
                    g.cfg.antiafk = v["value"].as_bool().unwrap_or(false);
                    g.apply_afk();
                }
                "antiafk_mins" => {
                    g.cfg.antiafk_mins = (v["value"].as_u64().unwrap_or(10) as u32).clamp(1, 60);
                    g.apply_afk();
                }
                "start_with_windows" => {
                    let on = v["value"].as_bool().unwrap_or(false);
                    match protocol::set_startup(&exe_path(), on) {
                        Ok(()) => g.cfg.start_with_windows = on,
                        Err(e) => {
                            toast(px, &format!("Startup change failed: {e}"));
                            js(px, format!("ST.boot({})", g.cfg.start_with_windows));
                        }
                    }
                }
                "protocol" => {
                    let on = v["value"].as_bool().unwrap_or(false);
                    let r = if on {
                        protocol::register(&exe_path()).map(|prev| {
                            for (k, cmd) in prev {
                                g.cfg.protocol_prev.entry(k).or_insert(cmd);
                            }
                        })
                    } else {
                        protocol::restore(&g.cfg.protocol_prev)
                    };
                    match r {
                        Ok(()) => g.cfg.protocol = on,
                        Err(e) => {
                            toast(px, &format!("Could not change the link handler: {e}"));
                            js(px, format!("ST.proto({})", g.cfg.protocol));
                        }
                    }
                }
                "multi_instance" => {
                    let on = v["value"].as_bool().unwrap_or(false);
                    g.cfg.multi_instance = on;
                    match set_multi(&mut g, on) {
                        Ok(Some(note)) => toast(px, note),
                        Ok(None) => {}
                        Err(e) => {
                            g.cfg.multi_instance = false;
                            toast(px, &format!("Multi-instance failed: {e}"));
                            js(px, "ST.multi(false)".into());
                        }
                    }
                }
                "combat_fx" => {
                    let fx = s("value");
                    g.cfg.combat_fx = if ["reduced", "min"].contains(&fx.as_str()) { fx } else { "normal".into() };
                }
                "sync_fps_cap" => {
                    g.cfg.sync_fps_cap = v["value"].as_bool().unwrap_or(true);
                    if !g.cfg.sync_fps_cap && !g.running {
                        if let Some(orig) = g.cfg.orig_fps_cap.take() {
                            let _ = fastflags::write_game(&[("int", "FramerateCap", orig.to_string())]);
                        }
                    }
                }
                "launch_method" => {
                    g.cfg.launch_method = if s("value") == "uri" { "uri" } else { "auto" }.into();
                }
                _ => return,
            }
            let write_now = (s("key") == "write_flags" && g.cfg.write_flags)
                || s("key") == "sync_fps_cap"
                || s("key") == "combat_fx";
            drop(g);
            if write_now {
                edit_flags(st, px, |_| {});
            } else {
                settings::save(&st.lock().unwrap().cfg);
            }
        }
        "set_flags" => {
            let add = v["flags"].as_object().map(fastflags::from_map).unwrap_or_default();
            let del: Vec<String> = v["del"]
                .as_array()
                .map(|a| a.iter().filter_map(|k| k.as_str().map(String::from)).collect())
                .unwrap_or_default();
            let replace = v["replace"].as_bool().unwrap_or(false);
            edit_flags(st, px, |f| {
                if replace {
                    f.clear();
                }
                for k in &del {
                    f.remove(k);
                }
                f.extend(add);
            });
        }
        "read_disk" => {
            let mut g = st.lock().unwrap();
            g.players = fastflags::detect();
            match g.players.first() {
                Some(p) => {
                    let flags = fastflags::read(p);
                    let n = flags.len();
                    g.cfg.flags = flags;
                    settings::save(&g.cfg);
                    let f = serde_json::to_string(&g.cfg.flags).unwrap_or_default();
                    drop(g);
                    js(px, format!("ST.flags({f},null)"));
                    toast(px, &format!("{n} flags loaded from Roblox"));
                }
                None => toast(px, "No Roblox install found"),
            }
        }
        "rescan" => {
            let mut g = st.lock().unwrap();
            g.players = fastflags::detect();
            let snap = g.snapshot();
            drop(g);
            js(px, format!("ST.installs({snap})"));
        }
        "import_file" => {
            let px = px.clone();
            thread::spawn(move || {
                let Some(p) = rfd::FileDialog::new().add_filter("JSON", &["json", "txt"]).pick_file() else { return };
                let r = fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| fastflags::parse(&t));
                let _ = px.send_event(Ev::Import(r));
            });
        }
        "export_file" => {
            let json = fastflags::to_json(&st.lock().unwrap().cfg.flags);
            let px = px.clone();
            thread::spawn(move || {
                let Some(p) = rfd::FileDialog::new()
                    .add_filter("JSON", &["json"])
                    .set_file_name("styletrap-flags.json")
                    .save_file()
                else {
                    return;
                };
                let msg = match fs::write(&p, json) {
                    Ok(()) => "Flags exported".to_string(),
                    Err(e) => format!("Export failed: {e}"),
                };
                let _ = px.send_event(Ev::Js(format!("ST.toast({})", json!(msg))));
            });
        }
        "open_folder" => {
            let g = st.lock().unwrap();
            match g.players.first() {
                Some(p) => {
                    let d = p.settings_dir();
                    let _ = fs::create_dir_all(&d);
                    launcher::open_folder(&d);
                }
                None => toast(px, "No Roblox install found"),
            }
        }
        "restart" => {
            let (st, px) = (st.clone(), px.clone());
            thread::spawn(move || {
                st.lock().unwrap().closing.extend(sessions::pids());
                launcher::kill_roblox();
                for _ in 0..30 {
                    if !launcher::roblox_running() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(200));
                }
                thread::sleep(Duration::from_millis(800));
                st.lock().unwrap().running = false;
                launch(&st, &px, None);
            });
        }
        "launch" => {
            let raw = s("place");
            if raw.trim().is_empty() {
                launch(st, px, None);
            } else if let Some(id) = launcher::place_id(&raw) {
                launch(st, px, Some(id));
            } else {
                toast(px, "Invalid place ID or link");
                js(px, "ST.launched(false)".into());
            }
        }
        _ => {}
    }
}

fn set_multi(st: &mut St, on: bool) -> Result<Option<&'static str>, String> {
    if !on {
        st.multi = None;
        return Ok(None);
    }
    if st.multi.is_none() {
        let lock = multi::Lock::acquire()?;
        let late = lock.late;
        st.multi = Some(lock);
        if late {
            return Ok(Some("Close Roblox once, then multi-instance works"));
        }
    }
    Ok(None)
}

fn save_window(st: &Shared, w: &Window) {
    if w.is_maximized() || w.is_minimized() {
        return;
    }
    let scale = w.scale_factor();
    let mut g = st.lock().unwrap();
    let size = w.inner_size().to_logical::<u32>(scale);
    g.cfg.window_w = size.width;
    g.cfg.window_h = size.height;
    if let Ok(p) = w.outer_position() {
        let p = p.to_logical::<i32>(scale);
        g.cfg.window_x = Some(p.x);
        g.cfg.window_y = Some(p.y);
    }
}

fn already_running(focus: bool) -> bool {
    use windows::{
        core::w,
        Win32::{
            Foundation::{GetLastError, ERROR_ALREADY_EXISTS},
            System::Threading::CreateMutexW,
            UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE},
        },
    };
    unsafe {
        let _ = CreateMutexW(None, false, w!("Local\\styletrap-single-instance"));
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return false;
        }
        if focus {
            if let Ok(h) = FindWindowW(None, w!("styletrap")) {
                let _ = ShowWindow(h, SW_RESTORE);
                let _ = SetForegroundWindow(h);
            }
        }
        true
    }
}

fn main() {
    let link = std::env::args().skip(1).find(|a| protocol::is_link(a));
    if already_running(link.is_none()) {
        if let Some(l) = &link {
            push_link(l);
        }
        return;
    }
    let mut cfg = settings::load();
    let players = fastflags::detect();
    if cfg.flags.is_empty() {
        if let Some(p) = players.first() {
            cfg.flags = fastflags::read(p);
        }
    }
    let bg = settings::theme_rgba(&cfg.theme);
    let (ww, wh, wx, wy) = (cfg.window_w.max(760), cfg.window_h.max(500), cfg.window_x, cfg.window_y);
    let running = launcher::roblox_running();
    let rpc = discord::start();
    let afk = antiafk::start();
    wicon::start();
    let mut state = St {
        cfg,
        players,
        running,
        multi: None,
        closing: Default::default(),
        rpc,
        now_playing: None,
        play_start: None,
        afk,
        tray: None,
    };
    thread::spawn(accounts::purge_saved);
    state.push_rpc();
    state.apply_afk();
    if protocol::startup_on(&exe_path()) != state.cfg.start_with_windows {
        let _ = protocol::set_startup(&exe_path(), state.cfg.start_with_windows);
    }
    if shortcut::ensure(&exe_path(), !state.cfg.shortcut_made) && !state.cfg.shortcut_made {
        state.cfg.shortcut_made = true;
        settings::save(&state.cfg);
    }
    if state.cfg.multi_instance && set_multi(&mut state, true).is_err() {
        state.cfg.multi_instance = false;
    }
    if state.cfg.protocol && !protocol::is_ours(&exe_path()) {
        if let Ok(prev) = protocol::register(&exe_path()) {
            state.cfg.protocol_prev.extend(prev);
        }
    }
    let _ = fs::remove_dir_all(inbox());
    let st: Shared = Arc::new(Mutex::new(state));

    let event_loop = EventLoopBuilder::<Ev>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let mut wb = WindowBuilder::new()
        .with_title("styletrap")
        .with_inner_size(LogicalSize::new(ww, wh))
        .with_min_inner_size(LogicalSize::new(760u32, 500u32))
        .with_theme(Some(Theme::Dark))
        .with_decorations(false)
        .with_window_icon(Icon::from_rgba(ICON64.to_vec(), 64, 64).ok());
    if let (Some(x), Some(y)) = (wx, wy) {
        if x > -2000 && y > -2000 {
            wb = wb.with_position(LogicalPosition::new(x, y));
        }
    }
    let window = wb.build(&event_loop).expect("window");

    {
        use tao::platform::windows::WindowExtWindows;
        let (tray_tx, tray_rx) = std::sync::mpsc::channel::<tray::Cmd>();
        if let Ok(handle) = tray::start(window.hwnd() as isize, tray_tx).recv() {
            st.lock().unwrap().tray = Some(handle);
        }
        let px = proxy.clone();
        thread::spawn(move || {
            while let Ok(cmd) = tray_rx.recv() {
                let _ = px.send_event(match cmd {
                    tray::Cmd::Open => Ev::TrayOpen,
                    tray::Cmd::Quit => Ev::Quit,
                });
            }
        });
    }

    let mut ctx = WebContext::new(Some(settings::dir().join("webview")));
    let st_proto = st.clone();
    let px_ipc = proxy.clone();
    let webview = WebViewBuilder::new_with_web_context(&mut ctx)
        .with_url(APP_URL)
        .with_devtools(cfg!(debug_assertions))
        .with_background_color(bg)
        .with_hotkeys_zoom(false)
        .with_custom_protocol("st".into(), move |_id, req| serve(&st_proto, &req))
        .with_ipc_handler(move |req: Request<String>| {
            let _ = px_ipc.send_event(Ev::Ui(req.into_body()));
        })
        .with_navigation_handler(|u: String| u.starts_with(APP_URL))
        .build(&window)
        .expect("webview");

    {
        let px = proxy.clone();
        thread::spawn(move || loop {
            if let Ok(rd) = fs::read_dir(inbox()) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.extension().is_some_and(|x| x == "link") {
                        if let Ok(l) = fs::read_to_string(&p) {
                            let _ = fs::remove_file(&p);
                            if px.send_event(Ev::Link(l)).is_err() {
                                return;
                            }
                        }
                    }
                }
            }
            thread::sleep(Duration::from_millis(250));
        });
    }
    if let Some(l) = link {
        let _ = proxy.send_event(Ev::Link(l));
    }

    {
        let st = st.clone();
        thread::spawn(move || loop {
            thread::sleep(Duration::from_secs(3));
            let exe = exe_path();
            if !st.lock().unwrap().cfg.protocol || protocol::is_ours(&exe) {
                continue;
            }
            if let Ok(prev) = protocol::register(&exe) {
                let mut g = st.lock().unwrap();
                g.cfg.protocol_prev.extend(prev);
                settings::save(&g.cfg);
            }
        });
    }

    {
        let px = proxy.clone();
        thread::spawn(move || {
            let mut last = None;
            loop {
                let now = launcher::roblox_count();
                if last != Some(now) {
                    last = Some(now);
                    if px.send_event(Ev::Running(now)).is_err() {
                        break;
                    }
                }
                thread::sleep(Duration::from_secs(2));
            }
        });
    }

    {
        let st = st.clone();
        let px = proxy.clone();
        thread::spawn(move || {
            let mut tracker = sessions::Tracker::default();
            let mut users: std::collections::HashMap<u64, Value> = std::collections::HashMap::new();
            let mut prev: std::collections::HashSet<u32> = Default::default();
            let mut last_sent = String::new();
            let mut last_reconnect: Option<Instant> = None;
            let mut warned_dup = false;
            loop {
                thread::sleep(Duration::from_secs(3));
                let list = tracker.scan();
                let now: std::collections::HashSet<u32> = list.iter().map(|(p, _)| *p).collect();

                let gone: Vec<u32> = prev.difference(&now).copied().collect();
                prev = now;
                let (reconnect, closed_by_us) = {
                    let mut g = st.lock().unwrap();
                    let by_us = gone.iter().any(|p| g.closing.contains(p));
                    for p in &gone {
                        g.closing.remove(p);
                    }
                    (g.cfg.auto_reconnect, by_us)
                };
                let cooled = last_reconnect.is_none_or(|t| t.elapsed() > Duration::from_secs(30));
                if reconnect && !gone.is_empty() && !closed_by_us && cooled {
                    if let Some((place, job)) = launcher::last_session() {
                        last_reconnect = Some(Instant::now());
                        toast(&px, "Reconnecting…");
                        join(st.clone(), px.clone(), place, Some(job));
                    }
                }

                let view: Vec<Value> = list
                    .iter()
                    .map(|(pid, user)| {
                        let info = user.map(|id| {
                            users
                                .entry(id)
                                .or_insert_with(|| match accounts::user_info(id) {
                                    Some((name, display, avatar)) => json!({ "id": id, "name": name, "display": display, "avatar": avatar }),
                                    None => json!({ "id": id, "name": "", "display": format!("User {id}"), "avatar": "" }),
                                })
                                .clone()
                        });
                        json!({ "pid": pid, "user": info })
                    })
                    .collect();
                let mut seen = std::collections::HashSet::new();
                let dup = list.iter().filter_map(|(_, u)| *u).any(|id| !seen.insert(id));
                if dup && !warned_dup {
                    toast(&px, "Same account in two clients: Roblox will close one. Use a different account.");
                }
                warned_dup = dup;
                let text = Value::Array(view).to_string();
                if text != last_sent {
                    last_sent = text.clone();
                    js(&px, format!("ST.sessions({text})"));
                }
            }
        });
    }

    event_loop.run(move |event, _, cf| {
        *cf = ControlFlow::Wait;
        let _ = &ctx;
        match event {
            Event::UserEvent(Ev::Ui(body)) => on_ui(&st, &proxy, &window, &body),
            Event::UserEvent(Ev::Js(code)) => {
                let _ = webview.evaluate_script(&code);
            }
            Event::UserEvent(Ev::Link(uri)) => handle_link(st.clone(), proxy.clone(), uri),
            Event::UserEvent(Ev::TrayOpen) => {
                if let Some(tray) = st.lock().unwrap().tray {
                    tray.restore();
                }
            }
            Event::UserEvent(Ev::Running(count)) => {
                let on = count > 0;
                let was = {
                    let mut g = st.lock().unwrap();
                    let was = std::mem::replace(&mut g.running, on);
                    if !on {
                        g.now_playing = None;
                        g.play_start = None;
                    }
                    g.push_rpc();
                    was
                };
                let _ = webview.evaluate_script(&format!("ST.running({count})"));
                if was && !on {
                    {
                        let mut g = st.lock().unwrap();
                        if g.multi.as_ref().is_some_and(|l| l.late) {
                            g.multi = None;
                            let _ = set_multi(&mut g, true);
                        }
                    }
                    edit_flags(&st, &proxy, |_| {});
                }
            }
            Event::UserEvent(Ev::Bg(r)) => match r {
                Ok(path) => {
                    let mut g = st.lock().unwrap();
                    g.cfg.bg_path = path;
                    settings::save(&g.cfg);
                    let snap = g.snapshot();
                    drop(g);
                    let _ = webview.evaluate_script(&format!("ST.bg({snap})"));
                }
                Err(e) => {
                    let _ = webview.evaluate_script(&format!("ST.toast({})", json!(e)));
                }
            },
            Event::UserEvent(Ev::Import(r)) => match r {
                Ok(flags) => {
                    let n = flags.len();
                    edit_flags(&st, &proxy, |f| f.extend(flags));
                    toast(&proxy, &format!("{n} flags imported"));
                }
                Err(e) => toast(&proxy, &e),
            },
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                let hide = {
                    let g = st.lock().unwrap();
                    g.tray.filter(|_| g.cfg.minimize_to_tray)
                };
                match hide {
                    Some(tray) => tray.hide_to_tray(),
                    None => {
                        save_window(&st, &window);
                        settings::save(&st.lock().unwrap().cfg);
                        *cf = ControlFlow::Exit;
                    }
                }
            }
            Event::UserEvent(Ev::Quit) => {
                save_window(&st, &window);
                settings::save(&st.lock().unwrap().cfg);
                *cf = ControlFlow::Exit;
            }
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => {
                let _ = webview.evaluate_script(&format!("ST.wstate({})", window.is_maximized()));
            }
            _ => {}
        }
    });
}
