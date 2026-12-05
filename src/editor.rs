use crate::{
    backup::{self, Backup},
    hardware,
    paint::Preview,
    startup,
    widgets::{Entry, Field, Settings, Slot, Widget},
};
use crate::{
    network,
    order::{DeviceOption, Order},
};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, BufWriter, Write},
    path::Path,
    process::{Child, Command, Stdio},
    ptr::{null, null_mut},
    sync::atomic::{AtomicU32, Ordering},
    sync::mpsc::{self, Sender},
    thread,
};
use windows_sys::{
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
    core::w,
};

pub const RELOAD_SETTINGS: u32 = WM_APP + 4;
static EDITOR_PID: AtomicU32 = AtomicU32::new(0);

fn report(message: &str) {
    let text: Vec<_> = message.encode_utf16().chain(Some(0)).collect();
    unsafe {
        MessageBoxW(null_mut(), text.as_ptr(), w!("TaskbarKit"), MB_ICONERROR);
    }
}

unsafe extern "system" fn activate(hwnd: HWND, pid: LPARAM) -> i32 {
    unsafe {
        let mut actual = 0;
        GetWindowThreadProcessId(hwnd, &mut actual);
        if actual == pid as u32 && IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null()
        {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd);
            return 0;
        }
        1
    }
}

// Only the tray process launches the editor. Its inherited pipes disappear when either end exits.
pub enum DeviceEdit {
    Move(String, String),
    SetVisible(String, bool),
}

pub struct DeviceRequest {
    pub entries: Vec<Entry>,
    pub edit: Option<DeviceEdit>,
    pub reply: Sender<(
        Vec<DeviceOption>,
        hardware::Storage,
        Preview,
        Option<String>,
    )>,
}

pub enum Request {
    Preview(DeviceRequest),
    ExportOrder(Sender<Order>),
    Import(Box<Backup>, Sender<io::Result<()>>),
}

pub fn open(requests: Sender<Request>) {
    let pid = EDITOR_PID.load(Ordering::Acquire);
    if pid != 0 {
        unsafe {
            EnumWindows(Some(activate), pid as LPARAM);
        }
        return;
    }
    let child = (|| {
        let exe = std::env::current_exe()?
            .with_file_name("Editor")
            .join("TaskbarKit.Editor.exe");
        Command::new(&exe)
            .env("TASKBARKIT_LANGUAGE", crate::language::pick("en", "ru"))
            .current_dir(exe.parent().unwrap())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
    })();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => {
            report(&format!(
                "{}\n{e}",
                crate::language::pick(
                    "Could not open the editor. Check the Editor folder next to TaskbarKit.exe.",
                    "Не удалось открыть редактор. Проверьте папку Editor рядом с TaskbarKit.exe."
                )
            ));
            return;
        }
    };
    EDITOR_PID.store(child.id(), Ordering::Release);
    unsafe {
        AllowSetForegroundWindow(child.id());
    }
    thread::spawn(move || {
        let session = match communicate(&mut child, requests) {
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
            result => result,
        };
        if session.is_err() {
            let _ = child.kill();
        }
        let status = child.wait();
        EDITOR_PID.store(0, Ordering::Release);
        if let Err(e) = session {
            report(&format!(
                "{}: {e}",
                crate::language::pick("Editor communication error", "Ошибка связи с редактором")
            ));
        } else if let Ok(status) = status
            && !status.success()
        {
            report(&format!(
                "{} ({status}).",
                crate::language::pick(
                    "The editor exited with an error",
                    "Редактор завершился с ошибкой"
                )
            ));
        }
    });
}

fn card(
    settings: &Settings,
    entry: Entry,
    devices: &[DeviceOption],
    storage: &hardware::Storage,
    sources: &[(network::Source, String)],
    preview: Value,
) -> Value {
    let widget = entry.widget;
    let mut fields: Vec<_> = entry
        .editable_fields()
        .map(|field| {
            let selected = field.editor_choices(entry).position(|(index, _)| index == entry.prefs.index(field)).unwrap();
            let choices: Vec<_> = field.editor_choices(entry)
                .map(|(_, (key, label))| json!({"key":key,"label":crate::language::label(label)}))
                .collect();
            json!({"key":field.key(),"label":field.label(),"selected":selected,
                "hidden":field==Field::BatteryTwoRows && entry.prefs.charge_below(),
                "toggle":matches!(field, Field::Icon|Field::BatteryTwoRows|Field::BatteryAutoAdd|Field::MusicCover|Field::MusicText),"choices":choices})
        })
        .collect();
    let mut label = entry.label();
    if widget == Widget::Network {
        let selected = sources
            .iter()
            .position(|(source, _)| *source == entry.source)
            .unwrap_or(0);
        label = format!(
            "{} · {}",
            crate::language::pick("Network", "Сеть"),
            sources[selected].1
        );
        let choices: Vec<_> = sources
            .iter()
            .map(|(s, label)| json!({"key":s.key(),"label":label}))
            .collect();
        fields.insert(
            0,
            json!({"key":"source","label":crate::language::pick("Connection", "Подключение"),"selected":selected,"choices":choices}),
        );
    }
    if widget == Widget::Hardware && matches!(entry.prefs.key(Field::Component), "ssd" | "hdd") {
        let mut disks = vec![
            json!({"key":"auto","label":crate::language::pick("First available drive", "Первый доступный диск")}),
        ];
        for disk in storage
            .disks
            .iter()
            .filter(|d| d.kind == entry.prefs.key(Field::Component))
        {
            disks.push(json!({"key":disk.id.to_string(),"label":disk.name}));
        }
        let selected = entry.disk.map_or(0, |id| {
            let key = id.to_string();
            disks
                .iter()
                .position(|d| d["key"] == key)
                .unwrap_or_else(|| {
                    disks.push(json!({"key":key,"label":crate::language::pick("Drive unavailable", "Диск недоступен")}));
                    disks.len() - 1
                })
        });
        fields.insert(
            0,
            json!({"key":"disk","label":crate::language::pick("Drive", "Накопитель"),"selected":selected,"choices":disks}),
        );
    }
    let glyph = match widget {
        Widget::Network => entry.source.glyph(),
        Widget::Hardware => match entry.prefs.key(Field::Component) {
            "ssd" | "hdd" => hardware::DRIVE_GLYPH,
            _ if entry.prefs.key(Field::Reading) == "temperature" => "\u{e9ca}",
            _ => "\u{e9d2}",
        },
        _ => widget.glyph(),
    };
    json!({"slot":entry.slot.key(),"battery":widget==Widget::Batteries,"sortedBattery":entry.sorted_battery(),"spacer":widget==Widget::Spacer,"separator":widget.separator(),"fullHeightOnly":widget.full_height_only(),"preview":preview,
           "key":entry.id.to_string(),"label":label,"glyph":glyph,
            "panel":entry.panel,"enabled":entry.enabled,"fields":fields,
            "devices":(widget==Widget::Batteries).then(||devices.iter().map(|d|json!({"id":d.id,"name":d.name,"visible":settings.device_selected(&entry, &d.id, d.visible)})).collect::<Vec<_>>())})
}

fn snapshot(
    s: &Settings,
    devices: &[DeviceOption],
    storage: &hardware::Storage,
    preview: &Preview,
    error: Option<String>,
    message: Option<&str>,
) -> Value {
    let selected: Vec<_> = s
        .entries
        .iter()
        .filter(|e| e.widget == Widget::Network)
        .map(|e| e.source)
        .collect();
    let sources = network::choices(&selected);
    let cards: Vec<_> = s
        .entries
        .iter()
        .zip(preview.images(s))
        .map(|(entry, image)| card(s, *entry, devices, storage, &sources, image))
        .collect();
    let mut library = Vec::new();
    for widget in Widget::ALL {
        if widget == Widget::Hardware {
            for &(key, label) in Field::Component.choices() {
                for (_, (reading, caption)) in Entry::library_readings(key) {
                    library.push(json!({"key":key, "label":crate::language::label(label), "reading":{"key":reading,"label":crate::language::label(caption)}}));
                }
            }
        } else if widget == Widget::Batteries {
            for (key, label) in [
                (widget.key(), widget.label()),
                (
                    crate::widgets::BATTERIES_BY_CHARGE,
                    crate::language::label("Устройства по заряду"),
                ),
            ] {
                library.push(json!({"key":key, "label":label, "group":crate::language::pick("Batteries", "Заряд")}));
            }
        } else {
            library.push(json!({"key":widget.key(),"label":widget.label()}));
        }
    }
    let startup = startup::enabled();
    let error = error.or_else(|| startup.as_ref().err().map(|e| e.to_string()));
    let monitors: Vec<_> = crate::taskbar::screens()
        .into_iter()
        .enumerate()
        .map(|(i, m)| {
            let (key, label) = m.identity();
            json!({"key":key,"label":if i==0 {format!("{label} · {}", crate::language::pick("primary","основной"))} else {label}})
        })
        .collect();
    json!({"language":s.language.key(),"locale":crate::language::pick("en","ru"),"monitors":monitors,"start":crate::taskbar::start_alignment().ok(),"panels":s.panels.iter().map(|p|json!({"id":p.id,"name":p.name,"right":p.right,"scope":p.monitors.json().as_str().unwrap_or("selected"),"screens":match &p.monitors {crate::widgets::Monitors::Selected(ids)=>ids.iter().cloned().collect::<Vec<_>>(),_=>vec![]},"align":p.align.key()})).collect::<Vec<_>>(),"cards":cards,"library":library,"startup":startup.ok(),"error":error,"message":message})
}

fn panel_id(cmd: &Value) -> io::Result<usize> {
    cmd["panel"]
        .as_u64()
        .and_then(|v| usize::try_from(v).ok())
        .ok_or_else(|| {
            io::Error::other(crate::language::pick(
                "No panel selected",
                "Не выбрана панель",
            ))
        })
}

fn change(s: &mut Settings, cmd: &Value) -> io::Result<()> {
    let bad = || {
        io::Error::other(crate::language::pick(
            "Invalid editor command",
            "Некорректная команда редактора",
        ))
    };
    let key = cmd["key"].as_str().unwrap_or_default();
    let id = || key.parse::<u64>().map_err(|_| bad());
    let flag = || cmd["enabled"].as_bool().ok_or_else(bad);
    match cmd["op"].as_str() {
        Some("map-order") => {
            let order: Vec<i64> =
                serde_json::from_value(cmd["order"].clone()).map_err(|_| bad())?;
            let old = crate::taskbar::start_alignment()?;
            let align = s.apply_map_order(&order).ok_or_else(bad)?;
            if old != align {
                crate::taskbar::set_start_alignment(align)?;
                if let Err(e) = s.save() {
                    crate::taskbar::set_start_alignment(old)?;
                    return Err(e);
                }
                notify_reload();
                return Ok(());
            }
        }
        Some("panel-add") => {
            let id = s
                .panels
                .iter()
                .map(|p| p.id)
                .max()
                .unwrap_or(1)
                .checked_add(1)
                .ok_or_else(bad)?;
            s.panels.push(crate::widgets::Panel::new(id, true));
        }
        Some("panel-clone") => {
            let order = crate::order::Order::load();
            s.remember_devices(order.known_ids());
            s.clone_panel(panel_id(cmd)?, &order.visible_ids())
                .ok_or_else(bad)?;
        }
        Some("panel-remove") => s.remove_panel(panel_id(cmd)?).ok_or_else(bad)?,
        Some("panel") => {
            let p = s
                .panels
                .iter_mut()
                .find(|p| Some(p.id as u64) == cmd["panel"].as_u64())
                .ok_or_else(bad)?;
            match key {
                "name" => {
                    let name = cmd["value"].as_str().ok_or_else(bad)?.trim();
                    if name.is_empty() || name.chars().any(char::is_control) {
                        return Err(bad());
                    }
                    p.name = Some(name.to_owned());
                }
                "screens" => {
                    p.monitors = crate::widgets::Monitors::parse(
                        &serde_json::from_str(cmd["value"].as_str().ok_or_else(bad)?)
                            .map_err(|_| bad())?,
                    )
                    .ok_or_else(bad)?
                }
                "align" => {
                    p.align = cmd["value"]
                        .as_str()
                        .and_then(crate::widgets::Align::parse)
                        .ok_or_else(bad)?
                }
                _ => return Err(bad()),
            }
        }
        Some("language") => {
            s.language = cmd["value"]
                .as_str()
                .and_then(crate::language::Preference::parse)
                .ok_or_else(bad)?
        }
        Some("refresh") => return Ok(()),
        Some("startup") => return startup::set(flag()?),
        Some("sensor") => {
            return hardware::start_sensors(true, false);
        }
        Some("show-device") => {
            let group = cmd["target"]
                .as_str()
                .and_then(|v| v.parse().ok())
                .ok_or_else(bad)?;
            let mut known = crate::order::Order::load().known_ids();
            known.insert(key.into());
            s.remember_devices(known);
            let ids = s.selections.get_mut(&group).ok_or_else(bad)?;
            if flag()? {
                ids.insert(key.into());
            } else {
                ids.remove(key);
            }
        }
        Some("add") => {
            let batteries = matches!(key, "batteries" | crate::widgets::BATTERIES_BY_CHARGE);
            let order = batteries.then(crate::order::Order::load);
            if let Some(order) = &order {
                s.remember_devices(order.known_ids());
            }
            let id = s
                .add(key, cmd["value"].as_str(), panel_id(cmd)?)
                .ok_or_else(bad)?;
            if key == crate::widgets::BATTERIES_BY_CHARGE
                && let Some(ids) = s.selections.get_mut(&id)
            {
                *ids = order.unwrap().visible_ids();
            }
        }
        Some("remove" | "toggle" | "option" | "move") => {
            let id = id()?;
            let at = s.entries.iter().position(|e| e.id == id).ok_or_else(bad)?;
            match cmd["op"].as_str() {
                Some("remove") => {
                    s.remove(at);
                    s.selections.remove(&id);
                }
                Some("toggle") => s.entries[at].enabled = flag()?,
                Some("move") => {
                    let panel = panel_id(cmd)?;
                    let anchor = |name: &str| {
                        cmd[name]
                            .as_str()
                            .map(|key| key.parse::<u64>().map_err(|_| bad()))
                            .transpose()
                    };
                    let slot = cmd["slot"].as_str().and_then(Slot::parse).ok_or_else(bad)?;
                    s.place(id, panel, slot, anchor("before")?, anchor("target")?)
                        .ok_or_else(bad)?;
                }
                _ => {
                    let e = &mut s.entries[at];
                    let field = cmd["target"].as_str().ok_or_else(bad)?;
                    let value = cmd["value"].as_str().ok_or_else(bad)?;
                    if field == "source" && e.widget == Widget::Network {
                        e.source = network::Source::parse(value).ok_or_else(bad)?;
                    } else if field == "disk"
                        && e.widget == Widget::Hardware
                        && matches!(e.prefs.key(Field::Component), "ssd" | "hdd")
                    {
                        e.disk = if value == "auto" {
                            None
                        } else {
                            Some(value.parse().map_err(|_| bad())?)
                        };
                    } else {
                        let f = e
                            .editable_fields()
                            .find(|f| f.key() == field)
                            .ok_or_else(bad)?;
                        let (index, _) = f
                            .editor_choices(*e)
                            .find(|(_, (key, _))| *key == value)
                            .ok_or_else(bad)?;
                        if f == Field::BatteryAutoAdd {
                            s.set_auto_add(at, index, &crate::order::Order::load());
                        } else {
                            e.prefs.set(f, index);
                        }
                    }
                }
            }
        }
        _ => return Err(bad()),
    }
    s.save()?;
    if cmd["op"] == "language" {
        s.language.activate();
    }
    notify_reload();
    Ok(())
}
fn notify_reload() {
    unsafe {
        let hwnd = FindWindowW(w!("TaskbarKit.TaskbarStrip"), null());
        if !hwnd.is_null() {
            PostMessageW(hwnd, RELOAD_SETTINGS, 0, 0);
        }
    }
}

fn transfer(
    requests: &Sender<Request>,
    settings: &mut Settings,
    cmd: &Value,
    importing: bool,
) -> io::Result<String> {
    use crate::language::pick;
    let path = cmd["value"]
        .as_str()
        .map(Path::new)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| {
            io::Error::other(pick(
                "No settings file selected.",
                "Не выбран файл настроек.",
            ))
        })?;
    let result = if importing {
        (|| {
            let backup = Backup::read(path)?;
            let next = backup.settings.clone();
            let (reply, result) = mpsc::channel();
            requests
                .send(Request::Import(Box::new(backup), reply))
                .map_err(io::Error::other)?;
            result.recv().map_err(io::Error::other)??;
            *settings = next;
            Ok(pick("Settings imported.", "Настройки импортированы.").into())
        })()
    } else {
        (|| {
            let (reply, result) = mpsc::channel();
            requests
                .send(Request::ExportOrder(reply))
                .map_err(io::Error::other)?;
            let order = result.recv().map_err(io::Error::other)?;
            let saved = backup::export(path, settings, &order)?;
            Ok(format!(
                "{}\n{}",
                pick("Settings exported.", "Настройки экспортированы."),
                saved.display()
            ))
        })()
    };
    result.map_err(|error: io::Error| {
        let title = if importing {
            pick(
                "Could not import settings.",
                "Не удалось импортировать настройки.",
            )
        } else {
            pick(
                "Could not export settings.",
                "Не удалось экспортировать настройки.",
            )
        };
        io::Error::other(format!("{title} {error}"))
    })
}

fn communicate(child: &mut Child, requests: Sender<Request>) -> io::Result<()> {
    let mut output = BufWriter::new(child.stdin.take().unwrap());
    let mut state = Settings::load();
    let send = |out: &mut BufWriter<std::process::ChildStdin>,
                state: &Settings,
                edit,
                error: Option<String>,
                message: Option<&str>| {
        let (reply, result) = mpsc::channel();
        requests
            .send(Request::Preview(DeviceRequest {
                entries: state.entries.clone(),
                edit,
                reply,
            }))
            .map_err(io::Error::other)?;
        let (devices, storage, preview, order_error) = result.recv().map_err(io::Error::other)?;
        serde_json::to_writer(
            &mut *out,
            &snapshot(
                state,
                &devices,
                &storage,
                &preview,
                error.or(order_error),
                message,
            ),
        )?;
        out.write_all(b"\n")?;
        out.flush()
    };
    send(&mut output, &state, None, None, None)?;
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let mut next = state.clone();
        let mut edit = None;
        let mut message = None;
        let result = serde_json::from_str::<Value>(&line?)
            .map_err(io::Error::other)
            .and_then(|cmd| {
                let key = |field: &str| {
                    cmd[field].as_str().map(str::to_owned).ok_or_else(|| {
                        io::Error::other(crate::language::pick(
                            "No device specified",
                            "Не указано устройство",
                        ))
                    })
                };
                edit = match cmd["op"].as_str() {
                    Some("import-settings" | "export-settings") => {
                        message = Some(transfer(
                            &requests,
                            &mut next,
                            &cmd,
                            cmd["op"] == "import-settings",
                        )?);
                        return Ok(());
                    }
                    Some("move-device") => Some(DeviceEdit::Move(key("key")?, key("target")?)),
                    Some("show-device")
                        if cmd["target"]
                            .as_str()
                            .and_then(|v| v.parse::<u64>().ok())
                            .is_some_and(|id| {
                                next.entries
                                    .iter()
                                    .any(|e| e.id == id && e.widget == Widget::Batteries)
                                    && !next.selections.contains_key(&id)
                            }) =>
                    {
                        Some(DeviceEdit::SetVisible(
                            key("key")?,
                            cmd["enabled"].as_bool().ok_or_else(|| {
                                io::Error::other(crate::language::pick(
                                    "Visibility was not specified",
                                    "Не указана видимость",
                                ))
                            })?,
                        ))
                    }
                    _ => return change(&mut next, &cmd),
                };
                Ok(())
            });
        let error = match result {
            Ok(()) => {
                state = next;
                None
            }
            Err(e) => Some(e.to_string()),
        };
        send(&mut output, &state, edit, error, message.as_deref())?;
    }
    Ok(())
}
