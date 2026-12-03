use crate::widgets::{Align, Preferences, Slot, Tile};
use std::collections::HashMap;
use std::ptr::{null, null_mut};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::*;
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};
use windows_sys::core::w;

pub fn shell() -> HWND {
    unsafe { FindWindowW(w!("Shell_TrayWnd"), null()) }
}

#[derive(Hash, Eq, PartialEq)]
struct ButtonArea {
    bar: isize,
    bounds: [i32; 4],
    tray_left: i32,
    dpi: u32,
}

#[derive(Default)]
pub struct TaskbarButtons {
    edges: HashMap<ButtonArea, (i32, i32)>,
}

impl TaskbarButtons {
    pub fn scan(&mut self) -> Vec<(isize, (i32, i32))> {
        let previous = std::mem::take(&mut self.edges);
        screens()
            .into_iter()
            .filter_map(|screen| {
                let bar = screen.bar;
                let bounds = rect(bar)?;
                let tray = tray_rect(bar, bounds);
                let area = ButtonArea {
                    bar: bar as isize,
                    bounds: [bounds.left, bounds.top, bounds.right, bounds.bottom],
                    tray_left: tray.left,
                    dpi: screen.dpi,
                };
                // Explorer can expose no buttons while its taskbar context menu is open.
                let edges = button_bounds(bar, tray).or_else(|| previous.get(&area).copied())?;
                self.edges.insert(area, edges);
                Some((bar as isize, edges))
            })
            .collect()
    }
}

#[derive(Clone, Copy)]
pub struct Screen {
    pub bar: HWND,
    monitor: HMONITOR,
    pub dpi: u32,
}
impl Screen {
    pub fn identity(self) -> (String, String) {
        unsafe {
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            GetMonitorInfoW(self.monitor, &mut info.monitorInfo);
            let name = |v: &[u16]| {
                String::from_utf16_lossy(&v[..v.iter().position(|&n| n == 0).unwrap_or(v.len())])
            };
            let display = name(&info.szDevice);
            let mut device = DISPLAY_DEVICEW::default();
            device.cb = size_of::<DISPLAY_DEVICEW>() as u32;
            let path = if EnumDisplayDevicesW(info.szDevice.as_ptr(), 0, &mut device, 1) != 0 {
                name(&device.DeviceID)
            } else {
                String::new()
            };
            let number = display.rsplit("DISPLAY").next().unwrap_or(&display);
            (
                if path.is_empty() {
                    display.clone()
                } else {
                    path
                },
                format!("{} {number}", crate::language::pick("Display", "Экран")),
            )
        }
    }
}

pub fn start_alignment() -> std::io::Result<u32> {
    use windows_sys::Win32::System::Registry::*;
    let mut value = 1u32;
    let mut size = 4;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced"),
            w!("TaskbarAl"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    match status {
        0 => Ok(value),
        ERROR_FILE_NOT_FOUND => Ok(1),
        err => Err(std::io::Error::from_raw_os_error(err as i32)),
    }
}
pub fn set_start_alignment(value: u32) -> std::io::Result<()> {
    use windows_sys::Win32::System::Registry::*;
    if value > 1 {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced"),
            w!("TaskbarAl"),
            REG_DWORD,
            (&value as *const u32).cast(),
            4,
        )
    };
    if status != 0 {
        return Err(std::io::Error::from_raw_os_error(status as i32));
    }
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            w!("TraySettings") as isize,
            SMTO_ABORTIFHUNG,
            200,
            null_mut(),
        );
    }
    Ok(())
}
pub fn screens() -> Vec<Screen> {
    unsafe extern "system" fn collect(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
        unsafe {
            (*(data as *mut Vec<HMONITOR>)).push(m);
        }
        1
    }
    unsafe {
        let primary = shell();
        let main = MonitorFromWindow(primary, MONITOR_DEFAULTTOPRIMARY);
        let mut monitors: Vec<HMONITOR> = Vec::new();
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(collect),
            &mut monitors as *mut _ as isize,
        );
        monitors.sort_by_key(|&m| (m != main, m as usize));
        let mut bars = vec![primary];
        loop {
            let bar = FindWindowExW(
                null_mut(),
                if bars.len() == 1 {
                    null_mut()
                } else {
                    *bars.last().unwrap()
                },
                w!("Shell_SecondaryTrayWnd"),
                null(),
            );
            if bar.is_null() {
                break;
            }
            bars.push(bar);
        }
        monitors
            .into_iter()
            .map(|monitor| {
                let bar = bars
                    .iter()
                    .copied()
                    .find(|&b| {
                        !b.is_null() && MonitorFromWindow(b, MONITOR_DEFAULTTONULL) == monitor
                    })
                    .unwrap_or(null_mut());
                let mut dx = 96;
                let mut dy = 96;
                if bar.is_null() {
                    windows_sys::Win32::UI::HiDpi::GetDpiForMonitor(monitor, 0, &mut dx, &mut dy);
                } else {
                    dx = GetDpiForWindow(bar);
                }
                Screen {
                    bar,
                    monitor,
                    dpi: dx.max(96),
                }
            })
            .collect()
    }
}
fn tray_rect(bar: HWND, bounds: RECT) -> RECT {
    unsafe {
        [w!("TrayNotifyWnd"), w!("ClockButton")]
            .into_iter()
            .find_map(|class| rect(FindWindowExW(bar, null_mut(), class, null())))
            .unwrap_or(RECT {
                left: (bounds.right - dip(90, GetDpiForWindow(bar).max(96))).max(bounds.left),
                ..bounds
            })
    }
}
fn button_bounds(taskbar: HWND, tray_rect: RECT) -> Option<(i32, i32)> {
    unsafe {
        let uia: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let root = uia
            .ElementFromHandle(windows::Win32::Foundation::HWND(taskbar))
            .ok()?;
        let cache = uia.CreateCacheRequest().ok()?;
        cache.AddProperty(UIA_ControlTypePropertyId).ok()?;
        cache.AddProperty(UIA_BoundingRectanglePropertyId).ok()?;
        let elements = root
            .FindAllBuildCache(
                TreeScope_Descendants,
                &uia.CreateTrueCondition().ok()?,
                &cache,
            )
            .ok()?;
        let mut bounds: Option<(i32, i32)> = None;
        for i in 0..elements.Length().ok()? {
            let Ok(el) = elements.GetElement(i) else {
                continue;
            };
            let interactive = [
                UIA_ButtonControlTypeId,
                UIA_ListItemControlTypeId,
                UIA_MenuItemControlTypeId,
                UIA_CheckBoxControlTypeId,
                UIA_TabItemControlTypeId,
                UIA_SplitButtonControlTypeId,
            ];
            if !el
                .CachedControlType()
                .is_ok_and(|kind| interactive.contains(&kind))
            {
                continue;
            }
            if let Ok(r) = el.CachedBoundingRectangle() {
                if r.right > r.left
                    // XAML can start the first tray button one physical pixel
                    // before TrayNotifyWnd at fractional display scales.
                    && r.right <= tray_rect.left
                    && r.bottom > tray_rect.top
                    && r.top < tray_rect.bottom
                {
                    let (first, last) = bounds.unwrap_or((r.left, r.right));
                    bounds = Some((first.min(r.left), last.max(r.right)));
                }
            }
        }
        bounds
    }
}

fn rect(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    (!hwnd.is_null() && unsafe { GetWindowRect(hwnd, &mut r) } != 0).then_some(r)
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum CellRow {
    Full,
    Upper,
    Lower,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cell {
    pub opacity: u8,
    pub tile: Tile,
    pub row: CellRow,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Cell {
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }

    pub fn rect(self) -> RECT {
        RECT {
            left: self.x,
            top: self.y,
            right: self.x + self.width,
            bottom: self.y + self.height,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Layout {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub cells: Vec<Cell>,
    pub dpi: u32,
    pub on_bar: bool,
}
pub fn dip(px: i32, dpi: u32) -> i32 {
    (px * dpi as i32 + 48) / 96
}

// If Explorer declines a child window, it may also stack above an ordinary
// topmost popup. Keep that popup beside the open flyout until the shell dismisses it.
pub fn avoid_flyout(l: &mut Layout, bar: HWND) {
    unsafe {
        let Some(b) = rect(bar) else { return };
        let gap = dip(4, l.dpi);
        if l.on_bar {
            // A restricted process cannot share Explorer's z-order. Use the
            // work-area side of the taskbar, where Explorer cannot cover us.
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(
                MonitorFromWindow(bar, MONITOR_DEFAULTTOPRIMARY),
                &mut monitor,
            ) == 0
            {
                return;
            }
            l.y = if b.top - monitor.rcMonitor.top > monitor.rcMonitor.bottom - b.bottom {
                b.top - gap - l.height
            } else {
                b.bottom + gap
            };
            l.on_bar = false;
        }
        let panel = FindWindowW(w!("ControlCenterWindow"), null());
        if panel.is_null() || IsWindowVisible(panel) == 0 {
            return;
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(
            panel,
            DWMWA_CLOAKED as u32,
            (&mut cloaked as *mut u32).cast(),
            4,
        ) < 0
            || cloaked != 0
        {
            return;
        }
        if MonitorFromWindow(panel, MONITOR_DEFAULTTONULL)
            != MonitorFromWindow(bar, MONITOR_DEFAULTTONULL)
        {
            return;
        }
        let Some(p) = rect(panel) else {
            return;
        };
        if b.right - b.left <= b.bottom - b.top || p.right <= p.left || p.bottom <= p.top {
            return;
        }
        l.x = l.x.min(p.left - gap - l.width).max(b.left + gap);
    }
}

// Opening Quick Settings can raise Explorer above the strip without changing
// the foreground window, the strip's visible flag, or either window's bounds.
pub fn covers_strip(layout: &Layout, surface: HWND, bar: HWND) -> bool {
    if !layout.on_bar {
        return false;
    }
    if bar.is_null() {
        return false;
    }
    layout.cells.iter().any(|cell| {
        let point = POINT {
            x: layout.x + cell.x + cell.width / 2,
            y: layout.y + cell.y + cell.height / 2,
        };
        unsafe {
            let hit = WindowFromPoint(point);
            hit != surface && GetAncestor(hit, GA_ROOT) == bar
        }
    })
}

pub fn positions(
    screen: Screen,
    panels: &[Vec<(usize, Align)>; 2],
    zones: &[Vec<(Tile, i32)>; 2],
    dpi: u32,
    buttons: Option<(i32, i32)>,
    prefs: Preferences,
) -> Option<(Option<Layout>, Option<Layout>)> {
    let [left_widths, device_widths] = zones;
    unsafe {
        let bar = screen.bar;
        let monitor = screen.monitor;
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if (!bar.is_null() && IsWindowVisible(bar) == 0) || GetMonitorInfoW(monitor, &mut info) == 0
        {
            return None;
        }
        let m = info.rcMonitor;
        let b = rect(bar).unwrap_or(RECT {
            top: info.rcWork.bottom - dip(44, dpi),
            ..info.rcWork
        });
        let t = if bar.is_null() {
            RECT { left: b.right, ..b }
        } else {
            tray_rect(bar, b)
        };
        // Auto-hide moves the taskbar almost entirely outside its monitor.
        if b.bottom.min(m.bottom) - b.top.max(m.top) < dip(8, dpi)
            || b.right.min(m.right) - b.left.max(m.left) < dip(8, dpi)
        {
            return None;
        }
        let front = GetForegroundWindow();
        if !front.is_null()
            && front != bar
            && front != GetShellWindow()
            && MonitorFromWindow(front, MONITOR_DEFAULTTONULL) == monitor
        {
            let mut class = [0; 64];
            let len = GetClassNameW(front, class.as_mut_ptr(), class.len() as i32);
            let shell_surface = match String::from_utf16_lossy(&class[..len as usize]).as_str() {
                "WorkerW" | "Progman" | "ControlCenterWindow" => true,
                // Explorer hosts the taskbar thumbnails in a monitor-sized XAML window.
                "XamlExplorerHostIslandWindow" => {
                    let mut host_pid = 0;
                    let mut shell_pid = 0;
                    GetWindowThreadProcessId(front, &mut host_pid);
                    GetWindowThreadProcessId(shell(), &mut shell_pid);
                    host_pid != 0 && host_pid == shell_pid
                }
                _ => false,
            };
            if !shell_surface
                && rect(front).is_some_and(|r| {
                    r.left <= m.left && r.right >= m.right && r.top <= m.top && r.bottom >= m.bottom
                })
            {
                return None;
            }
        }
        let apps = if bar.is_null() {
            None
        } else {
            let rebar = FindWindowExW(bar, null_mut(), w!("ReBarWindow32"), null());
            rect(FindWindowExW(
                if rebar.is_null() { bar } else { rebar },
                null_mut(),
                w!("MSTaskSwWClass"),
                null(),
            ))
        };
        let middle = b.left + (t.left - b.left) / 2;
        let (first, last) = if bar.is_null() {
            (middle, middle)
        } else {
            buttons
                .or_else(|| apps.map(|r| (r.left, r.right)))
                .unwrap_or((b.left, t.left))
        };
        let gap = dip(4, dpi);
        let right = (!device_widths.is_empty()).then(|| {
            let mut l = arrange(device_widths, b, t, m, dpi, last, prefs);
            if b.right - b.left > b.bottom - b.top {
                let start = if l.on_bar { last + gap } else { middle + gap };
                align_panels(&mut l, start, t.left - gap, &panels[1]);
            }
            if bar.is_null() {
                l.on_bar = false;
            }
            l
        });
        let left_limit = right
            .as_ref()
            .filter(|l| l.on_bar)
            .map_or(first, |l| first.min(l.x));
        if left_widths.is_empty() {
            return Some((None, right));
        }
        let mut left = left_zone(left_widths, b, t, m, dpi, left_limit, prefs);
        if b.right - b.left > b.bottom - b.top {
            let end = if left.on_bar {
                left_limit.min(t.left) - gap
            } else {
                middle - gap
            };
            align_panels(&mut left, b.left + gap, end, &panels[0]);
        }
        if bar.is_null() {
            left.on_bar = false;
        }
        if let Some(r) = &right
            && left.x < r.x + r.width
            && r.x < left.x + left.width
            && left.y < r.y + r.height
            && r.y < left.y + left.height
        {
            left.y = if b.top - m.top > m.bottom - b.bottom {
                r.y - left.height - dip(4, dpi)
            } else {
                r.y + r.height + dip(4, dpi)
            };
            left.on_bar = false;
        }
        Some((Some(left), right))
    }
}

fn align_panels(layout: &mut Layout, start: i32, end: i32, panels: &[(usize, Align)]) {
    // Adjacent panels anchored to the same edge occupy one continuous run.
    let runs = panels.chunk_by(|a, b| a.1 == b.1 && matches!(a.1, Align::Left | Align::Right));
    let run_count = runs.clone().count();
    if run_count == 1 {
        align_columns(layout, start, end, panels[0].1);
        return;
    }
    let extra = end - start - layout.width;
    if extra < 0 || layout.cells.is_empty() {
        return;
    }
    let mut offset = 0;
    for (index, run) in runs.enumerate() {
        let count = run.iter().map(|(count, _)| count).sum::<usize>();
        let align = run[0].1;
        let cells = &layout.cells[offset..offset + count];
        let left = cells[0].x;
        let width = cells.iter().map(|c| c.x + c.width).max().unwrap() - left;
        let mut block = Layout {
            x: 0,
            y: 0,
            width,
            height: layout.height,
            cells: cells.to_vec(),
            dpi: layout.dpi,
            on_bar: layout.on_bar,
        };
        for c in &mut block.cells {
            c.x -= left;
        }
        let share = |n: usize| (extra as i64 * n as i64 / run_count as i64) as i32;
        align_columns(
            &mut block,
            left + share(index),
            left + width + share(index + 1),
            align,
        );
        for (c, new) in layout.cells[offset..offset + count]
            .iter_mut()
            .zip(block.cells)
        {
            c.x = block.x + new.x;
        }
        offset += count;
    }
    layout.x = start;
    layout.width = end - start;
}
// A stacked pair shares one column. Distribute unused width between columns once.
fn align_columns(layout: &mut Layout, start: i32, end: i32, align: Align) {
    let extra = end - start - layout.width;
    if extra < 0 {
        return;
    }
    layout.x = start;
    match align {
        Align::Left => (),
        Align::Right => layout.x += extra,
        Align::Center => layout.x += extra / 2,
        Align::Between | Align::Evenly => {
            let mut groups: Vec<i32> = layout.cells.iter().map(|c| c.x).collect();
            // Wrapped layouts already consume the available width.
            groups.sort_unstable();
            groups.dedup();
            let count = groups.len() as i32;
            if count == 0 {
                return;
            }
            for c in &mut layout.cells {
                let n = groups.binary_search(&c.x).unwrap_or(0) as i32;
                c.x += if align == Align::Evenly {
                    extra * (n + 1) / (count + 1)
                } else if count > 1 {
                    extra * n / (count - 1)
                } else {
                    0
                };
            }
            layout.width += extra;
        }
    }
}

fn left_zone(
    widths: &[(Tile, i32)],
    bar: RECT,
    tray: RECT,
    monitor: RECT,
    dpi: u32,
    first_button: i32,
    prefs: Preferences,
) -> Layout {
    let gap = dip(4, dpi);
    let mut l = arrange(widths, bar, tray, monitor, dpi, i32::MIN / 2, prefs);
    if bar.bottom - bar.top > bar.right - bar.left {
        l.y = monitor.top + gap;
        return l;
    }
    l.x = bar.left.max(monitor.left) + gap;
    if l.x + l.width + gap > first_button.min(tray.left) {
        l.on_bar = false;
        l.y = if bar.top - monitor.top > monitor.bottom - bar.bottom {
            bar.top - gap - l.height
        } else {
            bar.bottom + gap
        };
    }
    l
}

fn arrange(
    widths: &[(Tile, i32)],
    bar: RECT,
    tray: RECT,
    monitor: RECT,
    dpi: u32,
    edge: i32,
    prefs: Preferences,
) -> Layout {
    let gap = dip(4, dpi);
    let vertical = bar.bottom - bar.top > bar.right - bar.left;
    let row = if vertical {
        dip(40, dpi)
    } else {
        (bar.bottom - bar.top - 2 * gap).clamp(dip(20, dpi), dip(40, dpi))
    };
    let limit = (monitor.right - monitor.left - gap * 2).max(1);
    let (cells, width, height) = arrange_cells(widths, row, limit, dpi, prefs);
    let right = if vertical {
        monitor.right - gap
    } else {
        tray.left - gap
    };
    let mut x = (right - width).max(monitor.left + gap);
    let y = if vertical {
        x = if bar.left == monitor.left {
            bar.right + gap
        } else {
            bar.left - width - gap
        };
        (tray.top - height).max(monitor.top)
    } else if x >= edge + gap && height <= bar.bottom - bar.top {
        bar.top + (bar.bottom - bar.top - height) / 2
    } else if bar.top - monitor.top > monitor.bottom - bar.bottom {
        bar.top - height - gap
    } else {
        bar.bottom + gap
    };
    Layout {
        x,
        y,
        width,
        height,
        cells,
        dpi,
        on_bar: !vertical && y >= bar.top && y + height <= bar.bottom,
    }
}

pub fn arrange_cells(
    widths: &[(Tile, i32)],
    row: i32,
    limit: i32,
    dpi: u32,
    prefs: Preferences,
) -> (Vec<Cell>, i32, i32) {
    let any_device = |predicate: fn(Preferences) -> bool| {
        widths
            .iter()
            .any(|(t, _)| t.device().is_some() && predicate(t.charge_style(prefs)))
    };
    let stacked = any_device(Preferences::battery_two_rows);
    let row = if any_device(Preferences::charge_below) {
        row.max(dip(34, dpi))
    } else if stacked || widths.iter().any(|(t, _)| matches!(t, Tile::Compact(..))) {
        row.max(dip(32, dpi))
    } else {
        row
    };
    let spacing = dip(1, dpi);
    let (mut cursor, mut top, mut width) = (0, 0, 0);
    let mut cells = Vec::with_capacity(widths.len());
    let mut previous_device = false;
    let mut tiles = widths.iter().copied().peekable();
    while let Some((tile, w)) = tiles.next() {
        let device = tile.device().is_some();
        let compact = device && tile.charge_style(prefs).battery_two_rows()
            || matches!(tile, Tile::Compact(..));
        let bottom = if compact {
            tiles.next_if(|(next, _)| {
                if device {
                    next.device().is_some() && next.group() == tile.group()
                } else {
                    matches!(tile, Tile::Compact(_, Slot::Upper))
                        && matches!(next, Tile::Compact(_, Slot::Joined))
                }
            })
        } else {
            None
        };
        let w = w.max(bottom.map_or(0, |(_, width)| width)).min(limit);
        if previous_device && device && !compact {
            cursor += spacing;
        }
        previous_device = device;
        if cursor != 0 && cursor + w > limit {
            cursor = 0;
            top += row + spacing;
        }
        let lower = matches!(tile, Tile::Compact(_, Slot::Lower | Slot::Joined));
        cells.push(Cell {
            opacity: 255,
            tile,
            row: if lower {
                CellRow::Lower
            } else if compact {
                CellRow::Upper
            } else {
                CellRow::Full
            },
            x: cursor,
            y: if lower { top + row / 2 } else { top },
            width: w,
            height: if lower {
                row - row / 2
            } else if compact {
                row / 2
            } else {
                row
            },
        });
        if let Some((tile, _)) = bottom {
            cells.push(Cell {
                opacity: 255,
                tile,
                row: CellRow::Lower,
                x: cursor,
                y: top + row / 2,
                width: w,
                height: row - row / 2,
            });
        }
        width = width.max(cursor + w);
        cursor += w;
    }
    let height = top + row;
    (cells, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn widths(values: &[i32]) -> Vec<(Tile, i32)> {
        values
            .iter()
            .enumerate()
            .map(|(i, &w)| (Tile::Device(i, None), w))
            .collect()
    }
    #[test]
    fn same_edge_panels_stay_adjacent() {
        let tiles = [
            (Tile::Widget(0), 35),
            (Tile::Compact(1, Slot::Upper), 80),
            (Tile::Compact(2, Slot::Joined), 60),
            (Tile::Widget(3), 25),
        ];
        let (cells, width, height) = arrange_cells(&tiles, 40, 400, 96, Preferences::default());
        let base = Layout {
            x: 0,
            y: 0,
            width,
            height,
            dpi: 96,
            on_bar: true,
            cells,
        };
        for (align, x) in [(Align::Left, -400), (Align::Right, -140)] {
            let mut l = base.clone();
            align_panels(&mut l, -400, 0, &[(1, align), (2, align), (1, align)]);
            assert_eq!((l.x, l.width), (x, width));
            assert_eq!(l.cells, base.cells);
        }
        let mut mixed = base.clone();
        align_panels(
            &mut mixed,
            0,
            400,
            &[(1, Align::Left), (2, Align::Left), (1, Align::Right)],
        );
        assert_eq!(mixed.cells[1].x, 35);
        assert_eq!(mixed.cells[3].x, 375);
    }

    #[test]
    fn neighbouring_panels_share_space_without_splitting_widget_pairs() {
        let tiles = [
            (Tile::Compact(0, Slot::Upper), 10),
            (Tile::Compact(1, Slot::Joined), 10),
            (Tile::Widget(2), 20),
        ];
        let (cells, width, height) = arrange_cells(&tiles, 40, 400, 96, Preferences::default());
        let mut layout = Layout {
            x: 0,
            y: 0,
            width,
            height,
            dpi: 96,
            on_bar: true,
            cells,
        };
        align_panels(
            &mut layout,
            -200,
            -80,
            &[(2, Align::Center), (1, Align::Right)],
        );
        assert_eq!(layout.x, -200);
        assert_eq!(layout.cells[0].x, 22);
        assert_eq!(layout.cells[0].x, layout.cells[1].x);
        assert_eq!(layout.cells[2].x, 100);
        assert_eq!(layout.width, 120);
    }

    #[test]
    fn aligns_stacked_columns_independently_on_negative_monitor_coordinates() {
        let tiles = [
            (Tile::Compact(0, Slot::Upper), 10),
            (Tile::Compact(1, Slot::Joined), 10),
            (Tile::Widget(2), 20),
        ];
        let (cells, width, height) = arrange_cells(&tiles, 40, 400, 96, Preferences::default());
        let base = Layout {
            x: 0,
            y: 0,
            width,
            height,
            dpi: 96,
            on_bar: true,
            cells,
        };
        for (align, offsets) in [
            (Align::Left, [0, 10]),
            (Align::Right, [90, 100]),
            (Align::Center, [45, 55]),
            (Align::Evenly, [30, 70]),
            (Align::Between, [0, 100]),
        ] {
            let mut l = base.clone();
            align_columns(&mut l, -400, -280, align);
            assert_eq!(l.x + l.cells[0].x, -400 + offsets[0]);
            assert_eq!(l.cells[0].x, l.cells[1].x);
            assert_eq!(l.x + l.cells[2].x, -400 + offsets[1]);
        }
    }

    #[test]
    fn two_rows_pair_only_devices_and_preserve_hit_targets() {
        let monitor = RECT {
            right: 1920,
            bottom: 1080,
            ..Default::default()
        };
        let tiles = [
            (Tile::Widget(0), 60),
            (Tile::Device(0, None), 40),
            (Tile::Device(1, None), 65),
            (Tile::Device(2, None), 30),
        ];
        for dpi in [96, 120, 144, 192] {
            let bar = RECT {
                top: 1080 - dip(41, dpi),
                ..monitor
            };
            let tray = RECT { left: 1600, ..bar };
            let mut prefs = Preferences::default();
            prefs.set(crate::widgets::Field::BatteryTwoRows, 1);
            let layout = arrange(&tiles, bar, tray, monitor, dpi, 800, prefs);
            let [widget, first, second, last] = layout.cells[..] else {
                panic!()
            };
            assert_eq!(widget.height, layout.height);
            assert_eq!(
                (first.x, second.x, first.width, second.width),
                (60, 60, 65, 65)
            );
            assert_eq!(first.height + second.height, layout.height);
            assert!(second.contains(first.x, first.height));
            assert!(!first.contains(first.x, first.height));
            assert_eq!((last.x, last.y), (125, 0));
            assert_eq!(
                [widget.row, first.row, second.row, last.row],
                [
                    CellRow::Full,
                    CellRow::Upper,
                    CellRow::Lower,
                    CellRow::Upper
                ]
            );
            assert!(!layout.cells.iter().any(|c| c.contains(last.x, last.height)));
            assert!(layout.on_bar);
        }
    }

    #[test]
    fn compact_instances_wrap_in_pairs_and_never_share_a_cell_with_batteries() {
        let tiles = [
            (Tile::Compact(0, Slot::Upper), 40),
            (Tile::Compact(1, Slot::Joined), 65),
            (Tile::Compact(2, Slot::Lower), 30),
            (Tile::Device(0, None), 20),
            (Tile::Widget(3), 52),
        ];
        for dpi in [96, 120, 144, 192] {
            let m = RECT {
                right: 1920,
                bottom: 1080,
                ..Default::default()
            };
            let bar = RECT {
                top: 1080 - dip(40, dpi),
                ..m
            };
            let l = arrange(
                &tiles,
                bar,
                RECT { left: 1600, ..bar },
                m,
                dpi,
                800,
                Preferences::default(),
            );
            let c = &l.cells;
            assert_eq!(c[0].x, c[1].x);
            assert!(c[1].contains(c[0].x, c[0].height));
            assert_eq!(c[2].x, 65);
            assert_eq!(c[2].row, CellRow::Lower);
            assert_eq!(c[2].y, c[1].y);
            assert!(!c[2].contains(65, 0) && c[2].contains(65, c[1].y));
            assert_eq!(c[3].row, CellRow::Full);
            assert_eq!(c[4].row, CellRow::Full);
        }
    }

    #[test]
    fn strip_moves_above_only_when_needed() {
        let m = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let b = RECT { top: 1032, ..m };
        let t = RECT { left: 1600, ..b };
        let normal = arrange(
            &widths(&[57, 48, 48]),
            b,
            t,
            m,
            96,
            1200,
            Preferences::default(),
        );
        let weather = left_zone(
            &widths(&[140, 80]),
            b,
            t,
            m,
            96,
            650,
            Preferences::default(),
        );
        assert_eq!(weather.cells[1].x, 141);
        assert!(weather.on_bar && weather.x == 4 && weather.x + weather.width < normal.x);
        let occupied = left_zone(&widths(&[140, 80]), b, t, m, 96, 8, Preferences::default());
        assert!(!occupied.on_bar && occupied.y + occupied.height <= b.top);
        assert_eq!(normal.width, 155);
        assert!(!normal.cells.iter().any(|c| c.contains(57, 10)));
        assert!(normal.cells[1].contains(58, 10));
        assert_eq!(normal.x + normal.width, 1596);
        assert!(normal.y >= b.top && normal.y + normal.height <= b.bottom);
        let crowded = arrange(
            &widths(&[57, 48, 48]),
            b,
            t,
            m,
            96,
            1500,
            Preferences::default(),
        );
        assert!(crowded.y + crowded.height < b.top);
        let many = arrange(
            &widths(&[80; 40]),
            b,
            t,
            m,
            144,
            1500,
            Preferences::default(),
        );
        assert!(many.height > many.cells[0].height && many.x + many.width <= m.right);
    }
}
