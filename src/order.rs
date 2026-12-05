use crate::devices::Device;
use serde_json::{Value, json};
use std::{fs, io, path::PathBuf};

#[derive(Clone, Default)]
pub struct Order {
    entries: Vec<Entry>,
    dirty: bool,
}

pub struct DeviceOption {
    pub id: String,
    pub name: String,
    pub visible: bool,
}

#[derive(Clone)]
struct Entry {
    id: String,
    hidden_name: Option<String>,
}

impl Order {
    fn path(app: &str) -> io::Result<PathBuf> {
        std::env::var_os("LOCALAPPDATA")
            .map(|p| PathBuf::from(p).join(app).join("order.txt"))
            .ok_or_else(|| {
                io::Error::other(crate::language::pick(
                    "LOCALAPPDATA unavailable",
                    "Переменная LOCALAPPDATA недоступна",
                ))
            })
    }

    pub fn load() -> Self {
        let current = Self::path("TaskbarKit").and_then(fs::read_to_string);
        match current {
            Ok(contents) => Self::decode(&contents),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let legacy = Self::path("WirelessChargeStatus").and_then(fs::read_to_string);
                if let Ok(contents) = legacy {
                    let mut order = Self::decode(&contents);
                    order.dirty = true;
                    order
                } else {
                    Self::default()
                }
            }
            Err(_) => Self::default(),
        }
    }

    fn decode(contents: &str) -> Self {
        // Visible entries keep the original file format: one stable ID per line.
        let entries = contents
            .lines()
            .filter(|line| !line.is_empty())
            .map(
                |line| match line.strip_prefix('!').and_then(|s| s.split_once('\t')) {
                    Some((name, id)) => Entry {
                        id: id.into(),
                        hidden_name: Some(name.into()),
                    },
                    None => Entry {
                        id: line.into(),
                        hidden_name: None,
                    },
                },
            )
            .collect();
        Self {
            entries,
            dirty: false,
        }
    }

    pub(crate) fn encode(&self) -> String {
        self.entries
            .iter()
            .map(|e| match &e.hidden_name {
                Some(name) => format!("!{}\t{}", name.replace(['\t', '\n', '\r'], " "), e.id),
                None => e.id.clone(),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn to_json(&self) -> Value {
        let entries: Vec<_> = self
            .entries
            .iter()
            .map(|entry| {
                let name = entry
                    .hidden_name
                    .as_ref()
                    .map(|name| name.replace(['\t', '\n', '\r'], " "));
                json!({"id": entry.id, "hiddenName": name})
            })
            .collect();
        entries.into()
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        let mut entries = Vec::new();
        for item in value.as_array()? {
            let id = item["id"].as_str()?;
            if id.is_empty()
                || id.contains(['\n', '\r'])
                || id.starts_with('!') && id.contains('\t')
            {
                return None;
            }
            let hidden_name: Option<String> =
                serde_json::from_value(item["hiddenName"].clone()).ok()?;
            if hidden_name
                .as_ref()
                .is_some_and(|name| name.contains(['\t', '\n', '\r']))
            {
                return None;
            }
            entries.push(Entry {
                id: id.into(),
                hidden_name,
            });
        }
        Some(Self {
            entries,
            dirty: false,
        })
    }

    pub fn device_options(&self, connected: &[Device]) -> Vec<DeviceOption> {
        self.entries
            .iter()
            .filter_map(|entry| {
                let name = connected
                    .iter()
                    .find(|d| d.id == entry.id)
                    .map(|d| &d.name)
                    .or(entry.hidden_name.as_ref())?;
                Some(DeviceOption {
                    id: entry.id.clone(),
                    name: name.clone(),
                    visible: entry.hidden_name.is_none(),
                })
            })
            .collect()
    }

    pub fn visible_ids(&self) -> std::collections::BTreeSet<String> {
        self.entries
            .iter()
            .filter(|e| e.hidden_name.is_none())
            .map(|e| e.id.clone())
            .collect()
    }

    pub fn known_ids(&self) -> std::collections::BTreeSet<String> {
        self.entries.iter().map(|e| e.id.clone()).collect()
    }

    pub fn is_visible(&self, id: &str) -> bool {
        !self
            .entries
            .iter()
            .any(|e| e.id == id && e.hidden_name.is_some())
    }

    pub fn set_hidden(&mut self, id: &str, name: Option<&str>) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.hidden_name = name.map(str::to_owned);
            self.dirty = true;
        }
    }

    pub fn apply(&mut self, devices: &mut [Device]) {
        for d in devices.iter() {
            if !self.entries.iter().any(|e| e.id == d.id) {
                self.entries.push(Entry {
                    id: d.id.clone(),
                    hidden_name: None,
                });
                self.dirty = true;
            }
        }
        devices.sort_by_key(|d| self.entries.iter().position(|e| e.id == d.id));
    }

    pub fn move_to(&mut self, source: &str, target: &str) {
        let index = |key| self.entries.iter().position(|e| e.id == key);
        if let (Some(from), Some(to)) = (index(source), index(target))
            && from != to
        {
            let item = self.entries.remove(from);
            self.entries.insert(to, item);
            self.dirty = true;
        }
    }

    pub fn save(&mut self) -> io::Result<()> {
        if self.dirty {
            let path = Self::path("TaskbarKit")?;
            fs::create_dir_all(path.parent().unwrap())?;
            let tmp = path.with_extension("tmp");
            fs::write(&tmp, self.encode())?;
            fs::rename(tmp, path)?;
            self.dirty = false;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::Source;
    fn scan(order: &mut Order, ids: &[&str]) -> Vec<String> {
        let mut devices: Vec<_> = ids
            .iter()
            .map(|id| Device {
                id: (*id).into(),
                name: "same name".into(),
                source: Source::Bluetooth,
                level: None,
                glyph: None,
                symbol: None,
            })
            .collect();
        order.apply(&mut devices);
        devices
            .into_iter()
            .filter(|d| order.is_visible(&d.id))
            .map(|d| d.id)
            .collect()
    }
    #[test]
    fn hiding_survives_rescans_and_restart_and_restore_keeps_position() {
        let mut order = Order::decode("b\na");
        order.set_hidden("b", Some("Мышь & клавиатура"));
        assert_eq!(scan(&mut order, &["c", "a", "b"]), ["a", "c"]);
        let mut reloaded = Order::decode(&order.encode());
        let options = reloaded.device_options(&[]);
        assert_eq!(options.len(), 1);
        assert_eq!(options[0].id, "b");
        assert_eq!(options[0].name, "Мышь & клавиатура");
        assert!(!options[0].visible);
        assert_eq!(scan(&mut reloaded, &["b"]), Vec::<String>::new());
        reloaded.set_hidden("b", None);
        assert_eq!(scan(&mut reloaded, &["c", "b", "a"]), ["b", "a", "c"]);
    }

    #[test]
    fn new_devices_append_and_known_devices_retain_custom_positions() {
        let mut order = Order::default();
        assert_eq!(scan(&mut order, &["b", "c"]), ["b", "c"]);
        assert_eq!(scan(&mut order, &["a", "c", "b"]), ["b", "c", "a"]);
        order.move_to("a", "b");
        assert_eq!(scan(&mut order, &["c", "a"]), ["a", "c"]);
        order.move_to("a", "c");
        assert_eq!(
            scan(&mut order, &["d", "c", "b", "a"]),
            ["b", "c", "a", "d"]
        );
    }
}
