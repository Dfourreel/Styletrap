use windows::core::{Interface, HSTRING};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, IShellLinkW, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT};

fn desktop() -> Option<std::path::PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(Into::into)
    }
}

fn write(lnk: &std::path::Path, exe: &str) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe))?;
        if let Some(dir) = std::path::Path::new(exe).parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        link.SetIconLocation(&HSTRING::from(exe), 0)?;
        link.SetDescription(&HSTRING::from("styletrap - Roblox launcher"))?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(lnk.as_os_str()), true)
    }
}

pub fn ensure(exe: &str, first: bool) -> bool {
    let Some(lnk) = desktop().map(|d| d.join("styletrap.lnk")) else { return false };
    if !first && !lnk.exists() {
        return false;
    }
    write(&lnk, exe).is_ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn writes_a_shortcut_and_finds_desktop() {
        assert!(super::desktop().is_some_and(|d| d.exists()));
        let lnk = std::env::temp_dir().join("styletrap-test.lnk");
        super::write(&lnk, &std::env::current_exe().unwrap().display().to_string()).unwrap();
        assert!(std::fs::metadata(&lnk).unwrap().len() > 0);
        std::fs::remove_file(lnk).unwrap();
    }
}
