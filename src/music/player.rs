use std::{path::Path, ptr::null_mut};
use windows::Win32::{
    Foundation::HWND as Window,
    Storage::EnhancedStorage::PKEY_AppUserModel_ID,
    UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, LPARAM},
    System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    },
    UI::{
        Shell::{SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW, ShellExecuteExW},
        WindowsAndMessaging::*,
    },
};

struct Search<'a> {
    source: &'a str,
    executable: bool,
    window: HWND,
}

fn matches_process(hwnd: HWND, source: &str) -> bool {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let mut path = [0; 32768];
        let mut len = path.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 {
            return false;
        }
        let path = String::from_utf16_lossy(&path[..len as usize]);
        path.eq_ignore_ascii_case(source)
            || Path::new(&path)
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case(source))
    }
}

fn matches_window_id(hwnd: HWND, source: &str) -> bool {
    unsafe {
        let Ok(store) = SHGetPropertyStoreForWindow::<IPropertyStore>(Window(hwnd)) else {
            return false;
        };
        store
            .GetValue(&PKEY_AppUserModel_ID)
            .is_ok_and(|id| id.to_string().eq_ignore_ascii_case(source))
    }
}

unsafe extern "system" fn find_window(hwnd: HWND, data: LPARAM) -> i32 {
    unsafe {
        let search = &mut *(data as *mut Search<'_>);
        if !GetWindow(hwnd, GW_OWNER).is_null()
            || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0
        {
            return 1;
        }
        let visible = IsWindowVisible(hwnd) != 0;
        // A tray player can hide its main window. Ignore hidden helper windows.
        if !visible
            && (!search.window.is_null()
                || GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_CAPTION != WS_CAPTION
                || GetWindowTextLengthW(hwnd) == 0)
        {
            return 1;
        }
        let matches = if search.executable {
            matches_process(hwnd, search.source)
        } else {
            matches_window_id(hwnd, search.source)
        };
        if matches {
            search.window = hwnd;
            if visible {
                return 0;
            }
        }
        1
    }
}

fn is_spotify(source: &str) -> bool {
    source.eq_ignore_ascii_case("Spotify")
        || source.eq_ignore_ascii_case("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify")
        || Path::new(source)
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("Spotify.exe"))
}

fn shell_open(item: &str) -> bool {
    let item: Vec<_> = item.encode_utf16().chain(Some(0)).collect();
    let mut launch = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI,
        lpFile: item.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut launch) != 0 }
}

pub(super) fn open(source: &str) {
    if source.is_empty() || source.contains('\0') {
        return;
    }
    // Let Spotify restore its own UI, including when it is hidden in the tray.
    if is_spotify(source) && shell_open("spotify:") {
        return;
    }
    let executable = Path::new(source)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"));
    let mut search = Search {
        source,
        executable,
        window: null_mut(),
    };
    unsafe {
        EnumWindows(Some(find_window), &mut search as *mut _ as LPARAM);
        if !search.window.is_null() {
            if IsIconic(search.window) != 0 {
                ShowWindowAsync(search.window, SW_RESTORE);
            } else if IsWindowVisible(search.window) == 0 {
                ShowWindowAsync(search.window, SW_SHOW);
            }
            SetForegroundWindow(search.window);
            return;
        }
    }
    // Resolve registered desktop and packaged applications inside AppsFolder.
    if !source.contains(['\\', '/', ':']) && source != "." && source != ".." {
        shell_open(&format!("shell:AppsFolder\\{source}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_spotify_desktop_session_ids() {
        for id in [
            "Spotify",
            "Spotify.exe",
            r"C:\Program Files\Spotify\SPOTIFY.EXE",
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
        ] {
            assert!(is_spotify(id), "{id}");
        }
        for id in ["chrome.exe", r"C:\Spotify\player.exe", "MySpotify.exe"] {
            assert!(!is_spotify(id), "{id}");
        }
    }
}
