use std::collections::BTreeMap;
use windows::{
    core::{HSTRING, PCWSTR},
    Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegGetValueW, RegSetValueExW, HKEY, HKEY_CLASSES_ROOT,
        HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
    },
};

const SCHEMES: [&str; 2] = ["roblox-player", "roblox"];
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

pub fn set_startup(exe: &str, on: bool) -> Result<(), String> {
    unsafe {
        if on {
            write(RUN_KEY, Some("styletrap"), &format!("\"{exe}\""))
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), &HSTRING::from("styletrap"));
            Ok(())
        }
    }
}

pub fn startup_on(exe: &str) -> bool {
    read_default_value(HKEY_CURRENT_USER, RUN_KEY, "styletrap")
        .is_some_and(|c| c.to_lowercase().contains(&exe.to_lowercase()))
}

fn read_default(root: HKEY, sub: &str) -> Option<String> {
    let sub = HSTRING::from(sub);
    let mut size = 0u32;
    unsafe {
        if RegGetValueW(root, &sub, PCWSTR::null(), RRF_RT_REG_SZ, None, None, Some(&mut size)).is_err() {
            return None;
        }
        let mut buf = vec![0u16; size as usize / 2 + 1];
        if RegGetValueW(root, &sub, PCWSTR::null(), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut size))
            .is_err()
        {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }
}

fn read_default_value(root: HKEY, sub: &str, name: &str) -> Option<String> {
    let (sub, name) = (HSTRING::from(sub), HSTRING::from(name));
    let mut size = 0u32;
    unsafe {
        if RegGetValueW(root, &sub, PCWSTR(name.as_ptr()), RRF_RT_REG_SZ, None, None, Some(&mut size)).is_err() {
            return None;
        }
        let mut buf = vec![0u16; size as usize / 2 + 1];
        if RegGetValueW(root, &sub, PCWSTR(name.as_ptr()), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut size)).is_err() {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }
}

fn write(sub: &str, name: Option<&str>, value: &str) -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(sub),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        )
        .ok()
        .map_err(|e| e.message())?;
        let wide: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
        let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
        let name = name.map(HSTRING::from);
        let r = RegSetValueExW(key, name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr())), None, REG_SZ, Some(bytes));
        let _ = RegCloseKey(key);
        r.ok().map_err(|e| e.message())
    }
}

fn command_of(scheme: &str) -> Option<String> {
    read_default(HKEY_CLASSES_ROOT, &format!("{scheme}\\shell\\open\\command"))
}

pub fn is_ours(exe: &str) -> bool {
    SCHEMES.iter().all(|s| command_of(s).is_some_and(|c| c.to_lowercase().contains(&exe.to_lowercase())))
}

pub fn register(exe: &str) -> Result<BTreeMap<String, String>, String> {
    let mut previous = BTreeMap::new();
    for s in SCHEMES {
        if let Some(cmd) = command_of(s).filter(|c| !c.to_lowercase().contains("styletrap")) {
            previous.insert(s.to_string(), cmd);
        }
        let base = format!("Software\\Classes\\{s}");
        write(&base, None, "URL: Roblox Protocol")?;
        write(&base, Some("URL Protocol"), "")?;
        write(&format!("{base}\\shell\\open\\command"), None, &format!("\"{exe}\" \"%1\""))?;
    }
    Ok(previous)
}

pub fn restore(previous: &BTreeMap<String, String>) -> Result<(), String> {
    for (scheme, cmd) in previous {
        write(&format!("Software\\Classes\\{scheme}\\shell\\open\\command"), None, cmd)?;
    }
    Ok(())
}

pub fn is_link(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    l.starts_with("roblox-player:") || l.starts_with("roblox:")
}

pub fn without_inapp(uri: &str) -> String {
    uri.split('+').filter(|p| !p.starts_with("LaunchExp:")).collect::<Vec<_>>().join("+")
}

pub fn place_of(uri: &str) -> Option<String> {
    for tag in ["placeId%3D", "placeId=", "placeId%3A", "placeId:"] {
        if let Some(i) = uri.find(tag) {
            let id: String = uri[i + tag.len()..].chars().take_while(|c| c.is_ascii_digit()).collect();
            if !id.is_empty() {
                return Some(id);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn website_link_loses_inapp_only() {
        let uri = "roblox-player:1+launchmode:play+gameinfo:T+launchtime:1+LaunchExp:InApp+browsertrackerid:9";
        assert_eq!(without_inapp(uri), "roblox-player:1+launchmode:play+gameinfo:T+launchtime:1+browsertrackerid:9");
    }

    #[test]
    fn reads_current_link_handler() {
        let cmd = command_of("roblox-player");
        println!("roblox-player handler: {cmd:?}");
        assert!(cmd.is_some_and(|c| c.contains("%1")));
    }

    #[test]
    fn recognises_roblox_links() {
        assert!(is_link("roblox-player:1+x") && is_link("roblox://experiences/start") && !is_link("https://x"));
        assert_eq!(place_of("roblox://experiences/start?placeId=123&x=1").as_deref(), Some("123"));
    }
}
