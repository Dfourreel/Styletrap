use std::sync::mpsc::Sender;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW, GetCursorPos,
    GetMessageW, LoadIconW, RegisterClassW, SetForegroundWindow, ShowWindow, TrackPopupMenu, TranslateMessage,
    HICON, IDI_APPLICATION, MF_STRING, MSG, SW_HIDE, SW_SHOW, TPM_BOTTOMALIGN, TPM_RIGHTBUTTON, WNDCLASSW, WM_APP,
    WM_COMMAND, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP, WS_OVERLAPPED,
};

const CB_MSG: u32 = WM_APP + 1;
const SHOW_MAIN: u32 = WM_APP + 2;
const RESTORE: u32 = WM_APP + 3;
const ID_OPEN: usize = 1;
const ID_QUIT: usize = 2;

pub enum Cmd {
    Open,
    Quit,
}

struct State {
    main: HWND,
    tx: Sender<Cmd>,
    icon: HICON,
    shown: bool,
}

fn icon_data(win: HWND, icon: HICON) -> NOTIFYICONDATAW {
    let mut d = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: win,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: CB_MSG,
        hIcon: icon,
        ..Default::default()
    };
    let tip: Vec<u16> = "styletrap".encode_utf16().collect();
    d.szTip[..tip.len()].copy_from_slice(&tip);
    d
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let ptr = windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(h, windows::Win32::UI::WindowsAndMessaging::GWLP_USERDATA);
    let st = ptr as *mut State;
    if st.is_null() {
        return DefWindowProcW(h, msg, wp, lp);
    }
    let st = &mut *st;
    match msg {
        CB_MSG => {
            let ev = (lp.0 as u32) & 0xffff;
            if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                let _ = st.tx.send(Cmd::Open);
            } else if ev == WM_RBUTTONUP {
                let menu = CreatePopupMenu().unwrap_or_default();
                let _ = AppendMenuW(menu, MF_STRING, ID_OPEN, w!("Open styletrap"));
                let _ = AppendMenuW(menu, MF_STRING, ID_QUIT, w!("Quit"));
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                let _ = SetForegroundWindow(h);
                let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, p.x, p.y, Some(0), h, None);
                let _ = DestroyMenu(menu);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            match (wp.0 & 0xffff) as usize {
                ID_OPEN => { let _ = st.tx.send(Cmd::Open); }
                ID_QUIT => { let _ = st.tx.send(Cmd::Quit); }
                _ => {}
            }
            LRESULT(0)
        }
        m if m == SHOW_MAIN => {
            if !st.shown {
                let _ = Shell_NotifyIconW(NIM_ADD, &icon_data(h, st.icon));
                st.shown = true;
            }
            let _ = ShowWindow(st.main, SW_HIDE);
            LRESULT(0)
        }
        m if m == RESTORE => {
            if st.shown {
                let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(h, st.icon));
                st.shown = false;
            }
            let _ = ShowWindow(st.main, SW_SHOW);
            let _ = SetForegroundWindow(st.main);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

#[derive(Clone, Copy)]
pub struct Tray {
    hwnd: isize,
}
unsafe impl Send for Tray {}

impl Tray {
    pub fn hide_to_tray(&self) {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(HWND(self.hwnd as *mut _)), SHOW_MAIN, WPARAM(0), LPARAM(0));
        }
    }
    pub fn restore(&self) {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(HWND(self.hwnd as *mut _)), RESTORE, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn start(main: isize, tx: Sender<Cmd>) -> std::sync::mpsc::Receiver<Tray> {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Tray>();
    std::thread::spawn(move || unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("styletrap_tray");
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: class, ..Default::default() };
        RegisterClassW(&wc);
        let Ok(win) = CreateWindowExW(Default::default(), class, w!("styletrap_tray"), WS_OVERLAPPED, 0, 0, 0, 0, None, None, Some(hinst.into()), None)
        else {
            return;
        };
        let icon = LoadIconW(Some(hinst.into()), PCWSTR(1 as *const u16))
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default();
        let state = Box::into_raw(Box::new(State { main: HWND(main as *mut _), tx, icon, shown: false }));
        windows::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(win, windows::Win32::UI::WindowsAndMessaging::GWLP_USERDATA, state as isize);
        let _ = ready_tx.send(Tray { hwnd: win.0 as isize });

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
    ready_rx
}
