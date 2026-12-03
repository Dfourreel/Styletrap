use std::sync::{
    atomic::{AtomicBool, AtomicU32, Ordering},
    Arc,
};
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};

pub struct AntiAfk {
    pub on: Arc<AtomicBool>,
    pub mins: Arc<AtomicU32>,
}

fn roblox_focused() -> bool {
    unsafe {
        let h = GetForegroundWindow();
        if h.0.is_null() {
            return false;
        }
        let mut buf = [0u16; 32];
        let n = GetWindowTextW(h, &mut buf);
        n > 0 && String::from_utf16_lossy(&buf[..n as usize]) == "Roblox"
    }
}

fn nudge() {
    let mv = |dx: i32| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT { dx, dy: 0, mouseData: 0, dwFlags: MOUSEEVENTF_MOVE, time: 0, dwExtraInfo: 0 },
        },
    };
    let batch = [mv(1), mv(-1)];
    unsafe {
        SendInput(&batch, std::mem::size_of::<INPUT>() as i32);
    }
}

pub fn start() -> AntiAfk {
    let on = Arc::new(AtomicBool::new(false));
    let mins = Arc::new(AtomicU32::new(10));
    let (o, m) = (on.clone(), mins.clone());
    std::thread::spawn(move || {
        let mut last = Instant::now();
        loop {
            std::thread::sleep(Duration::from_secs(15));
            if !o.load(Ordering::Relaxed) {
                last = Instant::now();
                continue;
            }
            let gap = Duration::from_secs(m.load(Ordering::Relaxed).clamp(1, 60) as u64 * 60);
            if last.elapsed() >= gap && roblox_focused() {
                nudge();
                last = Instant::now();
            }
        }
    });
    AntiAfk { on, mins }
}
