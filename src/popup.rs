use crate::{paint, taskbar::dip};
use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED},
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Editor = 1,
    Refresh,
    Exit,
}

impl Command {
    const ALL: [Self; 3] = [Self::Editor, Self::Refresh, Self::Exit];

    fn label(self) -> PCWSTR {
        match self {
            Self::Editor => crate::language::pick(w!("Widget editor…"), w!("Редактор виджетов…")),
            Self::Refresh => crate::language::pick(w!("Refresh"), w!("Обновить")),
            Self::Exit => crate::language::pick(w!("Exit"), w!("Выход")),
        }
    }

    fn glyph(self) -> PCWSTR {
        match self {
            Self::Editor => w!("\u{e713}"),
            Self::Refresh => w!("\u{e72c}"),
            Self::Exit => w!("\u{e7e8}"),
        }
    }
}

#[derive(Clone, Copy)]
struct Colors {
    background: u32,
    highlight: u32,
    text: u32,
    border: u32,
}

impl Colors {
    fn new(light: bool) -> Self {
        if light {
            Self {
                background: 0xf9f9f9,
                highlight: 0xeeeeee,
                text: 0x191919,
                border: 0xd5d5d5,
            }
        } else {
            Self {
                background: 0x2c2c2c,
                highlight: 0x383838,
                text: 0xffffff,
                border: 0x454545,
            }
        }
    }
}

struct Item {
    command: Command,
    dpi: u32,
    colors: Colors,
}

fn text(dc: HDC, mut rect: RECT, label: PCWSTR, face: PCWSTR, size: i32) {
    unsafe {
        let font = paint::font(face, size, FW_NORMAL);
        let old = SelectObject(dc, font);
        DrawTextW(
            dc,
            label,
            -1,
            &mut rect,
            DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(dc, old);
        DeleteObject(font);
    }
}

impl Item {
    fn padding(&self) -> (i32, i32) {
        (
            dip(
                if self.command == Command::Editor {
                    4
                } else {
                    0
                },
                self.dpi,
            ),
            dip(if self.command == Command::Exit { 4 } else { 0 }, self.dpi),
        )
    }

    fn draw(&self, dc: HDC, bounds: RECT, selected: bool) {
        let unit = |n| dip(n, self.dpi);
        let (top, bottom) = self.padding();
        let row = RECT {
            left: bounds.left + unit(3),
            right: bounds.right - unit(3),
            top: bounds.top + top + unit(1),
            bottom: bounds.bottom - bottom - unit(1),
        };
        unsafe {
            let saved = SaveDC(dc);
            let brush = GetStockObject(DC_BRUSH);
            SetDCBrushColor(dc, self.colors.background);
            FillRect(dc, &bounds, brush);
            if selected {
                SelectObject(dc, brush);
                SelectObject(dc, GetStockObject(NULL_PEN));
                SetDCBrushColor(dc, self.colors.highlight);
                RoundRect(
                    dc,
                    row.left,
                    row.top,
                    row.right,
                    row.bottom,
                    unit(8),
                    unit(8),
                );
            }
            SetTextColor(dc, self.colors.text);
            SetBkMode(dc, TRANSPARENT as i32);
            text(
                dc,
                RECT {
                    left: row.left + unit(10),
                    ..row
                },
                self.command.glyph(),
                w!("Segoe Fluent Icons"),
                unit(16),
            );
            text(
                dc,
                RECT {
                    left: row.left + unit(38),
                    ..row
                },
                self.command.label(),
                w!("Segoe UI Variable Text"),
                unit(14),
            );
            RestoreDC(dc, saved);
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MEASUREITEM => {
                let d = &mut *(lp as *mut MEASUREITEMSTRUCT);
                let Some(item) = (d.itemData as *const Item).as_ref() else {
                    return 0;
                };
                let (top, bottom) = item.padding();
                d.itemWidth = dip(188, item.dpi) as u32;
                d.itemHeight = (dip(32, item.dpi) + top + bottom) as u32;
                1
            }
            WM_DRAWITEM => {
                let d = &*(lp as *const DRAWITEMSTRUCT);
                let Some(item) = (d.itemData as *const Item).as_ref() else {
                    return 0;
                };
                item.draw(d.hDC, d.rcItem, d.itemState & ODS_SELECTED != 0);
                1
            }
            WM_ENTERIDLE if wp == MSGF_MENU as usize && lp != 0 => {
                // lParam is the visible native menu window. The owner itself is transparent.
                if GetWindowLongPtrW(hwnd, GWLP_USERDATA) != lp {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, lp);
                    let border = Colors::new(paint::light_theme()).border;
                    DwmSetWindowAttribute(
                        lp as HWND,
                        DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                        (&DWMWCP_ROUND as *const i32).cast(),
                        size_of::<i32>() as u32,
                    );
                    DwmSetWindowAttribute(
                        lp as HWND,
                        DWMWA_BORDER_COLOR as u32,
                        (&border as *const u32).cast(),
                        size_of::<u32>() as u32,
                    );
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

// Native tracking provides keyboard navigation, outside-click dismissal and monitor placement.
pub fn choose(position: POINT) -> Option<Command> {
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = w!("TaskbarKit.PopupOwner");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        });
        let owner = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TOPMOST,
            class,
            w!("TaskbarKit"),
            WS_POPUP,
            position.x,
            position.y,
            1,
            1,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if owner.is_null() {
            return None;
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            DestroyWindow(owner);
            return None;
        }
        let dpi = GetDpiForWindow(owner).max(96);
        let colors = Colors::new(paint::light_theme());
        let brush = CreateSolidBrush(colors.background);
        SetMenuInfo(
            menu,
            &MENUINFO {
                cbSize: size_of::<MENUINFO>() as u32,
                fMask: MIM_BACKGROUND | MIM_STYLE,
                hbrBack: brush,
                dwStyle: MNS_NOCHECK,
                ..Default::default()
            },
        );
        let items = Command::ALL.map(|command| Item {
            command,
            dpi,
            colors,
        });
        for item in &items {
            let mi = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_ID | MIIM_DATA | MIIM_FTYPE | MIIM_STRING,
                wID: item.command as u32,
                fType: MFT_OWNERDRAW,
                dwItemData: item as *const _ as usize,
                dwTypeData: item.command.label().cast_mut(),
                ..Default::default()
            };
            InsertMenuItemW(menu, u32::MAX, 1, &mi);
        }
        SetLayeredWindowAttributes(owner, 0, 0, LWA_ALPHA);
        ShowWindow(owner, SW_SHOWNOACTIVATE);
        SetForegroundWindow(owner);
        let id = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            position.x,
            position.y,
            0,
            owner,
            null(),
        );
        DestroyMenu(menu);
        DestroyWindow(owner);
        DeleteObject(brush);
        Command::ALL
            .into_iter()
            .find(|&command| command as i32 == id)
    }
}
