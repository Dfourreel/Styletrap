use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

const NO_WINDOW: u32 = 0x0800_0000;

pub fn open_uri(uri: &str) -> bool {
    Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", uri])
        .creation_flags(NO_WINDOW)
        .spawn()
        .is_ok()
}

pub fn launch_player(exe: &Path, uri: Option<&str>) -> bool {
    exe.exists()
        && Command::new(exe)
            .arg(uri.unwrap_or("--app"))
            .current_dir(exe.parent().unwrap_or(exe))
            .spawn()
            .is_ok()
}

pub fn spawn_player(exe: &Path, args: &[String]) -> Option<std::process::Child> {
    if !exe.exists() {
        return None;
    }
    Command::new(exe).args(args).current_dir(exe.parent().unwrap_or(exe)).spawn().ok()
}

pub fn last_session() -> Option<(String, String)> {
    let dir = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").ok()?).join("Roblox").join("logs");
    let newest = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "log"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max_by_key(|(t, _)| *t)?
        .1;
    let text = std::fs::read_to_string(&newest).ok()?;
    let marker = "Joining game '";
    let i = text.rfind(marker)? + marker.len();
    let rest = &text[i..];
    let job: String = rest.chars().take_while(|&c| c != '\'').collect();
    let after = rest.find("place ")? + "place ".len();
    let place: String = rest[after..].chars().take_while(|c| c.is_ascii_digit()).collect();
    (!job.is_empty() && !place.is_empty()).then_some((place, job))
}

pub fn kill_roblox() {
    let _ = Command::new("taskkill")
        .args(["/IM", "RobloxPlayerBeta.exe", "/F"])
        .creation_flags(NO_WINDOW)
        .output();
}

pub fn open_folder(dir: &Path) {
    let _ = Command::new("explorer").arg(dir).spawn();
}

pub fn roblox_count() -> usize {
    Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq RobloxPlayerBeta.exe", "/NH", "/FO", "CSV"])
        .creation_flags(NO_WINDOW)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).matches("\"RobloxPlayerBeta.exe\"").count())
        .unwrap_or(0)
}

pub fn roblox_running() -> bool {
    roblox_count() > 0
}

pub fn place_id(input: &str) -> Option<String> {
    let s = input.trim();
    let digits = if let Some(i) = s.find("/games/") {
        &s[i + 7..]
    } else if let Some(i) = s.find("placeId=") {
        &s[i + 8..]
    } else {
        s
    };
    let id: String = digits.chars().take_while(|c| c.is_ascii_digit()).collect();
    (!id.is_empty() && id.len() <= 20).then_some(id)
}
