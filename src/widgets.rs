mod legacy;
use crate::devices::Device;
use crate::network::{ROW_KEYS, Source as NetworkSource};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::{fs, io, path::PathBuf};

pub const BATTERIES_BY_CHARGE: &str = "batteries-by-charge";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Widget {
    Weather,
    Network,
    Hardware,
    Batteries,
    Spacer,
    Music,
    Fold,
    Divider,
}
impl Widget {
    pub const ALL: [Self; 8] = [
        Self::Weather,
        Self::Network,
        Self::Hardware,
        Self::Batteries,
        Self::Spacer,
        Self::Music,
        Self::Fold,
        Self::Divider,
    ];
    pub fn key(self) -> &'static str {
        [
            "weather",
            "network",
            "hardware",
            "batteries",
            "spacer",
            "music",
            "fold",
            "divider",
        ][self as usize]
    }
    pub fn label(self) -> &'static str {
        crate::language::label(
            [
                "Погода",
                "Подключение",
                "Аппаратный показатель",
                "Заряд устройств",
                "Отступ",
                "Музыка",
                "Сворачивание",
                "Невидимый разделитель",
            ][self as usize],
        )
    }
    pub fn glyph(self) -> &'static str {
        [
            "\u{e753}", "\u{e968}", "\u{e9ca}", "\u{e83f}", "\u{e7ad}", "\u{ec4f}", "\u{e76b}",
            "\u{e7ad}",
        ][self as usize]
    }
    pub fn separator(self) -> bool {
        matches!(self, Self::Fold | Self::Divider)
    }
    pub fn full_height_only(self) -> bool {
        matches!(self, Self::Batteries | Self::Spacer) || self.separator()
    }
    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|w| w.key() == key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Full,
    Upper,
    Lower,
    Joined,
}
impl Slot {
    pub fn key(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Upper => "upper",
            Self::Lower => "lower",
            Self::Joined => "joined",
        }
    }
    pub fn parse(key: &str) -> Option<Self> {
        [Self::Full, Self::Upper, Self::Lower, Self::Joined]
            .into_iter()
            .find(|s| s.key() == key)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChargeGroup {
    pub id: u64,
    pub display: u8,
    pub stacked: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tile {
    Fold(u64, u8),
    Divider(u64),
    Spacer(usize),
    Widget(usize),
    Compact(usize, Slot),
    Device(usize, Option<ChargeGroup>),
}
impl Tile {
    pub fn same_item(self, other: Self) -> bool {
        match (self, other) {
            (Self::Fold(a, _), Self::Fold(b, _)) => a == b,
            _ => self == other,
        }
    }

    pub fn device(self) -> Option<usize> {
        if let Self::Device(i, _) = self {
            Some(i)
        } else {
            None
        }
    }
    pub fn charge_style(self, fallback: Preferences) -> Preferences {
        if let Self::Device(_, Some(group)) = self {
            let mut p = Preferences::default();
            p.set(Field::BatteryDisplay, group.display as usize);
            p.set(Field::BatteryTwoRows, usize::from(group.stacked));
            p
        } else {
            fallback
        }
    }
    pub fn group(self) -> Option<u64> {
        match self {
            Self::Device(_, Some(group)) => Some(group.id),
            _ => None,
        }
    }
    pub fn entry(self) -> Option<usize> {
        match self {
            Self::Widget(i) | Self::Compact(i, _) => Some(i),
            _ => None,
        }
    }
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
    BatteryTwoRows,
    Icon,
    WeatherRows,
    NetworkRows,
    Size,
    Component,
    Reading,
    BatteryClick,
    MusicCover,
    MusicText,
    BatterySort,
    BatteryLimit,
    BatteryAutoAdd,
}
impl Field {
    pub const ALL: [Self; 25] = [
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
        Self::BatteryTwoRows,
        Self::Icon,
        Self::WeatherRows,
        Self::NetworkRows,
        Self::Size,
        Self::Component,
        Self::Reading,
        Self::BatteryClick,
        Self::MusicCover,
        Self::MusicText,
        Self::BatterySort,
        Self::BatteryLimit,
        Self::BatteryAutoAdd,
    ];
    pub fn fields(widget: Widget) -> &'static [Field] {
        use Field::*;
        match widget {
            Widget::Weather => &[WeatherRows, Icon, Interval, Provider, WeatherClick],
            Widget::Network => &[NetworkRows, Icon, NetworkClick],
            Widget::Hardware => &[Component, Reading, Size, Icon],
            Widget::Batteries => &[
                BatteryDisplay,
                BatteryTwoRows,
                BatterySort,
                BatteryLimit,
                BatteryAutoAdd,
                BatteryClick,
            ],
            Widget::Music => &[MusicCover, MusicText],
            Widget::Spacer | Widget::Fold | Widget::Divider => &[],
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
            "battery-two-rows",
            "icon",
            "weather-rows",
            "network-rows",
            "size",
            "component",
            "reading",
            "battery-click",
            "music-cover",
            "music-text",
            "battery-sort",
            "battery-limit",
            "battery-auto-add",
        ][self as usize]
    }
    pub fn label(self) -> &'static str {
        crate::language::label(match self {
            Self::Interval => "Обновление",
            Self::Provider => "Источник",
            Self::BatteryDisplay => "На панели",
            Self::BatteryTwoRows => "В два ряда",
            Self::BatterySort => "Сортировка",
            Self::BatteryLimit => "Максимум устройств",
            Self::BatteryAutoAdd => "Добавлять новые устройства",
            Self::ShowTemperature => "Температура",
            Self::ShowLoad => "Загрузка, %",
            Self::ShowClock => "Частота",
            Self::RamDisplay => "ОЗУ",
            Self::VramDisplay => "VRAM",
            Self::Icon => "Показывать значок",
            Self::WeatherRows | Self::NetworkRows => "Вид",
            Self::Size => "Размер",
            Self::Component => "Компонент",
            Self::Reading => "Показатель",
            Self::MusicCover => "Показывать обложку",
            Self::MusicText => "Показывать текст",
            _ => "При нажатии",
        })
    }
    pub fn editor_choices(
        self,
        entry: Entry,
    ) -> impl Iterator<Item = (usize, (&'static str, &'static str))> {
        self.choices()
            .iter()
            .copied()
            .enumerate()
            .filter(move |(_, (key, _))| {
                (self != Self::BatterySort || *key != "manual")
                    && (self != Self::BatteryClick || *key != "expand" || entry.sorted_battery())
            })
    }

    pub fn choices(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::WeatherRows => &[("two", "Две строки"), ("one", "Одна строка")],
            Self::NetworkRows => &[("compact", "Компактный"), ("full", "Две строки")],
            Self::Size => &[("small", "Маленький"), ("large", "Крупный")],
            Self::Component => &[
                ("cpu", "CPU"),
                ("gpu", "GPU"),
                ("ram", "ОЗУ"),
                ("vram", "VRAM"),
                ("ssd", "SSD"),
                ("hdd", "HDD"),
            ],
            Self::Reading => &[
                ("percent", "Проценты"),
                ("temperature", "Температура"),
                ("current", "Текущее значение"),
                ("ratio", "Текущее / максимум"),
            ],
            Self::Interval => &[
                ("5", "5 минут"),
                ("15", "15 минут"),
                ("30", "30 минут"),
                ("60", "1 час"),
            ],
            Self::Provider => &[("yandex", "Яндекс Погода"), ("open-meteo", "Open-Meteo")],
            Self::BatteryClick => &[
                ("bluetooth", "Меню Bluetooth"),
                ("expand", "Раскрывать список"),
                ("none", "Ничего"),
            ],
            Self::BatterySort => &[
                ("manual", "Вручную"),
                ("ascending", "Сначала низкий заряд"),
                ("descending", "Сначала высокий заряд"),
            ],
            Self::BatteryLimit => &[
                ("all", "Без ограничения"),
                ("1", "1"),
                ("2", "2"),
                ("3", "3"),
                ("4", "4"),
                ("5", "5"),
                ("6", "6"),
                ("7", "7"),
                ("8", "8"),
                ("9", "9"),
                ("10", "10"),
            ],
            Self::WeatherClick => &[("yandex", "Яндекс Погода"), ("none", "Ничего")],
            Self::NetworkClick => &[
                ("speedtest", "Speedtest"),
                ("taskmgr", "Открыть Диспетчер задач"),
                ("none", "Ничего"),
            ],
            Self::ProcessorClick | Self::MemoryClick => {
                &[("none", "Ничего"), ("taskmgr", "Открыть Диспетчер задач")]
            }
            Self::ShowTemperature
            | Self::ShowLoad
            | Self::ShowClock
            | Self::BatteryTwoRows
            | Self::BatteryAutoAdd
            | Self::Icon
            | Self::MusicCover
            | Self::MusicText => &[("off", "Выкл."), ("on", "Вкл.")],
            Self::RamDisplay | Self::VramDisplay => &[
                ("gb", "Занято / всего, ГБ"),
                ("percent", "Занято, %"),
                ("used-gb", "Занято, ГБ"),
            ],
            Self::BatteryDisplay => &[
                ("percent", "Значки и проценты"),
                ("icons", "Только значки"),
                ("level", "Иконка с зарядом"),
                ("level-below", "Иконка с зарядом и процентом снизу"),
            ],
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Preferences([usize; Field::ALL.len()]);
impl Default for Preferences {
    fn default() -> Self {
        Self([
            1, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 1,
        ])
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
    pub fn charge_below(self) -> bool {
        self.key(Field::BatteryDisplay) == "level-below"
    }
    pub fn battery_two_rows(self) -> bool {
        !self.charge_below() && self.key(Field::BatteryTwoRows) == "on"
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Entry {
    pub id: u64,
    pub widget: Widget,
    pub slot: Slot,
    pub panel: usize,
    pub enabled: bool,
    pub prefs: Preferences,
    pub source: NetworkSource,
    pub disk: Option<u64>,
}
impl Entry {
    pub fn expands_battery(self) -> bool {
        self.sorted_battery() && self.prefs.key(Field::BatteryClick) == "expand"
    }
    fn migrate_battery_click(&mut self, legacy_expand: bool) {
        if self.sorted_battery() && legacy_expand {
            self.prefs.set(Field::BatteryClick, 1);
        } else if !self.sorted_battery() && self.prefs.key(Field::BatteryClick) == "expand" {
            self.prefs.set(Field::BatteryClick, 0);
        }
    }

    pub fn sorted_battery(self) -> bool {
        self.widget == Widget::Batteries && self.prefs.key(Field::BatterySort) != "manual"
    }

    pub fn compact(self) -> bool {
        self.slot != Slot::Full
    }
    fn default_slot(&self, previous: Option<&Entry>) -> Slot {
        let small = match self.widget {
            Widget::Hardware => self.prefs.key(Field::Size) == "small",
            Widget::Network => self.prefs.key(Field::NetworkRows) == "compact",
            _ => false,
        };
        if !small {
            Slot::Full
        } else if previous.is_some_and(|p| p.panel == self.panel && p.slot == Slot::Upper) {
            Slot::Joined
        } else {
            Slot::Upper
        }
    }
    fn set_slot(&mut self, slot: Slot) {
        self.slot = slot;
        let large = usize::from(slot == Slot::Full);
        match self.widget {
            Widget::Hardware => self.prefs.set(Field::Size, large),
            Widget::Network => self.prefs.set(Field::NetworkRows, large),
            _ => {}
        }
    }
    pub fn fields(self) -> Vec<Field> {
        let mut fields = Field::fields(self.widget).to_vec();
        if self.widget == Widget::Hardware {
            match self.prefs.key(Field::Component) {
                "cpu" | "gpu" => fields.push(Field::ProcessorClick),
                "ram" | "vram" => fields.push(Field::MemoryClick),
                _ => {}
            }
        }
        fields
    }
    pub fn editable_fields(self) -> impl Iterator<Item = Field> {
        self.fields().into_iter().filter(move |f| {
            !matches!(
                f,
                Field::Component | Field::Reading | Field::Size | Field::NetworkRows
            ) && !(*f == Field::WeatherRows && self.compact())
                && (*f != Field::BatterySort || self.sorted_battery())
        })
    }
    fn reading_choices(component: &str) -> &'static [(&'static str, &'static str)] {
        match component {
            "cpu" | "gpu" => &[
                ("percent", "Загрузка, %"),
                ("temperature", "Температура"),
                ("current", "Частота"),
                ("ratio", "Частота / максимум"),
            ],
            _ => &[
                ("percent", "Занято, %"),
                ("temperature", "Температура"),
                ("current", "Занятый объём"),
                ("ratio", "Занято / всего"),
            ],
        }
    }
    pub fn library_readings(
        component: &str,
    ) -> impl Iterator<Item = (usize, (&'static str, &'static str))> {
        Self::reading_choices(component)
            .iter()
            .copied()
            .enumerate()
            .filter(move |(_, (key, _))| {
                !(matches!(component, "ram" | "vram") && *key == "temperature")
            })
    }
    pub fn label(self) -> String {
        if self.sorted_battery() {
            return crate::language::label("Устройства по заряду").into();
        }
        if self.widget == Widget::Hardware {
            format!(
                "{} · {}",
                crate::language::label(
                    Field::Component.choices()[self.prefs.index(Field::Component)].1
                ),
                crate::language::label(
                    Self::reading_choices(self.prefs.key(Field::Component))
                        [self.prefs.index(Field::Reading)]
                    .1
                )
            )
        } else {
            self.widget.label().into()
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    Left,
    Right,
    Center,
    Evenly,
    Between,
}
impl Align {
    pub const ALL: [Self; 5] = [
        Self::Left,
        Self::Right,
        Self::Center,
        Self::Evenly,
        Self::Between,
    ];
    pub fn key(self) -> &'static str {
        ["left", "right", "center", "space-evenly", "space-between"][self as usize]
    }
    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.key() == key)
    }
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Monitors {
    Primary,
    All,
    Selected(BTreeSet<String>),
}
impl Monitors {
    pub fn shows(&self, id: &str, primary: bool) -> bool {
        match self {
            Self::Primary => primary,
            Self::All => true,
            Self::Selected(ids) => ids.contains(id),
        }
    }
    pub fn json(&self) -> serde_json::Value {
        match self {
            Self::All => "all".into(),
            Self::Primary => "primary".into(),
            Self::Selected(ids) => serde_json::json!(ids),
        }
    }
    pub fn parse(v: &serde_json::Value) -> Option<Self> {
        match v.as_str() {
            Some("all") => Some(Self::All),
            Some("primary") => Some(Self::Primary),
            _ => Some(Self::Selected(serde_json::from_value(v.clone()).ok()?)),
        }
    }
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Panel {
    pub name: Option<String>,
    pub id: usize,
    pub right: bool,
    pub monitors: Monitors,
    pub align: Align,
}
impl Panel {
    pub fn new(id: usize, right: bool) -> Self {
        Self {
            id,
            right,
            name: None,
            monitors: Monitors::Primary,
            align: if right { Align::Right } else { Align::Left },
        }
    }
    pub fn defaults() -> Vec<Self> {
        vec![Self::new(0, false), Self::new(1, true)]
    }
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Settings {
    pub language: crate::language::Preference,
    pub panels: Vec<Panel>,
    pub entries: Vec<Entry>,
    pub selections: BTreeMap<u64, BTreeSet<String>>,
    // IDs known when explicit device selections were last edited.
    pub known_devices: Option<BTreeSet<String>>,
}
impl Default for Settings {
    fn default() -> Self {
        Self::decode("")
    }
}
impl Settings {
    fn panel_separator(&self, panel: usize) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|e| e.panel == panel && e.widget.separator())
    }

    pub fn divider_for(&self, tile: Tile) -> Option<u64> {
        let index = tile.entry().or_else(|| {
            let id = tile.group()?;
            self.entries.iter().position(|e| e.id == id)
        })?;
        let panel = self.entries.get(index)?.panel;
        self.entries[index + 1..]
            .iter()
            .take_while(|e| e.panel == panel)
            .find(|e| e.enabled && e.widget == Widget::Divider)
            .map(|e| e.id)
    }
    fn path() -> io::Result<PathBuf> {
        Ok(
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?)
                .join("TaskbarKit")
                .join("widgets.txt"),
        )
    }
    pub fn add(&mut self, key: &str, reading: Option<&str>, panel: usize) -> Option<u64> {
        let mut prefs = Preferences::default();
        let widget =
            if let Some(component) = Field::Component.choices().iter().position(|v| v.0 == key) {
                let reading = reading?;
                let (metric, _) = Entry::library_readings(key).find(|(_, (k, _))| *k == reading)?;
                prefs.set(Field::Component, component);
                prefs.set(Field::Reading, metric);
                Widget::Hardware
            } else {
                if reading.is_some() {
                    return None;
                }
                if key == BATTERIES_BY_CHARGE {
                    prefs.set(Field::BatterySort, 1);
                    prefs.set(Field::BatteryLimit, 1);
                    Widget::Batteries
                } else {
                    Widget::parse(key).filter(|w| *w != Widget::Hardware)?
                }
            };
        if widget.separator() && self.panel_separator(panel).is_some() {
            return None;
        }
        let id = self
            .entries
            .iter()
            .map(|e| e.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)?;
        self.panels.iter().find(|p| p.id == panel)?;
        let at = self.entries.partition_point(|e| e.panel <= panel);
        let mut entry = Entry {
            id,
            widget,
            panel,
            slot: Slot::Full,
            enabled: true,
            prefs,
            disk: None,
            source: NetworkSource::DEFAULTS[1],
        };
        entry.slot = entry.default_slot(self.entries[..at].last());
        if widget == Widget::Batteries && self.entries.iter().any(|e| e.widget == widget) {
            self.selections.insert(id, BTreeSet::new());
        }
        self.entries.insert(at, entry);
        Some(id)
    }
    pub fn clone_panel(&mut self, id: usize, visible_devices: &BTreeSet<String>) -> Option<()> {
        let index = self.panels.iter().position(|p| p.id == id)?;
        let mut panel = self.panels[index].clone();
        panel.id = self.panels.iter().map(|p| p.id).max()?.checked_add(1)?;
        let name = panel.name.take().unwrap_or_else(|| match id {
            0 => crate::language::pick("Left panel", "Левая панель").into(),
            1 => crate::language::pick("Right panel", "Правая панель").into(),
            _ => format!("{} {}", crate::language::pick("Panel", "Панель"), id + 1),
        });
        panel.name = Some(format!(
            "{name} ({})",
            crate::language::pick("copy", "копия")
        ));
        let mut copies: Vec<_> = self
            .entries
            .iter()
            .copied()
            .filter(|e| e.panel == id)
            .collect();
        let last = self.entries.iter().map(|e| e.id).max().unwrap_or(0);
        last.checked_add(copies.len() as u64)?;
        for (i, entry) in copies.iter_mut().enumerate() {
            let new_id = last + (i as u64 + 1);
            if entry.widget == Widget::Batteries {
                let selection = self
                    .selections
                    .get(&entry.id)
                    .unwrap_or(visible_devices)
                    .clone();
                self.selections.insert(new_id, selection);
            }
            entry.id = new_id;
            entry.panel = panel.id;
        }
        self.panels.insert(index + 1, panel);
        self.entries.extend(copies);
        Some(())
    }

    pub fn remove_panel(&mut self, id: usize) -> Option<()> {
        let index = self.panels.iter().position(|p| p.id == id)?;
        self.panels.remove(index);
        self.entries.retain(|e| {
            if e.panel == id {
                self.selections.remove(&e.id);
                return false;
            }
            true
        });
        Some(())
    }

    fn migrate(text: &str) -> Self {
        let old = legacy::Settings::decode(text);
        let mut entries = Vec::new();
        for group in old.entries {
            let mut add = |widget, component, reading, source| {
                let mut prefs = old.preferences;
                prefs.set(Field::Component, component);
                prefs.set(Field::Reading, reading);
                let mut e = Entry {
                    slot: Slot::Full,
                    id: entries.len() as u64 + 1,
                    widget,
                    panel: usize::from(group.right),
                    enabled: group.enabled,
                    prefs,
                    source,
                    disk: None,
                };
                e.slot = e.default_slot(entries.last());
                entries.push(e);
            };
            let source = old.network[0];
            match group.widget {
                legacy::Widget::Weather => add(Widget::Weather, 0, 0, source),
                legacy::Widget::Batteries => add(Widget::Batteries, 0, 0, source),
                legacy::Widget::Network => {
                    for source in old.network {
                        add(Widget::Network, 0, 0, source)
                    }
                }
                legacy::Widget::Processors => {
                    for metric in old.preferences.columns() {
                        for component in [0, 1] {
                            add(
                                Widget::Hardware,
                                component,
                                match metric {
                                    Metric::Load => 0,
                                    Metric::Temperature => 1,
                                    Metric::Clock => 2,
                                },
                                source,
                            )
                        }
                    }
                }
                legacy::Widget::Memory => {
                    for (component, field) in [(2, Field::RamDisplay), (3, Field::VramDisplay)] {
                        add(
                            Widget::Hardware,
                            component,
                            match old.preferences.key(field) {
                                "gb" => 3,
                                "used-gb" => 2,
                                _ => 0,
                            },
                            source,
                        )
                    }
                }
            }
        }
        Self {
            language: Default::default(),
            entries,
            panels: Panel::defaults(),
            selections: BTreeMap::new(),
            known_devices: None,
        }
    }
    fn decode(text: &str) -> Self {
        let mut language = Default::default();
        let mut lines = text.lines();
        if lines.next() != Some("layout 2") {
            return Self::migrate(text);
        }
        let mut entries = Vec::new();
        let mut selections = BTreeMap::new();
        let mut known_devices = None;
        let mut panels = Panel::defaults();
        let mut strips = Vec::new();
        let mut empty_panels = false;
        let mut names = BTreeMap::<usize, String>::new();
        for line in lines {
            if let Some(ids) = line.strip_prefix("known-devices ") {
                known_devices = serde_json::from_str(ids).ok();
                continue;
            }
            if let Some(value) = line.strip_prefix("language ") {
                language = crate::language::Preference::parse(value).unwrap_or_default();
                continue;
            }
            if line == "panels-empty" {
                empty_panels = true;
                continue;
            }
            if let Some((id, json)) = line
                .strip_prefix("panel-name ")
                .and_then(|v| v.split_once(' '))
            {
                if let (Ok(id), Ok(name)) = (id.parse(), serde_json::from_str(json)) {
                    names.insert(id, name);
                }
                continue;
            }
            if let Some(fields) = line.strip_prefix("strip ") {
                let mut parts = fields.splitn(4, ' ');
                if let (Some(id), Some(side @ ("left" | "right")), Some(align), Some(monitors)) = (
                    parts.next().and_then(|v| v.parse().ok()),
                    parts.next(),
                    parts.next().and_then(Align::parse),
                    parts
                        .next()
                        .and_then(|v| serde_json::from_str(v).ok())
                        .as_ref()
                        .and_then(Monitors::parse),
                ) && !strips.iter().any(|p: &Panel| p.id == id)
                {
                    strips.push(Panel {
                        name: None,
                        id,
                        right: side == "right",
                        align,
                        monitors,
                    });
                }
                continue;
            }
            if let Some(fields) = line.strip_prefix("panel ") {
                let mut parts = fields.split_whitespace();
                if let (
                    Some(side @ ("left" | "right")),
                    Some(scope @ ("primary" | "all")),
                    Some(align),
                ) = (
                    parts.next(),
                    parts.next(),
                    parts.next().and_then(Align::parse),
                ) {
                    let p = &mut panels[usize::from(side == "right")];
                    p.align = align;
                    p.monitors = if scope == "all" {
                        Monitors::All
                    } else {
                        Monitors::Primary
                    };
                }
                continue;
            }
            if let Some((id, json)) = line
                .strip_prefix("selection ")
                .and_then(|v| v.split_once(' '))
            {
                if let (Ok(id), Ok(ids)) = (id.parse::<u64>(), serde_json::from_str(json)) {
                    selections.insert(id, ids);
                }
                continue;
            }
            let mut parts = line.split_whitespace();
            let (Some(id), Some(widget), Some(side), Some(visible)) = (
                parts.next().and_then(|v| v.parse::<u64>().ok()),
                parts.next().and_then(Widget::parse),
                parts.next(),
                parts.next(),
            ) else {
                continue;
            };
            if id == 0
                || entries.iter().any(|e: &Entry| e.id == id)
                || !(matches!(side, "left" | "right")
                    || side
                        .strip_prefix("p")
                        .and_then(|v| v.parse::<usize>().ok())
                        .is_some())
                || !matches!(visible, "on" | "off")
            {
                continue;
            }
            let mut saved_slot = None;
            let mut e = Entry {
                slot: Slot::Full,
                id,
                widget,
                panel: side
                    .strip_prefix("p")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(usize::from(side == "right")),
                enabled: visible == "on",
                prefs: Preferences::default(),
                disk: None,
                source: NetworkSource::DEFAULTS[1],
            };
            let mut legacy_expand = false;
            for option in parts {
                let Some((key, value)) = option.split_once('=') else {
                    continue;
                };
                if key == "battery-expand" {
                    legacy_expand = value == "on";
                } else if key == "slot" {
                    saved_slot = Slot::parse(value)
                } else if key == "disk" {
                    e.disk = value.parse().ok()
                } else if key == "source" {
                    if let Some(source) = NetworkSource::parse(value) {
                        e.source = source
                    }
                } else if let Some(f) = Field::ALL.into_iter().find(|f| f.key() == key)
                    && let Some(i) = f.choices().iter().position(|v| v.0 == value)
                {
                    e.prefs.set(f, i)
                }
            }
            e.migrate_battery_click(legacy_expand);
            let previous = entries.last();
            let slot = match saved_slot {
                _ if e.widget.full_height_only() => Slot::Full,
                Some(Slot::Joined)
                    if !previous.is_some_and(|p| p.panel == e.panel && p.slot == Slot::Upper) =>
                {
                    Slot::Lower
                }
                Some(slot) => slot,
                None => e.default_slot(previous),
            };
            e.set_slot(slot);
            entries.push(e);
        }
        if empty_panels || !strips.is_empty() {
            panels = strips;
        }
        for p in &mut panels {
            p.name = names.remove(&p.id);
        }
        entries.retain(|e| panels.iter().any(|p| p.id == e.panel));
        Self::keep_first_separator(&mut entries);
        entries.sort_by_key(|e| e.panel);
        selections.retain(|id, _| {
            entries
                .iter()
                .any(|e| e.id == *id && e.widget == Widget::Batteries)
        });
        Self {
            language,
            entries,
            panels,
            selections,
            known_devices,
        }
    }
    fn keep_first_separator(entries: &mut Vec<Entry>) {
        let mut panels = BTreeSet::new();
        entries.retain(|e| !e.widget.separator() || panels.insert(e.panel));
    }

    pub(crate) fn encode(&self) -> String {
        use std::fmt::Write;
        let mut text = String::from("layout 2\n");
        writeln!(text, "language {}", self.language.key()).unwrap();
        if self.panels.is_empty() {
            text.push_str("panels-empty\n");
        }
        for p in &self.panels {
            if let Some(name) = &p.name {
                writeln!(
                    text,
                    "panel-name {} {}",
                    p.id,
                    serde_json::to_string(name).unwrap()
                )
                .unwrap();
            }
            writeln!(
                text,
                "strip {} {} {} {}",
                p.id,
                if p.right { "right" } else { "left" },
                p.align.key(),
                p.monitors.json()
            )
            .unwrap();
        }
        for e in &self.entries {
            write!(
                text,
                "{} {} {} {}",
                e.id,
                e.widget.key(),
                match e.panel {
                    0 => "left".into(),
                    1 => "right".into(),
                    n => format!("p{n}"),
                },
                if e.enabled { "on" } else { "off" }
            )
            .unwrap();
            write!(text, " slot={}", e.slot.key()).unwrap();
            for f in e.fields() {
                write!(text, " {}={}", f.key(), e.prefs.key(f)).unwrap();
            }
            if e.widget == Widget::Network {
                write!(text, " source={}", e.source.key()).unwrap();
            }
            if let Some(id) = e.disk {
                write!(text, " disk={id}").unwrap();
            }
            text.push('\n');
        }
        if let Some(known) = &self.known_devices {
            writeln!(
                text,
                "known-devices {}",
                serde_json::to_string(known).unwrap()
            )
            .unwrap();
        }
        for (id, ids) in &self.selections {
            writeln!(
                text,
                "selection {id} {}",
                serde_json::to_string(ids).unwrap()
            )
            .unwrap();
        }
        text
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
        fs::write(&temp, self.encode())?;
        fs::rename(temp, path)
    }
    pub fn to_json(&self) -> Value {
        let panels: Vec<_> = self
            .panels
            .iter()
            .map(|p| {
                json!({"id": p.id, "name": p.name, "right": p.right,
                       "alignment": p.align.key(), "monitors": p.monitors.json()})
            })
            .collect();
        let widgets: Vec<_> = self
            .entries
            .iter()
            .map(|e| {
                let options: BTreeMap<_, _> = e
                    .fields()
                    .into_iter()
                    .map(|f| (f.key(), e.prefs.key(f)))
                    .collect();
                let mut widget = json!({"id": e.id, "type": e.widget.key(), "panel": e.panel,
                                        "slot": e.slot.key(), "enabled": e.enabled, "options": options});
                if e.widget == Widget::Network {
                    widget["source"] = e.source.key().into();
                }
                if let Some(disk) = e.disk {
                    widget["disk"] = disk.to_string().into();
                }
                if let Some(selection) = self.selections.get(&e.id) {
                    widget["devices"] = json!(selection);
                }
                widget
            })
            .collect();
        json!({"language": self.language.key(), "panels": panels, "widgets": widgets, "knownDevices": self.known_devices})
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        let language = crate::language::Preference::parse(value["language"].as_str()?)?;
        let mut panel_ids = BTreeSet::new();
        let mut panels = Vec::new();
        for panel in value["panels"].as_array()? {
            let id = i32::try_from(panel["id"].as_u64()?).ok()? as usize;
            if !panel_ids.insert(id) {
                return None;
            }
            panels.push(Panel {
                id,
                name: serde_json::from_value(panel["name"].clone()).ok()?,
                right: panel["right"].as_bool()?,
                align: Align::parse(panel["alignment"].as_str()?)?,
                monitors: Monitors::parse(&panel["monitors"])?,
            });
        }
        let mut widget_ids = BTreeSet::new();
        let mut selections = BTreeMap::new();
        let mut entries = Vec::new();
        for widget in value["widgets"].as_array()? {
            let id = widget["id"].as_u64()?;
            let panel = usize::try_from(widget["panel"].as_u64()?).ok()?;
            if id == 0 || !widget_ids.insert(id) || !panel_ids.contains(&panel) {
                return None;
            }
            let kind = Widget::parse(widget["type"].as_str()?)?;
            let mut entry = Entry {
                id,
                panel,
                widget: kind,
                enabled: widget["enabled"].as_bool()?,
                slot: Slot::Full,
                prefs: Preferences::default(),
                source: NetworkSource::DEFAULTS[1],
                disk: None,
            };
            let mut legacy_expand = false;
            for (key, value) in widget["options"].as_object()? {
                if key == "battery-expand" {
                    legacy_expand = match value.as_str()? {
                        "on" => true,
                        "off" => false,
                        _ => return None,
                    };
                    continue;
                }
                let field = Field::ALL.into_iter().find(|f| f.key() == key)?;
                let value = value.as_str()?;
                let index = field.choices().iter().position(|&(k, _)| k == value)?;
                entry.prefs.set(field, index);
            }
            entry.migrate_battery_click(legacy_expand);
            let slot = Slot::parse(widget["slot"].as_str()?)?;
            if kind.full_height_only() && slot != Slot::Full {
                return None;
            }
            entry.set_slot(slot);
            if kind == Widget::Network {
                entry.source = NetworkSource::parse(widget["source"].as_str()?)?;
            }
            if let Some(disk) = widget.get("disk") {
                entry.disk = Some(disk.as_str()?.parse().ok()?);
            }
            if let Some(devices) = widget.get("devices") {
                if kind != Widget::Batteries {
                    return None;
                }
                selections.insert(id, serde_json::from_value(devices.clone()).ok()?);
            }
            entries.push(entry);
        }
        entries.sort_by_key(|e| e.panel);
        for (index, entry) in entries.iter().enumerate() {
            if entry.slot == Slot::Joined
                && !index.checked_sub(1).is_some_and(|previous| {
                    entries[previous].panel == entry.panel && entries[previous].slot == Slot::Upper
                })
            {
                return None;
            }
        }
        Self::keep_first_separator(&mut entries);
        Some(Self {
            language,
            panels,
            entries,
            selections,
            known_devices: serde_json::from_value(value["knownDevices"].clone()).ok()?,
        })
    }
    pub fn remove(&mut self, index: usize) -> Entry {
        let e = self.entries.remove(index);
        if e.slot == Slot::Upper
            && let Some(lower) = self.entries.get_mut(index)
            && lower.slot == Slot::Joined
        {
            lower.slot = Slot::Lower;
        }
        e
    }

    /// Insert a column before an anchor, or share a column with a specific other widget.
    pub fn place(
        &mut self,
        id: u64,
        panel: usize,
        slot: Slot,
        before: Option<u64>,
        partner: Option<u64>,
    ) -> Option<()> {
        self.panels.iter().find(|p| p.id == panel)?;
        let from = self.entries.iter().position(|e| e.id == id)?;
        if self.entries[from].widget.separator()
            && self.panel_separator(panel).is_some_and(|e| e.id != id)
        {
            return None;
        }
        if slot == Slot::Joined
            || self.entries[from].widget.full_height_only() && slot != Slot::Full
        {
            return None;
        }
        let anchor = partner.or(before);
        if anchor == Some(id) || before.is_some() && partner.is_some() {
            return None;
        }
        if let Some(key) = anchor {
            let i = self
                .entries
                .iter()
                .position(|e| e.id == key && e.panel == panel)?;
            let target = self.entries[i];
            if partner.is_some() {
                let upper_busy = target.slot == Slot::Joined && self.entries[i - 1].id != id;
                let lower_busy = target.slot == Slot::Upper
                    && self
                        .entries
                        .get(i + 1)
                        .is_some_and(|e| e.slot == Slot::Joined && e.id != id);
                if target.widget.full_height_only()
                    || slot == Slot::Full
                    || upper_busy
                    || lower_busy
                {
                    return None;
                }
            }
        }
        let mut moving = self.remove(from);
        moving.panel = panel;
        moving.set_slot(slot);
        let mut at = self
            .entries
            .iter()
            .position(|e| Some(e.id) == anchor)
            .unwrap_or_else(|| self.entries.partition_point(|e| e.panel <= panel));
        if partner.is_some() {
            if slot == Slot::Upper {
                self.entries[at].set_slot(Slot::Joined);
            } else {
                self.entries[at].set_slot(Slot::Upper);
                moving.set_slot(Slot::Joined);
                at += 1;
            }
        } else if self.entries.get(at).is_some_and(|e| e.slot == Slot::Joined) {
            at -= 1
        }
        self.entries.insert(at, moving);
        Some(())
    }
    /// Reorder panels on the edited monitor, retaining other panels in their slots.
    pub fn apply_map_order(&mut self, order: &[i64]) -> Option<u32> {
        let start = order.iter().position(|&id| id == -1)?;
        let mut reordered = Vec::new();
        let mut seen = BTreeSet::new();
        for (index, &id) in order.iter().enumerate() {
            if index == start {
                continue;
            }
            let id = usize::try_from(id).ok()?;
            if !seen.insert(id) {
                return None;
            }
            let mut panel = self.panels.iter().find(|p| p.id == id)?.clone();
            panel.right = index > start;
            reordered.push(panel);
        }
        let targets = self.panels.iter_mut().filter(|p| seen.contains(&p.id));
        for (target, panel) in targets.zip(reordered) {
            *target = panel;
        }
        Some(u32::from(start != 0))
    }
    pub fn initialize_device_history(&mut self, order: &crate::order::Order) -> bool {
        if self.known_devices.is_some() || self.selections.is_empty() {
            return false;
        }
        self.known_devices = Some(order.known_ids());
        true
    }

    pub fn remember_devices(&mut self, mut known: BTreeSet<String>) {
        if let Some(previous) = &self.known_devices {
            for entry in &self.entries {
                if entry.prefs.key(Field::BatteryAutoAdd) == "on"
                    && let Some(ids) = self.selections.get_mut(&entry.id)
                {
                    ids.extend(known.difference(previous).cloned());
                }
            }
            known.extend(previous.iter().cloned());
        }
        self.known_devices = Some(known);
    }

    pub fn set_auto_add(&mut self, at: usize, index: usize, order: &crate::order::Order) {
        self.remember_devices(order.known_ids());
        let entry = &mut self.entries[at];
        self.selections
            .entry(entry.id)
            .or_insert_with(|| order.visible_ids());
        entry.prefs.set(Field::BatteryAutoAdd, index);
    }

    pub fn device_selected(&self, e: &Entry, id: &str, visible: bool) -> bool {
        self.selections.get(&e.id).map_or(visible, |ids| {
            ids.contains(id)
                || (e.prefs.key(Field::BatteryAutoAdd) == "on"
                    && self
                        .known_devices
                        .as_ref()
                        .is_some_and(|known| !known.contains(id)))
        })
    }

    pub fn battery_devices(
        &self,
        e: &Entry,
        devices: &[Device],
        expanded: bool,
        visible: impl Fn(&str) -> bool,
    ) -> Vec<usize> {
        let mut selected: Vec<_> = devices
            .iter()
            .enumerate()
            .filter_map(|(i, d)| {
                let level = d.level?;
                self.device_selected(e, &d.id, visible(&d.id))
                    .then_some((i, level))
            })
            .collect();
        match e.prefs.key(Field::BatterySort) {
            "ascending" => selected.sort_by_key(|&(_, level)| level),
            "descending" => selected.sort_by_key(|&(_, level)| std::cmp::Reverse(level)),
            _ => {}
        }
        if !expanded && let Ok(limit) = e.prefs.key(Field::BatteryLimit).parse() {
            selected.truncate(limit);
        }
        selected.into_iter().map(|(i, _)| i).collect()
    }

    pub fn visible_battery_devices<'a>(
        &self,
        devices: &'a [Device],
        visible: impl Fn(&str) -> bool,
    ) -> Vec<&'a Device> {
        let mut seen = BTreeSet::new();
        self.entries
            .iter()
            .filter(|e| e.enabled && e.widget == Widget::Batteries)
            .flat_map(|e| self.battery_devices(e, devices, false, &visible))
            .filter(|&i| seen.insert(i))
            .map(|i| &devices[i])
            .collect()
    }
    pub fn battery(&self) -> Preferences {
        self.entries
            .iter()
            .find(|e| e.widget == Widget::Batteries)
            .map(|e| e.prefs)
            .unwrap_or_default()
    }
    pub fn weather_interval(&self, provider: &str) -> Option<u64> {
        self.entries
            .iter()
            .filter(|e| e.widget == Widget::Weather && e.enabled && e.prefs.weather().0 == provider)
            .map(|e| e.prefs.weather().1)
            .min()
    }
    pub fn tiles(&self, widths: &[i32], groups: &[Vec<(Tile, i32)>]) -> Vec<Vec<(Tile, i32)>> {
        let mut zones = vec![Vec::new(); self.panels.len()];
        for (i, e) in self.entries.iter().enumerate().filter(|(_, e)| e.enabled) {
            let zone = &mut zones[self.panels.iter().position(|p| p.id == e.panel).unwrap()];
            if e.widget == Widget::Batteries {
                zone.extend_from_slice(&groups[i]);
            } else if let Some(&w) = widths.get(i) {
                zone.push((
                    if e.widget == Widget::Spacer {
                        Tile::Spacer(i)
                    } else if e.widget == Widget::Fold {
                        Tile::Fold(e.id, 0)
                    } else if e.widget == Widget::Divider {
                        Tile::Divider(e.id)
                    } else if e.compact() {
                        Tile::Compact(
                            i,
                            if e.slot == Slot::Joined && !self.entries[i - 1].enabled {
                                Slot::Lower
                            } else {
                                e.slot
                            },
                        )
                    } else {
                        Tile::Widget(i)
                    },
                    w,
                ))
            }
        }
        zones
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fold_can_be_inserted_before_a_saved_column_and_round_trips() {
        let mut settings = Settings::decode(
            "layout 2\nstrip 0 left center \"all\"\n3 network left on slot=upper source=vpn\n2 network left off slot=joined source=ethernet",
        );
        let previous = settings.clone();
        let id = settings.add("fold", None, 0).unwrap();
        assert_eq!(settings.place(id, 0, Slot::Upper, None, Some(3)), None);
        settings.place(id, 0, Slot::Full, Some(3), None).unwrap();
        assert_eq!(settings.entries[1..], previous.entries);
        assert_eq!(Settings::decode(&settings.encode()), settings);
        assert_eq!(Settings::from_json(&settings.to_json()), Some(settings));
    }

    #[test]
    fn separators_are_unique_across_add_move_and_old_layout_import() {
        let mut settings = Settings::decode(
            "layout 2\n1 batteries left on\n2 fold left on\n3 fold left on\n4 weather right on",
        );
        assert_eq!(
            settings.entries.iter().map(|e| e.id).collect::<Vec<_>>(),
            [1, 2, 4]
        );
        let mut backup = settings.to_json();
        let mut duplicate = backup["widgets"][1].clone();
        duplicate["id"] = 3.into();
        backup["widgets"].as_array_mut().unwrap().push(duplicate);
        assert_eq!(Settings::from_json(&backup), Some(settings.clone()));
        settings.entries[1].enabled = false;
        assert_eq!(settings.add("divider", None, 0), None);
        let divider = settings.add("divider", None, 1).unwrap();
        assert_eq!(settings.add("fold", None, 1), None);
        assert_eq!(settings.place(divider, 0, Slot::Full, None, None), None);
        assert_eq!(settings.divider_for(Tile::Widget(2)), Some(divider));
        assert_eq!(settings.divider_for(Tile::Widget(0)), None);
        settings
            .place(divider, 1, Slot::Full, Some(4), None)
            .unwrap();
        assert_eq!(settings.divider_for(Tile::Widget(3)), None);
        assert_eq!(Settings::decode(&settings.encode()), settings);
    }

    #[test]
    fn new_device_policy_preserves_existing_choices_across_toggles_and_reload() {
        let mut settings = Settings::decode(
            "layout 2\n1 batteries right on\n2 batteries right on battery-sort=ascending\nselection 2 [\"mouse\"]",
        );
        let order = |ids: &[&str]| {
            crate::order::Order::from_json(&json!(
                ids.iter()
                    .map(
                        |id| json!({"id": id, "hiddenName": (*id == "hidden").then_some("Hidden")})
                    )
                    .collect::<Vec<_>>()
            ))
            .unwrap()
        };
        let initial = order(&["mouse", "keyboard", "hidden"]);
        assert!(settings.initialize_device_history(&initial));
        let selected = |s: &Settings, group: usize, id: &str| {
            s.device_selected(&s.entries[group], id, initial.is_visible(id))
        };
        assert!(
            settings
                .entries
                .iter()
                .all(|e| e.prefs.key(Field::BatteryAutoAdd) == "on")
        );
        assert!(!selected(&settings, 0, "hidden"));
        assert!(!selected(&settings, 1, "keyboard"));
        assert!(selected(&settings, 1, "mouse"));

        settings.set_auto_add(0, 0, &initial);
        assert!(!selected(&settings, 0, "new"));
        assert!(selected(&settings, 1, "new"));
        let discovered = order(&["mouse", "keyboard", "hidden", "new"]);
        settings.set_auto_add(1, 0, &discovered);
        assert!(selected(&settings, 1, "new"));
        settings.set_auto_add(0, 1, &discovered);
        assert!(!selected(&settings, 0, "new"));
        assert!(selected(&settings, 0, "next"));
        assert!(!selected(&settings, 1, "next"));
        assert!(!selected(&settings, 0, "hidden"));
        settings
            .remember_devices(order(&["mouse", "keyboard", "hidden", "new", "next"]).known_ids());
        settings.selections.get_mut(&1).unwrap().remove("next");
        let restored = Settings::decode(&settings.encode());
        assert!(!selected(&restored, 0, "next"));
        assert!(selected(&restored, 0, "another"));
        assert_eq!(Settings::from_json(&restored.to_json()), Some(settings));
    }

    #[test]
    fn battery_click_migrates_from_the_old_switch_in_layouts_and_backups() {
        for (sort, click, expand, expected) in [
            ("ascending", "none", "on", "expand"),
            ("descending", "bluetooth", "on", "expand"),
            ("ascending", "none", "off", "none"),
            ("manual", "bluetooth", "on", "bluetooth"),
        ] {
            let previous = format!(
                "layout 2\n1 batteries right on battery-expand={expand} battery-sort={sort} battery-click={click}"
            );
            let settings = Settings::decode(&previous);
            let e = settings.entries[0];
            assert_eq!(e.prefs.key(Field::BatteryClick), expected);
            let options: Vec<_> = Field::BatteryClick
                .editor_choices(e)
                .map(|(_, (key, _))| key)
                .collect();
            if e.sorted_battery() {
                assert_eq!(options, ["bluetooth", "expand", "none"]);
            } else {
                assert_eq!(options, ["bluetooth", "none"]);
            }
            assert!(!settings.encode().contains("battery-expand"));
            assert_eq!(Settings::decode(&settings.encode()), settings);
            let mut backup = settings.to_json();
            let opts = &mut backup["widgets"][0]["options"];
            opts["battery-expand"] = expand.into();
            opts["battery-click"] = click.into();
            assert_eq!(Settings::from_json(&backup), Some(settings));
        }
    }

    #[test]
    fn charge_settings_round_trip_alongside_a_previous_layout() {
        let mut settings = Settings::decode(
            "layout 2\n3 batteries right on slot=full battery-display=level battery-two-rows=on battery-click=none\nselection 3 [\"mouse\"]",
        );
        let previous = settings.entries[0];
        assert_eq!(previous.prefs.key(Field::BatterySort), "manual");
        assert!(!previous.editable_fields().any(|f| f == Field::BatterySort));
        assert_eq!(previous.prefs.key(Field::BatteryLimit), "all");
        settings.add(BATTERIES_BY_CHARGE, None, 1).unwrap();
        assert!(
            settings.entries[1]
                .editable_fields()
                .any(|f| f == Field::BatterySort)
        );
        assert_eq!(
            Field::BatterySort
                .editor_choices(settings.entries[1])
                .map(|(i, (key, _))| (i, key))
                .collect::<Vec<_>>(),
            [(1, "ascending"), (2, "descending")]
        );
        let prefs = &mut settings.entries[1].prefs;
        assert_eq!(prefs.key(Field::BatterySort), "ascending");
        assert_eq!(prefs.key(Field::BatteryLimit), "1");
        prefs.set(Field::BatterySort, 2);
        prefs.set(Field::BatteryLimit, 3);
        assert_eq!(settings.entries[0], previous);
        assert_eq!(Settings::decode(&settings.encode()), settings);
        assert_eq!(Settings::from_json(&settings.to_json()), Some(settings));
    }

    #[test]
    fn music_display_options_default_on_and_save_independently() {
        let mut settings = Settings::decode(
            "layout 2\n1 music left on slot=full\n2 music right on slot=lower\n3 spacer right on slot=full",
        );
        assert!(settings.entries[..2].iter().all(|e| {
            e.prefs.key(Field::MusicCover) == "on" && e.prefs.key(Field::MusicText) == "on"
        }));
        settings.entries[0].prefs.set(Field::MusicCover, 0);
        settings.entries[1].prefs.set(Field::MusicText, 0);
        assert_eq!(Settings::decode(&settings.encode()), settings);
        assert!(!settings.encode().lines().last().unwrap().contains("music-"));
    }
    #[test]
    fn spacers_remain_full_height_when_moved_and_reloaded() {
        let mut s = Settings::decode(
            "layout 2\n1 network left on slot=upper\n2 network left on slot=joined",
        );
        let gap = s.add("spacer", None, 0).unwrap();
        let other = s.add("spacer", None, 0).unwrap();
        assert_eq!(s.place(gap, 0, Slot::Upper, None, Some(2)), None);
        assert_eq!(s.place(1, 0, Slot::Lower, None, Some(gap)), None);
        s.place(gap, 0, Slot::Full, Some(2), None).unwrap();
        assert_eq!(
            s.entries.iter().map(|e| e.id).collect::<Vec<_>>(),
            [gap, 1, 2, other]
        );
        assert_eq!(Settings::decode(&s.encode()), s);
        assert_eq!(
            Settings::decode("layout 2\n1 spacer left on slot=lower").entries[0].slot,
            Slot::Full
        );
        s.entries[0].enabled = false;
        assert_eq!(
            s.tiles(&[8, 24, 28, 8], &[])[0],
            [
                (Tile::Compact(1, Slot::Upper), 24),
                (Tile::Compact(2, Slot::Joined), 28),
                (Tile::Spacer(3), 8)
            ]
        );
    }

    #[test]
    fn panel_copy_preserves_layout_and_has_independent_widgets_and_devices() {
        let mut s = Settings::decode(
            "layout 2\npanel left all center\n1 network left off slot=upper source=ethernet\n2 network left on slot=joined source=vpn\n3 batteries left on\n4 batteries right on\n5 batteries left on\nselection 5 [\"phone\"]",
        );
        let original = s.clone();
        let devices = BTreeSet::from(["mouse".to_owned()]);
        s.clone_panel(0, &devices).unwrap();
        assert_eq!(s.panels.iter().map(|p| p.id).collect::<Vec<_>>(), [0, 2, 1]);
        let mut expected = original.panels[0].clone();
        expected.name = Some("Left panel (copy)".into());
        expected.id = 2;
        assert_eq!(s.panels[1], expected);
        for (i, entry) in original.entries.iter().filter(|e| e.panel == 0).enumerate() {
            let copy = Entry {
                id: 6 + i as u64,
                panel: 2,
                ..*entry
            };
            assert_eq!(s.entries[original.entries.len() + i], copy);
        }
        assert_eq!(s.selections[&8], devices);
        assert_eq!(s.selections[&9], s.selections[&5]);
        assert_eq!(Settings::decode(&s.encode()), s);
        s.selections.get_mut(&9).unwrap().clear();
        s.remove_panel(2).unwrap();
        assert_eq!(s, original);
        s.remove_panel(0).unwrap();
        s.remove_panel(1).unwrap();
        assert!(s.panels.is_empty() && s.entries.is_empty() && s.selections.is_empty());
        assert_eq!(Settings::decode(&s.encode()), s);
    }

    #[test]
    fn dropping_the_last_panel_after_start_left_aligns_windows() {
        let mut settings = Settings::decode("layout 2\n1 weather left on\n2 batteries right on");
        settings.panels.push(Panel::new(2, false));
        assert_eq!(settings.apply_map_order(&[-1, 1, 0]), Some(0));
        assert!(settings.panels[0].right && settings.panels[1].right);
        assert!(!settings.panels[2].right);
        assert_eq!(settings.apply_map_order(&[0, -1, 1]), Some(1));
        assert!(!settings.panels[0].right);
        assert_eq!(Settings::decode(&settings.encode()), settings);
        let before = settings.clone();
        assert_eq!(settings.apply_map_order(&[1, -1, 1]), None);
        assert_eq!(before, settings);
    }
    #[test]
    fn language_preference_round_trips_without_changing_the_previous_layout() {
        let legacy = Settings::decode("layout 2\n1 spacer left on slot=full");
        assert_eq!(legacy.language, crate::language::Preference::System);
        for key in ["en", "ru", "auto"] {
            let mut s = legacy.clone();
            s.language = crate::language::Preference::parse(key).unwrap();
            assert_eq!(Settings::decode(&s.encode()), s);
            assert_eq!(s.entries, legacy.entries);
        }
    }

    #[test]
    fn independent_panel_options_survive_reload() {
        let mut s = Settings::decode("layout 2\n1 weather left on");
        assert_eq!(s.panels, Panel::defaults());
        s.panels[0] = Panel {
            name: Some("Погода и сеть".into()),
            id: 0,
            right: false,
            monitors: Monitors::All,
            align: Align::Evenly,
        };
        s.panels[1].align = Align::Between;
        assert_eq!(Settings::decode(&s.encode()), s);
    }
    #[test]
    fn old_panel_scopes_and_custom_display_groups_round_trip() {
        let mut s = Settings::decode(
            "layout 2\npanel left all center\npanel right primary right\n1 weather left on\n2 batteries right on",
        );
        assert!(s.panels[0].monitors.shows("unplugged", false));
        let mut panel = Panel::new(2, false);
        panel.monitors = Monitors::Selected(["monitor-b".to_owned()].into());
        assert!(!panel.monitors.shows("monitor-a", true));
        s.panels.insert(0, panel);
        s.place(1, 2, Slot::Full, None, None).unwrap();
        s.add("network", None, 2).unwrap();
        assert_eq!(Settings::decode(&s.encode()), s);
    }
    #[test]
    fn library_pairs_are_complete_at_creation_and_survive_a_round_trip() {
        let mut s = Settings::decode("layout 2\n");
        for &(component, _) in Field::Component.choices() {
            assert!(s.add(component, None, 0).is_none());
            assert!(s.add(component, Some("unknown"), 1).is_none());
            for (_, (reading, _)) in Entry::library_readings(component) {
                s.add(component, Some(reading), 1).unwrap();
                let restored = Settings::decode(&s.encode());
                let e = restored.entries.last().unwrap();
                assert!(e.panel == 1);
                assert_eq!(
                    (e.prefs.key(Field::Component), e.prefs.key(Field::Reading)),
                    (component, reading)
                );
                assert!(
                    e.editable_fields()
                        .all(|f| !matches!(f, Field::Component | Field::Reading))
                );
            }
        }
        assert_eq!(s.entries.len(), 22);
        for component in ["ram", "vram"] {
            assert!(s.add(component, Some("temperature"), 0).is_none());
            let saved = Settings::decode(&format!(
                "layout 2\n1 hardware left on component={component} reading=temperature"
            ));
            let restored = Settings::decode(&saved.encode());
            assert_eq!(restored.entries[0].prefs.key(Field::Reading), "temperature");
            assert!(restored.entries[0].label().ends_with("Temperature"));
        }
        assert!(s.add("hardware", None, 1).is_none());
        assert!(s.add("weather", Some("temperature"), 0).is_none());
    }

    #[test]
    fn migrate_saved_layout_and_reload_each_selected_reading() {
        let old = "weather left on\nnetwork left on\nprocessors left on\nmemory left on\nbatteries right on\noption interval 15\noption provider yandex\noption network-click taskmgr\noption processor-click taskmgr\noption memory-click taskmgr\noption battery-display level\noption show-temperature on\noption show-load on\noption show-clock off\noption ram-display used-gb\noption vram-display percent\noption network-top ethernet\noption network-bottom vpn";
        let initial = Settings::decode(old);
        let s = Settings::decode(&initial.encode());
        assert_eq!(initial.encode(), s.encode());
        let imported = Settings::from_json(&s.to_json()).unwrap();
        assert_eq!(s.encode(), imported.encode());
        assert_eq!(s.entries.len(), 10);
        assert_eq!(s.entries[0].prefs.weather(), ("yandex", 15));
        assert_eq!(s.entries[1].source.key(), "ethernet");
        assert_eq!(s.entries[2].source.key(), "vpn");
        assert_eq!(s.entries[1].prefs.key(Field::NetworkClick), "taskmgr");
        let hardware: Vec<_> = s
            .entries
            .iter()
            .filter(|e| e.widget == Widget::Hardware)
            .map(|e| (e.prefs.key(Field::Component), e.prefs.key(Field::Reading)))
            .collect();
        assert_eq!(
            hardware,
            [
                ("cpu", "percent"),
                ("gpu", "percent"),
                ("cpu", "temperature"),
                ("gpu", "temperature"),
                ("ram", "current"),
                ("vram", "percent")
            ]
        );
        assert_eq!(s.entries[3].prefs.key(Field::ProcessorClick), "taskmgr");
        assert_eq!(s.entries[7].prefs.key(Field::MemoryClick), "taskmgr");
        assert!(s.entries[9].panel == 1);
        assert_eq!(s.battery().key(Field::BatteryDisplay), "level");
    }
    #[test]
    fn instances_move_and_change_independently_and_empty_zones_survive_reload() {
        let mut s = Settings::decode("layout 2\n");
        assert!(s.entries.is_empty());
        let a = s.add("network", None, 1).unwrap();
        let b = s.add("network", None, 1).unwrap();
        let battery = s.add("batteries", None, 0).unwrap();
        let second = s.add("batteries", None, 1).unwrap();
        assert_eq!(
            s.entries
                .iter()
                .find(|e| e.id == battery)
                .unwrap()
                .prefs
                .key(Field::BatteryClick),
            "bluetooth"
        );
        s.entries
            .iter_mut()
            .find(|e| e.id == second)
            .unwrap()
            .prefs
            .set(Field::BatteryClick, 2);
        s.selections
            .get_mut(&second)
            .unwrap()
            .insert("test device".into());
        assert_eq!(Settings::decode(&s.encode()), s);
        s.entries.pop();
        s.selections.remove(&second);
        s.place(b, 1, Slot::Full, Some(a), None).unwrap();
        s.entries[1].source = NetworkSource::parse("vpn-00000000000000000000000000000001").unwrap();
        s.entries[1].prefs.set(Field::Icon, 0);
        s.entries[1].prefs.set(Field::NetworkRows, 1);
        s.entries[2].enabled = false;
        s.place(battery, 1, Slot::Full, Some(b), None).unwrap();
        let s = Settings::decode(&s.encode());
        assert_eq!(
            s.entries.iter().map(|e| e.id).collect::<Vec<_>>(),
            [battery, b, a]
        );
        assert_eq!(s.entries[2].prefs.key(Field::Icon), "on");
        assert_eq!(
            s.entries[1].source.key(),
            "vpn-00000000000000000000000000000001"
        );
        assert_eq!(
            s.tiles(
                &[0, 85, 40],
                &[
                    vec![(Tile::Device(0, None), 25), (Tile::Device(1, None), 30)],
                    vec![],
                    vec![]
                ]
            ),
            [
                vec![],
                vec![
                    (Tile::Device(0, None), 25),
                    (Tile::Device(1, None), 30),
                    (Tile::Widget(1), 85)
                ]
            ]
        );
    }
    #[test]
    fn visual_slots_survive_splitting_hiding_moving_and_removing_a_partner() {
        let mut s = Settings::decode(
            "layout 2\n1 weather left on weather-rows=two\n2 hardware left on size=small\n3 network left on network-rows=compact\n4 batteries right on",
        );
        assert_eq!(
            s.entries.iter().map(|e| e.slot).collect::<Vec<_>>(),
            [Slot::Full, Slot::Upper, Slot::Joined, Slot::Full]
        );
        s.place(2, 0, Slot::Lower, None, Some(1)).unwrap();
        assert_eq!(
            s.entries.iter().map(|e| e.slot).collect::<Vec<_>>(),
            [Slot::Upper, Slot::Joined, Slot::Lower, Slot::Full]
        );
        s.entries[0].enabled = false;
        assert_eq!(
            s.tiles(&[40, 50, 60, 0], &[vec![], vec![], vec![], vec![]])[0],
            [
                (Tile::Compact(1, Slot::Lower), 50),
                (Tile::Compact(2, Slot::Lower), 60)
            ]
        );
        s = Settings::decode(&s.encode());
        assert_eq!(s.entries[0].prefs.key(Field::WeatherRows), "two");
        assert_eq!(s.place(4, 0, Slot::Upper, None, Some(3)), None);
        s.place(3, 1, Slot::Full, Some(4), None).unwrap();
        assert_eq!(s.entries[2].prefs.key(Field::NetworkRows), "full");
        s.remove(0);
        let restored = Settings::decode(&s.encode());
        assert_eq!(restored.entries[0].slot, Slot::Lower);
        assert!(restored.entries[1].panel == 1);
    }

    #[test]
    fn older_hidden_groups_and_battery_modes_survive_migration() {
        let s = Settings::decode(
            "temperatures left off\nmemory right off\nload right on\noption gpu-display ghz\noption load-click taskmgr\noption battery-display level-below\noption battery-two-rows on\noption provider open-meteo\noption weather-click none",
        );
        let right: Vec<_> = s.entries.iter().filter(|e| e.panel == 1).collect();
        assert!(right[..2].iter().all(|e| !e.enabled));
        assert_eq!(right[4].prefs.key(Field::Reading), "current");
        assert_eq!(right[4].prefs.key(Field::ProcessorClick), "taskmgr");
        let weather = s
            .entries
            .iter()
            .find(|e| e.widget == Widget::Weather)
            .unwrap();
        assert_eq!(weather.prefs.weather(), ("open-meteo", 15));
        assert_eq!(weather.prefs.key(Field::WeatherClick), "none");
        let mut prefs = Settings::decode(&s.encode()).battery();
        assert!(prefs.charge_below() && !prefs.battery_two_rows());
        prefs.set(Field::BatteryDisplay, 2);
        assert!(prefs.battery_two_rows());
    }
}
