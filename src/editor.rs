use crate::network;
use crate::{
    hardware, startup,
    widgets::{Field, Settings, Widget},
};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, Write},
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
pub struct DeviceRequest {
    pub movement: Option<(String, String)>,
    pub reply: Sender<(Vec<(String, String)>, Option<String>)>,
}

pub fn open(requests: Sender<DeviceRequest>) {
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
            .current_dir(exe.parent().unwrap())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
    })();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => {
            report(&format!(
                "Не удалось открыть редактор. Проверьте папку Editor рядом с TaskbarKit.exe.\n{e}"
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
            report(&format!("Ошибка связи с редактором: {e}"));
        } else if status.is_ok_and(|s| !s.success()) {
            report("Редактор завершился с ошибкой. Проверьте наличие Windows App Runtime 2.7 x64.");
        }
    });
}

fn snapshot(s: &Settings, devices: &[(String, String)], error: Option<String>) -> Value {
    let cards: Vec<_> = s
        .entries
        .iter()
        .map(|entry| {
            let widget = entry.widget;
            let mut fields: Vec<_> = Field::fields(widget)
                .iter()
                .map(|&field| {
                    let choices: Vec<_> = field
                        .choices()
                        .iter()
                        .map(|&(key, label)| json!({ "key": key, "label": label }))
                        .collect();
                    json!({
                        "key": field.key(),
                        "label": field.label(),
                        "selected": s.preferences.index(field),
                        "choices": choices,
                        "checkbox": crate::widgets::Metric::ALL.iter().any(|m| m.field() == field),
                    })
                })
                .collect();
            if widget == Widget::Network {
                let sources = network::choices(s.network);
                let choices: Vec<_> = sources
                    .iter()
                    .map(|(source, label)| json!({"key":source.key(),"label":label}))
                    .collect();
                for (i, key) in network::ROW_KEYS.into_iter().enumerate() {
                    let selected = sources
                        .iter()
                        .position(|(source, _)| *source == s.network[i]);
                    fields.insert(
                        i,
                        json!({"key":key, "label":(["Верхняя строка","Нижняя строка"][i]),
                        "selected":selected.unwrap_or(0), "choices":choices}),
                    );
                }
            }
            json!({
                "key": widget.key(),
                "label": widget.label(),
                "glyph": widget.glyph(),
                "right": entry.right,
                "enabled": entry.enabled,
                "sensor": widget == Widget::Processors,
                "fields": fields,
                "devices": (widget == Widget::Batteries).then(|| devices.iter()
                    .map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>()),
            })
        })
        .collect();
    let startup = startup::enabled();
    let error = error.or_else(|| startup.as_ref().err().map(|e| e.to_string()));
    json!({"cards":cards,"startup":startup.ok(),"error":error})
}

fn change(s: &mut Settings, cmd: &Value) -> io::Result<()> {
    let bad = || io::Error::other("Некорректная команда редактора");
    let id = || {
        Widget::ALL
            .into_iter()
            .find(|w| Some(w.key()) == cmd["key"].as_str())
            .ok_or_else(bad)
    };
    let flag = || cmd["enabled"].as_bool().ok_or_else(bad);
    match cmd["op"].as_str() {
        Some("refresh") => return Ok(()),
        Some("startup") => return startup::set(flag()?),
        Some("sensor") => {
            hardware::request_cpu(null_mut());
            return Ok(());
        }
        Some("toggle") => {
            let widget = id()?;
            s.entries
                .iter_mut()
                .find(|e| e.widget == widget)
                .ok_or_else(bad)?
                .enabled = flag()?;
        }
        Some("move") => {
            let before = if cmd["before"].is_null() {
                None
            } else {
                Some(
                    Widget::ALL
                        .into_iter()
                        .find(|w| Some(w.key()) == cmd["before"].as_str())
                        .ok_or_else(bad)?,
                )
            };
            s.move_before(id()?, cmd["right"].as_bool().ok_or_else(bad)?, before);
        }
        Some("option") if network::ROW_KEYS.contains(&cmd["key"].as_str().unwrap_or_default()) => {
            let i = network::ROW_KEYS
                .iter()
                .position(|key| Some(*key) == cmd["key"].as_str())
                .ok_or_else(bad)?;
            s.network[i] = cmd["value"]
                .as_str()
                .and_then(network::Source::parse)
                .ok_or_else(bad)?;
        }
        Some("option") => {
            let f = Field::ALL
                .into_iter()
                .find(|f| Some(f.key()) == cmd["key"].as_str())
                .ok_or_else(bad)?;
            let index = f
                .choices()
                .iter()
                .position(|&(k, _)| Some(k) == cmd["value"].as_str())
                .ok_or_else(bad)?;
            s.preferences.set(f, index);
        }
        _ => return Err(bad()),
    }
    s.save()?;
    unsafe {
        let hwnd = FindWindowW(w!("TaskbarKit.TaskbarStrip"), null());
        if !hwnd.is_null() {
            PostMessageW(hwnd, RELOAD_SETTINGS, 0, 0);
        }
    }
    Ok(())
}

fn communicate(child: &mut Child, requests: Sender<DeviceRequest>) -> io::Result<()> {
    let mut output = child.stdin.take().unwrap();
    let mut state = Settings::load();
    let send =
        |out: &mut std::process::ChildStdin, state: &Settings, movement, error: Option<String>| {
            let (reply, result) = mpsc::channel();
            requests
                .send(DeviceRequest { movement, reply })
                .map_err(io::Error::other)?;
            let (devices, order_error) = result.recv().map_err(io::Error::other)?;
            serde_json::to_writer(&mut *out, &snapshot(state, &devices, error.or(order_error)))?;
            out.write_all(b"\n")?;
            out.flush()
        };
    send(&mut output, &state, None, None)?;
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let mut next = state.clone();
        let mut movement = None;
        let result = serde_json::from_str::<Value>(&line?)
            .map_err(io::Error::other)
            .and_then(|cmd| {
                if cmd["op"] == "move-device" {
                    let keys = cmd["key"]
                        .as_str()
                        .zip(cmd["target"].as_str())
                        .ok_or_else(|| io::Error::other("Не указано устройство"))?;
                    movement = Some((keys.0.to_owned(), keys.1.to_owned()));
                    Ok(())
                } else {
                    change(&mut next, &cmd)
                }
            });
        let error = match result {
            Ok(()) => {
                state = next;
                None
            }
            Err(e) => Some(e.to_string()),
        };
        send(&mut output, &state, movement, error)?;
    }
    Ok(())
}
