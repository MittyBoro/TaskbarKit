use std::{
    io,
    os::windows::ffi::OsStrExt,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::*,
    },
    core::w,
};

const RUN: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const APPROVED: *const u16 =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const NAME: *const u16 = w!("TaskbarKit");

fn command() -> io::Result<Vec<u16>> {
    let path = std::env::current_exe()?;
    Ok(std::iter::once(34)
        .chain(path.as_os_str().encode_wide())
        .chain("\" --login".encode_utf16())
        .chain(Some(0))
        .collect())
}

fn value(root: HKEY, key: *const u16, name: *const u16, flags: u32) -> io::Result<Vec<u8>> {
    unsafe {
        let mut size = 0;
        let mut status = RegGetValueW(root, key, name, flags, null_mut(), null_mut(), &mut size);
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(Vec::new());
        }
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let mut data = vec![0; size as usize];
        status = RegGetValueW(
            root,
            key,
            name,
            flags,
            null_mut(),
            data.as_mut_ptr().cast(),
            &mut size,
        );
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        data.truncate(size as usize);
        Ok(data)
    }
}
pub fn enabled() -> io::Result<bool> {
    status(HKEY_CURRENT_USER)
}
fn status(root: HKEY) -> io::Result<bool> {
    let existing = value(root, RUN, NAME, RRF_RT_REG_SZ)?;
    let expected = command()?;
    let actual = existing
        .chunks_exact(2)
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect::<Vec<_>>();
    if actual != expected {
        return Ok(false);
    }
    let approval = value(root, APPROVED, NAME, RRF_RT_REG_BINARY)?;
    Ok(!matches!(approval.first(), Some(3 | 7)))
}
fn remove(root: HKEY, key: *const u16, name: *const u16) -> io::Result<()> {
    let status = unsafe { RegDeleteKeyValueW(root, key, name) };
    if matches!(status, ERROR_SUCCESS | ERROR_FILE_NOT_FOUND) {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}
// A disabled legacy entry stays disabled. Prefer an existing TaskbarKit registration.
pub fn migrate() -> io::Result<()> {
    let root = HKEY_CURRENT_USER;
    // Upgrade the old quoted command while preserving the Task Manager enabled flag.
    let old: Vec<_> = std::iter::once(34)
        .chain(std::env::current_exe()?.as_os_str().encode_wide())
        .chain([34, 0])
        .flat_map(u16::to_le_bytes)
        .collect();
    if value(root, RUN, NAME, RRF_RT_REG_SZ)? == old {
        write_command(root)?;
    }
    let mut previous = Vec::new();
    for (legacy, filename) in [
        (w!("ToolarKit"), "ToolarKit.exe"),
        (w!("TaskBarBoe"), "TaskBarBoe.exe"),
    ] {
        let prior = value(root, RUN, legacy, RRF_RT_REG_SZ)?;
        if prior.is_empty() {
            continue;
        }
        let old_cmd: Vec<_> = prior
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        let old_cmd = String::from_utf16_lossy(&old_cmd);
        if !std::path::Path::new(old_cmd.trim_end_matches('\0').trim_matches('"'))
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(filename))
        {
            continue;
        }
        let enabled = !matches!(
            value(root, APPROVED, legacy, RRF_RT_REG_BINARY)?.first(),
            Some(3 | 7)
        );
        previous.push((legacy, enabled));
    }
    if previous.first().is_some_and(|(_, enabled)| *enabled)
        && value(root, RUN, NAME, RRF_RT_REG_SZ)?.is_empty()
    {
        set_in(root, true)?;
    }
    // Remove older registrations first so a retry still sees the newest preference.
    for (legacy, _) in previous.into_iter().rev() {
        remove(root, RUN, legacy)?;
        remove(root, APPROVED, legacy)?;
    }
    Ok(())
}

pub fn set(on: bool) -> io::Result<()> {
    set_in(HKEY_CURRENT_USER, on)
}
fn set_in(root: HKEY, on: bool) -> io::Result<()> {
    if !on {
        return remove(root, RUN, NAME);
    }
    write_command(root)?;
    if matches!(
        value(root, APPROVED, NAME, RRF_RT_REG_BINARY)?.first(),
        Some(3 | 7)
    ) {
        remove(root, APPROVED, NAME)?
    }
    Ok(())
}

fn write_command(root: HKEY) -> io::Result<()> {
    let cmd = command()?;
    if cmd.len() > 261 {
        return Err(io::Error::other(crate::language::pick(
            "The application path is too long for Windows startup.",
            "Путь к программе слишком длинный для автозагрузки Windows.",
        )));
    }
    unsafe {
        let mut key = null_mut();
        let status = RegCreateKeyExW(
            root,
            RUN,
            0,
            null(),
            0,
            KEY_SET_VALUE,
            null(),
            &mut key,
            null_mut(),
        );
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let status = RegSetValueExW(
            key,
            NAME,
            0,
            REG_SZ,
            cmd.as_ptr().cast(),
            (cmd.len() * 2) as u32,
        );
        RegCloseKey(key);
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registration_uses_quoted_current_exe_and_can_be_removed() {
        // Exercise the real registry API beneath an isolated root, outside the user's Run key.
        let path: Vec<u16> = format!("Software\\\\TaskbarKit-test-{}\\0", std::process::id())
            .encode_utf16()
            .collect();
        unsafe {
            let mut root = null_mut();
            assert_eq!(
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    path.as_ptr(),
                    0,
                    null(),
                    0,
                    KEY_ALL_ACCESS,
                    null(),
                    &mut root,
                    null_mut()
                ),
                0
            );
            let result = (|| -> io::Result<(bool, bool, bool)> {
                let before = status(root)?;
                set_in(root, true)?;
                let on = status(root)?;
                set_in(root, false)?;
                Ok((before, on, status(root)?))
            })();
            RegCloseKey(root);
            RegDeleteTreeW(HKEY_CURRENT_USER, path.as_ptr());
            assert_eq!(result.unwrap(), (false, true, false));
        }
    }
}
