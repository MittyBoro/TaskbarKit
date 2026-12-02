use crate::widgets::{Entry, Field, Preferences, Settings, Tile, Widget};
use crate::{
    devices::{Device, GLYPH_SIZE},
    hardware::{Sensors, Storage},
    network::Speed,
    taskbar::{Cell, CellRow, Layout, dip},
    weather::Weather,
};
use std::{ops::Range, ptr::null_mut};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::Registry::*,
        UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow},
    },
    core::w,
};

pub fn light_theme() -> bool {
    let mut value = 0u32;
    let mut size = 4;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        ) == 0
            && value != 0
    }
}

// GDI draws grayscale coverage into a top-down DIB. Convert that coverage
// to premultiplied BGRA before handing the surface to the desktop compositor.
pub fn present(
    hwnd: HWND,
    layout: &Layout,
    devices: &[Device],
    readings: &[Reading],
    prefs: Preferences,
    light: bool,
    hover: Option<usize>,
) -> bool {
    render_pixels(
        layout,
        devices,
        readings,
        prefs,
        light,
        hover,
        |dc, _| unsafe {
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                hwnd,
                null_mut(),
                std::ptr::null(),
                &SIZE {
                    cx: layout.width,
                    cy: layout.height,
                },
                dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            ) != 0
        },
    )
    .unwrap_or(false)
}

fn render_pixels<T>(
    layout: &Layout,
    devices: &[Device],
    readings: &[Reading],
    prefs: Preferences,
    light: bool,
    hover: Option<usize>,
    finish: impl FnOnce(HDC, &[u32]) -> T,
) -> Option<T> {
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let info = bitmap_info(layout.width, layout.height);
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() {
            DeleteDC(dc);
            return None;
        }
        let previous = SelectObject(dc, bitmap);
        let len = layout.width as usize * layout.height as usize;
        std::ptr::write_bytes(bits.cast::<u32>(), 0, len);
        let fade = draw_masks(dc, layout, devices, readings, prefs);
        GdiFlush();
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), len);
        colorize(pixels, layout, devices, prefs, &fade, light, hover);
        let result = finish(dc, pixels);
        SelectObject(dc, previous);
        DeleteObject(bitmap);
        DeleteDC(dc);
        Some(result)
    }
}

pub fn charge_tiles(
    settings: &Settings,
    devices: &[Device],
    dpi: u32,
    visible: impl Fn(&str) -> bool,
) -> Vec<Vec<(Tile, i32)>> {
    settings
        .entries
        .iter()
        .map(|e| {
            if e.widget != Widget::Batteries {
                return Vec::new();
            }
            let sizes = widths(devices, &[], dpi, e.prefs);
            devices
                .iter()
                .zip(sizes)
                .enumerate()
                .filter(|(_, (d, _))| {
                    settings
                        .selections
                        .get(&e.id)
                        .map_or_else(|| visible(&d.id), |ids| ids.contains(&d.id))
                })
                .map(|(i, (_, w))| {
                    (
                        Tile::Device(
                            i,
                            Some(crate::widgets::ChargeGroup {
                                id: e.id,
                                display: e.prefs.index(Field::BatteryDisplay) as u8,
                                stacked: e.prefs.battery_two_rows(),
                            }),
                        ),
                        w,
                    )
                })
                .collect()
        })
        .collect()
}

pub struct Preview {
    pub hidden: std::collections::BTreeSet<String>,
    pub devices: Vec<Device>,
    pub readings: Vec<Reading>,
    pub dpi: u32,
    pub light: bool,
}

impl Preview {
    pub fn images(&self, settings: &crate::widgets::Settings) -> Vec<serde_json::Value> {
        use crate::widgets::Tile;
        use serde_json::json;
        let dpi = self.dpi;
        let prefs = settings.battery();
        let widths = widths(&[], &self.readings, dpi, prefs);
        let groups = charge_tiles(settings, &self.devices, dpi, |id| !self.hidden.contains(id));
        settings
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                if e.widget == Widget::Spacer {
                    return serde_json::Value::Null;
                }
                let tiles = if e.widget == Widget::Batteries {
                    groups[i].clone()
                } else {
                    vec![(Tile::Widget(i), widths[i])]
                };
                let (cells, width, height) = crate::taskbar::arrange_cells(
                    &tiles,
                    dip(if e.compact() { 20 } else { 40 }, dpi),
                    dip(1200, dpi),
                    dpi,
                    prefs,
                );
                if width == 0 {
                    return serde_json::Value::Null;
                }
                let layout = Layout {
                    x: 0,
                    y: 0,
                    width,
                    height,
                    cells,
                    dpi,
                    on_bar: true,
                };
                let image = |_: HDC, pixels: &[u32]| {
                    json!({"width": width, "height": height, "dpi": dpi, "light": self.light, "pixels": pixels})
                };
                render_pixels(&layout, &self.devices, &self.readings, prefs, self.light, None, image)
                    .unwrap_or_default()
            })
            .collect()
    }
}

fn colorize(
    pixels: &mut [u32],
    layout: &Layout,
    devices: &[Device],
    prefs: Preferences,
    fade: &[Option<RECT>],
    light: bool,
    hover: Option<usize>,
) {
    let neutral = percent_color(None, light);
    let label_start = text_left(ICON, layout.dpi) as usize;
    let bg = if light { 240 } else { 35 };
    for (index, cell) in layout.cells.iter().enumerate() {
        if cell.tile == Tile::Spacer {
            continue;
        }
        let device = cell.tile.device().and_then(|i| devices.get(i));
        let prefs = cell.tile.charge_style(prefs);
        let captioned = prefs.charge_below();
        let level_icons = captioned || prefs.key(Field::BatteryDisplay) == "level";
        let level = device.and_then(|d| d.level);
        let percent = percent_color(level, light);
        let level_icon = level_icons && device.is_some();
        // In the captioned mode only the upper band contains the device silhouette.
        let icon_band = if level_icon && captioned {
            Cell {
                height: device_icon_rect(*cell, layout.dpi, true).bottom - cell.y,
                ..*cell
            }
        } else {
            *cell
        };
        let fill = level.filter(|_| level_icon).and_then(|value| {
            glyph_rows(pixels, layout.width, icon_band).map(|rows| (rows, value))
        });
        for y in 0..cell.height {
            let icon_opacity = match &fill {
                Some((rows, value)) => charge_opacity(rows, y, *value),
                None if level_icon => EMPTY_ICON_ALPHA,
                None => 255,
            };
            let fade_row = fade[index].filter(|r| (r.top..r.bottom).contains(&(cell.y + y)));
            let offset = ((cell.y + y) * layout.width + cell.x) as usize;
            for (x, pixel) in pixels[offset..offset + cell.width as usize]
                .iter_mut()
                .enumerate()
            {
                let coverage =
                    ((*pixel & 255) + ((*pixel >> 8) & 255) * 2 + ((*pixel >> 16) & 255)) / 4;
                let coverage = match fade_row {
                    Some(r) => coverage * fade_opacity(cell.x + x as i32, r.left, r.right) / 255,
                    None if icon_opacity < 255
                        && y < icon_band.height
                        && (captioned || x < label_start) =>
                    {
                        coverage * icon_opacity / 255
                    }
                    None => coverage,
                };
                let highlight = if hover == Some(index) {
                    rounded_highlight(x as i32, y, *cell, dip(4, layout.dpi))
                } else {
                    0
                };
                let tint = if light { 0 } else { 255 };
                // Compose the glyph over the hover tint, both in premultiplied BGRA.
                let remaining = 255 - coverage;
                let (alpha, background) = if layout.on_bar {
                    (
                        (coverage + highlight * remaining / 255).max(1),
                        tint * highlight * remaining / 255,
                    )
                } else {
                    let base = (bg * (255 - highlight) + tint * highlight) / 255;
                    (255, base * remaining)
                };
                let ink = if x >= label_start || level_icon {
                    percent
                } else {
                    neutral
                };
                let [r, g, b] = ink.map(|v| (v * coverage + background) / 255);
                *pixel = (alpha << 24) | (r << 16) | (g << 8) | b;
            }
        }
    }
}

fn bitmap_info(width: i32, height: i32) -> BITMAPINFO {
    let mut image = BITMAPINFO::default();
    image.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 32,
        ..Default::default()
    };
    image
}

pub(crate) fn font(face: *const u16, height: i32, weight: u32) -> HFONT {
    unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            weight as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_NATURAL_QUALITY as u32,
            0,
            face,
        )
    }
}

fn rounded_highlight(x: i32, y: i32, cell: Cell, radius: i32) -> u32 {
    let r = radius as f32;
    let dx = (r - (x.min(cell.width - 1 - x) as f32 + 0.5)).max(0.0);
    let dy = (r - (y.min(cell.height - 1 - y) as f32 + 0.5)).max(0.0);
    (16.0 * (r + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0)).round() as u32
}

fn percent_color(level: Option<u8>, light: bool) -> [u32; 3] {
    match (level, light) {
        (Some(0..=19), true) => [157, 71, 76],
        (Some(0..=19), false) => [232, 161, 164],
        (_, true) => [25; 3],
        (_, false) => [255; 3],
    }
}

fn indicator_font(dpi: u32) -> HFONT {
    font(w!("Segoe UI"), dip(13, dpi), FW_NORMAL)
}

fn device_font(prefs: Preferences, dpi: u32) -> HFONT {
    if prefs.charge_below() {
        font(w!("Segoe UI"), dip(10, dpi), FW_NORMAL)
    } else if prefs.battery_two_rows() {
        reading_font(dpi)
    } else {
        indicator_font(dpi)
    }
}

const ICON: i32 = 16;
const ROW_ICON_HEIGHT: i32 = 12;

const WEATHER_MIN_WIDTH: i32 = 124;
const WEATHER_MAX_WIDTH: i32 = 164;
const WEATHER_FADE: i32 = 22;
const NETWORK_ICON: i32 = 11;

fn side_inset(dpi: u32) -> i32 {
    dip(6, dpi)
}

fn text_left(icon: i32, dpi: u32) -> i32 {
    side_inset(dpi) + dip(icon, dpi) + dip(8, dpi)
}

impl CellRow {
    fn icon_rect(self, bounds: RECT, dpi: u32) -> RECT {
        let left = bounds.left + side_inset(dpi);
        let height = dip(
            if self == Self::Full {
                ICON
            } else {
                ROW_ICON_HEIGHT
            },
            dpi,
        );
        let top = bounds.top + (bounds.bottom - bounds.top - height) / 2;
        RECT {
            left,
            right: left + dip(ICON, dpi),
            top,
            bottom: top + height,
        }
    }
}

fn device_icon_rect(cell: Cell, dpi: u32, captioned: bool) -> RECT {
    if !captioned {
        return cell.row.icon_rect(cell.rect(), dpi);
    }
    let size = dip(ICON, dpi);
    let left = cell.x + (cell.width - size).max(0) / 2;
    let bottom = cell.y + cell.height / 2;
    RECT {
        left,
        top: bottom - size,
        right: (left + size).min(cell.x + cell.width),
        bottom,
    }
}

// right is the exclusive clipping boundary; the last visible column is transparent.
fn fade_opacity(x: i32, left: i32, right: i32) -> u32 {
    let span = (right - left - 1).max(1);
    ((right - 1 - x).clamp(0, span) * 255 / span) as u32
}

fn text_width(dc: HDC, text: &str, dpi: u32) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let label: Vec<_> = text.encode_utf16().collect();
    let mut size = SIZE::default();
    if unsafe { GetTextExtentPoint32W(dc, label.as_ptr(), label.len() as i32, &mut size) } == 0 {
        dip(8, dpi) * label.len() as i32
    } else {
        size.cx
    }
}

fn reading_font(dpi: u32) -> HFONT {
    font(w!("Segoe UI"), dip(12, dpi), FW_NORMAL)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    Spacer,
    Weather,
    WeatherLarge,
    WeatherSmall,
    Network,
    NetworkFull,
    Small,
    Large,
}

#[derive(Clone, Copy)]
enum Mark {
    Glyph(&'static str),
    Hardware(HardwareIcon),
}
#[derive(Clone, Copy)]
enum HardwareIcon {
    Cpu,
    Gpu,
    Memory,
}

fn hardware_icon(dc: HDC, kind: HardwareIcon, x: i32, y: i32, dpi: u32, large: bool) {
    // All three outlines share a 16 × 12 DIP grid.
    let px = |n: i32| x + (n * dpi as i32 + 48) / 96;
    let py = |n: i32| {
        y + if large {
            (n * dip(16, dpi) + 6) / 13
        } else {
            dip(n, dpi)
        }
    };
    unsafe {
        let pen = CreatePen(PS_SOLID, dip(1, dpi), 0xffffff);
        let old_pen = SelectObject(dc, pen);
        let old_brush = SelectObject(dc, GetStockObject(HOLLOW_BRUSH));
        let line = |x1, y1, x2, y2| {
            MoveToEx(dc, px(x1), py(y1), null_mut());
            LineTo(dc, px(x2), py(y2));
        };
        let rect = |x1, y1, x2, y2| {
            Rectangle(dc, px(x1), py(y1), px(x2), py(y2));
        };
        match kind {
            HardwareIcon::Cpu => {
                rect(3, 2, 13, 11);
                rect(6, 4, 10, 9);
                for i in [5, 8, 11] {
                    line(i, 0, i, 2);
                    line(i, 10, i, 13);
                }
                for i in [4, 7, 9] {
                    line(1, i, 3, i);
                    line(12, i, 15, i);
                }
            }
            HardwareIcon::Gpu => {
                rect(2, 2, 16, 10);
                line(1, 0, 1, 12);
                line(4, 10, 9, 10);
                Ellipse(dc, px(8), py(3), px(14), py(9));
                line(4, 5, 7, 5);
            }
            HardwareIcon::Memory => {
                rect(0, 2, 16, 10);
                for i in [3, 7, 11] {
                    rect(i, 4, i + 2, 8);
                    line(i, 10, i, 12);
                }
            }
        }
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        DeleteObject(pen);
    }
}
#[derive(Clone)]
pub struct Reading {
    ethernet: bool,
    style: Style,
    icon: Option<Mark>,
    lines: [String; 2],
    pub tip: String,
}
impl Reading {
    pub fn new(
        e: Entry,
        weather: &Weather,
        speed: &Speed,
        sensors: Sensors,
        cpu: Option<i32>,
        storage: &Storage,
    ) -> Self {
        let (style, icon, lines, tip) = match e.widget {
            Widget::Weather => {
                let two = !e.compact() && e.prefs.key(Field::WeatherRows) == "two";
                (
                    if e.compact() {
                        Style::WeatherSmall
                    } else if two {
                        Style::Weather
                    } else {
                        Style::WeatherLarge
                    },
                    Mark::Glyph(weather.icon),
                    [
                        weather.temperature.clone(),
                        if two {
                            weather.condition.clone()
                        } else {
                            String::new()
                        },
                    ],
                    weather.tooltip.clone(),
                )
            }
            Widget::Network => {
                let line = speed.line(e.source);
                let full = e.prefs.key(Field::NetworkRows) == "full";
                let lines = if full {
                    line.rate.full()
                } else {
                    [line.rate.to_string(), String::new()]
                };
                let tip = format!(
                    "{} · {}",
                    line.name,
                    if full {
                        crate::language::pick("Download ↓ / upload ↑", "Приём ↓ / отдача ↑")
                    } else {
                        crate::language::pick("Download / upload", "Приём / отдача")
                    }
                );
                (
                    if full {
                        Style::NetworkFull
                    } else {
                        Style::Network
                    },
                    Mark::Glyph(line.kind.glyph()),
                    lines,
                    tip,
                )
            }
            Widget::Hardware => {
                let component = e.prefs.key(Field::Component);
                let icon = match component {
                    "cpu" => Mark::Hardware(HardwareIcon::Cpu),
                    "gpu" | "vram" => Mark::Hardware(HardwareIcon::Gpu),
                    "ram" => Mark::Hardware(HardwareIcon::Memory),
                    _ => Mark::Glyph("\u{eda2}"),
                };
                let value = sensors.reading(e, cpu, storage);
                let tip = if let Some(disk) = storage.disk(e) {
                    format!("{} · {}", e.label(), disk.name)
                } else {
                    e.label()
                };
                (
                    if e.compact() {
                        Style::Small
                    } else {
                        Style::Large
                    },
                    icon,
                    [value, String::new()],
                    tip,
                )
            }
            Widget::Batteries | Widget::Spacer => (
                if e.widget == Widget::Spacer {
                    Style::Spacer
                } else {
                    Style::Small
                },
                Mark::Glyph(""),
                Default::default(),
                String::new(),
            ),
        };
        Self {
            style,
            ethernet: e.widget == Widget::Network
                && e.source.kind == crate::network::Kind::Ethernet,
            icon: (e.prefs.key(Field::Icon) == "on").then_some(icon),
            lines,
            tip,
        }
    }
    fn icon_width(&self) -> i32 {
        match self.style {
            Style::Weather => 24,
            Style::Network | Style::WeatherSmall => NETWORK_ICON,
            _ => ICON,
        }
    }
    fn left(&self, dpi: u32) -> i32 {
        if self.icon.is_none() {
            side_inset(dpi)
        } else {
            text_left(self.icon_width(), dpi)
        }
    }
    fn font_size(&self, row: usize) -> i32 {
        match self.style {
            Style::Weather if row == 1 => 11,
            Style::Weather => 13,
            Style::NetworkFull if self.ethernet => 11,
            Style::WeatherSmall | Style::Network => 11,
            Style::Small => 12,
            _ => 14,
        }
    }
    fn width(&self, dc: HDC, dpi: u32, fonts: &Fonts) -> i32 {
        let chrome = self.left(dpi) + side_inset(dpi);
        let width = |value: &str, row| {
            unsafe {
                SelectObject(dc, fonts.get(self.font_size(row)));
            }
            text_width(dc, value, dpi)
        };
        match self.style {
            Style::Spacer => dip(8, dpi),
            Style::Weather => {
                let icon_space = if self.icon.is_none() {
                    text_left(self.icon_width(), dpi) - side_inset(dpi)
                } else {
                    0
                };
                let natural = chrome + width(&self.lines[0], 0).max(width(&self.lines[1], 1));
                (natural.clamp(
                    dip(WEATHER_MIN_WIDTH, dpi) - icon_space,
                    dip(WEATHER_MAX_WIDTH, dpi) - icon_space,
                ) * 85
                    + 50)
                    / 100
            }
            Style::Network => {
                chrome + width(crate::language::pick("99 / 9.9 KB/s", "99 / 9,9 КБ/с"), 0)
            }
            Style::NetworkFull => {
                chrome + width(crate::language::pick("↓ 9.9 MB/s", "↓ 9,9 МБ/с"), 0)
            }
            _ => chrome + width(&self.lines[0], 0),
        }
    }
    pub fn summary(&self) -> String {
        format!("{} · {}", self.tip, self.lines.join(" ").trim())
    }
}
struct Fonts([HFONT; 5]);
impl Fonts {
    fn new(dpi: u32) -> Self {
        Self([10, 11, 12, 13, 14].map(|size| font(w!("Segoe UI"), dip(size, dpi), FW_NORMAL)))
    }
    fn get(&self, size: i32) -> HFONT {
        self.0[(size - 10) as usize]
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        for f in self.0 {
            unsafe {
                DeleteObject(f);
            }
        }
    }
}

pub fn widths(devices: &[Device], readings: &[Reading], dpi: u32, prefs: Preferences) -> Vec<i32> {
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let text_font = device_font(prefs, dpi);
        let old_font = SelectObject(dc, text_font);
        let chrome = text_left(ICON, dpi) + side_inset(dpi);
        let fonts = Fonts::new(dpi);
        let mut widths: Vec<_> = readings.iter().map(|r| r.width(dc, dpi, &fonts)).collect();
        SelectObject(dc, text_font);
        let caption_width = prefs
            .charge_below()
            .then(|| dip(ICON, dpi).max(text_width(dc, "100%", dpi)) + 2 * side_inset(dpi));
        widths.extend(devices.iter().map(|d| {
            if let Some(width) = caption_width {
                width
            } else if show_charge_label(d, prefs) {
                chrome + text_width(dc, &d.charge(), dpi)
            } else {
                dip(ICON, dpi) + 2 * side_inset(dpi)
            }
        }));
        SelectObject(dc, old_font);
        DeleteObject(text_font);
        DeleteDC(dc);
        widths
    }
}

fn draw_masks(
    dc: HDC,
    layout: &Layout,
    devices: &[Device],
    readings: &[Reading],
    prefs: Preferences,
) -> Vec<Option<RECT>> {
    let mut fade = vec![None; layout.cells.len()];
    unsafe {
        SetBkMode(dc, OPAQUE as i32);
        SetBkColor(dc, 0);
        SetTextColor(dc, 0xffffff);
        SetStretchBltMode(dc, HALFTONE);
        SetBrushOrgEx(dc, 0, 0, null_mut());
        let dpi = layout.dpi;
        let fonts = Fonts::new(dpi);
        let text_font = fonts.get(13);
        let original_font = SelectObject(dc, text_font);
        let icon_fonts = [ICON, ROW_ICON_HEIGHT]
            .map(|size| font(w!("Segoe Fluent Icons"), dip(size, dpi), FW_NORMAL));
        for (index, cell) in layout.cells.iter().enumerate() {
            let Some(r) = cell.tile.entry().and_then(|i| readings.get(i)) else {
                continue;
            };
            let rect = cell.rect();
            let left = cell.x + r.left(dpi);
            let right = rect.right - side_inset(dpi);
            if let Some(Mark::Hardware(kind)) = r.icon {
                hardware_icon(
                    dc,
                    kind,
                    cell.x + side_inset(dpi),
                    cell.y
                        + (cell.height - dip(if r.style == Style::Large { 16 } else { 13 }, dpi))
                            / 2,
                    dpi,
                    r.style == Style::Large,
                );
            } else if let Some(Mark::Glyph(glyph)) = r.icon {
                let weather = matches!(
                    r.style,
                    Style::Weather | Style::WeatherLarge | Style::WeatherSmall
                );
                let face = if weather {
                    w!("Segoe UI Emoji")
                } else {
                    w!("Segoe Fluent Icons")
                };
                let symbol = font(face, dip(r.icon_width(), dpi), FW_NORMAL);
                SelectObject(dc, symbol);
                label(
                    dc,
                    glyph,
                    RECT {
                        left: cell.x + side_inset(dpi),
                        right: cell.x + side_inset(dpi) + dip(r.icon_width(), dpi),
                        ..rect
                    },
                    DT_CENTER | DT_VCENTER,
                );
                SelectObject(dc, text_font);
                DeleteObject(symbol);
            }
            let two = matches!(r.style, Style::Weather | Style::NetworkFull);
            let mid = cell.y + cell.height / 2;
            for (row, line) in r.lines.iter().enumerate().take(if two { 2 } else { 1 }) {
                SelectObject(dc, fonts.get(r.font_size(row)));
                let area = RECT {
                    left,
                    right,
                    top: if row == 1 { mid } else { rect.top },
                    bottom: if two && row == 0 { mid } else { rect.bottom },
                };
                let align = if r.style != Style::Weather {
                    DT_VCENTER
                } else if row == 0 {
                    DT_BOTTOM
                } else {
                    DT_TOP
                };
                if r.style == Style::Weather && row == 1 {
                    if right > left && text_width(dc, line, dpi) > right - left {
                        fade[index] = Some(RECT {
                            left: left.max(right - dip(WEATHER_FADE, dpi)),
                            ..area
                        });
                    }
                    label(dc, line, area, DT_LEFT | align);
                } else {
                    metric_label(dc, line, area, align, dpi)
                }
            }
        }
        for cell in &layout.cells {
            let Some(d) = cell.tile.device().and_then(|i| devices.get(i)) else {
                continue;
            };
            let prefs = cell.tile.charge_style(prefs);
            let stacked = prefs.battery_two_rows();
            let icon = dip(if stacked { ROW_ICON_HEIGHT } else { ICON }, dpi);
            let icon_font = icon_fonts[usize::from(stacked)];
            let text_font = fonts.get(if prefs.charge_below() {
                10
            } else if stacked {
                12
            } else {
                13
            });
            let bounds = cell.rect();
            let area = device_icon_rect(*cell, layout.dpi, prefs.charge_below());
            SelectObject(dc, icon_font);
            let symbol = d.symbol.filter(|&ch| {
                let mut index = 0xffff;
                GetGlyphIndicesW(dc, &(ch as u16), 1, &mut index, GGI_MARK_NONEXISTING_GLYPHS)
                    != GDI_ERROR as u32
                    && index != 0xffff
                    && index != 0
            });
            if let Some(ch) = symbol {
                label(dc, &ch.to_string(), area, DT_CENTER | DT_VCENTER);
            } else if let Some(mask) = &d.glyph {
                let pixels: Vec<u32> = mask.iter().map(|&a| u32::from(a) * 0x010101).collect();
                let size = GLYPH_SIZE as i32;
                StretchDIBits(
                    dc,
                    area.left + (area.right - area.left - icon) / 2,
                    area.top,
                    icon,
                    icon,
                    0,
                    0,
                    size,
                    size,
                    pixels.as_ptr().cast(),
                    &bitmap_info(size, size),
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
            } else {
                SelectObject(dc, text_font);
                label(
                    dc,
                    &d.name.chars().next().unwrap_or('?').to_string(),
                    area,
                    DT_CENTER | DT_VCENTER,
                );
            }
            SelectObject(dc, text_font);
            if prefs.charge_below() {
                label(
                    dc,
                    &d.charge(),
                    RECT {
                        top: area.bottom + dip(1, layout.dpi),
                        ..bounds
                    },
                    DT_CENTER | DT_TOP,
                );
                continue;
            }
            if !show_charge_label(d, prefs) {
                continue;
            }
            label(
                dc,
                &d.charge(),
                RECT {
                    left: cell.x + text_left(ICON, layout.dpi),
                    right: cell.x + cell.width - side_inset(layout.dpi),
                    ..bounds
                },
                DT_LEFT | DT_VCENTER,
            );
        }
        SelectObject(dc, original_font);
        for f in icon_fonts {
            DeleteObject(f);
        }
    }
    fade
}

fn show_charge_label(device: &Device, prefs: Preferences) -> bool {
    prefs.percentages() || (device.level.is_none() && prefs.key(Field::BatteryDisplay) == "level")
}

// Measure the ink itself: a keyboard and a phone occupy different heights in the same slot.
fn glyph_rows(pixels: &[u32], stride: i32, cell: Cell) -> Option<Range<i32>> {
    let mut ink = (0..cell.height).filter(|&y| {
        let start = ((cell.y + y) * stride + cell.x) as usize;
        pixels[start..start + cell.width as usize]
            .iter()
            .any(|p| p & 0x00ff_ffff != 0)
    });
    let top = ink.next()?;
    Some(top..ink.next_back().unwrap_or(top) + 1)
}

const EMPTY_ICON_ALPHA: u32 = 96;

fn charge_opacity(rows: &Range<i32>, y: i32, level: u8) -> u32 {
    // Keep fractional coverage on the waterline even for the short two-row icons.
    let height = rows.end - rows.start;
    let filled = height * i32::from(level.min(100)) - (rows.end - 1 - y) * 100;
    EMPTY_ICON_ALPHA + ((255 - EMPTY_ICON_ALPHA) * filled.clamp(0, 100) as u32 + 50) / 100
}

// Keep the column anchors when an occasional three-digit reading needs more room.
fn metric_label(dc: HDC, value: &str, rect: RECT, align: u32, dpi: u32) {
    let available = rect.right - rect.left;
    if available <= 0 {
        return;
    }
    let natural = text_width(dc, value, dpi);
    if natural > available {
        unsafe {
            let saved = SaveDC(dc);
            if saved != 0 {
                let scale = available as f32 / natural as f32;
                let transform = XFORM {
                    eM11: scale,
                    eM22: 1.0,
                    eDx: rect.left as f32 * (1.0 - scale),
                    ..Default::default()
                };
                if SetGraphicsMode(dc, GM_ADVANCED) != 0 && SetWorldTransform(dc, &transform) != 0 {
                    label(
                        dc,
                        value,
                        RECT {
                            right: rect.left + natural,
                            ..rect
                        },
                        DT_LEFT | align,
                    );
                    RestoreDC(dc, saved);
                    return;
                }
                RestoreDC(dc, saved);
            }
        }
    }
    label(dc, value, rect, DT_LEFT | align);
}

fn label(dc: HDC, text: &str, mut rect: RECT, align: u32) {
    if text.is_empty() {
        return;
    }
    let text: Vec<_> = text.encode_utf16().collect();
    unsafe {
        DrawTextW(
            dc,
            text.as_ptr(),
            text.len() as i32,
            &mut rect,
            align | DT_SINGLELINE | DT_NOPREFIX,
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::Tile;

    #[test]
    fn separate_charge_groups_mix_full_and_stacked_devices() {
        let mut settings = Settings {
            language: Default::default(),
            panels: crate::widgets::Panel::defaults(),
            entries: vec![],
            selections: Default::default(),
        };
        settings.add("batteries", None, 0).unwrap();
        let second = settings.add("batteries", None, 0).unwrap();
        settings.entries[1].prefs.set(Field::BatteryTwoRows, 1);
        settings
            .selections
            .get_mut(&second)
            .unwrap()
            .extend(["c".into(), "d".into()]);
        let devices: Vec<_> = ["a", "b", "c", "d"]
            .into_iter()
            .map(|id| Device {
                id: id.into(),
                name: id.into(),
                level: Some(50),
                glyph: None,
                symbol: None,
                source: crate::devices::Source::Bluetooth,
            })
            .collect();
        for dpi in [96, 120, 144] {
            let groups = charge_tiles(&settings, &devices, dpi, |id| id == "a" || id == "b");
            let tiles = settings.tiles(&[0, 0], &groups);
            let (cells, width, height) = crate::taskbar::arrange_cells(
                &tiles[0],
                dip(40, dpi),
                1000,
                dpi,
                settings.battery(),
            );
            assert_eq!(
                cells
                    .iter()
                    .map(|c| c.tile.device().unwrap())
                    .collect::<Vec<_>>(),
                [0, 1, 2, 3]
            );
            assert_eq!(cells[0].height, height);
            assert_eq!(cells[1].height, height);
            assert_eq!(cells[2].x, cells[3].x);
            assert_eq!(cells[3].y, cells[2].height);
            let layout = Layout {
                cells,
                width,
                height,
                dpi,
                x: 0,
                y: 0,
                on_bar: true,
            };
            for light in [true, false] {
                assert!(
                    render_pixels(
                        &layout,
                        &devices,
                        &[],
                        settings.battery(),
                        light,
                        None,
                        |_, pixels| layout.cells.iter().all(|c| (c.y..c.y + c.height).any(|y| {
                            pixels[(y * width + c.x) as usize..(y * width + c.x + c.width) as usize]
                                .iter()
                                .any(|p| p >> 24 != 0)
                        }))
                    )
                    .unwrap()
                );
            }
        }
    }

    #[test]
    fn spacer_is_transparent_across_both_rows_at_each_scale() {
        let mut settings = Settings::default();
        let id = settings.add("spacer", None, 0).unwrap();
        let e = *settings.entries.iter().find(|e| e.id == id).unwrap();
        let reading = Reading::new(
            e,
            &Weather::default(),
            &Speed::default(),
            Sensors::default(),
            None,
            &Storage::default(),
        );
        let prefs = settings.battery();
        for dpi in [96, 120, 144] {
            let width = widths(&[], std::slice::from_ref(&reading), dpi, prefs)[0];
            assert_eq!(width, dip(8, dpi));
            let row = dip(40, dpi);
            let (cells, width, height) =
                crate::taskbar::arrange_cells(&[(Tile::Spacer, width)], row, 400, dpi, prefs);
            assert_eq!((cells[0].row, cells[0].height), (CellRow::Full, row));
            let layout = Layout {
                x: 0,
                y: 0,
                width,
                height,
                cells,
                dpi,
                on_bar: true,
            };
            for light in [true, false] {
                assert_eq!(
                    render_pixels(&layout, &[], &[], prefs, light, Some(0), |_, pixels| pixels
                        .iter()
                        .all(|&p| p == 0)),
                    Some(true)
                );
            }
        }
    }

    #[test]
    fn rasterize_both_weather_and_network_modes_at_fractional_dpi() {
        let settings = crate::widgets::Settings::default();
        for dpi in [96, 120, 144] {
            let mut weather = settings.entries[0];
            let mut network = settings.entries[1];
            let value = Weather {
                temperature: "−31 °C".into(),
                condition: "Сильный дождь с грозой в течение дня".into(),
                ..Default::default()
            };
            let reading = |e| {
                Reading::new(
                    e,
                    &value,
                    &Speed::default(),
                    Sensors::default(),
                    None,
                    &Storage::default(),
                )
            };
            let two = reading(weather);
            weather.prefs.set(Field::WeatherRows, 1);
            weather.prefs.set(Field::Icon, 0);
            let one = reading(weather);
            assert!(
                one.lines[1].is_empty()
                    && one.icon.is_none()
                    && one.font_size(0) > two.font_size(1)
            );
            network.source = crate::network::Source::DEFAULTS[1];
            let compact = reading(network);
            network.prefs.set(Field::NetworkRows, 1);
            let full = reading(network);
            assert_eq!(full.font_size(0), compact.font_size(0));
            assert_eq!(two.font_size(0), 13);
            assert_eq!(full.left(dpi), text_left(ICON, dpi));
            assert_eq!(two.icon_width(), 24);
            assert_eq!(full.lines, ["↓ —", "↑ —"]);
            let mut readings = [two, one, compact, full];
            readings[2].lines[0] = "999 / <0,1 МБ/с".into();
            let prefs = settings.battery();
            let widths = widths(&[], &readings, dpi, prefs);
            let height = dip(38, dpi);
            let mut x = 0;
            let cells = widths
                .iter()
                .enumerate()
                .map(|(i, &width)| {
                    let cell = Cell {
                        tile: Tile::Widget(i),
                        row: CellRow::Full,
                        x,
                        y: 0,
                        width,
                        height,
                    };
                    x += width;
                    cell
                })
                .collect();
            let layout = Layout {
                x: 0,
                y: 0,
                width: x,
                height,
                cells,
                dpi,
                on_bar: true,
            };
            unsafe {
                let dc = CreateCompatibleDC(null_mut());
                let mut bits = null_mut();
                let bitmap = CreateDIBSection(
                    dc,
                    &bitmap_info(x, height),
                    DIB_RGB_COLORS,
                    &mut bits,
                    null_mut(),
                    0,
                );
                assert!(!bitmap.is_null());
                let previous = SelectObject(dc, bitmap);
                let pixels =
                    std::slice::from_raw_parts_mut(bits.cast::<u32>(), (x * height) as usize);
                for light in [true, false] {
                    pixels.fill(0);
                    let fade = draw_masks(dc, &layout, &[], &readings, prefs);
                    GdiFlush();
                    assert!(fade[0].is_some() && fade[1..].iter().all(Option::is_none));
                    colorize(pixels, &layout, &[], prefs, &fade, light, None);
                    for cell in &layout.cells {
                        for half in [0, 1] {
                            let ink = (half * height / 2..(half + 1) * height / 2).flat_map(|y| {
                                &pixels[(y * x + cell.x) as usize
                                    ..(y * x + cell.x + cell.width) as usize]
                            });
                            assert!(ink.into_iter().any(|&p| p >> 24 > 128
                                && (if light { p & 255 < 64 } else { p & 255 > 128 })));
                        }
                    }
                }
                SelectObject(dc, previous);
                DeleteObject(bitmap);
                DeleteDC(dc);
            }
        }
    }

    #[test]
    fn editor_preview_uses_taskbar_metrics_for_full_and_half_height() {
        use crate::widgets::{Settings, Slot};
        let mut settings = Settings {
            language: Default::default(),
            panels: crate::widgets::Panel::defaults(),
            entries: vec![],
            selections: Default::default(),
        };
        let full = settings.add("cpu", Some("current"), 0).unwrap();
        settings.place(full, 0, Slot::Full, None, None).unwrap();
        settings.add("cpu", Some("current"), 1).unwrap();
        let sensors = Sensors {
            cpu_clock_mhz: Some(4200),
            ..Default::default()
        };
        for dpi in [96, 120, 144] {
            let readings: Vec<_> = settings
                .entries
                .iter()
                .map(|&e| {
                    Reading::new(
                        e,
                        &Weather::default(),
                        &Speed::default(),
                        sensors,
                        None,
                        &Storage::default(),
                    )
                })
                .collect();
            assert_eq!(readings[0].font_size(0), 14);
            assert_eq!(readings[0].icon_width(), 16);
            assert_eq!(readings[1].font_size(0), 12);
            for light in [true, false] {
                let preview = Preview {
                    hidden: Default::default(),
                    readings: readings.clone(),
                    devices: vec![],
                    dpi,
                    light,
                };
                let measured = widths(&[], &readings, dpi, settings.battery());
                for (i, image) in preview.images(&settings).iter().enumerate() {
                    let height = dip(if i == 0 { 40 } else { 20 }, dpi);
                    assert_eq!(image["height"], height);
                    assert_eq!(image["width"], measured[i]);
                    let pixels = image["pixels"].as_array().unwrap();
                    assert_eq!(pixels.len(), (height * measured[i]) as usize);
                    assert!(
                        pixels
                            .iter()
                            .filter_map(|p| p.as_u64())
                            .any(|p| p >> 24 > 128)
                    );
                }
            }
        }
    }

    #[test]
    fn charge_fills_the_visible_device_glyph_from_the_bottom() {
        let cell = Cell {
            tile: Tile::Device(0, None),
            row: CellRow::Lower,
            x: 1,
            y: 1,
            width: 3,
            height: 7,
        };
        let mut pixels = [0; 5 * 9];
        pixels[5] = 0xffffff; // Adjacent cell
        assert_eq!(glyph_rows(&pixels, 5, cell), None);
        pixels[3 * 5 + 2] = 0x101010;
        pixels[7 * 5 + 3] = 0xffffff;
        let rows = glyph_rows(&pixels, 5, cell).unwrap();
        assert_eq!(rows, 2..7);
        for y in rows.clone() {
            assert_eq!(charge_opacity(&rows, y, 0), EMPTY_ICON_ALPHA);
            assert_eq!(charge_opacity(&rows, y, 100), 255);
        }
        let half: Vec<_> = rows.clone().map(|y| charge_opacity(&rows, y, 50)).collect();
        assert_eq!(half, [EMPTY_ICON_ALPHA, EMPTY_ICON_ALPHA, 176, 255, 255]);
    }

    #[test]
    fn long_weather_line_fades_to_transparent_at_its_edge() {
        assert_eq!(fade_opacity(40, 90, 112), 255);
        assert_eq!(fade_opacity(90, 90, 112), 255);
        assert!((120..=135).contains(&fade_opacity(100, 90, 112)));
        assert_eq!(fade_opacity(111, 90, 112), 0);
    }

    #[test]
    fn only_known_levels_below_twenty_are_red_in_each_theme() {
        for light in [true, false] {
            let standard = percent_color(None, light);
            assert_eq!(standard[0], standard[1]);
            assert_eq!(standard[1], standard[2]);
            for level in 0..=100 {
                let color = percent_color(Some(level), light);
                if level < 20 {
                    assert!(color[0] > color[1] && color[0] > color[2]);
                } else {
                    assert_eq!(color, standard);
                }
            }
        }
    }
}
