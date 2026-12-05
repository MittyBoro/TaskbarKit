use crate::widgets::{Settings, Tile};
use crate::{
    devices::Device,
    paint,
    taskbar::{Layout, dip},
};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{
        Dwm::*,
        Gdi::{COLOR_INFOBK, COLOR_INFOTEXT, GetSysColor, InvalidateRect},
    },
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        Controls::*,
        WindowsAndMessaging::*,
    },
};
use windows_sys::core::w;

pub struct Tooltips {
    window: HWND,
    owner: HWND,
    labels: Vec<Vec<u16>>,
}
impl Drop for Tooltips {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.window);
        }
    }
}

impl Tooltips {
    pub fn new(owner: HWND) -> Self {
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_WIN95_CLASSES,
            });
            let window = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                TOOLTIPS_CLASSW,
                null(),
                WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
                0,
                0,
                0,
                0,
                owner,
                null_mut(),
                null_mut(),
                null(),
            );
            let tips = Self {
                window,
                owner,
                labels: Vec::new(),
            };
            if !window.is_null() {
                // A visually styled common control ignores the tooltip color messages.
                SetWindowTheme(window, w!(""), w!(""));
                let corners = DWMWCP_ROUNDSMALL;
                DwmSetWindowAttribute(
                    window,
                    DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                    (&corners as *const i32).cast(),
                    size_of_val(&corners) as u32,
                );
                tips.apply_theme(paint::light_theme());
            }
            tips
        }
    }

    pub fn apply_theme(&self, light: bool) {
        if self.window.is_null() {
            return;
        }
        unsafe {
            let mut contrast = HIGHCONTRASTW {
                cbSize: size_of::<HIGHCONTRASTW>() as u32,
                ..Default::default()
            };
            let high_contrast = SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                contrast.cbSize,
                (&mut contrast as *mut HIGHCONTRASTW).cast(),
                0,
            ) != 0
                && contrast.dwFlags & HCF_HIGHCONTRASTON != 0;
            let (background, text, border) = if high_contrast {
                (
                    GetSysColor(COLOR_INFOBK),
                    GetSysColor(COLOR_INFOTEXT),
                    DWMWA_COLOR_DEFAULT,
                )
            } else if light {
                (0xf9f9f9, 0x191919, 0xd5d5d5)
            } else {
                (0x2c2c2c, 0xffffff, 0x404040)
            };
            SendMessageW(self.window, TTM_SETTIPBKCOLOR, background as usize, 0);
            SendMessageW(self.window, TTM_SETTIPTEXTCOLOR, text as usize, 0);
            DwmSetWindowAttribute(
                self.window,
                DWMWA_BORDER_COLOR as u32,
                (&border as *const u32).cast(),
                size_of_val(&border) as u32,
            );
            InvalidateRect(self.window, null(), 1);
        }
    }

    pub fn enable(&self, enabled: bool) {
        unsafe {
            SendMessageW(self.window, TTM_ACTIVATE, enabled as usize, 0);
        }
    }

    pub fn update(
        &mut self,
        layout: Option<&Layout>,
        devices: &[Device],
        readings: &[paint::Reading],
        settings: &Settings,
        folds: Option<&crate::fold::ScreenFolds>,
    ) {
        if self.window.is_null() {
            return;
        }
        let mut tool = TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            hwnd: self.owner,
            uFlags: TTF_SUBCLASS | TTF_TRANSPARENT,
            ..Default::default()
        };
        unsafe {
            for id in 1..=self.labels.len() {
                tool.uId = id;
                SendMessageW(self.window, TTM_DELTOOLW, 0, &tool as *const _ as isize);
            }
            self.labels.clear();
            if let Some(layout) = layout {
                let margin = RECT {
                    left: dip(7, layout.dpi),
                    right: dip(7, layout.dpi),
                    top: dip(4, layout.dpi),
                    bottom: dip(4, layout.dpi),
                };
                SendMessageW(
                    self.window,
                    TTM_SETMARGIN,
                    0,
                    (&margin as *const RECT) as isize,
                );
                SendMessageW(
                    self.window,
                    TTM_SETMAXTIPWIDTH,
                    0,
                    dip(320, layout.dpi) as isize,
                );
                let mut add = |mut rect: RECT, text: &str| {
                    rect.right = rect.right.min(layout.width);
                    if rect.left >= rect.right || rect.top >= rect.bottom {
                        return;
                    }
                    let mut label: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
                    tool.uId = self.labels.len() + 1;
                    tool.rect = rect;
                    tool.lpszText = label.as_mut_ptr();
                    SendMessageW(self.window, TTM_ADDTOOLW, 0, &tool as *const _ as isize);
                    self.labels.push(label);
                };
                for cell in &layout.cells {
                    if cell.opacity < 255 || cell.x >= layout.width {
                        continue;
                    }
                    let divider = settings.divider_for(cell.tile);
                    let mut text = match cell.tile {
                        Tile::Fold(_, turn) => if turn >= 128 {
                            crate::language::pick(
                                "Show widgets to the right",
                                "Показать виджеты справа",
                            )
                        } else {
                            crate::language::pick(
                                "Hide widgets to the right",
                                "Скрыть виджеты справа",
                            )
                        }
                        .into(),
                        Tile::Spacer(_) | Tile::Divider(_) => continue,
                        Tile::Widget(n) | Tile::Compact(n, _) => {
                            let Some(r) = readings.get(n) else { continue };
                            if let Some(music) = &r.music
                                && divider.is_none()
                            {
                                let geometry = music.geometry(*cell, layout.dpi);
                                add(geometry.track, &r.tip);
                                for control in crate::music::Control::ALL {
                                    add(
                                        geometry.button(control),
                                        control.label(music.playback().playing),
                                    );
                                }
                                continue;
                            }
                            r.tip.clone()
                        }
                        Tile::Device(n, _) => {
                            let Some(d) = devices.get(n) else { continue };
                            format!(
                                "{} · {}",
                                d.name,
                                d.level.map(|v| format!("{v}%")).unwrap_or_else(|| {
                                    crate::language::pick("charge unknown", "заряд неизвестен")
                                        .into()
                                })
                            )
                        }
                    };
                    if let Some(id) = divider {
                        let hint = if folds.is_some_and(|f| f.folded.contains(&id)) {
                            crate::language::pick(
                                "Show widgets to the right",
                                "Показать виджеты справа",
                            )
                        } else {
                            crate::language::pick(
                                "Hide widgets to the right",
                                "Скрыть виджеты справа",
                            )
                        };
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(hint);
                    }
                    add(cell.rect(), &text);
                }
            }
        }
    }
}
