use crate::widgets::{Field, Metric, Preferences, Tile, Widget};
use crate::{
    devices::{Device, GLYPH_SIZE},
    hardware::Sensors,
    network::Line,
    taskbar::{Cell, Layout, dip},
    weather::Weather,
};
use std::ptr::null_mut;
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
    left_widgets: Option<(&Weather, &[Line; 2], Option<i32>, Sensors)>,
    prefs: Preferences,
    light: bool,
    hover: Option<usize>,
) -> bool {
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return false;
        }
        let info = bitmap_info(layout.width, layout.height);
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() {
            DeleteDC(dc);
            return false;
        }
        let previous = SelectObject(dc, bitmap);
        let len = layout.width as usize * layout.height as usize;
        std::ptr::write_bytes(bits.cast::<u32>(), 0, len);
        let fade = draw_masks(dc, layout, devices, left_widgets, prefs);
        GdiFlush();
        let neutral = percent_color(None, light);
        let label_start = text_left(ICON, layout.dpi) as usize;
        let bg = if light { 240 } else { 35 };
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), len);
        for (index, cell) in layout.cells.iter().enumerate() {
            let percent = percent_color(
                cell.tile.device().and_then(|i| devices.get(i)?.level),
                light,
            );
            for y in 0..cell.height {
                let fade_row = fade.filter(|r| {
                    cell.tile == Tile::Widget(Widget::Weather)
                        && (r.top..r.bottom).contains(&(cell.y + y))
                });
                let offset = ((cell.y + y) * layout.width + cell.x) as usize;
                for (x, pixel) in pixels[offset..offset + cell.width as usize]
                    .iter_mut()
                    .enumerate()
                {
                    let coverage =
                        ((*pixel & 255) + ((*pixel >> 8) & 255) * 2 + ((*pixel >> 16) & 255)) / 4;
                    let coverage = match fade_row {
                        Some(r) => {
                            coverage * fade_opacity(cell.x + x as i32, r.left, r.right) / 255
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
                    let ink = if left_widgets.is_some()
                        && cell.tile == Tile::Widget(Widget::Network)
                        && (x as i32) < text_left(NETWORK_ICON, layout.dpi)
                    {
                        [255; 3]
                    } else if x >= label_start {
                        percent
                    } else {
                        neutral
                    };
                    let [r, g, b] = ink.map(|v| (v * coverage + background) / 255);
                    *pixel = (alpha << 24) | (r << 16) | (g << 8) | b;
                }
            }
        }
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let ok = UpdateLayeredWindow(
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
        );
        SelectObject(dc, previous);
        DeleteObject(bitmap);
        DeleteDC(dc);
        ok != 0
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
const ICON: i32 = 16;
const WEATHER_ICON: i32 = 23;
const WEATHER_MIN_WIDTH: i32 = 112;
const WEATHER_MAX_WIDTH: i32 = 152;
const WEATHER_FADE: i32 = 22;
const NETWORK_ICON: i32 = 11;

fn side_inset(dpi: u32) -> i32 {
    dip(6, dpi)
}

fn text_left(icon: i32, dpi: u32) -> i32 {
    side_inset(dpi) + dip(icon, dpi) + dip(4, dpi)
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

const METRIC_GAP: i32 = 2;

fn hardware_font(dpi: u32) -> HFONT {
    font(w!("Segoe UI"), dip(12, dpi), FW_NORMAL)
}

// Use the same fixed text slots for measurement and drawing, independent of live samples.
fn processor_columns(
    dc: HDC,
    prefs: Preferences,
    dpi: u32,
) -> impl Iterator<Item = (Metric, i32, i32)> {
    let mut left = text_left(ICON, dpi);
    prefs.columns().map(move |metric| {
        let sample = match metric {
            Metric::Temperature => "99 °C",
            Metric::Load => "99%",
            Metric::Clock => "10,00 ГГц",
        };
        let start = left;
        let width = text_width(dc, sample, dpi);
        left += width + dip(METRIC_GAP, dpi);
        (metric, start, width)
    })
}

pub fn widths(
    devices: &[Device],
    weather: &Weather,
    sensors: Sensors,
    dpi: u32,
    prefs: Preferences,
) -> Vec<i32> {
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let text_font = indicator_font(dpi);
        let old_font = SelectObject(dc, text_font);
        let chrome = text_left(ICON, dpi) + side_inset(dpi);
        let temperature = text_width(dc, &weather.temperature, dpi);
        let small = font(w!("Segoe UI"), dip(11, dpi), FW_NORMAL);
        SelectObject(dc, small);
        let content = temperature.max(text_width(dc, &weather.condition, dpi));
        let natural_weather_width = (text_left(WEATHER_ICON, dpi) + side_inset(dpi) + content)
            .clamp(dip(WEATHER_MIN_WIDTH, dpi), dip(WEATHER_MAX_WIDTH, dpi));
        let weather_width = (natural_weather_width * 85 + 50) / 100;
        let speed_width =
            text_left(NETWORK_ICON, dpi) + text_width(dc, "99 / 9,9 КБ/с", dpi) + side_inset(dpi);
        let values = hardware_font(dpi);
        SelectObject(dc, values);
        let row_width = |minimum, rows: [String; 2]| {
            text_left(ICON, dpi)
                + side_inset(dpi)
                + rows
                    .iter()
                    .fold(text_width(dc, minimum, dpi), |width, row| {
                        width.max(text_width(dc, row, dpi))
                    })
        };
        let formats = [prefs.key(Field::RamDisplay), prefs.key(Field::VramDisplay)];
        let memory_min = if formats.contains(&"gb") {
            "99,9/99 ГБ"
        } else if formats.contains(&"used-gb") {
            "99,9 ГБ"
        } else {
            "100%"
        };
        let memory_width = row_width(memory_min, sensors.memory_rows(prefs));
        let processor_width = processor_columns(dc, prefs, dpi)
            .last()
            .map_or(0, |(_, start, width)| start + width + side_inset(dpi));
        SelectObject(dc, text_font);
        DeleteObject(values);
        let widths = [weather_width, speed_width, processor_width, memory_width]
            .into_iter()
            .chain(devices.iter().map(|d| {
                if prefs.percentages() {
                    chrome + text_width(dc, &d.charge(), dpi)
                } else {
                    dip(ICON, dpi) + 2 * side_inset(dpi)
                }
            }))
            .collect();
        SelectObject(dc, old_font);
        DeleteObject(small);
        DeleteObject(text_font);
        DeleteDC(dc);
        widths
    }
}

fn draw_masks(
    dc: HDC,
    layout: &Layout,
    devices: &[Device],
    left_widgets: Option<(&Weather, &[Line; 2], Option<i32>, Sensors)>,
    prefs: Preferences,
) -> Option<RECT> {
    let mut fade = None;
    unsafe {
        SetBkMode(dc, OPAQUE as i32);
        SetBkColor(dc, 0);
        SetTextColor(dc, 0xffffff);
        SetStretchBltMode(dc, HALFTONE);
        SetBrushOrgEx(dc, 0, 0, null_mut());
        let icon = dip(ICON, layout.dpi);
        let text_font = indicator_font(layout.dpi);
        let icon_font = font(w!("Segoe Fluent Icons"), icon, FW_NORMAL);
        let original_font = SelectObject(dc, text_font);
        let widget = |kind| layout.cells.iter().find(|c| c.tile == Tile::Widget(kind));
        if let (Some(cell), Some((weather, _, _, _))) = (widget(Widget::Weather), left_widgets) {
            let rect = cell.rect();
            let middle = cell.y + cell.height / 2;
            let left = cell.x + text_left(WEATHER_ICON, layout.dpi);
            let symbol_font = font(w!("Segoe UI Emoji"), dip(20, layout.dpi), FW_NORMAL);
            SelectObject(dc, symbol_font);
            label(
                dc,
                weather.icon,
                RECT {
                    left: cell.x + side_inset(layout.dpi),
                    right: cell.x + side_inset(layout.dpi) + dip(WEATHER_ICON, layout.dpi),
                    ..rect
                },
                DT_CENTER | DT_VCENTER,
            );
            let primary = font(
                w!("Segoe UI"),
                dip(13, layout.dpi).min(cell.height / 2),
                FW_SEMIBOLD,
            );
            SelectObject(dc, primary);
            label(
                dc,
                &weather.temperature,
                RECT {
                    left,
                    bottom: middle,
                    right: rect.right - side_inset(layout.dpi),
                    ..rect
                },
                DT_LEFT | DT_BOTTOM,
            );
            let secondary = font(
                w!("Segoe UI"),
                dip(11, layout.dpi).min(cell.height / 2),
                FW_NORMAL,
            );
            SelectObject(dc, secondary);
            let line = RECT {
                left,
                top: middle,
                right: rect.right - side_inset(layout.dpi),
                ..rect
            };
            if line.right > left
                && text_width(dc, &weather.condition, layout.dpi) > line.right - left
            {
                fade = Some(RECT {
                    left: left.max(line.right - dip(WEATHER_FADE, layout.dpi)),
                    ..line
                });
            }
            label(dc, &weather.condition, line, DT_LEFT | DT_TOP);
            SelectObject(dc, text_font);
            DeleteObject(secondary);
            DeleteObject(primary);
            DeleteObject(symbol_font);
        }
        if let (Some(cell), Some((_, speed, _, _))) = (widget(Widget::Network), left_widgets) {
            let dpi = layout.dpi;
            let value_font = font(w!("Segoe UI"), dip(11, dpi), FW_NORMAL);
            SelectObject(dc, value_font);
            let inset = side_inset(dpi);
            let icon_width = dip(NETWORK_ICON, dpi);
            let network_icons = font(w!("Segoe Fluent Icons"), icon_width, FW_NORMAL);
            let middle = cell.y + cell.height / 2;
            let row_height = dip(16, dpi).min(cell.height / 2);
            for (line, top) in speed.iter().zip([middle - row_height, middle]) {
                let area = |left, right| RECT {
                    left: cell.x + left,
                    right: cell.x + right,
                    top,
                    bottom: top + row_height,
                };
                SelectObject(dc, network_icons);
                label(
                    dc,
                    line.kind.glyph(),
                    area(inset, inset + icon_width),
                    DT_CENTER | DT_VCENTER,
                );
                SelectObject(dc, value_font);
                metric_label(
                    dc,
                    &line.rate.to_string(),
                    area(text_left(NETWORK_ICON, dpi), cell.width - side_inset(dpi)),
                    DT_LEFT | DT_VCENTER,
                    dpi,
                );
            }
            SelectObject(dc, text_font);
            DeleteObject(network_icons);
            DeleteObject(value_font);
        }
        if let Some((_, _, cpu, sensors)) = left_widgets {
            let dpi = layout.dpi;
            let value_font = hardware_font(dpi);
            SelectObject(dc, value_font);
            for (kind, icon) in [
                (Widget::Processors, HardwareIcon::Cpu),
                (Widget::Memory, HardwareIcon::Memory),
            ] {
                let Some(cell) = widget(kind) else { continue };
                let rect = cell.rect();
                let mid = rect.top + cell.height / 2;
                let draw_column = |[top, bottom]: [String; 2], start: i32, width: i32| {
                    let left = rect.left + start;
                    let right = (left + width).min(rect.right);
                    let bounds = RECT {
                        left,
                        right,
                        ..rect
                    };
                    for (value, row, align) in [
                        (
                            top,
                            RECT {
                                bottom: mid,
                                ..bounds
                            },
                            DT_BOTTOM,
                        ),
                        (bottom, RECT { top: mid, ..bounds }, DT_TOP),
                    ] {
                        if kind == Widget::Processors {
                            metric_label(dc, &value, row, DT_LEFT | align, dpi);
                        } else {
                            label(dc, &value, row, DT_LEFT | align);
                        }
                    }
                };
                if kind == Widget::Processors {
                    for (metric, start, width) in processor_columns(dc, prefs, dpi) {
                        draw_column(sensors.processor_column(metric, cpu), start, width);
                    }
                } else {
                    draw_column(
                        sensors.memory_rows(prefs),
                        text_left(ICON, dpi),
                        cell.width - text_left(ICON, dpi) - side_inset(dpi),
                    );
                }
                let x = cell.x + side_inset(dpi);
                hardware_icon(dc, icon, x, mid - dip(14, dpi), dpi);
                hardware_icon(dc, HardwareIcon::Gpu, x, mid + dip(2, dpi), dpi);
            }
            SelectObject(dc, text_font);
            DeleteObject(value_font);
        }
        for cell in &layout.cells {
            let Some(d) = cell.tile.device().and_then(|i| devices.get(i)) else {
                continue;
            };
            let y = cell.y;
            let left = cell.x + side_inset(layout.dpi);
            let area = RECT {
                left,
                top: y,
                right: left + icon,
                bottom: y + cell.height,
            };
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
                    left,
                    y + (cell.height - icon) / 2,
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
            if !prefs.percentages() {
                continue;
            }
            label(
                dc,
                &d.charge(),
                RECT {
                    left: cell.x + text_left(ICON, layout.dpi),
                    top: y,
                    right: cell.x + cell.width - side_inset(layout.dpi),
                    bottom: y + cell.height,
                },
                DT_LEFT | DT_VCENTER,
            );
        }
        SelectObject(dc, original_font);
        DeleteObject(icon_font);
        DeleteObject(text_font);
    }
    fade
}

enum HardwareIcon {
    Cpu,
    Gpu,
    Memory,
}

fn hardware_icon(dc: HDC, kind: HardwareIcon, x: i32, y: i32, dpi: u32) {
    // All three outlines share a 16 × 12 DIP grid.
    let px = |n: i32| x + (n * dpi as i32 + 48) / 96;
    let py = |n: i32| y + (n * dpi as i32 + 48) / 96;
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
