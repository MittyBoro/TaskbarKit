use super::{Field, NetworkSource, Preferences, ROW_KEYS};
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
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Entry {
    pub widget: Widget,
    pub right: bool,
    pub enabled: bool,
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
    pub(super) fn decode(text: &str) -> Self {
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
}
