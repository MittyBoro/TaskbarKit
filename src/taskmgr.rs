use std::{os::windows::ffi::OsStrExt, path::PathBuf, ptr::null};
use windows_sys::{
    Win32::{
        Foundation::HWND,
        System::SystemInformation::GetSystemDirectoryW,
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::w,
};

fn system_manager() -> Option<PathBuf> {
    unsafe {
        let mut buf = [0; 512];
        let len = GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) as usize;
        if len == 0 || len >= buf.len() {
            return None;
        }
        Some(PathBuf::from(String::from_utf16(&buf[..len]).ok()?).join("Taskmgr.exe"))
    }
}
pub fn open(hwnd: HWND) {
    let Some(path) = system_manager() else { return };
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        ShellExecuteW(
            hwnd,
            w!("open"),
            path.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    }
}
