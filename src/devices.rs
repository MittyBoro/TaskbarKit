use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind};
use windows::Foundation::IPropertyValue;
use windows::Graphics::Imaging::*;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use windows::core::{HSTRING, Interface, Result};
use windows_collections::IIterable;

pub struct Apartment;
impl Apartment {
    pub fn new() -> Result<Self> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

pub const GLYPH_SIZE: usize = 48;
#[derive(Copy, Clone, PartialEq)]
pub enum Source {
    Bluetooth,
    Receiver,
}

#[derive(Clone, PartialEq)]
pub struct Device {
    pub id: String,
    pub source: Source,
    pub name: String,
    pub level: Option<u8>,
    pub glyph: Option<Arc<[u8]>>,
    pub symbol: Option<char>,
}
impl Device {
    pub fn charge(&self) -> String {
        self.level
            .map(|n| format!("{n}%"))
            .unwrap_or_else(|| "—".into())
    }
}

fn glyph(info: &DeviceInformation) -> Result<Arc<[u8]>> {
    let stream = info.GetGlyphThumbnailAsync()?.join()?;
    let decoder = BitmapDecoder::CreateAsync(&stream)?.join()?;
    let transform = BitmapTransform::new()?;
    transform.SetScaledWidth(GLYPH_SIZE as u32)?;
    transform.SetScaledHeight(GLYPH_SIZE as u32)?;
    let pixels = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Straight,
            &transform,
            ExifOrientationMode::IgnoreExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )?
        .join()?
        .DetachPixelData()?;
    // Keep the system glyph's outline and render it in the current taskbar theme.
    let transparent = pixels.chunks_exact(4).any(|p| p[3] < 128);
    let mask: Vec<u8> = pixels
        .chunks_exact(4)
        .map(|p| {
            if transparent {
                p[3]
            } else {
                p[0].abs_diff(pixels[0])
            }
        })
        .collect();
    Ok(mask.into())
}

const CONTAINER: &str = "System.Devices.Aep.ContainerId";
const ADDRESS: &str = "System.Devices.Aep.DeviceAddress";
const CATEGORY: &str = "System.Devices.Aep.Category";
const BATTERY: &str = "System.Devices.BatteryLife";
const BT_BATTERY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";

// Match Windows device category components, including subcategories like
// Communication.Headset.Bluetooth. Keep the device's thumbnail for other classes.
fn outline_symbol(category: &HSTRING) -> Option<char> {
    category.to_string().split('.').find_map(|part| match part {
        "Headset" | "Headphone" | "Headphones" => Some('\u{e7f6}'),
        "Mouse" => Some('\u{e962}'),
        "Phone" | "CellPhone" => Some('\u{e8ea}'),
        "Keyboard" => Some('\u{e765}'),
        "Speaker" | "Speakers" => Some('\u{e7f5}'),
        _ => None,
    })
}

#[derive(Default)]
pub struct Reader {
    glyphs: HashMap<String, Arc<[u8]>>,
}

impl Reader {
    pub fn scan(&mut self) -> Result<Vec<Device>> {
        let mut rows = crate::logitech::devices();
        match self.bluetooth() {
            Ok(devices) => rows.extend(devices),
            Err(e) if rows.is_empty() => return Err(e),
            Err(_) => (),
        }
        rows.sort_by_cached_key(|d| d.name.to_lowercase());
        Ok(rows)
    }

    fn bluetooth(&mut self) -> Result<Vec<Device>> {
        let properties: IIterable<HSTRING> = [CONTAINER, ADDRESS, BATTERY, BT_BATTERY, CATEGORY]
            .map(HSTRING::from)
            .to_vec()
            .into();
        let connected = BluetoothConnectionStatus::Connected;
        let selectors = [
            BluetoothDevice::GetDeviceSelectorFromConnectionStatus(connected)?,
            BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(connected)?,
        ];
        let levels = super::pnp::batteries();
        let mut rows: Vec<Device> = Vec::new();
        let mut containers = HashMap::new();
        let mut addresses = HashMap::new();
        let mut active = HashSet::new();
        for selector in selectors {
            let list = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
                &selector,
                &properties,
                DeviceInformationKind::AssociationEndpoint,
            )?
            .join()?;
            for info in list {
                let id = info.Id()?.to_string();
                let props = info.Properties()?;
                let value = |key: &str| {
                    props
                        .Lookup(&HSTRING::from(key))
                        .ok()?
                        .cast::<IPropertyValue>()
                        .ok()
                };
                let mut categories = windows::core::Array::new();
                if let Some(v) = value(CATEGORY) {
                    let _ = v.GetStringArray(&mut categories);
                }
                let symbol = categories.iter().find_map(outline_symbol);
                let container = value(CONTAINER)
                    .and_then(|v| v.GetGuid().ok())
                    .map(|g| g.to_u128())
                    .filter(|v| *v != 0);
                let address = value(ADDRESS)
                    .and_then(|v| v.GetString().ok())
                    .map(|v| v.to_string().replace([':', '-'], "").to_ascii_uppercase())
                    .filter(|v| v.len() == 12);
                let level = address
                    .as_ref()
                    .and_then(|a| levels.addresses.get(a))
                    .or_else(|| container.as_ref().and_then(|c| levels.containers.get(c)))
                    .copied()
                    .or_else(|| {
                        [BATTERY, BT_BATTERY].iter().find_map(|k| {
                            let v = value(k)?;
                            v.GetUInt8()
                                .ok()
                                .or_else(|| v.GetUInt32().ok()?.try_into().ok())
                                .filter(|n| *n <= 100)
                        })
                    });
                active.insert(id.clone());
                if !self.glyphs.contains_key(&id) {
                    if let Ok(mask) = glyph(&info) {
                        self.glyphs.insert(id.clone(), mask);
                    }
                }
                let icon = self.glyphs.get(&id).cloned();
                let existing: Option<usize> = container
                    .and_then(|c| containers.get(&c).copied())
                    .or_else(|| address.as_ref().and_then(|a| addresses.get(a).copied()));
                let index = existing.unwrap_or(rows.len());
                if let Some(row) = rows.get_mut(index) {
                    row.level = row.level.or(level);
                    row.symbol = row.symbol.or(symbol);
                    if row.glyph.is_none() {
                        row.glyph = icon;
                    }
                } else {
                    let mut name = info.Name()?.to_string();
                    if name.is_empty() {
                        name = crate::language::pick("Bluetooth device", "Bluetooth-устройство")
                            .into();
                    }
                    rows.push(Device {
                        id: container
                            .map(|c| format!("bt-container:{c:032x}"))
                            .or_else(|| address.as_ref().map(|a| format!("bt-address:{a}")))
                            .unwrap_or_else(|| format!("bt-endpoint:{id}")),
                        source: Source::Bluetooth,
                        name,
                        level,
                        glyph: icon,
                        symbol,
                    });
                }
                if let Some(c) = container {
                    containers.insert(c, index);
                }
                if let Some(a) = address {
                    addresses.insert(a, index);
                }
            }
        }
        self.glyphs.retain(|id, _| active.contains(id));
        Ok(rows)
    }
}
