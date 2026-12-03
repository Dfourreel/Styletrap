use crate::fastflags::Flags;
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub theme: String,
    pub font: String,
    pub game_font: String,
    pub game_font_label: String,
    pub cursor: serde_json::Value,
    pub death_sound: String,
    pub death_sound_label: String,
    pub bg_path: String,
    pub bg_blur: u32,
    pub bg_dim: u32,
    pub write_flags: bool,
    pub launch_method: String,
    pub close_on_launch: bool,
    pub multi_instance: bool,
    pub protocol: bool,
    pub protocol_prev: std::collections::BTreeMap<String, String>,
    pub discord_rpc: bool,
    pub last_place: String,
    pub sync_fps_cap: bool,
    pub orig_fps_cap: Option<i64>,
    pub combat_fx: String,
    pub orig_quality: Option<[String; 3]>,
    pub minimize_to_tray: bool,
    pub auto_reconnect: bool,
    pub start_with_windows: bool,
    pub shortcut_made: bool,
    pub antiafk: bool,
    pub antiafk_mins: u32,
    pub profiles: std::collections::BTreeMap<String, Flags>,
    pub flags: Flags,
    pub window_w: u32,
    pub window_h: u32,
    pub window_x: Option<i32>,
    pub window_y: Option<i32>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "noir".into(),
            font: "system".into(),
            game_font: String::new(),
            game_font_label: String::new(),
            cursor: serde_json::Value::Null,
            death_sound: String::new(),
            death_sound_label: String::new(),
            bg_path: String::new(),
            bg_blur: 0,
            bg_dim: 40,
            write_flags: true,
            launch_method: "auto".into(),
            close_on_launch: false,
            multi_instance: false,
            protocol: false,
            protocol_prev: Default::default(),
            discord_rpc: true,
            last_place: String::new(),
            sync_fps_cap: true,
            orig_fps_cap: None,
            combat_fx: "normal".into(),
            orig_quality: None,
            minimize_to_tray: false,
            auto_reconnect: false,
            start_with_windows: false,
            shortcut_made: false,
            antiafk: false,
            antiafk_mins: 10,
            profiles: Default::default(),
            flags: Flags::new(),
            window_w: 980,
            window_h: 640,
            window_x: None,
            window_y: None,
        }
    }
}

pub const THEMES: [(&str, (u8, u8, u8)); 5] = [
    ("noir", (0, 0, 0)),
    ("graphite", (0x18, 0x19, 0x1b)),
    ("minuit", (0x06, 0x0a, 0x12)),
    ("rose", (0x0c, 0x06, 0x09)),
    ("papier", (0xf5, 0xf4, 0xf0)),
];

pub fn theme_ok(id: &str) -> bool {
    THEMES.iter().any(|(t, _)| *t == id)
}

pub fn theme_rgba(id: &str) -> (u8, u8, u8, u8) {
    let (r, g, b) = THEMES.iter().find(|(t, _)| *t == id).map(|t| t.1).unwrap_or((0, 0, 0));
    (r, g, b, 255)
}

pub fn dir() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_else(|_| ".".into())).join("styletrap")
}

pub fn load() -> Settings {
    let mut s: Settings = fs::read_to_string(dir().join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if !theme_ok(&s.theme) {
        s.theme = "noir".into();
    }
    s
}

pub fn save(s: &Settings) {
    let d = dir();
    let _ = fs::create_dir_all(&d);
    if let Ok(json) = serde_json::to_string_pretty(s) {
        let tmp = d.join("settings.json.tmp");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(tmp, d.join("settings.json"));
        }
    }
}
