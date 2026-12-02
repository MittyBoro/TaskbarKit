use crate::widgets::Tile;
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

// Query Explorer on a worker thread. Cache both properties in one cross-process call.
pub fn button_bounds() -> Option<(i32, i32)> {
    let taskbar = shell();
    let tray = unsafe { FindWindowExW(taskbar, null_mut(), w!("TrayNotifyWnd"), null()) };
    let tray_rect = rect(tray)?;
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
pub struct Cell {
    pub tile: Tile,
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

pub fn dpi() -> u32 {
    unsafe { GetDpiForWindow(shell()).max(96) }
}

// If Explorer declines a child window, it may also stack above an ordinary
// topmost popup. Keep that popup beside the open flyout until the shell dismisses it.
pub fn avoid_flyout(l: &mut Layout) {
    unsafe {
        let bar = shell();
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
pub fn covers_strip(layout: &Layout, surface: HWND) -> bool {
    if !layout.on_bar {
        return false;
    }
    let bar = shell();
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
    zones: &[Vec<(Tile, i32)>; 2],
    dpi: u32,
    buttons: Option<(i32, i32)>,
) -> Option<(Option<Layout>, Option<Layout>)> {
    let [left_widths, device_widths] = zones;
    unsafe {
        let bar = shell();
        let b = rect(bar)?;
        let tray = FindWindowExW(bar, null_mut(), w!("TrayNotifyWnd"), null());
        let t = rect(tray)?;
        let monitor = MonitorFromWindow(bar, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if IsWindowVisible(bar) == 0 || GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        let m = info.rcMonitor;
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
            let shell_surface = matches!(
                String::from_utf16_lossy(&class[..len as usize]).as_str(),
                "WorkerW" | "Progman" | "ControlCenterWindow"
            );
            if !shell_surface
                && rect(front).is_some_and(|r| {
                    r.left <= m.left && r.right >= m.right && r.top <= m.top && r.bottom >= m.bottom
                })
            {
                return None;
            }
        }
        let rebar = FindWindowExW(bar, null_mut(), w!("ReBarWindow32"), null());
        let apps = FindWindowExW(rebar, null_mut(), w!("MSTaskSwWClass"), null());
        let (first, last) = buttons
            .or_else(|| rect(apps).map(|r| (r.left, r.right)))
            .unwrap_or((b.left, t.left));
        let right = (!device_widths.is_empty()).then(|| arrange(device_widths, b, t, m, dpi, last));
        let left_limit = right
            .as_ref()
            .filter(|l| l.on_bar)
            .map_or(first, |l| first.min(l.x));
        if left_widths.is_empty() {
            return Some((None, right));
        }
        let mut left = left_zone(left_widths, b, t, m, dpi, left_limit);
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

fn left_zone(
    widths: &[(Tile, i32)],
    bar: RECT,
    tray: RECT,
    monitor: RECT,
    dpi: u32,
    first_button: i32,
) -> Layout {
    let gap = dip(4, dpi);
    let mut l = arrange(widths, bar, tray, monitor, dpi, i32::MIN / 2);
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
) -> Layout {
    let gap = dip(4, dpi);
    let vertical = bar.bottom - bar.top > bar.right - bar.left;
    let row = if vertical {
        dip(40, dpi)
    } else {
        (bar.bottom - bar.top - 2 * gap).clamp(dip(20, dpi), dip(40, dpi))
    };
    let limit = (monitor.right - monitor.left - gap * 2).max(1);
    let spacing = dip(1, dpi);
    let (mut cursor, mut top, mut width) = (0, 0, 0);
    let mut cells = Vec::with_capacity(widths.len());
    let mut previous_device = false;
    for &(tile, w) in widths {
        let w = w.min(limit);
        let device = tile.device().is_some();
        if previous_device && device {
            cursor += spacing;
        }
        previous_device = device;
        if cursor != 0 && cursor + w > limit {
            cursor = 0;
            top += row + spacing;
        }
        cells.push(Cell {
            tile,
            x: cursor,
            y: top,
            width: w,
            height: row,
        });
        width = width.max(cursor + w);
        cursor += w;
    }
    let height = top + row;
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

#[cfg(test)]
mod tests {
    use super::*;
    fn widths(values: &[i32]) -> Vec<(Tile, i32)> {
        values
            .iter()
            .enumerate()
            .map(|(i, &w)| (Tile::Device(i), w))
            .collect()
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
        let normal = arrange(&widths(&[57, 48, 48]), b, t, m, 96, 1200);
        let weather = left_zone(&widths(&[140, 80]), b, t, m, 96, 650);
        assert_eq!(weather.cells[1].x, 141);
        assert!(weather.on_bar && weather.x == 4 && weather.x + weather.width < normal.x);
        let occupied = left_zone(&widths(&[140, 80]), b, t, m, 96, 8);
        assert!(!occupied.on_bar && occupied.y + occupied.height <= b.top);
        assert_eq!(normal.width, 155);
        assert!(!normal.cells.iter().any(|c| c.contains(57, 10)));
        assert!(normal.cells[1].contains(58, 10));
        assert_eq!(normal.x + normal.width, 1596);
        assert!(normal.y >= b.top && normal.y + normal.height <= b.bottom);
        let crowded = arrange(&widths(&[57, 48, 48]), b, t, m, 96, 1500);
        assert!(crowded.y + crowded.height < b.top);
        let many = arrange(&widths(&[80; 40]), b, t, m, 144, 1500);
        assert!(many.height > many.cells[0].height && many.x + many.width <= m.right);
    }
}
