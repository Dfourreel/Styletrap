use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::Deserialize;
use serde_json::Value;
use std::{fs, path::PathBuf, time::Duration};
use windows::Win32::{
    Foundation::{LocalFree, HLOCAL},
    Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB},
};

#[derive(Deserialize)]
struct Saved {
    secret: String,
}

fn path() -> PathBuf {
    crate::settings::dir().join("accounts.json")
}

pub fn purge_saved() {
    let p = path();
    let Ok(text) = fs::read_to_string(&p) else { return };
    let list: Vec<Saved> = serde_json::from_str(&text).unwrap_or_default();
    let _ = fs::remove_file(&p);
    for s in list {
        let cookie = B64.decode(&s.secret).ok().and_then(|raw| dpapi(&raw, false).ok()).and_then(|b| String::from_utf8(b).ok());
        if let Some(c) = cookie {
            logout(&c);
        }
    }
}

pub fn user_info(id: u64) -> Option<(String, String, String)> {
    let u = get_json(&format!("https://users.roblox.com/v1/users/{id}"), None).ok()?;
    let avatar = get_json(
        &format!("https://thumbnails.roblox.com/v1/users/avatar-headshot?userIds={id}&size=150x150&format=Png"),
        None,
    )
    .ok()
    .and_then(|v| v["data"][0]["imageUrl"].as_str().map(String::from))
    .unwrap_or_default();
    Some((u["name"].as_str()?.to_string(), u["displayName"].as_str().unwrap_or("").to_string(), avatar))
}

fn dpapi(data: &[u8], encrypt: bool) -> Result<Vec<u8>, String> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if encrypt {
            CryptProtectData(&input, None, None, None, None, 0, &mut out)
        } else {
            CryptUnprotectData(&input, None, None, None, None, 0, &mut out)
        }
        .map_err(|e| e.message())?;
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut _)));
        Ok(bytes)
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).redirects(0).build()
}

fn short(r: ureq::Response) -> String {
    r.into_string().unwrap_or_default().chars().take(140).collect()
}

fn throttle() {
    use std::sync::Mutex;
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    const GAP: Duration = Duration::from_millis(350);
    let mut g = LAST.lock().unwrap();
    if let Some(t) = *g {
        let since = t.elapsed();
        if since < GAP {
            std::thread::sleep(GAP - since);
        }
    }
    *g = Some(std::time::Instant::now());
}

fn retry_after(r: &ureq::Response) -> Duration {
    let secs = r.header("retry-after").and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(4).clamp(1, 15);
    Duration::from_secs(secs)
}

fn post(url: &str, cookie: Option<&str>, headers: &[(&str, &str)], body: &str) -> Result<ureq::Response, String> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static TOKENS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
    let key: String = cookie.map(|c| c.chars().rev().take(48).collect()).unwrap_or_default();
    let cached = |k: &str| TOKENS.lock().unwrap().as_ref().and_then(|m| m.get(k).cloned());
    let remember = |k: &str, t: &str| {
        TOKENS.lock().unwrap().get_or_insert_with(HashMap::new).insert(k.to_string(), t.to_string());
    };
    let mut token = cached(&key).unwrap_or_default();
    let mut attempts = 0;
    loop {
        attempts += 1;
        if attempts > 7 {
            return Err("Roblox kept rate-limiting the request".into());
        }
        throttle();
        let mut req = agent()
            .post(url)
            .set("Content-Type", "application/json")
            .set("Referer", "https://www.roblox.com/")
            .set("Origin", "https://www.roblox.com")
            .set("User-Agent", "Roblox/WinInet");
        if let Some(c) = cookie {
            req = req.set("Cookie", &format!(".ROBLOSECURITY={c}"));
        }
        for (k, v) in headers {
            req = req.set(k, v);
        }
        if !token.is_empty() {
            req = req.set("x-csrf-token", &token);
        }
        match req.send_string(body) {
            Ok(r) => {
                if !token.is_empty() {
                    remember(&key, &token);
                }
                return Ok(r);
            }
            Err(ureq::Error::Status(403, r)) if r.header("x-csrf-token").is_some_and(|t| t != token) => {
                token = r.header("x-csrf-token").unwrap().to_string();
                remember(&key, &token);
            }
            Err(ureq::Error::Status(429, r)) => std::thread::sleep(retry_after(&r)),
            Err(ureq::Error::Status(code, r)) => return Err(format!("Roblox HTTP {code}: {}", short(r))),
            Err(e) => return Err(e.to_string()),
        }
    }
}

fn get_json(url: &str, cookie: Option<&str>) -> Result<Value, String> {
    for attempt in 0..4 {
        if cookie.is_some() {
            throttle();
        }
        let mut req = agent().get(url);
        if let Some(c) = cookie {
            req = req.set("Cookie", &format!(".ROBLOSECURITY={c}")).set("User-Agent", "Roblox/WinInet");
        }
        match req.call() {
            Ok(r) => return r.into_string().map_err(|e| e.to_string()).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string())),
            Err(ureq::Error::Status(429, r)) if attempt < 3 => std::thread::sleep(retry_after(&r)),
            Err(ureq::Error::Status(code, r)) => return Err(format!("Roblox HTTP {code}: {}", short(r))),
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("Roblox rate-limited the request".into())
}

fn logout(cookie: &str) {
    let _ = post("https://auth.roblox.com/v2/logout", Some(cookie), &[], "");
}

pub fn game_name(place: &str) -> Option<String> {
    let u = get_json(&format!("https://apis.roblox.com/universes/v1/places/{place}/universe"), None).ok()?;
    let universe = u["universeId"].as_u64()?;
    let g = get_json(&format!("https://games.roblox.com/v1/games?universeIds={universe}"), None).ok()?;
    g["data"][0]["name"].as_str().map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_round_trip() {
        let secret = b"_|WARNING:-DO-NOT-SHARE-THIS|_fake";
        let enc = dpapi(secret, true).unwrap();
        assert_ne!(enc.as_slice(), secret.as_slice());
        assert_eq!(dpapi(&enc, false).unwrap(), secret);
    }
}
