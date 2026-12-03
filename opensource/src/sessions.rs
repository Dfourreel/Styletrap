use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

const NO_WINDOW: u32 = 0x0800_0000;

pub fn pids() -> Vec<u32> {
    let Ok(o) = Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq RobloxPlayerBeta.exe", "/NH", "/FO", "CSV"])
        .creation_flags(NO_WINDOW)
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| l.split("\",\"").nth(1).and_then(|p| p.trim_matches('"').parse().ok()))
        .collect()
}

pub fn kill(pid: u32) {
    let _ = Command::new("taskkill").args(["/PID", &pid.to_string(), "/F"]).creation_flags(NO_WINDOW).output();
}

fn started(pid: u32) -> Option<SystemTime> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u).is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return None;
        }
        let ticks = ((c.dwHighDateTime as u64) << 32) | c.dwLowDateTime as u64;
        let since_unix = ticks.checked_sub(116_444_736_000_000_000)?;
        Some(UNIX_EPOCH + Duration::from_nanos(since_unix * 100))
    }
}

fn player_logs() -> Vec<(SystemTime, PathBuf)> {
    let Ok(base) = std::env::var("LOCALAPPDATA") else { return Vec::new() };
    let Ok(rd) = std::fs::read_dir(PathBuf::from(base).join("Roblox").join("logs")) else { return Vec::new() };
    rd.flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.ends_with(".log") && n.contains("_Player_") && !n.contains("CrashHandler")
        })
        .filter_map(|e| Some((e.metadata().ok()?.created().ok()?, e.path())))
        .collect()
}

fn user_in(log: &PathBuf) -> Option<u64> {
    let bytes = std::fs::read(log).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let i = text.rfind("userid:")? + "userid:".len();
    text[i..].chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok()
}

fn gap(log: SystemTime, start: SystemTime) -> Option<Duration> {
    match log.duration_since(start) {
        Ok(d) if d < Duration::from_secs(60) => Some(d),
        Ok(_) => None,
        Err(e) if e.duration() < Duration::from_secs(3) => Some(Duration::ZERO),
        Err(_) => None,
    }
}

#[derive(Default)]
pub struct Tracker {
    logs: HashMap<u32, PathBuf>,
}

impl Tracker {
    pub fn scan(&mut self) -> Vec<(u32, Option<u64>)> {
        let pids = pids();
        self.logs.retain(|pid, _| pids.contains(pid));
        let mut all: Option<Vec<(SystemTime, PathBuf)>> = None;
        let mut out = Vec::new();
        for pid in pids {
            if !self.logs.contains_key(&pid) {
                if let Some(start) = started(pid) {
                    let logs = all.get_or_insert_with(player_logs);
                    let taken: Vec<&PathBuf> = self.logs.values().collect();
                    let best = logs
                        .iter()
                        .filter(|(_, p)| !taken.contains(&p))
                        .filter_map(|(t, p)| gap(*t, start).map(|d| (d, p.clone())))
                        .min_by_key(|(d, _)| *d);
                    if let Some((_, p)) = best {
                        self.logs.insert(pid, p);
                    }
                }
            }
            out.push((pid, self.logs.get(&pid).and_then(user_in)));
        }
        out
    }
}
