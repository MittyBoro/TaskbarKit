use crate::{paint, taskbar::dip};
use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_DISABLED, ODS_SELECTED},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

#[derive(Clone, Copy)]
struct Colors {
    card: u32,
    edge: u32,
    fg: u32,
    sub: u32,
}
fn colors() -> Colors {
    if paint::light_theme() {
        Colors {
            card: 0xffffff,
            edge: 0xe1e1e1,
            fg: 0x191919,
            sub: 0x595959,
        }
    } else {
        Colors {
            card: 0x2d2d2d,
            edge: 0x393939,
            fg: 0xf5f5f5,
            sub: 0xbbbbbb,
        }
    }
}
// These helpers paint into a saved DC and use its stock brush and pen.
fn shape(dc: HDC, r: RECT, color: u32, border: u32, radius: i32) {
    unsafe {
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SelectObject(dc, GetStockObject(DC_PEN));
        SetDCBrushColor(dc, color);
        SetDCPenColor(dc, border);
        RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
    }
}
fn text(dc: HDC, r: RECT, s: &str, face: *const u16, size: i32, weight: u32, fg: u32) {
    let f = paint::font(face, size, weight);
    unsafe {
        let old = SelectObject(dc, f);
        SetTextColor(dc, fg);
        SetBkMode(dc, TRANSPARENT as i32);
        let buf: Vec<_> = s.encode_utf16().chain(Some(0)).collect();
        let mut r = r;
        DrawTextW(
            dc,
            buf.as_ptr(),
            (buf.len() - 1) as i32,
            &mut r,
            DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        SelectObject(dc, old);
        DeleteObject(f);
    }
}

pub struct Row {
    pub id: usize,
    pub label: String,
    pub detail: String,
    pub glyph: &'static str,
    pub checked: bool,
    pub disabled: bool,
}
impl Row {
    pub fn new(id: usize, label: impl Into<String>, glyph: &'static str) -> Self {
        Self {
            id,
            label: label.into(),
            glyph,
            detail: String::new(),
            checked: false,
            disabled: false,
        }
    }
    pub fn separator() -> Self {
        Self {
            disabled: true,
            ..Self::new(0, "", "")
        }
    }
    fn separator_row(&self) -> bool {
        self.label.is_empty() && self.id == 0
    }
}
struct Item<'a> {
    row: &'a Row,
    dpi: u32,
    width: i32,
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MEASUREITEM => {
                let d = &mut *(lp as *mut MEASUREITEMSTRUCT);
                if d.itemData == 0 {
                    return 0;
                }
                let i = &*(d.itemData as *const Item);
                d.itemWidth = dip(i.width, i.dpi) as u32;
                d.itemHeight = dip(if i.row.separator_row() { 9 } else { 33 }, i.dpi) as u32;
                1
            }
            WM_DRAWITEM => {
                let d = &*(lp as *const DRAWITEMSTRUCT);
                if d.itemData == 0 {
                    return 0;
                }
                let i = &*(d.itemData as *const Item);
                let row = i.row;
                let c = colors();
                let r = d.rcItem;
                let unit = |n| dip(n, i.dpi);
                let dc = d.hDC;
                let saved = SaveDC(dc);
                shape(dc, r, c.card, c.card, 0);
                if row.separator_row() {
                    let top = (r.top + r.bottom) / 2;
                    shape(
                        dc,
                        RECT {
                            left: r.left + unit(8),
                            right: r.right - unit(8),
                            top,
                            bottom: top + 1,
                        },
                        c.edge,
                        c.edge,
                        0,
                    );
                } else {
                    if d.itemState & ODS_SELECTED != 0 && !row.disabled {
                        let bg = if crate::paint::light_theme() {
                            0xefefef
                        } else {
                            0x404040
                        };
                        shape(
                            dc,
                            RECT {
                                left: r.left + unit(3),
                                right: r.right - unit(3),
                                top: r.top + unit(1),
                                bottom: r.bottom - unit(1),
                            },
                            bg,
                            bg,
                            unit(7),
                        );
                    }
                    let fg = if row.disabled || d.itemState & ODS_DISABLED != 0 {
                        c.sub
                    } else {
                        c.fg
                    };
                    let glyph = if row.checked { "\u{e73e}" } else { row.glyph };
                    text(
                        dc,
                        RECT {
                            left: r.left + unit(13),
                            right: r.left + unit(35),
                            ..r
                        },
                        glyph,
                        w!("Segoe Fluent Icons"),
                        unit(14),
                        FW_NORMAL,
                        fg,
                    );
                    let detail = if row.detail.is_empty() {
                        0
                    } else if row.detail.ends_with('%') {
                        53
                    } else {
                        115
                    };
                    text(
                        dc,
                        RECT {
                            left: r.left + unit(38),
                            right: r.right - unit(detail + 10),
                            ..r
                        },
                        &row.label,
                        w!("Segoe UI"),
                        unit(13),
                        FW_NORMAL,
                        fg,
                    );
                    if detail > 0 {
                        text(
                            dc,
                            RECT {
                                left: r.right - unit(detail + 4),
                                right: r.right - unit(5),
                                ..r
                            },
                            &row.detail,
                            w!("Segoe UI"),
                            unit(12),
                            FW_NORMAL,
                            c.sub,
                        );
                    }
                }
                RestoreDC(dc, saved);
                1
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
// Native menu tracking retains keyboard navigation, scrolling, outside-click dismissal and monitor placement.
pub fn choose(position: POINT, rows: &[Row], width: i32, dpi: u32) -> usize {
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
            return 0;
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            DestroyWindow(owner);
            return 0;
        }
        let brush = CreateSolidBrush(colors().card);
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
        let items: Vec<_> = rows.iter().map(|row| Item { row, dpi, width }).collect();
        for item in &items {
            let row = item.row;
            let mut label: Vec<u16> = row.label.encode_utf16().chain(Some(0)).collect();
            let mi = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_ID | MIIM_DATA | MIIM_FTYPE | MIIM_STATE | MIIM_STRING,
                wID: row.id as u32,
                fType: MFT_OWNERDRAW,
                fState: (if row.disabled { MFS_DISABLED } else { 0 })
                    | (if row.checked { MFS_CHECKED } else { 0 }),
                dwItemData: item as *const _ as usize,
                dwTypeData: label.as_mut_ptr(),
                ..Default::default()
            };
            InsertMenuItemW(menu, u32::MAX, 1, &mi);
        }
        SetLayeredWindowAttributes(owner, 0, 0, LWA_ALPHA);
        ShowWindow(owner, SW_SHOWNOACTIVATE);
        SetForegroundWindow(owner);
        let command = TrackPopupMenu(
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
        command as usize
    }
}
