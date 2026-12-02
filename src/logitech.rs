use crate::devices::{Device, Source};
use hidapi::{BusType, HidApi, HidDevice};
use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const REPORT: u8 = 0x11;
const TIMEOUT: Duration = Duration::from_millis(1500);
type Packet = [u8; 20];

#[derive(Copy, Clone, PartialEq)]
pub enum Software {
    Options,
    GHub,
}

impl Software {
    pub fn open(self) {
        let options = [
            r"LogiOptionsPlus\logioptionsplus.exe",
            r"Logitech\LogiOptions\LogiOptions.exe",
        ];
        let ghub = [r"LGHUB\lghub.exe"];
        let paths: &[&str] = match self {
            Self::Options => &options,
            Self::GHub => &ghub,
        };
        for path in paths {
            for root in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
                if let Some(base) = std::env::var_os(root) {
                    let exe = PathBuf::from(base).join(path);
                    if exe.is_file() && Command::new(exe).spawn().is_ok() {
                        return;
                    }
                }
            }
        }
    }
}

fn software(product_id: u16) -> Option<Software> {
    match product_id {
        0xc548 | 0xc52b | 0xc532 => Some(Software::Options),
        0xc539 | 0xc53a | 0xc53d | 0xc53f | 0xc541 | 0xc545 | 0xc547 | 0xc54d => {
            Some(Software::GHub)
        }
        _ => None,
    }
}

struct Receiver {
    handle: HidDevice,
    sequence: u8,
}

impl Receiver {
    fn send(&mut self, slot: u8, feature: u8, function: u8, args: &[u8]) -> Option<u8> {
        self.sequence = self.sequence % 15 + 1;
        let command = (function << 4) | self.sequence;
        let mut packet = [0; 20];
        packet[..4].copy_from_slice(&[REPORT, slot, feature, command]);
        packet[4..4 + args.len()].copy_from_slice(args);
        (self.handle.write(&packet).ok()? == packet.len()).then_some(command)
    }

    fn read(&self, deadline: Instant) -> Option<Packet> {
        loop {
            let time = deadline.checked_duration_since(Instant::now())?;
            let mut packet = [0; 20];
            let n = self
                .handle
                .read_timeout(&mut packet, time.as_millis().max(1) as i32)
                .ok()?;
            if n == 0 {
                return None;
            }
            if n == packet.len() && packet[0] == REPORT {
                return Some(packet);
            }
        }
    }

    fn online_slots(&mut self) -> Vec<u8> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos() as u8;
        let mut commands = [None; 7];
        for slot in 1..=6 {
            commands[slot as usize] = self.send(slot, 0, 1, &[0, 0, nonce]);
        }
        let deadline = Instant::now() + TIMEOUT;
        let mut slots = Vec::new();
        while let Some(p) = self.read(deadline) {
            let slot = p[1];
            if (1..=6).contains(&slot)
                && p[2] == 0
                && p[4] >= 2
                && p[6] == nonce
                && commands[slot as usize] == Some(p[3])
            {
                slots.push(slot);
                commands[slot as usize] = None;
            }
        }
        slots
    }

    fn query(&mut self, slot: u8, feature: u8, function: u8, args: &[u8]) -> Option<Packet> {
        let command = self.send(slot, feature, function, args)?;
        let deadline = Instant::now() + TIMEOUT;
        while let Some(p) = self.read(deadline) {
            if p[1] != slot {
                continue;
            }
            if p[2] == feature && p[3] == command {
                return Some(p);
            }
            if p[2] == 0xff && p[3] == feature && p[4] == command {
                return None;
            }
        }
        None
    }

    fn feature(&mut self, slot: u8, id: u16) -> Option<u8> {
        let index = self.query(slot, 0, 0, &id.to_be_bytes())?[4];
        (index != 0).then_some(index)
    }

    fn name(&mut self, slot: u8, feature: u8) -> Option<String> {
        let len = self.query(slot, feature, 0, &[])?[4] as usize;
        let mut bytes = Vec::with_capacity(len);
        while bytes.len() < len {
            let chunk = self.query(slot, feature, 1, &[bytes.len() as u8])?;
            bytes.extend_from_slice(&chunk[4..4 + (len - bytes.len()).min(16)]);
        }
        let name = String::from_utf8_lossy(&bytes)
            .trim_matches('\0')
            .trim()
            .to_owned();
        (!name.is_empty()).then_some(name)
    }

    fn battery(&mut self, slot: u8) -> Option<u8> {
        if let Some(index) = self.feature(slot, 0x1004)
            && let Some(data) = self.query(slot, index, 1, &[])
        {
            let n = data[4];
            if (1..=100).contains(&n) {
                return Some(n);
            }
            if n == 0
                && self
                    .query(slot, index, 0, &[])
                    .is_some_and(|p| p[5] & 2 != 0)
            {
                return Some(0);
            }
        }
        let index = self.feature(slot, 0x1000)?;
        let n = self.query(slot, index, 0, &[])?[4];
        (1..=100).contains(&n).then_some(n)
    }

    fn device(&mut self, slot: u8, app: Software, receiver: &str) -> Device {
        let feature = self.feature(slot, 5);
        let name = feature
            .and_then(|i| self.name(slot, i))
            .unwrap_or_else(|| format!("Logitech · устройство {slot}"));
        let kind = feature
            .and_then(|i| self.query(slot, i, 2, &[]))
            .map(|p| p[4]);
        let symbol = match kind {
            Some(0..=2) => '\u{e765}',
            Some(3..=5) => '\u{e962}',
            Some(8) => '\u{e7f6}',
            _ => '\u{e88e}',
        };
        // A unit ID follows the peripheral across receiver ports and pairing slots.
        let unit = self
            .feature(slot, 3)
            .and_then(|i| self.query(slot, i, 0, &[]))
            .map(|p| u32::from_be_bytes([p[5], p[6], p[7], p[8]]))
            .filter(|&n| n != 0 && n != u32::MAX);
        let id = unit
            .map(|n| format!("logi-unit:{n:08x}"))
            .unwrap_or_else(|| {
                format!(
                    "logi-slot:{receiver}:{slot}:{}",
                    name.replace(['\n', '\r'], " ")
                )
            });
        Device {
            id,
            source: Source::Receiver(app),
            name,
            level: self.battery(slot),
            glyph: None,
            symbol: Some(symbol),
        }
    }
}

pub fn devices() -> Vec<Device> {
    let mut devices = Vec::new();
    let Ok(api) = HidApi::new() else {
        return devices;
    };
    let mut seen = HashSet::new();
    for info in api.device_list() {
        if info.vendor_id() != 0x046d
            || !matches!(info.bus_type(), BusType::Usb)
            || info.usage_page() != 0xff00
            || info.usage() != 2
        {
            continue;
        }
        let Some(app) = software(info.product_id()) else {
            continue;
        };
        if !seen.insert(info.path()) {
            continue;
        }
        if let Ok(handle) = info.open_device(&api) {
            let mut receiver = Receiver {
                handle,
                sequence: 9,
            };
            for slot in receiver.online_slots() {
                devices.push(receiver.device(slot, app, &info.path().to_string_lossy()));
            }
        }
    }
    devices
}
