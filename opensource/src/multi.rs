use windows::{
    core::w,
    Win32::{
        Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE},
        System::Threading::{CreateEventW, CreateMutexW},
    },
};

pub struct Lock {
    handles: Vec<isize>,
    pub late: bool,
}

impl Lock {
    pub fn acquire() -> Result<Lock, String> {
        let mut lock = Lock { handles: Vec::new(), late: false };
        unsafe {
            let m = CreateMutexW(None, true, w!("ROBLOX_singletonMutex")).map_err(|e| e.message())?;
            lock.late |= GetLastError() == ERROR_ALREADY_EXISTS;
            lock.handles.push(m.0 as isize);
            let e = CreateEventW(None, true, false, w!("ROBLOX_singletonEvent")).map_err(|e| e.message())?;
            lock.late |= GetLastError() == ERROR_ALREADY_EXISTS;
            lock.handles.push(e.0 as isize);
        }
        Ok(lock)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};

    #[test]
    fn lock_creates_roblox_singleton_objects() {
        let lock = Lock::acquire().unwrap();
        assert_eq!(lock.handles.len(), 2);
        let seen = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, w!("ROBLOX_singletonMutex")) };
        assert!(seen.is_ok(), "mutex should exist while the lock is held");
        let _ = unsafe { CloseHandle(seen.unwrap()) };
        drop(lock);
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        for h in self.handles.drain(..) {
            unsafe {
                let _ = CloseHandle(HANDLE(h as *mut _));
            }
        }
    }
}
