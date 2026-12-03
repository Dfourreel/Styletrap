use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub type Flags = BTreeMap<String, String>;

pub struct Player {
    pub dir: PathBuf,
    pub source: &'static str,
}

impl Player {
    pub fn version(&self) -> String {
        self.dir.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string()
    }
    pub fn settings_dir(&self) -> PathBuf {
        self.dir.join("ClientSettings")
    }
    pub fn file(&self) -> PathBuf {
        self.settings_dir().join("ClientAppSettings.json")
    }
}

fn roots() -> Vec<(PathBuf, &'static str)> {
    let mut v = Vec::new();
    let mut add = |var: &str, sub: &[&str], name: &'static str| {
        if let Ok(base) = env::var(var) {
            let mut p = PathBuf::from(base);
            for s in sub {
                p.push(s);
            }
            v.push((p, name));
        }
    };
    add("LOCALAPPDATA", &["Roblox", "Versions"], "Roblox");
    add("ProgramFiles(x86)", &["Roblox", "Versions"], "Roblox");
    add("ProgramFiles", &["Roblox", "Versions"], "Roblox");
    add("LOCALAPPDATA", &["Bloxstrap", "Versions"], "Bloxstrap");
    add("LOCALAPPDATA", &["Fishstrap", "Versions"], "Fishstrap");
    add("LOCALAPPDATA", &["styletrap", "Versions"], "styletrap");
    v
}

fn link_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for e in fs::read_dir(src)?.flatten() {
        let (from, to) = (e.path(), dst.join(e.file_name()));
        if e.file_type()?.is_dir() {
            if e.file_name() != "ClientSettings" {
                link_tree(&from, &to)?;
            }
        } else if fs::hard_link(&from, &to).is_err() {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

pub fn mirror(src: &Path, slot: usize) -> Option<PathBuf> {
    let base = PathBuf::from(env::var("LOCALAPPDATA").ok()?).join("styletrap").join("Versions");
    let ver = src.file_name()?.to_str()?.to_string();
    let dst = base.join(format!("{ver}-{slot}"));
    if dst.join("RobloxPlayerBeta.exe").exists() {
        return Some(dst);
    }
    if let Ok(rd) = fs::read_dir(&base) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with(&ver) {
                continue;
            }
            let exe = e.path().join("RobloxPlayerBeta.exe");
            if !exe.exists() || fs::remove_file(&exe).is_ok() {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }
    let tmp = base.join(format!("{ver}-{slot}.tmp"));
    let _ = fs::remove_dir_all(&tmp);
    link_tree(src, &tmp).ok()?;
    fs::rename(&tmp, &dst).ok()?;
    Some(dst)
}

pub fn detect() -> Vec<Player> {
    let mut found: Vec<(SystemTime, Player)> = Vec::new();
    for (root, source) in roots() {
        let Ok(rd) = fs::read_dir(&root) else { continue };
        for e in rd.flatten() {
            let dir = e.path();
            let exe = dir.join("RobloxPlayerBeta.exe");
            let Ok(t) = fs::metadata(&exe).and_then(|m| m.modified()) else { continue };
            if !found.iter().any(|(_, p)| p.dir == dir) {
                found.push((t, Player { dir, source }));
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, p)| p).collect()
}

pub fn value_str(v: &Value) -> Option<String> {
    Some(match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    })
}

pub fn parse(json: &str) -> Result<Flags, String> {
    let v: Value = serde_json::from_str(json.trim_start_matches('\u{feff}')).map_err(|e| format!("Invalid JSON: {e}"))?;
    match v {
        Value::Object(map) => Ok(from_map(&map)),
        Value::Array(items) => Ok(items
            .iter()
            .filter(|o| o.get("enabled").and_then(Value::as_bool) != Some(false))
            .filter_map(|o| {
                let k = ["name", "key", "flag"].iter().find_map(|f| o.get(*f)?.as_str())?;
                Some((k.to_string(), value_str(o.get("value")?)?))
            })
            .filter(|(k, _)| valid_key(k))
            .collect()),
        _ => Err("Expected a JSON object or list of flags".into()),
    }
}

pub fn from_map(map: &Map<String, Value>) -> Flags {
    map.iter()
        .filter(|(k, _)| valid_key(k))
        .filter_map(|(k, v)| Some((k.clone(), value_str(v)?)))
        .collect()
}

pub fn valid_key(k: &str) -> bool {
    !k.is_empty() && k.len() <= 200 && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub fn read(p: &Player) -> Flags {
    fs::read_to_string(p.file()).ok().and_then(|s| parse(&s).ok()).unwrap_or_default()
}

pub fn to_json(flags: &Flags) -> String {
    let obj: Map<String, Value> = flags.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect();
    serde_json::to_string_pretty(&Value::Object(obj)).unwrap_or_else(|_| "{}".into())
}

fn write_one(dir: &Path, file: &Path, json: &str) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let tmp = file.with_extension("json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, file)
}

pub fn strap_targets() -> Vec<(&'static str, PathBuf)> {
    let Ok(la) = env::var("LOCALAPPDATA") else { return Vec::new() };
    ["Bloxstrap", "Fishstrap"]
        .into_iter()
        .map(|n| (n, PathBuf::from(&la).join(n)))
        .filter(|(n, d)| d.join(format!("{n}.exe")).exists() || d.join("Settings.json").exists())
        .map(|(n, d)| (n, d.join("Modifications").join("ClientSettings")))
        .collect()
}

pub struct Written {
    pub installs: usize,
    pub straps: Vec<&'static str>,
}

pub fn write_all(players: &[Player], flags: &Flags) -> Result<Written, String> {
    let json = to_json(flags);
    let mut w = Written { installs: 0, straps: Vec::new() };
    let mut err = None;
    for p in players {
        match write_one(&p.settings_dir(), &p.file(), &json) {
            Ok(()) => w.installs += 1,
            Err(e) => err = err.or(Some(format!("{} : {e}", p.dir.display()))),
        }
    }
    for (name, dir) in strap_targets() {
        match write_one(&dir, &dir.join("ClientAppSettings.json"), &json) {
            Ok(()) => w.straps.push(name),
            Err(e) => err = err.or(Some(format!("{name} : {e}"))),
        }
    }
    match err {
        Some(e) if w.installs == 0 && w.straps.is_empty() => Err(e),
        _ => Ok(w),
    }
}

pub const FPS_FLAG: &str = "DFIntTaskSchedulerTargetFps";

pub fn global_settings() -> Option<PathBuf> {
    let p = PathBuf::from(env::var("LOCALAPPDATA").ok()?).join("Roblox").join("GlobalBasicSettings_13.xml");
    p.exists().then_some(p)
}

pub type GameSetting = (&'static str, &'static str, String);

fn value_span(xml: &str, kind: &str, name: &str) -> Option<(usize, usize)> {
    let open = format!("<{kind} name=\"{name}\">");
    let start = xml.find(&open)? + open.len();
    let end = start + xml[start..].find(&format!("</{kind}>"))?;
    Some((start, end))
}

pub fn read_game(kind: &str, name: &str) -> Option<String> {
    let xml = fs::read_to_string(global_settings()?).ok()?;
    let (s, e) = value_span(&xml, kind, name)?;
    Some(xml[s..e].trim().to_string())
}

pub fn read_cap() -> Option<i64> {
    read_game("int", "FramerateCap")?.parse().ok()
}

pub fn write_game(entries: &[GameSetting]) -> Result<(), String> {
    let path = global_settings().ok_or("GlobalBasicSettings_13.xml not found")?;
    let original = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let xml = edit_xml(&original, entries)?;
    if xml != original {
        let tmp = path.with_extension("xml.tmp");
        fs::write(&tmp, xml).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn edit_xml(xml: &str, entries: &[GameSetting]) -> Result<String, String> {
    let mut xml = xml.to_string();
    for (kind, name, value) in entries {
        xml = match value_span(&xml, kind, name) {
            Some((s, e)) => format!("{}{value}{}", &xml[..s], &xml[e..]),
            None => {
                let i = xml.find("</Properties>").ok_or("Unexpected XML layout")?;
                format!("{}\t<{kind} name=\"{name}\">{value}</{kind}>\n\t\t{}", &xml[..i], &xml[i..])
            }
        };
    }
    Ok(xml)
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = "<roblox>\n\t<Item class=\"UserGameSettings\">\n\t\t<Properties>\n\t\t\t<int name=\"FramerateCap\">240</int>\n\t\t\t<int name=\"GraphicsQualityLevel\">21</int>\n\t\t\t<bool name=\"ReducedMotion\">false</bool>\n\t\t\t<token name=\"SavedQualityLevel\">10</token>\n\t\t</Properties>\n\t</Item>\n</roblox>";

    #[test]
    fn min_effects_then_restore_round_trips() {
        let q = quality_for("min").unwrap();
        let set: Vec<GameSetting> =
            QUALITY_KEYS.iter().zip(q).map(|((k, n), v)| (*k, *n, v.to_string())).collect();
        let low = edit_xml(XML, &set).unwrap();
        assert_eq!(value_span(&low, "token", "SavedQualityLevel").map(|(s, e)| &low[s..e]), Some("1"));
        assert_eq!(value_span(&low, "int", "GraphicsQualityLevel").map(|(s, e)| &low[s..e]), Some("1"));
        assert_eq!(value_span(&low, "bool", "ReducedMotion").map(|(s, e)| &low[s..e]), Some("true"));
        assert!(low.contains("<int name=\"FramerateCap\">240</int>"));

        let back: Vec<GameSetting> = QUALITY_KEYS
            .iter()
            .zip(["10", "21", "false"])
            .map(|((k, n), v)| (*k, *n, v.to_string()))
            .collect();
        assert_eq!(edit_xml(&low, &back).unwrap(), XML);
    }

    #[test]
    fn missing_entry_is_inserted_inside_properties() {
        let out = edit_xml(XML, &[("int", "Brand", "7".into())]).unwrap();
        let i = out.find("<int name=\"Brand\">7</int>").unwrap();
        assert!(i < out.find("</Properties>").unwrap());
    }
}

pub fn quality_for(fx: &str) -> Option<[&'static str; 3]> {
    match fx {
        "reduced" => Some(["3", "5", "false"]),
        "min" => Some(["1", "1", "true"]),
        _ => None,
    }
}

pub const QUALITY_KEYS: [(&str, &str); 3] =
    [("token", "SavedQualityLevel"), ("int", "GraphicsQualityLevel"), ("bool", "ReducedMotion")];

#[cfg(test)]
mod mirror_tests {
    #[test]
    fn mirrors_newest_install_with_links() {
        let Some(src) = super::detect().into_iter().find(|p| p.source != "styletrap") else { return };
        let t = std::time::Instant::now();
        let dst = super::mirror(&src.dir, 99).expect("mirror");
        println!("mirrored {} -> {} in {:?}", src.dir.display(), dst.display(), t.elapsed());
        assert!(dst.join("RobloxPlayerBeta.exe").exists());
        assert!(super::mirror(&src.dir, 99).is_some());
        std::fs::remove_dir_all(&dst).unwrap();
    }
}

#[cfg(test)]
mod list_format_tests {
    #[test]
    fn reads_name_value_lists() {
        let f = super::parse(r#"[{"name":"FFlagA","value":"False","enabled":true},{"name":"FIntB","value":"5","enabled":false},{"name":"DFIntC","value":7}]"#).unwrap();
        assert_eq!(f.get("FFlagA").map(String::as_str), Some("False"));
        assert!(!f.contains_key("FIntB"));
        assert_eq!(f.get("DFIntC").map(String::as_str), Some("7"));
    }

    #[test]
    fn reads_users_desktop_file() {
        let Ok(t) = std::fs::read_to_string(r"C:\Users\spoty\Desktop\fastflag.json") else { return };
        let f = super::parse(&t).unwrap();
        println!("desktop file: {} flags", f.len());
        assert!(f.len() > 1900);
    }
}
