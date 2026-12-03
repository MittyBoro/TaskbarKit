use std::os::windows::ffi::OsStrExt;
use std::{fs, io, path::PathBuf};
use windows_sys::Win32::Storage::FileSystem::CopyFileW;

pub fn dir() -> io::Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?)
            .join("TaskbarKit"),
    )
}

// Copy only known settings. CopyFileW with fail-if-exists preserves newer settings
// and lets another launch safely resume an interrupted migration.
pub fn migrate() -> io::Result<()> {
    let Some(base) = std::env::var_os("LOCALAPPDATA") else {
        return Ok(());
    };
    let base = PathBuf::from(base);
    let Some(old) = ["ToolarKit", "TaskBarBoe"]
        .iter()
        .map(|name| base.join(name))
        .find(|path| path.is_dir())
    else {
        return Ok(());
    };
    let new = base.join("TaskbarKit");
    fs::create_dir_all(&new)?;
    for name in ["order.txt", "widgets.txt", "weather-city.txt"] {
        let wide = |path: PathBuf| {
            path.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        };
        let source = wide(old.join(name));
        let target = wide(new.join(name));
        if unsafe { CopyFileW(source.as_ptr(), target.as_ptr(), 1) } == 0 {
            let error = io::Error::last_os_error();
            if !matches!(
                error.kind(),
                io::ErrorKind::AlreadyExists | io::ErrorKind::NotFound
            ) {
                return Err(error);
            }
        }
    }
    Ok(())
}
