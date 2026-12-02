use crate::{
    devices::Apartment,
    network,
    widgets::{Entry, Field, Widget},
};
use std::{
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    UI::Accessibility::*,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::{SystemInformation::GetSystemDirectoryW, Threading::*},
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::*},
    },
    core::w,
};

static NAVIGATING: AtomicBool = AtomicBool::new(false);
fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}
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
fn manager() -> Option<(HWND, u32, bool)> {
    unsafe {
        let hwnd = FindWindowW(w!("TaskManagerWindow"), null());
        if hwnd.is_null() {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return None;
        }
        let mut buf = [0; 1024];
        let mut len = buf.len() as u32;
        let valid = QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut len) != 0
            && system_manager().is_some_and(|path| {
                String::from_utf16_lossy(&buf[..len as usize])
                    .eq_ignore_ascii_case(&path.to_string_lossy())
            });
        let mut token = null_mut();
        let mut elevation = TOKEN_ELEVATION::default();
        let mut n = 0;
        if OpenProcessToken(p, TOKEN_QUERY, &mut token) != 0 {
            GetTokenInformation(
                token,
                TokenElevation,
                (&mut elevation as *mut TOKEN_ELEVATION).cast(),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut n,
            );
            CloseHandle(token);
        }
        CloseHandle(p);
        valid.then_some((hwnd, pid, elevation.TokenIsElevated != 0))
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Graph {
    Cpu,
    Memory,
    Network,
}

impl Graph {
    fn argument(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Memory => "memory",
            Self::Network => "network",
        }
    }

    fn from_argument(value: &str) -> Option<Self> {
        [Self::Cpu, Self::Memory, Self::Network]
            .into_iter()
            .find(|graph| graph.argument() == value)
    }
}

fn invoke(element: &IUIAutomationElement) -> Option<bool> {
    unsafe {
        let button: IUIAutomationInvokePattern =
            element.GetCurrentPatternAs(UIA_InvokePatternId).ok()?;
        Some(button.Invoke().is_ok())
    }
}

fn navigate(hwnd: HWND, graph: Graph) -> Option<bool> {
    unsafe {
        let _apt = Apartment::new().ok()?;
        let uia: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let root = uia
            .ElementFromHandle(windows::Win32::Foundation::HWND(hwnd))
            .ok()?;
        let cache = uia.CreateCacheRequest().ok()?;
        for prop in [UIA_AutomationIdPropertyId, UIA_NamePropertyId] {
            cache.AddProperty(prop).ok()?
        }
        let all = uia.CreateTrueCondition().ok()?;
        let alias = if graph == Graph::Network {
            network::active_alias().unwrap_or_default()
        } else {
            String::new()
        };
        for _ in 0..8 {
            let els = root
                .FindAllBuildCache(TreeScope_Descendants, &all, &cache)
                .ok()?;
            let mut perf = None;
            let mut adapters = Vec::new();
            let mut active_id = None;
            for i in 0..els.Length().ok()? {
                let el = els.GetElement(i).ok()?;
                let id = el.CachedAutomationId().unwrap_or_default().to_string();
                if id == "PerformanceItem" {
                    perf = Some(el)
                } else if matches!(
                    (graph, id.as_str()),
                    (Graph::Cpu, "dashSidebarCpuButton")
                        | (Graph::Memory, "dashSidebarMemoryButton")
                ) {
                    return invoke(&el);
                } else if graph != Graph::Network {
                    continue;
                } else if let Some(adapter_id) = id.strip_prefix("net_entry_") {
                    adapters.push((adapter_id.to_owned(), el));
                } else if let Some(adapter_id) = id.strip_prefix("sidebar_net_adapter_name_")
                    && !alias.is_empty()
                    && el
                        .CachedName()
                        .is_ok_and(|n| n.to_string().eq_ignore_ascii_case(&alias))
                {
                    active_id = Some(adapter_id.to_owned());
                }
            }
            if !adapters.is_empty() {
                let (_, chosen) = adapters
                    .iter()
                    .find(|(id, _)| Some(id) == active_id.as_ref())
                    .or_else(|| {
                        adapters.iter().find(|(_, el)| {
                            el.CachedName()
                                .is_ok_and(|n| n.to_string().eq_ignore_ascii_case(&alias))
                        })
                    })
                    .unwrap_or(&adapters[0]);
                return invoke(chosen);
            }
            if let Some(perf) = perf {
                let tab: IUIAutomationSelectionItemPattern =
                    perf.GetCurrentPatternAs(UIA_SelectionItemPatternId).ok()?;
                if !tab.CurrentIsSelected().ok()?.as_bool() {
                    tab.Select().ok()?;
                }
            } else {
                return None;
            }
            thread::sleep(Duration::from_millis(180));
        }
        Some(false)
    }
}
// An elevated Task Manager exposes only the outer window to an ordinary UIA client.
pub fn helper(pid: u32, name: &str) {
    let Some(graph) = Graph::from_argument(name) else {
        return;
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let Some((hwnd, actual, _)) = manager() else {
            return;
        };
        if actual != pid || navigate(hwnd, graph) == Some(true) {
            return;
        }
        // Task Manager can invalidate the UIA tree while switching pages.
        thread::sleep(Duration::from_millis(200));
    }
}
pub fn open(hwnd: HWND, entry: Entry) {
    let graph = match entry.widget {
        Widget::Hardware if matches!(entry.prefs.key(Field::Component), "cpu" | "gpu") => {
            Graph::Cpu
        }
        Widget::Hardware => Graph::Memory,
        Widget::Network => Graph::Network,
        _ => return,
    };
    let Some(path) = system_manager() else { return };
    let path = wide(path.as_os_str());
    let result = unsafe {
        ShellExecuteW(
            hwnd,
            w!("open"),
            path.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 || NAVIGATING.swap(true, Ordering::AcqRel) {
        return;
    }
    thread::spawn(move || {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if let Some((target, pid, elevated)) = manager() {
                if navigate(target, graph) == Some(true) {
                    break;
                }
                if elevated && start.elapsed() > Duration::from_secs(1) {
                    if let Ok(exe) = std::env::current_exe() {
                        let exe = wide(exe.as_os_str());
                        let params =
                            wide(format!("--taskmgr-graph {pid} {}", graph.argument()).as_ref());
                        unsafe {
                            ShellExecuteW(
                                null_mut(),
                                w!("runas"),
                                exe.as_ptr(),
                                params.as_ptr(),
                                null(),
                                SW_HIDE,
                            );
                        }
                    }
                    break;
                }
            }
            thread::sleep(Duration::from_millis(200));
        }
        NAVIGATING.store(false, Ordering::Release);
    });
}
