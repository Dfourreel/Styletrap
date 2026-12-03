use std::time::Duration;
use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetSystemMetrics, LoadImageW, SendMessageTimeoutW, ICON_BIG, ICON_SMALL,
    IMAGE_ICON, LR_DEFAULTCOLOR, SMTO_ABORTIFHUNG, SM_CXICON, SM_CXSMICON, WM_GETICON, WM_SETICON,
};

fn load(size: i32) -> isize {
    unsafe {
        let Ok(inst) = GetModuleHandleW(None) else { return 0 };
        LoadImageW(Some(inst.into()), PCWSTR(1 as *const u16), IMAGE_ICON, size, size, LR_DEFAULTCOLOR)
            .map(|h| h.0 as isize)
            .unwrap_or(0)
    }
}

unsafe fn send(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let mut out = 0usize;
    SendMessageTimeoutW(h, msg, WPARAM(wp), LPARAM(lp), SMTO_ABORTIFHUNG, 500, Some(&mut out));
    out as isize
}

unsafe extern "system" fn each(h: HWND, icons: LPARAM) -> BOOL {
    let mut buf = [0u16; 32];
    let n = GetClassNameW(h, &mut buf);
    if n > 0 && String::from_utf16_lossy(&buf[..n as usize]) == "WINDOWSCLIENT" {
        let (big, small) = *(icons.0 as *const (isize, isize));
        if send(h, WM_GETICON, ICON_BIG as usize, 0) != big {
            send(h, WM_SETICON, ICON_BIG as usize, big);
            send(h, WM_SETICON, ICON_SMALL as usize, small);
        }
    }
    true.into()
}

pub fn start() {
    std::thread::spawn(|| {
        let icons = unsafe { (load(GetSystemMetrics(SM_CXICON).max(32)), load(GetSystemMetrics(SM_CXSMICON).max(16))) };
        if icons.0 == 0 {
            return;
        }
        loop {
            unsafe {
                let _ = EnumWindows(Some(each), LPARAM(&icons as *const _ as isize));
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}
