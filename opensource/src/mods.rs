use crate::fastflags::{strap_targets, Player};
use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

pub const CURSOR: [&str; 3] = [
    "content/textures/Cursors/KeyboardMouse/ArrowCursor.png",
    "content/textures/Cursors/KeyboardMouse/ArrowFarCursor.png",
    "content/textures/MouseLockedCursor.png",
];
pub const DEATH: [&str; 1] = ["content/sounds/ouch.ogg"];

pub fn cursor_split(target: &str) -> (Vec<&'static str>, Vec<&'static str>) {
    let (arrows, lock) = (&CURSOR[..2], &CURSOR[2..]);
    match target {
        "lock" => (lock.to_vec(), arrows.to_vec()),
        "cursor" => (arrows.to_vec(), lock.to_vec()),
        _ => (CURSOR.to_vec(), Vec::new()),
    }
}

pub fn apply_cursor(png: &[u8], target: &str, players: &[Player]) -> Result<usize, String> {
    let (to_set, to_restore) = cursor_split(target);
    restore(&to_restore, players);
    apply(&to_set, png, players)
}

pub fn put(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(d) = path.parent() {
        fs::create_dir_all(d)?;
    }
    let _ = fs::remove_file(path);
    fs::write(path, bytes)
}

fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s: OsString = p.as_os_str().to_owned();
    s.push(suffix);
    s.into()
}

pub fn apply(rels: &[&str], bytes: &[u8], players: &[Player]) -> Result<usize, String> {
    let mut done = 0;
    for p in players {
        let mut ok = true;
        for rel in rels {
            let f = p.dir.join(rel);
            if fs::read(&f).is_ok_and(|b| b == bytes) {
                continue;
            }
            let bak = with_suffix(&f, ".st-backup");
            if f.exists() && !bak.exists() && fs::copy(&f, &bak).is_err() {
                ok = false;
                continue;
            }
            if put(&f, bytes).is_err() {
                ok = false;
            }
        }
        if ok {
            done += 1;
        }
    }
    for (_, cs) in strap_targets() {
        let Some(mods) = cs.parent() else { continue };
        for rel in rels {
            let f = mods.join(rel);
            if !fs::read(&f).is_ok_and(|b| b == bytes) && put(&f, bytes).is_ok() {
                let _ = put(&with_suffix(&f, ".styletrap"), b"");
            }
        }
    }
    if done == 0 {
        return Err("No install could be changed (close Roblox and retry)".into());
    }
    Ok(done)
}

pub fn restore(rels: &[&str], players: &[Player]) {
    for p in players {
        for rel in rels {
            let f = p.dir.join(rel);
            let bak = with_suffix(&f, ".st-backup");
            if bak.exists() {
                let _ = fs::remove_file(&f);
                let _ = fs::rename(&bak, &f);
            }
        }
    }
    for (_, cs) in strap_targets() {
        let Some(mods) = cs.parent() else { continue };
        for rel in rels {
            let f = mods.join(rel);
            let mark = with_suffix(&f, ".styletrap");
            if mark.exists() {
                let _ = fs::remove_file(&f);
                let _ = fs::remove_file(mark);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_then_restores_without_touching_linked_original() {
        let root = std::env::temp_dir().join(format!("st-mods-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        let rel = "content/sounds/ouch.ogg";
        fs::create_dir_all(a.join("content/sounds")).unwrap();
        fs::write(a.join(rel), b"original").unwrap();
        fs::create_dir_all(b.join("content/sounds")).unwrap();
        fs::hard_link(a.join(rel), b.join(rel)).unwrap();

        let copy = [Player { dir: b.clone(), source: "styletrap" }];
        apply(&[rel], b"custom", &copy).unwrap();
        assert_eq!(fs::read(b.join(rel)).unwrap(), b"custom");
        assert_eq!(fs::read(a.join(rel)).unwrap(), b"original", "linked original must stay");

        restore(&[rel], &copy);
        assert_eq!(fs::read(b.join(rel)).unwrap(), b"original");
        let _ = fs::remove_dir_all(&root);
    }
}
