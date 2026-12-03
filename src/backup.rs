use crate::{language::pick, order::Order, weather, widgets::Settings};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};
use windows_sys::Win32::Storage::FileSystem::MoveFileW;

const VERSION: u64 = 1;
const CITY_FILE: &str = "weather-city.txt";

pub struct Backup {
    pub settings: Settings,
    pub order: Order,
    city: String,
}

impl Backup {
    pub fn read(path: &Path) -> io::Result<Self> {
        Self::decode(&fs::read_to_string(path)?)
    }

    fn decode(text: &str) -> io::Result<Self> {
        let json: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
        if json["format"] != "TaskbarKit" || json["version"].as_u64() != Some(VERSION) {
            return Err(io::Error::other(pick(
                "Unsupported TaskbarKit settings file.",
                "Формат файла настроек TaskbarKit не поддерживается.",
            )));
        }
        let invalid = || {
            io::Error::other(pick(
                "The settings file contains invalid data.",
                "Файл настроек содержит некорректные данные.",
            ))
        };
        let city = json["weatherCity"].as_str().ok_or_else(invalid)?;
        if weather::parse_city(city) != Some(city) {
            return Err(invalid());
        }
        Ok(Self {
            settings: Settings::from_json(&json["layout"]).ok_or_else(invalid)?,
            order: Order::from_json(&json["deviceOrder"]).ok_or_else(invalid)?,
            city: city.to_owned(),
        })
    }

    pub fn install(&self) -> io::Result<()> {
        let dir = profile_dir()?;
        fs::create_dir_all(&dir)?;
        replace_files(
            &dir,
            [
                ("widgets.txt", self.settings.encode()),
                ("order.txt", self.order.encode()),
                (CITY_FILE, format!("{}\n", self.city)),
            ],
        )
    }
}

fn profile_dir() -> io::Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?)
            .join("TaskbarKit"),
    )
}

fn document(settings: &Settings, order: &Order, city: &str) -> Value {
    json!({
        "format": "TaskbarKit",
        "version": VERSION,
        "layout": settings.to_json(),
        "deviceOrder": order.to_json(),
        "weatherCity": city,
    })
}

pub fn export(path: &Path, settings: &Settings, order: &Order) -> io::Result<PathBuf> {
    let city_path = profile_dir()?.join(CITY_FILE);
    let city = match fs::read_to_string(city_path) {
        Ok(raw) => weather::parse_city(&raw)
            .unwrap_or(weather::DEFAULT_CITY)
            .to_owned(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => weather::DEFAULT_CITY.into(),
        Err(e) => return Err(e),
    };
    write_export(path, &document(settings, order, &city))
}

fn write_export(path: &Path, document: &Value) -> io::Result<PathBuf> {
    let stem = path
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or(io::ErrorKind::InvalidInput)?;
    let dir = fs::canonicalize(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    let mut json = serde_json::to_string_pretty(document)?;
    json.push('\n');
    let staged = StagedFile::write(&dir, json.as_bytes())?;
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let source = wide(&staged.0);
    for index in 1..=u32::MAX {
        let name = if index == 1 {
            format!("{stem}.json")
        } else {
            format!("{stem}-{index}.json")
        };
        let target = wide(&dir.join(&name));
        // MoveFileW publishes the complete file without replacing an earlier export.
        if unsafe { MoveFileW(source.as_ptr(), target.as_ptr()) } != 0 {
            return Ok(path.with_file_name(name));
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::AlreadyExists {
            return Err(error);
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

struct StagedFile(PathBuf);

impl StagedFile {
    fn write(dir: &Path, data: &[u8]) -> io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        loop {
            let index = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = dir.join(format!(".taskbarkit-{}-{index}.tmp", std::process::id()));
            let mut file = match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => file,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            };
            let staged = Self(path);
            let result = file.write_all(data).and_then(|_| file.sync_all());
            drop(file);
            result?;
            return Ok(staged);
        }
    }

    fn replace(&self, path: &Path) -> io::Result<()> {
        fs::rename(&self.0, path)
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn replace_files<const N: usize>(dir: &Path, files: [(&str, String); N]) -> io::Result<()> {
    // Prepare all replacements and rollback copies before touching the live profile.
    let mut prepared = Vec::new();
    for (name, contents) in files {
        let path = dir.join(name);
        let old = match fs::read(&path) {
            Ok(data) => Some(StagedFile::write(dir, &data)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        prepared.push((path, StagedFile::write(dir, contents.as_bytes())?, old));
    }
    for (index, (path, new, _)) in prepared.iter().enumerate() {
        if let Err(error) = new.replace(path) {
            let mut rollback_error = None;
            for (path, _, old) in prepared[..index].iter().rev() {
                let result = match old {
                    Some(old) => old.replace(path),
                    None => fs::remove_file(path),
                };
                if let Err(e) = result {
                    rollback_error = Some(e);
                }
            }
            return Err(match rollback_error {
                Some(e) => io::Error::other(format!(
                    "{error}\n{} {e}",
                    pick(
                        "Could not restore the previous settings.",
                        "Не удалось восстановить предыдущие настройки.",
                    )
                )),
                None => error,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

    #[test]
    fn backup_round_trips_layout_device_order_and_city() {
        let mut settings = Settings::default();
        settings.language = crate::language::Preference::Russian;
        settings.panels[0].name = Some("Рабочий экран".into());
        let order = Order::from_json(&json!([
            {"id": "bt:01", "hiddenName": "Мышь"},
            {"id": "bt:02", "hiddenName": null}
        ]))
        .unwrap();
        let mut json = document(&settings, &order, "Стамбул");
        let backup = Backup::decode(&format!("\u{feff}{json}")).unwrap();
        assert_eq!(backup.settings.encode(), settings.encode());
        assert_eq!(backup.order.encode(), "!Мышь\tbt:01\nbt:02");
        assert_eq!(backup.city, "Стамбул");

        json["layout"]["widgets"][0]["panel"] = 10.into();
        assert!(Backup::decode(&json.to_string()).is_err());
        json["version"] = 2.into();
        assert!(Backup::decode(&json.to_string()).is_err());
    }

    #[test]
    fn dated_exports_can_be_imported_and_keep_earlier_copies() {
        let dir =
            std::env::temp_dir().join(format!("taskbarkit-export-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let requested = dir.join("TaskbarKit-2026-12-03.json");
        let settings = Settings::default();
        let order = Order::default();
        let first = write_export(&requested, &document(&settings, &order, "Тамбов")).unwrap();
        let second = write_export(&requested, &document(&settings, &order, "Стамбул")).unwrap();
        assert_eq!(first, requested);
        assert_eq!(second, dir.join("TaskbarKit-2026-12-03-2.json"));
        let first_backup = Backup::read(&first).unwrap();
        assert_eq!(first_backup.city, "Тамбов");
        assert_eq!(first_backup.settings.encode(), settings.encode());
        assert_eq!(Backup::read(&second).unwrap().city, "Стамбул");
        fs::remove_file(first).unwrap();
        fs::remove_file(second).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn failed_replacement_restores_old_profile_and_can_be_retried() {
        let dir =
            std::env::temp_dir().join(format!("taskbarkit-backup-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let widgets = dir.join("widgets.txt");
        let order = dir.join("order.txt");
        fs::write(&widgets, "old layout").unwrap();
        fs::write(&order, "old order").unwrap();
        // Reading the old order is allowed, but Windows refuses to replace the open file.
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&order)
            .unwrap();
        let files = || {
            [
                ("widgets.txt", "new layout".into()),
                ("order.txt", "new order".into()),
            ]
        };
        assert!(replace_files(&dir, files()).is_err());
        assert_eq!(fs::read_to_string(&widgets).unwrap(), "old layout");
        assert_eq!(fs::read_to_string(&order).unwrap(), "old order");
        drop(lock);
        replace_files(&dir, files()).unwrap();
        assert_eq!(fs::read_to_string(&widgets).unwrap(), "new layout");
        assert_eq!(fs::read_to_string(&order).unwrap(), "new order");
        fs::remove_file(widgets).unwrap();
        fs::remove_file(order).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
