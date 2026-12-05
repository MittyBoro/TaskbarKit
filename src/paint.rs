use crate::widgets::{Entry, Field, Preferences, Settings, Tile, Widget};
use crate::{
    devices::{Device, GLYPH_SIZE},
    hardware::{Sensors, Storage},
    music::{self, Control, Snapshot},
    network::Speed,
    taskbar::{Cell, CellRow, Layout, dip},
    weather::Weather,
};
use std::{ops::Range, ptr::null_mut, time::Duration};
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
    hover: Option<Hit>,
    music_time: MusicScrollTime,
) -> (bool, bool) {
    let mut marquee = Marquee {
        time: Some(music_time),
        active: false,
    };
    let presented = render_pixels(
        layout,
        devices,
        readings,
        prefs,
        light,
        hover,
        &mut marquee,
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
    .unwrap_or(false);
    (presented, marquee.active)
}

#[derive(Clone, Copy)]
pub struct MusicScrollTime {
    pub elapsed: Duration,
    pub paused_at: Option<Duration>,
}

#[derive(Default)]
struct Marquee {
    time: Option<MusicScrollTime>,
    active: bool,
}

fn render_pixels<T>(
    layout: &Layout,
    devices: &[Device],
    readings: &[Reading],
    prefs: Preferences,
    light: bool,
    hover: Option<Hit>,
    marquee: &mut Marquee,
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
        let fade = draw_masks(dc, layout, devices, readings, prefs, marquee);
        GdiFlush();
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), len);
        colorize(
            pixels, layout, devices, readings, prefs, &fade, light, hover,
        );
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
    expanded: &std::collections::BTreeSet<u64>,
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
            settings
                .battery_devices(
                    e,
                    devices,
                    e.expands_battery() && expanded.contains(&e.id),
                    &visible,
                )
                .into_iter()
                .map(|i| {
                    (
                        Tile::Device(
                            i,
                            Some(crate::widgets::ChargeGroup {
                                id: e.id,
                                display: e.prefs.index(Field::BatteryDisplay) as u8,
                                stacked: e.prefs.battery_two_rows(),
                            }),
                        ),
                        sizes[i],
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
        let groups = charge_tiles(settings, &self.devices, dpi, &Default::default(), |id| {
            !self.hidden.contains(id)
        });
        settings
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                if matches!(e.widget, Widget::Spacer | Widget::Divider) {
                    return serde_json::Value::Null;
                }
                let tiles = if e.widget == Widget::Batteries {
                    groups[i].clone()
                } else {
                    vec![(if e.widget == Widget::Fold { Tile::Fold(e.id, 0) } else { Tile::Widget(i) }, widths[i])]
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
                render_pixels(&layout, &self.devices, &self.readings, prefs, self.light, None, &mut Marquee::default(), image)
                    .unwrap_or_default()
            })
            .collect()
    }
}

fn colorize(
    pixels: &mut [u32],
    layout: &Layout,
    devices: &[Device],
    readings: &[Reading],
    prefs: Preferences,
    fade: &[Option<RECT>],
    light: bool,
    hover: Option<Hit>,
) {
    let neutral = percent_color(None, light);
    let label_start = text_left(ICON, layout.dpi) as usize;
    let bg = if light { 240 } else { 35 };
    for (index, cell) in layout.cells.iter().enumerate() {
        let visible_width = cell.width.min(layout.width - cell.x);
        if visible_width <= 0 || matches!(cell.tile, Tile::Spacer(_)) {
            continue;
        }
        let music = cell
            .tile
            .entry()
            .and_then(|i| readings.get(i))
            .and_then(|reading| reading.music.as_ref());
        let geometry = music.map(|m| m.geometry(*cell, layout.dpi));
        // Keep the taskbar-style outline one physical pixel wide at every DPI.
        let stroke = 1;
        let backdrop = geometry.as_ref().map(|g| {
            let rect = g.backdrop;
            let inner = RECT {
                left: rect.left + stroke,
                top: rect.top + stroke,
                right: rect.right - stroke,
                bottom: rect.bottom - stroke,
            };
            (rect, inner)
        });
        let radius = dip(4, layout.dpi);
        let hover_alpha = if music.is_some() { 28 } else { 16 };
        let fill_alpha = Music::fill_alpha(light);
        let tint = if light { 0 } else { 255 };
        let highlight_rect = hover
            .filter(|h| h.cell == index)
            .and_then(|h| match h.music {
                Some((_, music::Action::Playback(control))) => {
                    geometry.as_ref().map(|g| g.button(control))
                }
                Some((_, music::Action::OpenPlayer)) => geometry.as_ref().map(|g| g.backdrop),
                None => Some(cell.rect()),
            });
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
            glyph_rows(
                pixels,
                layout.width,
                Cell {
                    width: visible_width,
                    ..icon_band
                },
            )
            .map(|rows| (rows, value))
        });
        for y in 0..cell.height {
            let icon_opacity = match &fill {
                Some((rows, value)) => charge_opacity(rows, y, *value),
                None if level_icon => EMPTY_ICON_ALPHA,
                None => 255,
            };
            let fade_row = fade[index].filter(|r| (r.top..r.bottom).contains(&(cell.y + y)));
            let offset = ((cell.y + y) * layout.width + cell.x) as usize;
            for (x, pixel) in pixels[offset..offset + visible_width as usize]
                .iter_mut()
                .enumerate()
            {
                let coverage =
                    ((*pixel & 255) + ((*pixel >> 8) & 255) * 2 + ((*pixel >> 16) & 255)) / 4;
                let column = cell.x + x as i32;
                let coverage = match fade_row {
                    Some(r) if (r.left..r.right).contains(&column) => {
                        coverage * fade_opacity(column, r.left, r.right) / 255
                    }
                    _ if icon_opacity < 255
                        && y < icon_band.height
                        && (captioned || x < label_start) =>
                    {
                        coverage * icon_opacity / 255
                    }
                    _ => coverage,
                };
                let rounded = |rect, alpha| {
                    rounded_opacity(cell.x + x as i32, cell.y + y, rect, radius, alpha)
                };
                let highlight = highlight_rect.map_or(0, |rect| rounded(rect, hover_alpha));
                let (surface_alpha, surface_ink) = backdrop.map_or((0, 0), |(rect, inner)| {
                    let outer = rounded(rect, 255);
                    let inside = rounded_opacity(column, cell.y + y, inner, radius - stroke, 255);
                    let edge = (outer.saturating_sub(inside) * 16 + 127) / 255;
                    let fill = (outer * fill_alpha / 255) * (255 - edge) / 255;
                    (edge + fill, tint * edge + 255 * fill)
                });
                // Compose the glyph, hover tint and backdrop in premultiplied BGRA.
                let remaining = 255 - coverage;
                let (alpha, background) = if layout.on_bar {
                    let backdrop = surface_alpha * (255 - highlight) / 255;
                    (
                        (coverage + (highlight + backdrop) * remaining / 255).max(1),
                        (tint * highlight + surface_ink * (255 - highlight) / 255) * remaining
                            / 255,
                    )
                } else {
                    let panel = (bg * (255 - surface_alpha) + surface_ink) / 255;
                    let base = (panel * (255 - highlight) + tint * highlight) / 255;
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
        if let Some((cover, geometry)) = music.and_then(Music::cover).zip(geometry) {
            draw_cover(pixels, layout.width, geometry.cover, cover, radius);
        }
        if cell.opacity < 255 {
            let opacity = u32::from(cell.opacity);
            for y in cell.y..cell.y + cell.height {
                let start = (y * layout.width + cell.x) as usize;
                for pixel in &mut pixels[start..start + visible_width as usize] {
                    let rb = ((*pixel & 0x00ff00ff) * opacity >> 8) & 0x00ff00ff;
                    let ag = (((*pixel >> 8) & 0x00ff00ff) * opacity >> 8) & 0x00ff00ff;
                    *pixel = rb | (ag << 8);
                }
            }
        }
    }
    let overflow = layout
        .cells
        .iter()
        .map(|cell| cell.x + cell.width - layout.width)
        .max()
        .unwrap_or(0);
    if overflow > 0 {
        let fade_width = dip(LABEL_FADE, layout.dpi).min(overflow);
        let start = (layout.width - fade_width).max(0);
        for row in pixels.chunks_exact_mut(layout.width as usize) {
            for (x, pixel) in row.iter_mut().enumerate().skip(start as usize) {
                let opacity = fade_opacity(x as i32, start, layout.width);
                // Scale all four premultiplied channels, including covers and hover fills.
                let channels = pixel
                    .to_le_bytes()
                    .map(|v| ((u32::from(v) * opacity + 127) / 255) as u8);
                *pixel = u32::from_le_bytes(channels);
            }
        }
    }
}

fn draw_cover(pixels: &mut [u32], stride: i32, rect: RECT, cover: &[u8], radius: i32) {
    let size = music::COVER_SIZE as i32;
    let radius = radius.min((rect.right - rect.left).min(rect.bottom - rect.top) / 2);
    for y in rect.top..rect.bottom {
        let row = ((2 * (y - rect.top) + 1) * size / (2 * (rect.bottom - rect.top))) * size;
        for x in rect.left..rect.right.min(stride) {
            let opacity = rounded_opacity(x, y, rect, radius, 255);
            if opacity == 0 {
                continue;
            }
            let column = (2 * (x - rect.left) + 1) * size / (2 * (rect.right - rect.left));
            let source = ((row + column) * 4) as usize;
            let pixel = &mut pixels[(y * stride + x) as usize];
            let remaining = 255 - (u32::from(cover[source + 3]) * opacity + 127) / 255;
            let mut blended = 0;
            for (channel, &value) in cover[source..source + 4].iter().enumerate() {
                let shift = channel * 8;
                let background = (*pixel >> shift) & 255;
                let foreground = (u32::from(value) * opacity + 127) / 255;
                blended |= (foreground + (background * remaining + 127) / 255) << shift;
            }
            *pixel = blended;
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

fn rounded_opacity(x: i32, y: i32, rect: RECT, radius: i32, opacity: u32) -> u32 {
    if !(rect.left..rect.right).contains(&x) || !(rect.top..rect.bottom).contains(&y) {
        return 0;
    }
    if radius == 0 {
        return opacity;
    }
    let r = radius as f32;
    let dx = (r - ((x - rect.left).min(rect.right - 1 - x) as f32 + 0.5)).max(0.0);
    let dy = (r - ((y - rect.top).min(rect.bottom - 1 - y) as f32 + 0.5)).max(0.0);
    (opacity as f32 * (r + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0)).round() as u32
}

fn percent_color(level: Option<u8>, light: bool) -> [u32; 3] {
    match (level, light) {
        (Some(0..=20), true) => [157, 71, 76],
        (Some(0..=20), false) => [232, 161, 164],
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
const LABEL_FADE: i32 = 22;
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
    Fold,
    Spacer,
    Music,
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
    pub music: Option<Music>,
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
            Widget::Fold | Widget::Divider => (
                Style::Fold,
                Mark::Glyph(""),
                Default::default(),
                String::new(),
            ),
            Widget::Music => return Self::music(e, None),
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
                    _ => Mark::Glyph(crate::hardware::DRIVE_GLYPH),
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
            music: None,
        }
    }
    pub fn music(entry: Entry, snapshot: Option<Snapshot>) -> Self {
        let metadata = snapshot.as_ref().map(|s| s.metadata.as_ref());
        let title = metadata.map_or("", |m| m.title.trim());
        let title = if snapshot.is_none() {
            crate::language::pick("No active media", "Нет активного трека")
        } else if title.is_empty() {
            crate::language::pick("Unknown track", "Без названия")
        } else {
            title
        };
        let artist = metadata.map_or("", |m| m.artist.trim());
        let description: String = if artist.is_empty() {
            title.into()
        } else {
            format!("{artist} — {title}")
        };
        Self {
            ethernet: false,
            style: Style::Music,
            icon: None,
            lines: [
                description.clone(),
                snapshot
                    .as_ref()
                    .map_or_else(String::new, |s| s.progress.to_string()),
            ],
            tip: description,
            music: Some(Music {
                compact: entry.compact(),
                show_cover: entry.prefs.key(Field::MusicCover) == "on",
                show_text: entry.prefs.key(Field::MusicText) == "on",
                snapshot,
            }),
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
        if let Some(music) = &self.music {
            return music.width(dpi);
        }
        let chrome = self.left(dpi) + side_inset(dpi);
        let width = |value: &str, row| {
            unsafe {
                SelectObject(dc, fonts.get(self.font_size(row)));
            }
            text_width(dc, value, dpi)
        };
        match self.style {
            Style::Fold => dip(32, dpi),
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
        if self.music.is_some() {
            return self.tip.clone();
        }
        format!("{} · {}", self.tip, self.lines.join(" ").trim())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    pub cell: usize,
    pub music: Option<(u64, music::Action)>,
}

#[derive(Clone)]
pub struct Music {
    compact: bool,
    show_cover: bool,
    show_text: bool,
    snapshot: Option<Snapshot>,
}

pub struct MusicGeometry {
    pub track: RECT,
    backdrop: RECT,
    cover: RECT,
    title: RECT,
    buttons: [RECT; 3],
}

impl MusicGeometry {
    pub fn button(&self, control: Control) -> RECT {
        self.buttons[control as usize]
    }
}

impl Music {
    const BUTTON_WIDTH: i32 = 20;
    const BUTTON_GAP: i32 = 4;
    const INSET: i32 = 12;
    const COVER_GAP: i32 = 8;
    const CONTROL_GAP: i32 = 10;

    fn fill_alpha(light: bool) -> u32 {
        if light { 128 } else { 15 }
    }

    fn backdrop_gap(&self, dpi: u32) -> i32 {
        if self.compact { dip(1, dpi) } else { 0 }
    }

    fn cover_padding(&self, dpi: u32) -> i32 {
        dip(if self.compact { 1 } else { 4 }, dpi)
    }

    fn width(&self, dpi: u32) -> i32 {
        // Reserve the cover and its leading padding for the tallest taskbar row.
        let leading = if self.show_cover {
            let height = dip(if self.compact { 20 } else { 40 }, dpi);
            dip(2, dpi) + height - 2 * self.backdrop_gap(dpi) - self.cover_padding(dpi)
        } else {
            dip(Self::INSET, dpi)
        };
        leading
            + dip(Self::INSET, dpi)
            + 3 * dip(Self::BUTTON_WIDTH, dpi)
            + 2 * dip(Self::BUTTON_GAP, dpi)
            + i32::from(self.show_cover && self.show_text) * dip(Self::COVER_GAP, dpi)
            + i32::from(self.show_cover || self.show_text) * dip(Self::CONTROL_GAP, dpi)
            + i32::from(self.show_text) * dip(84, dpi)
    }

    pub fn geometry(&self, cell: Cell, dpi: u32) -> MusicGeometry {
        let bounds = cell.rect();
        let margin = dip(2, dpi).min(cell.width / 2);
        let row_gap = self.backdrop_gap(dpi);
        let backdrop = RECT {
            left: bounds.left + margin,
            right: bounds.right - margin,
            top: bounds.top + row_gap,
            bottom: bounds.bottom - row_gap,
        };
        let right = bounds.right - dip(Self::INSET, dpi).min(cell.width / 2);
        let left = if self.show_cover {
            backdrop.left + self.cover_padding(dpi)
        } else {
            bounds.left + dip(Self::INSET, dpi)
        }
        .min(right);
        let inner = right - left;
        let gap = dip(Self::BUTTON_GAP, dpi).min(inner / 5);
        let button_width = dip(Self::BUTTON_WIDTH, dpi).min((inner - 2 * gap) / 3);
        let vertical = dip(if self.compact { 2 } else { 3 }, dpi).min(cell.height / 4);
        let inner_height = cell.height - 2 * vertical;
        let button_height = dip(26, dpi).min(inner_height);
        let button_top = bounds.top + (cell.height - button_height) / 2;
        let controls = right - 3 * button_width - 2 * gap;
        let buttons = std::array::from_fn(|i| {
            let left = controls + i as i32 * (button_width + gap);
            RECT {
                left,
                right: left + button_width,
                top: button_top,
                bottom: button_top + button_height,
            }
        });
        let track_right = (controls - dip(Self::CONTROL_GAP, dpi)).max(left);
        let height = backdrop.bottom - backdrop.top;
        // A square inset on three sides ends at backdrop.left + height - padding.
        let padding = self
            .cover_padding(dpi)
            .max(backdrop.left + height - track_right);
        let cover_size = if self.show_cover {
            (height - 2 * padding).max(0)
        } else {
            0
        };
        let cover_left = if cover_size > 0 {
            backdrop.left + padding
        } else {
            left
        };
        let cover_top = backdrop.top + (height - cover_size) / 2;
        let cover = RECT {
            left: cover_left,
            right: cover_left + cover_size,
            top: cover_top,
            bottom: cover_top + cover_size,
        };
        let title_left =
            (cover.right + i32::from(self.show_cover) * dip(Self::COVER_GAP, dpi)).min(track_right);
        MusicGeometry {
            backdrop,
            track: RECT {
                left: cover_left,
                right: if self.show_cover || self.show_text {
                    track_right
                } else {
                    cover_left
                },
                ..bounds
            },
            cover,
            title: RECT {
                left: title_left,
                right: if self.show_text {
                    track_right
                } else {
                    title_left
                },
                top: bounds.top + vertical,
                bottom: bounds.bottom - vertical,
            },
            buttons,
        }
    }

    pub fn playback(&self) -> music::Playback {
        self.snapshot
            .as_ref()
            .map_or_else(Default::default, |s| s.playback)
    }

    pub fn session(&self) -> Option<u64> {
        self.snapshot.as_ref().map(|s| s.id)
    }

    fn cover(&self) -> Option<&[u8]> {
        if !self.show_cover {
            return None;
        }
        self.snapshot.as_ref()?.metadata.cover.as_deref()
    }

    fn draw(
        &self,
        dc: HDC,
        cell: Cell,
        dpi: u32,
        fonts: &Fonts,
        icons: HFONT,
        lines: &[String; 2],
        marquee: &mut Marquee,
    ) -> Option<RECT> {
        let geometry = self.geometry(cell, dpi);
        let playback = self.playback();
        let mut title = geometry.title;
        unsafe {
            SelectObject(dc, icons);
            if self.show_cover && self.cover().is_none() {
                label(
                    dc,
                    Widget::Music.glyph(),
                    geometry.cover,
                    DT_CENTER | DT_VCENTER,
                );
            }
            for control in Control::ALL {
                SetTextColor(
                    dc,
                    if playback.allows(control) {
                        0xffffff
                    } else {
                        0x767676
                    },
                );
                label(
                    dc,
                    control.glyph(playback.playing),
                    geometry.button(control),
                    DT_CENTER | DT_VCENTER,
                );
            }
            SetTextColor(dc, 0xffffff);
            if !self.show_text || title.left >= title.right || title.top >= title.bottom {
                return None;
            }
            let two_lines = !self.compact && !lines[1].is_empty();
            if two_lines {
                let bottom = title.bottom;
                title.bottom = cell.y + cell.height / 2;
                SelectObject(dc, fonts.get(10));
                SetTextColor(dc, 0xbfbfbf);
                metric_label(
                    dc,
                    &lines[1],
                    RECT {
                        top: title.bottom,
                        bottom,
                        ..title
                    },
                    DT_TOP,
                    dpi,
                );
                SetTextColor(dc, 0xffffff);
            }
            SelectObject(dc, fonts.get(if self.compact { 11 } else { 12 }));
            let align = if two_lines { DT_BOTTOM } else { DT_VCENTER };
            let text = &lines[0];
            let width = text_width(dc, text, dpi);
            let overflows = width > title.right - title.left;
            if overflows
                && self.snapshot.is_some()
                && let Some(time) = marquee.time
                && scroll_title(dc, text, title, width, align, dpi, time)
            {
                marquee.active = true;
            } else {
                label(dc, text, title, align);
            }
            overflows.then_some(RECT {
                left: title.left.max(title.right - dip(LABEL_FADE, dpi)),
                ..title
            })
        }
    }
}

fn scroll_title(
    dc: HDC,
    text: &str,
    area: RECT,
    width: i32,
    align: u32,
    dpi: u32,
    time: MusicScrollTime,
) -> bool {
    let period = width + dip(24, dpi);
    let speed = f64::from(dpi) * 18.0 / 96.0;
    let pause = 1.25;
    let cycle = pause + f64::from(period) / speed;
    let elapsed = time.elapsed.as_secs_f64();
    if let Some(paused_at) = time.paused_at
        && elapsed >= ((paused_at.as_secs_f64() / cycle).floor() + 1.0) * cycle
    {
        return false;
    }
    let phase = elapsed % cycle;
    let offset = ((phase - pause).max(0.0) * speed) as i32;
    unsafe {
        let saved = SaveDC(dc);
        if saved == 0 {
            return false;
        }
        IntersectClipRect(dc, area.left, area.top, area.right, area.bottom);
        for left in [area.left - offset, area.left - offset + period] {
            if left < area.right && left + width > area.left {
                label(
                    dc,
                    text,
                    RECT {
                        left,
                        right: left + width,
                        ..area
                    },
                    align,
                );
            }
        }
        RestoreDC(dc, saved);
    }
    true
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
            } else if prefs.percentages() {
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
    marquee: &mut Marquee,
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
        let icon_fonts = [ICON, ROW_ICON_HEIGHT, 10]
            .map(|size| font(w!("Segoe Fluent Icons"), dip(size, dpi), FW_NORMAL));
        let [_, music_icon, compact_music_icon] = icon_fonts;
        for (index, cell) in layout.cells.iter().enumerate() {
            if cell.x >= layout.width {
                continue;
            }
            if let Tile::Fold(_, turn) = cell.tile {
                draw_chevron(dc, *cell, dpi, turn);
                continue;
            }
            let Some(r) = cell.tile.entry().and_then(|i| readings.get(i)) else {
                continue;
            };
            if let Some(music) = &r.music {
                fade[index] = music.draw(
                    dc,
                    *cell,
                    dpi,
                    &fonts,
                    if music.compact {
                        compact_music_icon
                    } else {
                        music_icon
                    },
                    &r.lines,
                    marquee,
                );
                continue;
            }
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
                            left: left.max(right - dip(LABEL_FADE, dpi)),
                            ..area
                        });
                    }
                    label(dc, line, area, DT_LEFT | align);
                } else {
                    metric_label(dc, line, area, align, dpi)
                }
            }
        }
        for cell in layout.cells.iter().filter(|c| c.x < layout.width) {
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
            if !prefs.percentages() {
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

fn draw_chevron(dc: HDC, cell: Cell, dpi: u32, turn: u8) {
    let scale = dpi as f32 / 96.0;
    // At 125% Explorer's tray chevron has a 5.8 px diagonal leg and a 2 px stroke.
    const LEG: f32 = 4.65;
    const STROKE_RADIUS: f32 = 0.8;
    let angle = std::f32::consts::PI * (f32::from(turn) / 255.0 - 0.5);
    let (sin, cos) = angle.sin_cos();
    let radius = dip(7, dpi);
    let (cx, cy) = (cell.width / 2, cell.height / 2);
    for y in (cy - radius).max(0)..(cy + radius + 1).min(cell.height) {
        for x in (cx - radius).max(0)..(cx + radius + 1).min(cell.width) {
            let dx = (x as f32 + 0.5 - cell.width as f32 / 2.0) / scale;
            let dy = (y as f32 + 0.5 - cell.height as f32 / 2.0) / scale;
            // Reflect across the centre line to measure both rounded strokes.
            let px = (dx * cos + dy * sin).abs();
            let py = dy * cos - dx * sin + LEG / 2.0;
            let along = ((px + py) * 0.5).clamp(0.0, LEG);
            let distance = (px - along).hypot(py - along);
            let coverage = ((STROKE_RADIUS - distance) * scale + 0.5).clamp(0.0, 1.0);
            if coverage > 0.0 {
                let gray = (coverage * 255.0).round() as u32;
                unsafe { SetPixelV(dc, cell.x + x, cell.y + y, gray * 0x010101) };
            }
        }
    }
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
    if text.is_empty() || rect.left >= rect.right || rect.top >= rect.bottom {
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

    #[test]
    fn fold_chevron_rotates_in_the_same_bounds_in_both_themes() {
        let mut settings = Settings::default();
        let id = settings.add("fold", None, 0).unwrap();
        let entry = *settings.entries.iter().find(|e| e.id == id).unwrap();
        let reading = Reading::new(
            entry,
            &Weather::default(),
            &Speed::default(),
            Sensors::default(),
            None,
            &Storage::default(),
        );
        let prefs = settings.battery();
        for dpi in [96, 120, 144] {
            let width = widths(&[], std::slice::from_ref(&reading), dpi, prefs)[0];
            assert_eq!(width, dip(32, dpi));
            for light in [false, true] {
                let image = |turn| {
                    let (cells, width, height) = crate::taskbar::arrange_cells(
                        &[(Tile::Fold(id, turn), width)],
                        dip(40, dpi),
                        500,
                        dpi,
                        prefs,
                    );
                    let layout = Layout {
                        x: 0,
                        y: 0,
                        width,
                        height,
                        cells,
                        dpi,
                        on_bar: true,
                    };
                    render_pixels(
                        &layout,
                        &[],
                        &[],
                        prefs,
                        light,
                        None,
                        &mut Marquee::default(),
                        |_, pixels| pixels.to_vec(),
                    )
                    .unwrap()
                };
                let left = image(0);
                let right = image(255);
                assert!(
                    left.iter()
                        .any(|p| p >> 24 > 200 && (p & 255) == if light { 25 } else { 255 })
                );
                let middle = left.len() / width as usize / 2;
                let tip = &left[middle * width as usize..(middle + 1) * width as usize];
                assert!(tip[..width as usize / 2].iter().any(|p| p >> 24 > 127));
                assert!(tip[width as usize / 2..].iter().all(|p| p >> 24 < 127));
                assert_ne!(left, right);
                assert!(
                    left.iter()
                        .zip(right.iter().rev())
                        .all(|(&a, &b)| (a >> 24).abs_diff(b >> 24) <= 1)
                );
            }
        }
    }

    #[test]
    fn music_scroll_is_clipped_to_the_description_and_leaves_other_readings_in_place() {
        use crate::widgets::Slot;
        use std::sync::Arc;

        let mut settings = Settings::default();
        let id = settings.add("music", None, 0).unwrap();
        let entry = *settings.entries.iter().find(|e| e.id == id).unwrap();
        let cover: Arc<[u8]> = [12, 72, 196, 255]
            .repeat((music::COVER_SIZE * music::COVER_SIZE) as usize)
            .into();
        for dpi in [96, 120, 144] {
            for slot in [Slot::Full, Slot::Upper, Slot::Lower] {
                let entry = Entry { slot, ..entry };
                let readings =
                    ["Track".into(), "Длинное название трека ".repeat(12)].map(|title| {
                        Reading::music(
                            entry,
                            Some(Snapshot {
                                id: 1,
                                metadata: Arc::new(music::Metadata {
                                    title,
                                    artist: "Artist".into(),
                                    cover: Some(cover.clone()),
                                }),
                                playback: Default::default(),
                                progress: Default::default(),
                            }),
                        )
                    });
                let prefs = settings.battery();
                let measured = widths(&[], &readings, dpi, prefs);
                assert_eq!(measured[0], measured[1]);
                let tile = if entry.compact() {
                    Tile::Compact(0, slot)
                } else {
                    Tile::Widget(0)
                };
                let (cells, width, height) = crate::taskbar::arrange_cells(
                    &[(tile, measured[0])],
                    dip(40, dpi),
                    dip(300, dpi),
                    dpi,
                    prefs,
                );
                let geometry = readings[0].music.as_ref().unwrap().geometry(cells[0], dpi);
                let cover = geometry.cover;
                let padding = cover.top - geometry.backdrop.top;
                assert_eq!(padding, dip(if entry.compact() { 1 } else { 4 }, dpi));
                assert_eq!(cover.left - geometry.backdrop.left, padding);
                assert_eq!(geometry.backdrop.bottom - cover.bottom, padding);
                assert_eq!(cover.right - cover.left, cover.bottom - cover.top);
                assert_eq!(
                    geometry.title.left - geometry.cover.right,
                    dip(Music::COVER_GAP, dpi)
                );
                assert_eq!(
                    geometry.button(Control::Previous).left - geometry.title.right,
                    dip(Music::CONTROL_GAP, dpi)
                );
                assert_eq!(
                    geometry.button(Control::PlayPause).left
                        - geometry.button(Control::Previous).right,
                    dip(Music::BUTTON_GAP, dpi)
                );
                assert_eq!(readings[0].lines[0], "Artist — Track");
                let layout = Layout {
                    x: 0,
                    y: 0,
                    width,
                    height,
                    cells,
                    dpi,
                    on_bar: true,
                };
                let pixel = |x, y| (y * width + x) as usize;
                for light in [false, true] {
                    let frame = |reading, seconds, paused_at: Option<u64>| {
                        let mut marquee = Marquee {
                            time: Some(MusicScrollTime {
                                elapsed: Duration::from_secs(seconds),
                                paused_at: paused_at.map(Duration::from_secs),
                            }),
                            active: false,
                        };
                        let image = render_pixels(
                            &layout,
                            &[],
                            std::slice::from_ref(reading),
                            prefs,
                            light,
                            None,
                            &mut marquee,
                            |_, pixels| pixels.to_vec(),
                        )
                        .unwrap();
                        (marquee.active, image)
                    };
                    let (scrolls_short, _) = frame(&readings[0], 3, None);
                    let (scrolls_long, long) = frame(&readings[1], 0, None);
                    let (_, moved) = frame(&readings[1], 3, None);
                    let (finishing, paused) = frame(&readings[1], 3, Some(2));
                    assert!(finishing && paused == moved);
                    for seconds in [600, 700] {
                        let (scrolling, stopped) = frame(&readings[1], seconds, Some(2));
                        assert!(!scrolling && stopped == long);
                    }
                    assert!(!scrolls_short && scrolls_long);
                    let cell = layout.cells[0];
                    let title_bottom = if slot == Slot::Full {
                        cell.y + cell.height / 2
                    } else {
                        geometry.title.bottom
                    };
                    let mut saw_motion = false;
                    for (i, (&before, &after)) in long.iter().zip(&moved).enumerate() {
                        if before != after {
                            let x = i as i32 % width;
                            let y = i as i32 / width;
                            assert!((geometry.title.left..geometry.title.right).contains(&x));
                            assert!((geometry.title.top..title_bottom).contains(&y));
                            saw_motion = true;
                        }
                    }
                    assert!(saw_motion);
                    let backdrop = Music::fill_alpha(light);
                    let shade = backdrop * 0x01010101;
                    let surface_x = geometry.title.left;
                    let surface_y = cell.y + if entry.compact() { dip(1, dpi) } else { 0 };
                    assert!(long[pixel(surface_x, surface_y)] >> 24 > backdrop);
                    assert_eq!(long[pixel(surface_x - 2, surface_y + 1)], shade);
                    assert_eq!(
                        cell.x + cell.width - geometry.button(Control::Next).right,
                        dip(Music::INSET, dpi)
                    );
                    let cover = geometry.cover;
                    assert_eq!(
                        long[pixel(
                            (cover.left + cover.right) / 2,
                            (cover.top + cover.bottom) / 2
                        )],
                        0xffc4480c
                    );
                    assert_eq!(long[pixel(cover.right - 1, cover.top)], shade);
                    assert_eq!(long[pixel(cover.right - 1, cover.bottom - 1)], shade);
                    assert!(
                        long[pixel(cover.left, cover.top)..pixel(cover.right, cover.top)]
                            .iter()
                            .any(|value| (backdrop + 1..255).contains(&(value >> 24)))
                    );
                    for y in geometry.title.top..title_bottom {
                        assert_eq!(long[pixel(geometry.title.right - 1, y)], shade);
                        assert_eq!(moved[pixel(geometry.title.right - 1, y)], shade);
                    }
                    for control in Control::ALL {
                        let button = geometry.button(control);
                        assert!((button.top..button.bottom).any(|y| {
                            long[pixel(button.left, y)..pixel(button.right, y)]
                                .iter()
                                .any(|p| p >> 24 > backdrop)
                        }));
                    }
                    let middle = layout.cells[0].y + layout.cells[0].height / 2;
                    if slot == Slot::Full {
                        assert!((middle..layout.cells[0].height).any(|y| {
                            long[pixel(geometry.title.left, y)..pixel(geometry.title.right, y)]
                                .iter()
                                .any(|p| p >> 24 > backdrop)
                        }));
                    }
                }
                for (cover, text) in [(0, 0), (1, 0), (0, 1)] {
                    let mut e = entry;
                    e.prefs.set(Field::MusicCover, cover);
                    e.prefs.set(Field::MusicText, text);
                    let reading = Reading::music(e, None);
                    let music = reading.music.as_ref().unwrap();
                    let width = music.width(dpi);
                    assert!(width < measured[0]);
                    let geometry = music.geometry(
                        Cell {
                            width,
                            ..layout.cells[0]
                        },
                        dpi,
                    );
                    assert_eq!(geometry.cover.right > geometry.cover.left, cover == 1);
                    assert_eq!(geometry.title.right > geometry.title.left, text == 1);
                    assert!(Control::ALL.into_iter().all(|control| {
                        let button = geometry.button(control);
                        button.right - button.left == dip(Music::BUTTON_WIDTH, dpi)
                    }));
                }
            }
        }
    }
    use crate::widgets::Tile;

    #[test]
    fn charge_groups_rank_selected_devices_before_applying_the_limit() {
        let mut settings = Settings::default();
        let first = settings
            .entries
            .iter()
            .position(|e| e.widget == Widget::Batteries)
            .unwrap();
        let second = settings
            .add(crate::widgets::BATTERIES_BY_CHARGE, None, 1)
            .unwrap();
        let second_index = settings
            .entries
            .iter()
            .position(|e| e.id == second)
            .unwrap();
        settings
            .selections
            .get_mut(&second)
            .unwrap()
            .extend(["a", "b", "c", "d"].map(String::from));
        let mut devices: Vec<_> = [
            ("a", None),
            ("b", Some(20)),
            ("c", Some(20)),
            ("d", Some(0)),
            ("e", Some(100)),
        ]
        .into_iter()
        .map(|(id, level)| Device {
            id: id.into(),
            name: id.into(),
            level,
            glyph: None,
            symbol: None,
            source: crate::devices::Source::Bluetooth,
        })
        .collect();
        let indices = |settings: &Settings, devices: &[Device], group: usize| {
            charge_tiles(settings, devices, 120, &Default::default(), |id| id != "d")[group]
                .iter()
                .map(|(tile, _)| tile.device().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(indices(&settings, &devices, first), [1, 2, 4]);
        assert_eq!(indices(&settings, &devices, second_index), [3]);
        settings.entries[second_index]
            .prefs
            .set(Field::BatteryClick, 1);
        let expanded = charge_tiles(&settings, &devices, 120, &[second].into(), |id| id != "d");
        assert_eq!(
            expanded[second_index]
                .iter()
                .filter_map(|(tile, _)| tile.device())
                .collect::<Vec<_>>(),
            [3, 1, 2]
        );
        assert_eq!(expanded[first].len(), 3);
        assert_eq!(indices(&settings, &devices, second_index), [3]);
        settings.entries[second_index]
            .prefs
            .set(Field::BatteryLimit, 0);
        assert_eq!(indices(&settings, &devices, second_index), [3, 1, 2]);
        settings.entries[second_index]
            .prefs
            .set(Field::BatterySort, 2);
        assert_eq!(indices(&settings, &devices, second_index), [1, 2, 3]);
        settings.entries[second_index]
            .prefs
            .set(Field::BatteryLimit, 2);
        devices[3].level = Some(100);
        assert_eq!(indices(&settings, &devices, second_index), [3, 1]);
        assert_eq!(indices(&settings, &devices, first), [1, 2, 4]);
        devices[0].level = Some(99);
        devices[3].level = None;
        assert_eq!(indices(&settings, &devices, second_index), [0, 1]);
    }

    #[test]
    fn separate_charge_groups_mix_full_and_stacked_devices() {
        let mut settings = Settings {
            language: Default::default(),
            panels: crate::widgets::Panel::defaults(),
            entries: vec![],
            selections: Default::default(),
            known_devices: None,
        };
        settings.add("batteries", None, 0).unwrap();
        let second = settings.add("batteries", None, 0).unwrap();
        settings.entries[1].prefs.set(Field::BatteryTwoRows, 1);
        settings
            .selections
            .get_mut(&second)
            .unwrap()
            .extend(["c".into(), "d".into()]);
        let devices: Vec<_> = [("a", 0), ("b", 100), ("c", 20), ("d", 21)]
            .into_iter()
            .map(|(id, level)| Device {
                id: id.into(),
                name: id.into(),
                level: Some(level),
                glyph: None,
                symbol: None,
                source: crate::devices::Source::Bluetooth,
            })
            .collect();
        for dpi in [96, 120, 144] {
            let groups = charge_tiles(&settings, &devices, dpi, &Default::default(), |id| {
                id == "a" || id == "b"
            });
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
                        &mut Marquee::default(),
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
                crate::taskbar::arrange_cells(&[(Tile::Spacer(0), width)], row, 400, dpi, prefs);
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
                    render_pixels(
                        &layout,
                        &[],
                        &[],
                        prefs,
                        light,
                        Some(Hit {
                            cell: 0,
                            music: None
                        }),
                        &mut Marquee::default(),
                        |_, pixels| pixels.iter().all(|&p| p == 0)
                    ),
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
                        opacity: 255,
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
                    let fade =
                        draw_masks(dc, &layout, &[], &readings, prefs, &mut Marquee::default());
                    GdiFlush();
                    assert!(fade[0].is_some() && fade[1..].iter().all(Option::is_none));
                    colorize(pixels, &layout, &[], &[], prefs, &fade, light, None);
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
    fn disk_types_render_the_same_drive_icon() {
        use crate::widgets::Slot;
        let mut settings = Settings::default();
        settings.entries.clear();
        let ssd = settings.add("ssd", Some("ratio"), 0).unwrap();
        let hdd = settings.add("hdd", Some("ratio"), 0).unwrap();
        for slot in [Slot::Upper, Slot::Lower, Slot::Full] {
            for id in [ssd, hdd] {
                settings.place(id, 0, slot, None, None).unwrap();
            }
            for value in ["1 TB", "999.9/1000 GB"] {
                let readings: Vec<_> = settings
                    .entries
                    .iter()
                    .map(|&entry| {
                        let mut reading = Reading::new(
                            entry,
                            &Weather::default(),
                            &Speed::default(),
                            Sensors::default(),
                            None,
                            &Storage::default(),
                        );
                        reading.lines[0] = value.into();
                        reading
                    })
                    .collect();
                for dpi in [96, 120, 144] {
                    for light in [true, false] {
                        let images = Preview {
                            hidden: Default::default(),
                            devices: vec![],
                            readings: readings.clone(),
                            dpi,
                            light,
                        }
                        .images(&settings);
                        assert_eq!(images[0]["width"], images[1]["width"]);
                        assert!(images[0]["pixels"].is_array());
                        assert_eq!(images[0]["pixels"], images[1]["pixels"]);
                    }
                }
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
            known_devices: None,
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
    fn overflow_fades_both_rows_at_the_viewport_edge_in_both_themes() {
        use crate::widgets::Slot;
        for dpi in [96, 120, 144] {
            let tiles = [
                (Tile::Compact(0, Slot::Upper), dip(90, dpi)),
                (Tile::Compact(1, Slot::Joined), dip(60, dpi)),
                (Tile::Widget(2), dip(40, dpi)),
            ];
            let prefs = Preferences::default();
            let (cells, natural, height) =
                crate::taskbar::arrange_cells(&tiles, dip(40, dpi), i32::MAX, dpi, prefs);
            for width in [1, dip(55, dpi), natural] {
                let layout = Layout {
                    x: 0,
                    y: 0,
                    width,
                    height,
                    dpi,
                    on_bar: true,
                    cells: cells.clone(),
                };
                for light in [false, true] {
                    let mut pixels = vec![0xffffff; (width * height) as usize];
                    colorize(
                        &mut pixels,
                        &layout,
                        &[],
                        &[],
                        prefs,
                        &[None; 3],
                        light,
                        None,
                    );
                    for row in pixels.chunks_exact(width as usize) {
                        if width == natural {
                            assert!(row.iter().all(|p| p >> 24 == 255));
                        } else {
                            assert_eq!(row.last(), Some(&0));
                            if width > 1 {
                                assert_eq!(row[0] >> 24, 255);
                                assert!(row.iter().any(|p| (1..255).contains(&(p >> 24))));
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn charge_fills_the_visible_device_glyph_from_the_bottom() {
        let cell = Cell {
            opacity: 255,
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
    fn known_levels_up_to_and_including_twenty_are_red_in_each_theme() {
        for light in [true, false] {
            let standard = percent_color(None, light);
            assert_eq!(standard[0], standard[1]);
            assert_eq!(standard[1], standard[2]);
            for level in 0..=100 {
                let color = percent_color(Some(level), light);
                if level <= 20 {
                    assert!(color[0] > color[1] && color[0] > color[2]);
                } else {
                    assert_eq!(color, standard);
                }
            }
        }
    }
}
