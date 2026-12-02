use crate::network::{ROW_KEYS, Source as NetworkSource};
use std::{fs, io, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Widget {
    Weather,
    Network,
    Processors,
    Memory,
    Batteries,
}
use Widget::*;

impl Widget {
    pub const ALL: [Self; 5] = [Weather, Network, Processors, Memory, Batteries];
    pub fn key(self) -> &'static str {
        ["weather", "network", "processors", "memory", "batteries"][self as usize]
    }
    pub fn label(self) -> &'static str {
        [
            "Погода",
            "Скорость сети",
            "CPU и GPU",
            "Оперативная и видеопамять",
            "Заряд устройств",
        ][self as usize]
    }
    pub fn glyph(self) -> &'static str {
        ["\u{e753}", "\u{e968}", "\u{e9ca}", "\u{e950}", "\u{e83f}"][self as usize]
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tile {
    Widget(Widget),
    Device(usize),
}
impl Tile {
    pub fn device(self) -> Option<usize> {
        if let Self::Device(i) = self {
            Some(i)
        } else {
            None
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Entry {
    pub widget: Widget,
    pub right: bool,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Interval,
    Provider,
    NetworkClick,
    ProcessorClick,
    MemoryClick,
    BatteryDisplay,
    WeatherClick,
    ShowTemperature,
    ShowLoad,
    ShowClock,
    RamDisplay,
    VramDisplay,
}
impl Field {
    pub const ALL: [Self; 12] = [
        Self::Interval,
        Self::Provider,
        Self::NetworkClick,
        Self::ProcessorClick,
        Self::MemoryClick,
        Self::BatteryDisplay,
        Self::WeatherClick,
        Self::ShowTemperature,
        Self::ShowLoad,
        Self::ShowClock,
        Self::RamDisplay,
        Self::VramDisplay,
    ];
    pub fn fields(widget: Widget) -> &'static [Field] {
        use Field::*;
        match widget {
            Weather => &[Interval, Provider, WeatherClick],
            Network => &[NetworkClick],
            Processors => &[ShowLoad, ShowClock, ShowTemperature, ProcessorClick],
            Memory => &[RamDisplay, VramDisplay, MemoryClick],
            Batteries => &[BatteryDisplay],
        }
    }
    pub fn key(self) -> &'static str {
        [
            "interval",
            "provider",
            "network-click",
            "processor-click",
            "memory-click",
            "battery-display",
            "weather-click",
            "show-temperature",
            "show-load",
            "show-clock",
            "ram-display",
            "vram-display",
        ][self as usize]
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Interval => "Обновление",
            Self::Provider => "Источник",
            Self::BatteryDisplay => "На панели",
            Self::ShowTemperature => "Температура",
            Self::ShowLoad => "Загрузка, %",
            Self::ShowClock => "Частота",
            Self::RamDisplay => "ОЗУ",
            Self::VramDisplay => "VRAM",
            _ => "При нажатии",
        }
    }
    pub fn choices(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Interval => &[
                ("5", "5 минут"),
                ("15", "15 минут"),
                ("30", "30 минут"),
                ("60", "1 час"),
            ],
            Self::Provider => &[("yandex", "Яндекс Погода"), ("open-meteo", "Open-Meteo")],
            Self::WeatherClick => &[("yandex", "Яндекс Погода"), ("none", "Ничего")],
            Self::NetworkClick => &[
                ("speedtest", "Speedtest"),
                ("taskmgr", "Диспетчер задач · сеть"),
                ("none", "Ничего"),
            ],
            Self::ProcessorClick => &[("none", "Ничего"), ("taskmgr", "Диспетчер задач · ЦП")],
            Self::MemoryClick => &[("none", "Ничего"), ("taskmgr", "Диспетчер задач · память")],
            Self::ShowTemperature | Self::ShowLoad | Self::ShowClock => {
                &[("off", "Выкл."), ("on", "Вкл.")]
            }
            Self::RamDisplay | Self::VramDisplay => &[
                ("gb", "Занято / всего, ГБ"),
                ("percent", "Занято, %"),
                ("used-gb", "Занято, ГБ"),
            ],
            Self::BatteryDisplay => &[("percent", "Значки и проценты"), ("icons", "Только значки")],
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Preferences([usize; Field::ALL.len()]);
impl Default for Preferences {
    fn default() -> Self {
        Self([1, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0])
    }
}
impl Preferences {
    pub fn index(self, f: Field) -> usize {
        self.0[f as usize]
    }
    pub fn key(self, f: Field) -> &'static str {
        f.choices()[self.index(f)].0
    }
    pub fn set(&mut self, f: Field, i: usize) {
        if i < f.choices().len() {
            self.0[f as usize] = i
        }
    }
    pub fn columns(self) -> impl Iterator<Item = Metric> {
        Metric::ALL
            .into_iter()
            .filter(move |m| self.key(m.field()) == "on")
    }
    pub fn percentages(self) -> bool {
        self.key(Field::BatteryDisplay) == "percent"
    }
    pub fn weather(self) -> (&'static str, u64) {
        (
            self.key(Field::Provider),
            [5, 15, 30, 60][self.index(Field::Interval)],
        )
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Metric {
    Temperature,
    Load,
    Clock,
}
impl Metric {
    pub const ALL: [Self; 3] = [Self::Load, Self::Clock, Self::Temperature];
    pub fn field(self) -> Field {
        match self {
            Self::Temperature => Field::ShowTemperature,
            Self::Load => Field::ShowLoad,
            Self::Clock => Field::ShowClock,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Settings {
    pub network: [NetworkSource; 2],
    pub entries: Vec<Entry>,
    pub preferences: Preferences,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            entries: Widget::ALL
                .into_iter()
                .map(|widget| Entry {
                    widget,
                    right: widget == Batteries,
                    enabled: true,
                })
                .collect(),
            network: NetworkSource::DEFAULTS,
            preferences: Preferences::default(),
        }
    }
}
impl Settings {
    fn path() -> io::Result<PathBuf> {
        Ok(
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?)
                .join("TaskbarKit")
                .join("widgets.txt"),
        )
    }
    fn decode(text: &str) -> Self {
        let mut entries = Vec::new();
        let mut prefs = Preferences::default();
        let mut network = NetworkSource::DEFAULTS;
        let mut legacy = Vec::new();
        let mut legacy_ghz = [false; 2];
        let mut legacy_taskmgr = [false; 2];
        for line in text.lines() {
            let fields: Vec<_> = line.split_whitespace().collect();
            if let ["option", key, value] = fields.as_slice() {
                if let Some(i) = ROW_KEYS.iter().position(|k| k == key)
                    && let Some(source) = NetworkSource::parse(value)
                {
                    network[i] = source;
                    continue;
                }
                match *key {
                    "cpu-display" => legacy_ghz[0] = *value == "ghz",
                    "gpu-display" => legacy_ghz[1] = *value == "ghz",
                    "temperature-click" => legacy_taskmgr[0] = *value == "taskmgr",
                    "load-click" => legacy_taskmgr[1] = *value == "taskmgr",
                    _ => {}
                }
                if let Some(f) = Field::ALL.into_iter().find(|f| f.key() == *key)
                    && let Some(i) = f.choices().iter().position(|&(k, _)| k == *value)
                {
                    prefs.set(f, i);
                }
                continue;
            }
            let [key, side, enabled] = fields.as_slice() else {
                continue;
            };
            let right = match *side {
                "right" => true,
                "left" => false,
                _ => continue,
            };
            let enabled = match *enabled {
                "on" => true,
                "off" => false,
                _ => continue,
            };
            if matches!(*key, "temperatures" | "load") {
                legacy.push((
                    *key,
                    entries.len(),
                    Entry {
                        widget: Processors,
                        right,
                        enabled,
                    },
                ));
                continue;
            }
            let Some(widget) = Widget::ALL.into_iter().find(|w| w.key() == *key) else {
                continue;
            };
            if entries.iter().any(|e: &Entry| e.widget == widget) {
                continue;
            }
            entries.push(Entry {
                widget,
                right,
                enabled,
            });
        }
        if !entries.iter().any(|e| e.widget == Processors)
            && let Some(&(_, index, entry)) =
                legacy.iter().find(|(_, _, e)| e.enabled).or(legacy.first())
        {
            // Keep the first visible legacy tile's position and combine its displayed metrics.
            let active = |name| {
                legacy
                    .iter()
                    .any(|(key, _, e)| *key == name && (e.enabled || !entry.enabled))
            };
            prefs.set(Field::ShowTemperature, active("temperatures") as usize);
            prefs.set(
                Field::ShowLoad,
                (active("load") && legacy_ghz.contains(&false)) as usize,
            );
            prefs.set(
                Field::ShowClock,
                (active("load") && legacy_ghz.contains(&true)) as usize,
            );
            prefs.set(
                Field::ProcessorClick,
                ((active("temperatures") && legacy_taskmgr[0])
                    || (active("load") && legacy_taskmgr[1])) as usize,
            );
            entries.insert(index, entry);
        }
        for e in Self::default().entries {
            if !entries.iter().any(|x| x.widget == e.widget) {
                entries.push(e)
            }
        }
        entries.sort_by_key(|e| e.right);
        Self {
            entries,
            network,
            preferences: prefs,
        }
    }
    pub fn load() -> Self {
        Self::path()
            .and_then(fs::read_to_string)
            .map(|s| Self::decode(&s))
            .unwrap_or_default()
    }
    pub fn save(&self) -> io::Result<()> {
        let path = Self::path()?;
        fs::create_dir_all(path.parent().unwrap())?;
        let temp = path.with_extension("tmp");
        let mut text = self
            .entries
            .iter()
            .map(|e| {
                format!(
                    "{} {} {}\n",
                    e.widget.key(),
                    if e.right { "right" } else { "left" },
                    if e.enabled { "on" } else { "off" }
                )
            })
            .collect::<String>();
        for f in Field::ALL {
            text.push_str(&format!("option {} {}\n", f.key(), self.preferences.key(f)));
        }
        for (key, source) in ROW_KEYS.into_iter().zip(self.network) {
            text.push_str(&format!("option {key} {}\n", source.key()));
        }
        fs::write(&temp, text)?;
        fs::rename(temp, path)
    }
    pub fn move_before(&mut self, widget: Widget, right: bool, before: Option<Widget>) {
        if before == Some(widget) {
            return;
        }
        let Some(from) = self.entries.iter().position(|e| e.widget == widget) else {
            return;
        };
        let mut entry = self.entries.remove(from);
        entry.right = right;
        let idx = self
            .entries
            .iter()
            .position(|e| e.right == right && Some(e.widget) == before)
            .unwrap_or_else(|| self.entries.partition_point(|e| !e.right || right));
        self.entries.insert(idx, entry);
    }
    pub fn tiles(&self, widths: &[i32]) -> [Vec<(Tile, i32)>; 2] {
        let mut zones = [Vec::new(), Vec::new()];
        for e in self.entries.iter().filter(|e| e.enabled) {
            let row = &mut zones[e.right as usize];
            if e.widget == Batteries {
                row.extend(
                    widths
                        .iter()
                        .skip(Batteries as usize)
                        .enumerate()
                        .map(|(i, &w)| (Tile::Device(i), w)),
                );
            } else if let Some(&w) = widths.get(e.widget as usize).filter(|&&w| w > 0) {
                row.push((Tile::Widget(e.widget), w));
            }
        }
        zones
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn processor_upgrade_keeps_visible_position_and_selected_metrics() {
        let s = Settings::decode(
            "temperatures left off\nmemory right on\nload right on\noption gpu-display ghz\noption load-click taskmgr",
        );
        assert_eq!(
            s.entries.iter().filter(|e| e.widget == Processors).count(),
            1
        );
        let right: Vec<_> = s
            .entries
            .iter()
            .filter(|e| e.right)
            .map(|e| e.widget)
            .collect();
        assert_eq!(&right[..2], &[Memory, Processors]);
        assert_eq!(
            s.preferences.columns().collect::<Vec<_>>(),
            [Metric::Load, Metric::Clock]
        );
        assert_eq!(s.preferences.key(Field::ProcessorClick), "taskmgr");
        let s = Settings::decode(
            "processors right on\noption show-temperature off\noption show-load off\noption show-clock off",
        );
        assert_eq!(s.preferences.columns().count(), 0);
        assert!(s.tiles(&[40, 40, 0, 40])[1].is_empty());
    }
    #[test]
    fn network_rows_restore_independent_sources() {
        let pinned = "vpn-00000000000000000000000000000001";
        let s = Settings::decode(&format!(
            "option network-top wifi\noption network-bottom {pinned}"
        ));
        assert_eq!(s.network.map(|source| source.key()), ["wifi", pinned]);
        assert_eq!(
            Settings::decode("option network-bottom invalid").network,
            NetworkSource::DEFAULTS
        );
    }
    #[test]
    fn weather_click_is_independent_of_the_provider() {
        let old = Settings::decode("option provider open-meteo");
        assert_eq!(old.preferences.key(Field::WeatherClick), "yandex");
        let off = Settings::decode("option provider open-meteo\noption weather-click none");
        assert_eq!(off.preferences.key(Field::WeatherClick), "none");
        assert_eq!(old.preferences.weather(), off.preferences.weather());
    }

    #[test]
    fn saved_options_leave_existing_layout_and_unrelated_click_actions_intact() {
        let s = Settings::decode(
            "memory right off\noption memory-click taskmgr\noption provider open-meteo\noption interval 30\noption network-click invalid\noption battery-display icons",
        );
        assert_eq!(s.preferences.weather(), ("open-meteo", 30));
        assert_eq!(s.preferences.key(Field::MemoryClick), "taskmgr");
        assert_eq!(s.preferences.key(Field::ProcessorClick), "none");
        assert_eq!(s.preferences.key(Field::NetworkClick), "speedtest");
        assert!(!s.preferences.percentages());
        assert!(
            s.entries
                .iter()
                .any(|e| e.widget == Memory && e.right && !e.enabled)
        );
    }
    #[test]
    fn battery_moves_as_a_group_and_disabled_widgets_keep_their_slot() {
        let mut s = Settings::decode("network right off\nweather left on\n");
        s.move_before(Batteries, false, Some(Weather));
        let [left, right] = s.tiles(&[70, 80, 40, 90, 35, 55]);
        assert_eq!(
            &left[..3],
            &[
                (Tile::Device(0), 35),
                (Tile::Device(1), 55),
                (Tile::Widget(Weather), 70)
            ]
        );
        assert!(right.is_empty());
        s.entries
            .iter_mut()
            .find(|e| e.widget == Network)
            .unwrap()
            .enabled = true;
        assert_eq!(s.tiles(&[70, 80, 40, 90])[1], [(Tile::Widget(Network), 80)]);
    }
}
