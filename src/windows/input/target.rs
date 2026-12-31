use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::*, Security::*, System::Threading::*, UI::WindowsAndMessaging::*,
};

pub(super) fn integrity_level(process: HANDLE) -> Option<u32> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut length = 0;
        GetTokenInformation(token, TokenIntegrityLevel, null_mut(), 0, &mut length);
        let mut bytes = vec![0usize; (length as usize).div_ceil(size_of::<usize>())];
        let ok = GetTokenInformation(
            token,
            TokenIntegrityLevel,
            bytes.as_mut_ptr().cast(),
            length,
            &mut length,
        ) != 0;
        CloseHandle(token);
        if !ok {
            return None;
        }
        let label = &*bytes.as_ptr().cast::<TOKEN_MANDATORY_LABEL>();
        let count = *GetSidSubAuthorityCount(label.Label.Sid);
        (count > 0).then(|| *GetSidSubAuthority(label.Label.Sid, u32::from(count - 1)))
    }
}
#[derive(Clone, Copy)]
pub(super) struct Target {
    window: usize,
    pub(super) process: u32,
    thread: u32,
}
impl Target {
    pub(super) fn recipient(point: POINT) -> Option<Self> {
        unsafe {
            // GetCapture only sees the caller's thread. A foreground application
            // can already own native capture, including in another process.
            let mut info = std::mem::zeroed::<GUITHREADINFO>();
            info.cbSize = size_of::<GUITHREADINFO>() as u32;
            if GetGUIThreadInfo(0, &mut info) == 0 {
                return None;
            }
            let window = if info.hwndCapture.is_null() {
                WindowFromPoint(point)
            } else {
                info.hwndCapture
            };
            if window.is_null() {
                return None;
            }
            let mut process = 0;
            let thread = GetWindowThreadProcessId(window, &mut process);
            (thread != 0 && process != 0).then_some(Self {
                window: window as usize,
                process,
                thread,
            })
        }
    }
    pub(super) fn at(point: POINT, own: u32) -> Option<Self> {
        let target = Self::recipient(point)?;
        unsafe {
            if target.process == GetCurrentProcessId() {
                return Some(target);
            }
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, target.process);
            if process.is_null() {
                return None;
            }
            let integrity = integrity_level(process);
            CloseHandle(process);
            integrity.filter(|value| *value <= own).map(|_| target)
        }
    }
    pub(super) fn matches(self, point: POINT) -> bool {
        Self::recipient(point).is_some_and(|current| {
            self.window == current.window
                && self.process == current.process
                && self.thread == current.thread
        })
    }
}
