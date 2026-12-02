use std::{
    ptr, thread,
    time::{Duration, Instant},
};
use windows::{
    Networking::Connectivity::NetworkInformation,
    Win32::NetworkManagement::{
        IpHelper::*,
        Ndis::{IfOperStatusUp, TUNNEL_TYPE_6TO4, TUNNEL_TYPE_ISATAP, TUNNEL_TYPE_TEREDO},
    },
    core::GUID,
};

fn active_row() -> Option<(GUID, MIB_IF_ROW2)> {
    let adapter = NetworkInformation::GetInternetConnectionProfile()
        .ok()?
        .NetworkAdapter()
        .ok()?
        .NetworkAdapterId()
        .ok()?;
    let mut row = MIB_IF_ROW2::default();
    unsafe {
        ConvertInterfaceGuidToLuid(&adapter, &mut row.InterfaceLuid)
            .ok()
            .ok()?;
        GetIfEntry2(&mut row).ok().ok()?;
    }
    Some((adapter, row))
}
pub fn active_alias() -> Option<String> {
    let (_, row) = active_row()?;
    Some(String::from_utf16_lossy(
        &row.Alias[..row
            .Alias
            .iter()
            .position(|&x| x == 0)
            .unwrap_or(row.Alias.len())],
    ))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Vpn,
    Ethernet,
    Wifi,
}

impl Kind {
    const ALL: [Self; 3] = [Self::Vpn, Self::Ethernet, Self::Wifi];
    fn key(self) -> &'static str {
        match self {
            Self::Vpn => "vpn",
            Self::Ethernet => "ethernet",
            Self::Wifi => "wifi",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Vpn => "VPN",
            Self::Ethernet => "Ethernet",
            Self::Wifi => "Wi-Fi",
        }
    }
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Vpn => "\u{e705}",
            Self::Ethernet => "\u{e839}",
            Self::Wifi => "\u{e701}",
        }
    }
}

pub const ROW_KEYS: [&str; 2] = ["network-top", "network-bottom"];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    pub kind: Kind,
    id: Option<u128>,
}
impl Source {
    pub const DEFAULTS: [Self; 2] = [Self::auto(Kind::Vpn), Self::auto(Kind::Ethernet)];
    const fn auto(kind: Kind) -> Self {
        Self { kind, id: None }
    }
    pub fn glyph(self) -> &'static str {
        self.kind.glyph()
    }
    pub fn key(self) -> String {
        match self.id {
            Some(id) => format!("{}-{id:032x}", self.kind.key()),
            None => self.kind.key().into(),
        }
    }
    pub fn parse(key: &str) -> Option<Self> {
        let (kind, id) = match key.split_once('-') {
            Some((kind, hex)) if hex.len() == 32 => {
                (kind, Some(u128::from_str_radix(hex, 16).ok()?))
            }
            Some(_) => return None,
            None => (key, None),
        };
        Some(Self {
            kind: Kind::ALL.into_iter().find(|k| k.key() == kind)?,
            id,
        })
    }
}

#[derive(Clone)]
struct Counter {
    source: Source,
    name: String,
    hardware: bool,
    online: bool,
    index: u32,
    sent: u64,
    received: u64,
}

fn wide_text(buf: &[u16]) -> String {
    String::from_utf16_lossy(&buf[..buf.iter().position(|&n| n == 0).unwrap_or(buf.len())])
}

fn classify(ty: u32, hardware: bool, description: &str) -> Option<Kind> {
    if ty == IF_TYPE_IEEE80211 {
        return Some(Kind::Wifi);
    }
    if matches!(ty, IF_TYPE_TUNNEL | IF_TYPE_PPP) {
        return Some(Kind::Vpn);
    }
    if !hardware {
        let desc = description.to_lowercase();
        if [
            "tunnel",
            "wintun",
            "wireguard",
            "tap-windows",
            "openvpn",
            "vpn",
            "tailscale",
            "zerotier",
        ]
        .iter()
        .any(|token| desc.contains(token))
        {
            return Some(Kind::Vpn);
        }
    }
    (ty == IF_TYPE_ETHERNET_CSMACD).then_some(Kind::Ethernet)
}

fn counters() -> Vec<Counter> {
    let mut table = ptr::null_mut();
    unsafe {
        if GetIfTable2(&mut table).is_err() || table.is_null() {
            return Vec::new();
        }
        let rows =
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let mut result: Vec<_> = rows
            .iter()
            .filter_map(|row| {
                let flags = row.InterfaceAndOperStatusFlags._bitfield;
                // Exclude filter layers and IPv6 transition tunnels from the selectable links.
                if flags & 2 != 0
                    || matches!(
                        row.TunnelType,
                        TUNNEL_TYPE_6TO4 | TUNNEL_TYPE_ISATAP | TUNNEL_TYPE_TEREDO
                    )
                {
                    return None;
                }
                let hardware = flags & 1 != 0;
                let name = wide_text(&row.Alias);
                let kind = classify(row.Type, hardware, &wide_text(&row.Description))?;
                Some(Counter {
                    source: Source {
                        kind,
                        id: Some(row.InterfaceGuid.to_u128()),
                    },
                    name,
                    hardware,
                    online: row.OperStatus == IfOperStatusUp,
                    index: row.InterfaceIndex,
                    sent: row.OutOctets,
                    received: row.InOctets,
                })
            })
            .collect();
        FreeMibTable(table.cast());
        result.sort_by_key(|r| r.index);
        result
    }
}

pub fn choices(selected: &[Source]) -> Vec<(Source, String)> {
    let mut options: Vec<_> = Kind::ALL
        .into_iter()
        .map(|k| {
            (
                Source::auto(k),
                format!(
                    "{} · {}",
                    k.name(),
                    crate::language::pick("automatic", "автоматически")
                ),
            )
        })
        .collect();
    for row in counters()
        .into_iter()
        .filter(|r| r.online || selected.contains(&r.source))
    {
        options.push((
            row.source,
            format!("{} · {}", row.name, row.source.kind.name()),
        ));
    }
    for &source in selected {
        if !options.iter().any(|(s, _)| *s == source) {
            options.push((
                source,
                format!(
                    "{} · {} ({:08x})",
                    source.kind.name(),
                    crate::language::pick("adapter unavailable", "адаптер недоступен"),
                    source.id.unwrap_or_default() >> 96
                ),
            ));
        }
    }
    options
}

#[derive(Clone, Default, PartialEq)]
pub struct Speed(Vec<Reading>);
#[derive(Clone, PartialEq)]
struct Reading {
    source: Source,
    name: String,
    hardware: bool,
    rate: RateLabel,
}
#[derive(Clone)]
pub struct Line {
    pub kind: Kind,
    pub name: String,
    pub rate: RateLabel,
}

#[derive(Clone, PartialEq)]
pub struct RateLabel {
    pub outgoing: String,
    pub incoming: String,
    unit: &'static str,
}

impl Default for RateLabel {
    fn default() -> Self {
        Self {
            outgoing: "—".into(),
            incoming: "—".into(),
            unit: "",
        }
    }
}

impl std::fmt::Display for RateLabel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} / {}", self.incoming, self.with_unit(&self.outgoing))
    }
}

impl RateLabel {
    fn with_unit(&self, value: &str) -> String {
        if self.unit.is_empty() {
            value.to_owned()
        } else {
            format!("{value} {}", self.unit)
        }
    }
    pub fn full(&self) -> [String; 2] {
        [
            format!("↓ {}", self.with_unit(&self.incoming)),
            format!("↑ {}", self.with_unit(&self.outgoing)),
        ]
    }
}
impl Speed {
    fn sample(now: &[Counter], last: &[Counter], elapsed: Duration) -> Self {
        Self(
            now.iter()
                .filter(|r| r.online)
                .map(|row| {
                    let rate = last
                        .iter()
                        .find(|old| {
                            old.online && old.source == row.source && row.index == old.index
                        })
                        .and_then(|old| {
                            let sent = row.sent.checked_sub(old.sent)?;
                            let received = row.received.checked_sub(old.received)?;
                            (!elapsed.is_zero() && elapsed <= Duration::from_secs(5)).then(|| {
                                let rate =
                                    |bytes| (bytes as f64 / elapsed.as_secs_f64()).round() as u64;
                                format_pair(rate(sent), rate(received))
                            })
                        })
                        .unwrap_or_default();
                    Reading {
                        source: row.source,
                        name: row.name.clone(),
                        hardware: row.hardware,
                        rate,
                    }
                })
                .collect(),
        )
    }

    #[cfg(test)]
    pub fn rows(&self, sources: [Source; 2]) -> [Line; 2] {
        sources.map(|s| self.line(s))
    }
    pub fn line(&self, s: Source) -> Line {
        let row = self.0.iter().find(|r| match s.id {
            Some(_) => r.source == s,
            None => r.source.kind == s.kind && (s.kind != Kind::Ethernet || r.hardware),
        });
        Line {
            kind: s.kind,
            name: row.map_or_else(|| s.kind.name().into(), |r| r.name.clone()),
            rate: row.map_or_else(RateLabel::default, |r| r.rate.clone()),
        }
    }
}

fn format_pair(sent: u64, received: u64) -> RateLabel {
    let max = sent.max(received);
    let mut divisor = 1u64;
    let mut unit = crate::language::pick("B/s", "Б/с");
    for next in crate::language::pick(
        ["KB/s", "MB/s", "GB/s", "TB/s"],
        ["КБ/с", "МБ/с", "ГБ/с", "ТБ/с"],
    ) {
        if max < divisor * 1000 {
            break;
        }
        divisor *= 1000;
        unit = next;
    }
    let number = |bytes: u64| {
        let value = bytes as f64 / divisor as f64;
        if divisor == 1 || bytes == 0 {
            bytes.to_string()
        } else if value < 0.1 {
            crate::language::pick("<0.1", "<0,1").into()
        } else if value < 10.0 {
            format!("{value:.1}").replace('.', crate::language::pick(".", ","))
        } else {
            format!("{value:.0}")
        }
    };
    RateLabel {
        outgoing: number(sent),
        incoming: number(received),
        unit,
    }
}

pub fn run(mut publish: impl FnMut(Speed) -> bool) {
    let mut previous = counters();
    let mut time = Instant::now();
    loop {
        thread::sleep(Duration::from_secs(1));
        let next = counters();
        let now = Instant::now();
        if !publish(Speed::sample(&next, &previous, now.duration_since(time))) {
            break;
        }
        previous = next;
        time = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interfaces_have_independent_rates_and_baselines() {
        let counter = |kind, id, hardware| Counter {
            source: Source { kind, id: Some(id) },
            name: format!("adapter {id}"),
            hardware,
            online: true,
            index: id as u32,
            sent: 20,
            received: 40,
        };
        let before = [
            counter(Kind::Ethernet, 1, false),
            counter(Kind::Ethernet, 2, true),
            counter(Kind::Vpn, 3, false),
        ];
        let mut next = before.clone();
        next[1].sent += 400;
        next[1].received += 1200;
        next[2].sent += 2200;
        next[2].received += 6000;
        let sample = Speed::sample(&next, &before, Duration::from_secs(2));
        let [vpn, eth] = sample.rows(Source::DEFAULTS);
        assert_eq!(vpn.rate.to_string(), "3.0 / 1.1 KB/s");
        assert_eq!(eth.rate.to_string(), "600 / 200 B/s");
        assert_eq!(
            sample.rows([next[0].source, Source::auto(Kind::Wifi)])[0].name,
            "adapter 1"
        );
        next[2].sent = 0;
        assert_eq!(
            Speed::sample(&next, &before, Duration::from_secs(1)).rows(Source::DEFAULTS)[0]
                .rate
                .to_string(),
            "— / —"
        );
        assert_eq!(
            Speed::default().rows(Source::DEFAULTS)[0].rate.to_string(),
            "— / —"
        );
        assert_eq!(classify(53, false, "Meta Tunnel"), Some(Kind::Vpn));
        assert_eq!(Source::parse(&next[2].source.key()), Some(next[2].source));
        assert_eq!(format_pair(50, 2_000_000).to_string(), "2.0 / <0.1 MB/s");
    }
}
