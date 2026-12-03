use crate::fastflags::{strap_targets, Player};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

const NAME: &str = "StyletrapFont";
const BACKUP: &str = "families.st-backup";
const MARKER: &str = ".styletrap";

pub fn ext_of(p: &Path) -> Option<String> {
    let e = p.extension()?.to_str()?.to_ascii_lowercase();
    ["ttf", "otf"].contains(&e.as_str()).then_some(e)
}

fn copy_jsons(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)?.flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "json") {
            let _ = fs::remove_file(to.join(e.file_name()));
            fs::copy(&p, to.join(e.file_name()))?;
        }
    }
    Ok(())
}

fn rewrite(src: &Path, out: &Path, asset: &str) -> std::io::Result<usize> {
    fs::create_dir_all(out)?;
    let mut n = 0;
    for e in fs::read_dir(src)?.flatten() {
        let p = e.path();
        if !p.extension().is_some_and(|x| x == "json") {
            continue;
        }
        let Ok(mut v) = serde_json::from_str::<Value>(&fs::read_to_string(&p)?) else { continue };
        if let Some(faces) = v["faces"].as_array_mut() {
            for f in faces {
                f["assetId"] = json!(asset);
            }
        }
        crate::mods::put(&out.join(e.file_name()), serde_json::to_string_pretty(&v).unwrap_or_default().as_bytes())?;
        n += 1;
    }
    Ok(n)
}

fn same_len(a: &Path, b: &Path) -> bool {
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.len() == y.len(),
        _ => false,
    }
}

fn fonts_dir(root: &Path) -> PathBuf {
    root.join("content").join("fonts")
}

pub fn apply(font: &Path, players: &[Player]) -> Result<usize, String> {
    let ext = ext_of(font).ok_or("Pick a .ttf or .otf font")?;
    let file = format!("{NAME}.{ext}");
    let asset = format!("rbxasset://fonts/{file}");
    let mut done = 0;
    let mut pristine: Option<PathBuf> = None;
    for p in players {
        let fonts = fonts_dir(&p.dir);
        let fam = fonts.join("families");
        if !fam.exists() {
            continue;
        }
        let bak = fonts.join(BACKUP);
        if !bak.exists() {
            copy_jsons(&fam, &bak).map_err(|e| e.to_string())?;
        }
        if pristine.is_none() {
            pristine = Some(bak.clone());
        }
        let dest = fonts.join(&file);
        if dest.exists() && same_len(font, &dest) {
            done += 1;
            continue;
        }
        let _ = fs::remove_file(&dest);
        if fs::copy(font, &dest).is_err() {
            continue;
        }
        if rewrite(&bak, &fam, &asset).is_ok() {
            done += 1;
        }
    }
    if let Some(src) = pristine {
        for (_, cs) in strap_targets() {
            let Some(mods) = cs.parent() else { continue };
            let fonts = fonts_dir(mods);
            let fam = fonts.join("families");
            if fam.join(MARKER).exists() && same_len(font, &fonts.join(&file)) {
                continue;
            }
            if rewrite(&src, &fam, &asset).is_ok() {
                let _ = fs::write(fam.join(MARKER), "");
                let _ = fs::copy(font, fonts.join(&file));
            }
        }
    }
    if done == 0 {
        return Err("No install could be changed (close Roblox and retry)".into());
    }
    Ok(done)
}

pub fn restore(players: &[Player]) {
    for p in players {
        let fonts = fonts_dir(&p.dir);
        let bak = fonts.join(BACKUP);
        if bak.exists() && copy_jsons(&bak, &fonts.join("families")).is_ok() {
            let _ = fs::remove_dir_all(&bak);
        }
        for ext in ["ttf", "otf"] {
            let _ = fs::remove_file(fonts.join(format!("{NAME}.{ext}")));
        }
    }
    for (_, cs) in strap_targets() {
        let Some(mods) = cs.parent() else { continue };
        let fonts = fonts_dir(mods);
        let fam = fonts.join("families");
        if fam.join(MARKER).exists() {
            let _ = fs::remove_dir_all(&fam);
        }
        for ext in ["ttf", "otf"] {
            let _ = fs::remove_file(fonts.join(format!("{NAME}.{ext}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_every_face_and_keeps_backup_pristine() {
        let root = std::env::temp_dir().join(format!("st-font-{}", std::process::id()));
        let fam = root.join("families");
        fs::create_dir_all(&fam).unwrap();
        fs::write(
            fam.join("Arimo.json"),
            r#"{"name":"Arimo","faces":[{"name":"Regular","assetId":"rbxasset://fonts/Arimo-Regular.ttf"},{"name":"Bold","assetId":"rbxasset://fonts/Arimo-Bold.ttf"}]}"#,
        )
        .unwrap();
        let bak = root.join(BACKUP);
        copy_jsons(&fam, &bak).unwrap();
        assert_eq!(rewrite(&bak, &fam, "rbxasset://fonts/StyletrapFont.ttf").unwrap(), 1);
        let out = fs::read_to_string(fam.join("Arimo.json")).unwrap();
        assert_eq!(out.matches("StyletrapFont.ttf").count(), 2);
        assert!(fs::read_to_string(bak.join("Arimo.json")).unwrap().contains("Arimo-Bold.ttf"));
        let _ = fs::remove_dir_all(&root);
    }
}
