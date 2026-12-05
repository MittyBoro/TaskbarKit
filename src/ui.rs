use crate::{
    devices::{Apartment, Device, Reader},
    hardware::{self, Sensors},
    music,
    network::{self, Speed},
    order::Order,
    paint,
    taskbar::{self, Layout},
    tooltips::Tooltips,
    weather::{self, Weather},
};
use crate::{
    editor, fold,
    widgets::{Field, Settings, Tile, Widget},
};
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::ScreenToClient,
        System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
        UI::{
            Controls::WM_MOUSELEAVE,
            HiDpi::*,
            Input::KeyboardAndMouse::{
                GetCapture, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
            },
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const BUTTONS_CHANGED: u32 = WM_APP + 5;
const RESIZE_TIMER: usize = 4;
const TRAY_EVENT: u32 = WM_APP + 1;
const OPEN_MENU: u32 = WM_APP + 2;
const FOLD_TIMER: usize = 3;
const MUSIC_SCROLL_TIMER: usize = 2;
enum Update {
    Devices(Result<Vec<Device>, String>),
    Buttons(taskbar::ButtonSnapshot),
    Weather(usize, Weather),
    Speed(Speed),
    Sensors(Sensors),
    Storage(hardware::Storage),
    Music(Option<music::Snapshot>),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Zone {
    Left,
    Right,
}
impl Zone {
    fn class(self) -> *const u16 {
        match self {
            Zone::Left => w!("TaskbarKit.LeftStrip"),
            Zone::Right => w!("TaskbarKit.TaskbarStrip"),
        }
    }
}

struct ZoneWindow {
    popup: HWND,
    surface: HWND,
    child: HWND,
    retry_child: Instant,
    layout: Option<Layout>,
    monitor: String,
    fold_layouts: Option<(HWND, Layout, Layout)>,
    hovered: Option<paint::Hit>,
    scrolls_music: bool,
}
impl ZoneWindow {
    fn new(popup: HWND) -> Self {
        Self {
            popup,
            surface: popup,
            child: null_mut(),
            retry_child: Instant::now(),
            layout: None,
            monitor: String::new(),
            fold_layouts: None,
            hovered: None,
            scrolls_music: false,
        }
    }
}
struct State {
    updates: Receiver<Update>,
    editor_requests: Receiver<editor::Request>,
    editor_sender: Sender<editor::Request>,
    refresh: Sender<()>,
    weather_refresh: [Sender<()>; 2],
    storage_refresh: Sender<()>,
    storage: hardware::Storage,
    music_requests: Sender<music::Request>,
    music: Option<music::Snapshot>,
    music_scroll_start: Instant,
    music_paused_at: Option<Duration>,
    music_timer: bool,
    folds: fold::Screens,
    elevated_storage: Option<Instant>,
    readings: Vec<paint::Reading>,
    weather: [Weather; 2],
    speed: Speed,
    sensors: Sensors,
    cpu: Option<i32>,
    cpu_seen: Option<Instant>,
    connected: Vec<Device>,
    order: Order,
    widgets: Settings,
    press: Option<Press>,
    status: String,
    edges: taskbar::AnimatedButtons,
    resize_timer: bool,
    shell_event: u32,
    button_refresh: mpsc::SyncSender<()>,
    zones: Vec<ZoneWindow>,
    widths:
        std::collections::BTreeMap<(u32, std::collections::BTreeSet<u64>), Vec<Vec<(Tile, i32)>>>,
    dpi: u32,
    light: bool,
    theme_changed: bool,
    repaint: bool,
    notify_icon: bool,
    explorer_restart: u32,
    controller: HWND,
    menu_pending: bool,
}
impl State {
    fn refresh_weather(&mut self) {
        self.weather = Default::default();
        for refresh in &self.weather_refresh {
            let _ = refresh.send(());
        }
    }

    fn refresh_language(&mut self) {
        self.refresh_weather();
        let _ = self.refresh.send(());
        notification(self.controller, NIM_MODIFY);
        self.repaint = true;
    }

    fn apply_widgets(&mut self, value: Settings, imported: bool) {
        if self.widgets.language != value.language {
            self.refresh_language();
        } else if imported {
            self.refresh_weather();
        } else {
            for (index, provider) in ["yandex", "open-meteo"].into_iter().enumerate() {
                if self.widgets.weather_interval(provider) != value.weather_interval(provider) {
                    let _ = self.weather_refresh[index].send(());
                }
            }
        }
        if needs_storage(&value) && !needs_storage(&self.widgets) {
            let _ = self.storage_refresh.send(());
        }
        let music = needs_music(&value);
        if music != needs_music(&self.widgets) {
            let _ = self.music_requests.send(music::Request::Enable(music));
            if !music {
                self.music = None;
            }
        }
        if imported {
            self.folds.clear();
        } else if fold::reconcile(&mut self.folds, &value) {
            self.save_folds();
        }
        unsafe { KillTimer(self.controller, FOLD_TIMER) };
        self.widgets = value;
        self.order.apply(&mut self.connected);
        let _ = self.order.save();
        self.repaint = true;
    }

    fn save_folds(&self) {
        if let Err(error) = crate::profile::dir().and_then(|dir| fold::save(&dir, &self.folds)) {
            eprintln!("Could not save taskbar fold state: {error}");
        }
    }

    fn reading(&self, e: crate::widgets::Entry) -> paint::Reading {
        if e.widget == Widget::Music {
            return paint::Reading::music(e, self.music.clone());
        }
        paint::Reading::new(
            e,
            &self.weather[e.prefs.index(Field::Provider)],
            &self.speed,
            self.sensors,
            self.cpu,
            &self.storage,
        )
    }

    fn zone(&self, hwnd: HWND) -> Option<usize> {
        self.zones.iter().position(|z| z.surface == hwnd)
    }
    fn empty_label(&self) -> &str {
        if self.connected.is_empty() {
            &self.status
        } else {
            crate::language::pick(
                "No battery readings to display",
                "Нет показаний заряда для отображения",
            )
        }
    }
}

thread_local! { static STATE: RefCell<Option<State>> = const { RefCell::new(None) }; }
thread_local! { static TIPS: RefCell<Vec<Option<Tooltips>>> = const { RefCell::new(Vec::new()) }; }
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn worker(updates: Sender<Update>, requests: Receiver<()>) {
    let _apartment = match Apartment::new() {
        Ok(a) => a,
        Err(e) => {
            let _ = updates.send(Update::Devices(Err(e.to_string())));
            return;
        }
    };
    let mut reader = Reader::default();
    loop {
        let data = reader.scan().map_err(|e| e.to_string());
        if updates.send(Update::Devices(data)).is_err()
            || matches!(
                requests.recv_timeout(Duration::from_secs(15)),
                Err(mpsc::RecvTimeoutError::Disconnected)
            )
        {
            break;
        }
    }
}

fn watch_buttons(controller_id: isize, updates: Sender<Update>, requests: Receiver<()>) {
    let Ok(_apartment) = Apartment::new() else {
        return;
    };
    let mut previous = Default::default();
    let mut settle = false;
    loop {
        let measured = taskbar::scan_buttons(&previous);
        if measured != previous {
            previous = measured.clone();
            if updates.send(Update::Buttons(measured)).is_err() {
                break;
            }
            unsafe {
                PostMessageW(controller_id as HWND, BUTTONS_CHANGED, 0, 0);
            }
        }
        // Explorer can deliver the shell notification before its buttons finish moving.
        let delay = if settle {
            Duration::from_millis(220)
        } else {
            Duration::from_secs(3)
        };
        match requests.recv_timeout(delay) {
            Ok(()) => {
                thread::sleep(Duration::from_millis(50));
                while requests.try_recv().is_ok() {}
                settle = true;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => settle = false,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn popup_window(instance: HINSTANCE, zone: Zone, mirror: bool) -> std::io::Result<HWND> {
    unsafe {
        let class = if mirror {
            w!("TaskbarKit.MirrorStrip")
        } else {
            zone.class()
        };
        let wc = WNDCLASSW {
            hInstance: instance,
            lpszClassName: class,
            lpfnWndProc: Some(wnd_proc),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: LoadIconW(instance, 1usize as *const u16),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(std::io::Error::last_os_error());
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED,
            class,
            if zone == Zone::Left {
                crate::language::pick(w!("TaskbarKit Weather"), w!("Погода TaskbarKit"))
            } else {
                w!("TaskbarKit")
            },
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        Ok(hwnd)
    }
}

pub fn run() -> std::io::Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Keep the original mutex so an older instance cannot overlap the new strip.
        let mutex = CreateMutexW(null(), 0, w!("Local\\BluetoothIcons.Taskbar.Instance"));
        if mutex.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(mutex);
            return Ok(());
        }
        crate::profile::migrate()?;
        crate::startup::migrate()?;
        let instance = GetModuleHandleW(null());
        let hwnd = popup_window(instance, Zone::Right, false)?;
        let left = popup_window(instance, Zone::Left, false)?;
        let (send, updates) = mpsc::channel();
        let (editor_sender, editor_requests) = mpsc::channel();
        let (refresh, requests) = mpsc::channel();
        let (button_refresh, button_requests) = mpsc::sync_channel(1);
        let (storage_refresh, storage_requests) = mpsc::channel();
        let (music_requests, music_commands) = mpsc::channel();
        let [(first, rx_first), (second, rx_second)] = std::array::from_fn(|_| mpsc::channel());
        let weather_refresh = [first, second];
        let mut widgets = Settings::load();
        let order = Order::load();
        if widgets.initialize_device_history(&order) {
            widgets.save()?;
        }
        let folds = crate::profile::dir()
            .map(|dir| fold::load(&dir, &widgets))
            .unwrap_or_default();
        let music_enabled = needs_music(&widgets);
        STATE.with(|s| {
            *s.borrow_mut() = Some(State {
                updates,
                editor_sender,
                editor_requests,
                refresh,
                weather_refresh,
                weather: Default::default(),
                readings: Vec::new(),
                storage: Default::default(),
                music_requests,
                music: None,
                music_scroll_start: Instant::now(),
                music_paused_at: None,
                music_timer: false,
                folds,
                elevated_storage: None,
                storage_refresh,
                speed: Speed::default(),
                sensors: Sensors::default(),
                cpu: None,
                cpu_seen: None,
                connected: Vec::new(),
                order,
                widgets,
                press: None,
                status: crate::language::pick("Searching for devices…", "Поиск устройств…").into(),
                edges: Default::default(),
                resize_timer: false,
                shell_event: RegisterWindowMessageW(w!("SHELLHOOK")),
                button_refresh,
                zones: vec![ZoneWindow::new(left), ZoneWindow::new(hwnd)],
                widths: Default::default(),
                dpi: 0,
                light: paint::light_theme(),
                theme_changed: false,
                repaint: true,
                notify_icon: false,
                explorer_restart: RegisterWindowMessageW(w!("TaskbarCreated")),
                controller: hwnd,
                menu_pending: false,
            })
        });
        TIPS.with(|tips| {
            *tips.borrow_mut() = vec![Some(Tooltips::new(left)), Some(Tooltips::new(hwnd))]
        });
        thread::Builder::new()
            .name("Sensor startup".into())
            .spawn(|| {
                let login = std::env::args_os().any(|a| a == "--login");
                let _ = hardware::start_sensors(false, login);
            })?;
        let sensor_updates = send.clone();
        thread::Builder::new()
            .name("Hardware sensors".into())
            .spawn(move || {
                hardware::monitor(|sensors| sensor_updates.send(Update::Sensors(sensors)).is_ok())
            })?;
        let speed_updates = send.clone();
        thread::Builder::new()
            .name("Network counters".into())
            .spawn(move || {
                network::run(|speed| speed_updates.send(Update::Speed(speed)).is_ok())
            })?;
        let music_updates = send.clone();
        thread::Builder::new()
            .name("Windows media session".into())
            .spawn(move || {
                music::run(music_enabled, music_commands, |value| {
                    music_updates.send(Update::Music(value)).is_ok()
                })
            })?;
        for (index, (provider, requests)) in ["yandex", "open-meteo"]
            .into_iter()
            .zip([rx_first, rx_second])
            .enumerate()
        {
            let tx = send.clone();
            thread::Builder::new()
                .name(format!("Weather · {provider}"))
                .spawn(move || {
                    weather::run(provider, requests, |_, value| {
                        tx.send(Update::Weather(index, value)).is_ok()
                    })
                })?;
        }
        let storage_updates = send.clone();
        thread::Builder::new()
            .name("Storage and DIMM sensors".into())
            .spawn(move || {
                loop {
                    if needs_storage(&Settings::load())
                        && storage_updates
                            .send(Update::Storage(hardware::Storage::sample()))
                            .is_err()
                    {
                        break;
                    }
                    if matches!(
                        storage_requests.recv_timeout(Duration::from_secs(30)),
                        Err(mpsc::RecvTimeoutError::Disconnected)
                    ) {
                        break;
                    }
                    while storage_requests.try_recv().is_ok() {}
                }
            })?;
        RegisterShellHookWindow(hwnd);
        let button_updates = send.clone();
        let controller_id = hwnd as isize;
        thread::Builder::new()
            .name("Taskbar button bounds".into())
            .spawn(move || watch_buttons(controller_id, button_updates, button_requests))?;
        thread::Builder::new()
            .name("Wireless device reader".into())
            .spawn(move || worker(send, requests))?;
        if SetTimer(hwnd, 1, 500, None) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut msg = MSG::default();
        loop {
            match GetMessageW(&mut msg, null_mut(), 0, 0) {
                0 => break,
                -1 => return Err(std::io::Error::last_os_error()),
                _ => {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        STATE.with(|s| s.borrow_mut().take());
        CloseHandle(mutex);
    }
    Ok(())
}

fn notification(hwnd: HWND, action: u32) -> bool {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: TRAY_EVENT,
        ..Default::default()
    };
    let tip = wide(crate::language::pick(
        "TaskbarKit — taskbar widgets",
        "TaskbarKit — индикаторы панели задач",
    ));
    data.szTip[..tip.len()].copy_from_slice(&tip);
    unsafe {
        if action == NIM_ADD {
            data.hIcon = LoadIconW(GetModuleHandleW(null()), 1usize as *const u16);
        }
        if action == NIM_MODIFY {
            data.uFlags = NIF_TIP;
        }
        Shell_NotifyIconW(action, &data) != 0
    }
}

fn display_window(index: usize, bar: HWND, controller: HWND, layout: Option<&Layout>) -> HWND {
    if !layout.is_some_and(|l| l.on_bar) {
        return controller;
    }
    unsafe {
        if bar.is_null() {
            return controller;
        }
        let (child, retry) = STATE.with(|slot| {
            let slot = slot.borrow();
            let s = slot.as_ref().unwrap();
            (s.zones[index].child, s.zones[index].retry_child)
        });
        if !child.is_null() && GetParent(child) == bar {
            return child;
        }
        if child.is_null() && Instant::now() < retry {
            return controller;
        }
        if !child.is_null() {
            DestroyWindow(child);
        }
        // Share Explorer's stacking order while keeping the controller independent.
        let previous_dpi = SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(bar));
        let child = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_NOPARENTNOTIFY,
            if index >= 2 {
                w!("TaskbarKit.MirrorStrip")
            } else if index == 0 {
                Zone::Left.class()
            } else {
                Zone::Right.class()
            },
            if index % 2 == 0 {
                crate::language::pick(w!("TaskbarKit Weather"), w!("Погода TaskbarKit"))
            } else {
                w!("TaskbarKit")
            },
            WS_CHILD,
            0,
            0,
            1,
            1,
            bar,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if !previous_dpi.is_null() {
            SetThreadDpiAwarenessContext(previous_dpi);
        }
        STATE.with(|slot| {
            let mut slot = slot.borrow_mut();
            let s = slot.as_mut().unwrap();
            let s = &mut s.zones[index];
            s.child = child;
            if child.is_null() {
                s.retry_child = Instant::now() + Duration::from_secs(10);
            }
        });
        if child.is_null() { controller } else { child }
    }
}

fn tick(hwnd: HWND) {
    let (layouts, redraw, metrics_changed, tray_present, title, theme) = STATE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let s = slot.as_mut().unwrap();
        let mut redraw = std::mem::take(&mut s.repaint);
        let mut title_changed = redraw;
        let mut metrics_changed = false;
        let mut widths_changed = false;
        if s.cpu_seen
            .is_some_and(|at| at.elapsed() > Duration::from_secs(18))
        {
            s.cpu_seen = None;
            if s.cpu.take().is_some() {
                widths_changed = true;
                metrics_changed = true;
                title_changed = true;
            }
        }
        while let Ok(update) = s.updates.try_recv() {
            match update {
                Update::Speed(speed) => {
                    if speed != s.speed {
                        redraw |= s.widgets.entries.iter().any(|e| {
                            e.widget == Widget::Network
                                && e.enabled
                                && s.speed.line(e.source).name != speed.line(e.source).name
                        });
                        s.speed = speed;
                        metrics_changed = true;
                        title_changed = true;
                    }
                }
                Update::Sensors(sensors) => {
                    if sensors != s.sensors {
                        s.sensors = sensors;
                        widths_changed = true;
                        metrics_changed = true;
                        title_changed = true;
                    }
                }
                Update::Storage(storage) => {
                    if !s
                        .elevated_storage
                        .is_some_and(|seen| seen.elapsed() < Duration::from_secs(75))
                        && storage != s.storage
                    {
                        s.storage = storage;
                        redraw = true;
                        title_changed = true;
                    }
                }
                Update::Buttons(edges) => {
                    s.edges.update(edges, Instant::now(), animations_enabled())
                }
                Update::Music(value) => {
                    if needs_music(&s.widgets) && s.music != value {
                        let (description_changed, details_changed) = match (&s.music, &value) {
                            (Some(before), Some(after)) => {
                                let description = before.id != after.id
                                    || before.metadata.title != after.metadata.title
                                    || before.metadata.artist != after.metadata.artist;
                                (
                                    description,
                                    description
                                        || before.metadata.cover != after.metadata.cover
                                        || before.playback != after.playback,
                                )
                            }
                            _ => (true, true),
                        };
                        let playing = value.as_ref().is_some_and(|track| track.playback.playing);
                        if description_changed {
                            s.music_scroll_start = Instant::now();
                            s.music_paused_at = (!playing).then_some(Duration::ZERO);
                        } else if playing {
                            if s.music_paused_at.take().is_some()
                                && !s
                                    .zones
                                    .iter()
                                    .any(|z| z.layout.is_some() && z.scrolls_music)
                            {
                                s.music_scroll_start = Instant::now();
                            }
                        } else if s.music_paused_at.is_none() {
                            s.music_paused_at = Some(s.music_scroll_start.elapsed());
                        }
                        s.music = value;
                        redraw |= details_changed;
                        title_changed |= details_changed;
                        metrics_changed |= s.widgets.entries.iter().any(|e| {
                            e.enabled
                                && e.widget == Widget::Music
                                && !e.compact()
                                && e.prefs.key(Field::MusicText) == "on"
                        });
                    }
                }
                Update::Weather(source, value) => {
                    if value != s.weather[source] {
                        s.weather[source] = value;
                        redraw = true;
                        title_changed = true;
                    }
                }
                Update::Devices(data) => {
                    let (devices, status) = match data {
                        Ok(v) => (
                            v,
                            crate::language::pick(
                                "No wireless devices connected",
                                "Нет подключённых беспроводных устройств",
                            )
                            .into(),
                        ),
                        Err(e) => (
                            Vec::new(),
                            format!(
                                "{}: {e}",
                                crate::language::pick(
                                    "Could not read devices",
                                    "Ошибка чтения устройств"
                                )
                            ),
                        ),
                    };
                    let mut devices = devices;
                    s.order.apply(&mut devices);
                    let _ = s.order.save();
                    if s.connected != devices || status != s.status {
                        s.connected = devices;
                        s.status = status;
                        title_changed = true;
                        redraw = true;
                    }
                }
            }
        }
        while let Ok(request) = s.editor_requests.try_recv() {
            let request = match request {
                editor::Request::Preview(request) => request,
                editor::Request::ExportOrder(reply) => {
                    let _ = reply.send(s.order.clone());
                    continue;
                }
                editor::Request::Import(backup, reply) => {
                    let result = backup.install();
                    if result.is_ok() {
                        s.order = backup.order;
                        backup.settings.language.activate();
                        s.apply_widgets(backup.settings, true);
                        redraw = true;
                        title_changed = true;
                    }
                    let _ = reply.send(result);
                    continue;
                }
            };
            let mut error = None;
            let mut devices = s.order.device_options(&s.connected);
            if let Some(edit) = request.edit {
                let find = |id: &str| devices.iter().find(|d| d.id == id);
                match edit {
                    editor::DeviceEdit::Move(id, target)
                        if find(&id).is_some() && find(&target).is_some() =>
                    {
                        s.order.move_to(&id, &target)
                    }
                    editor::DeviceEdit::SetVisible(id, visible) if let Some(d) = find(&id) => s
                        .order
                        .set_hidden(&id, (!visible).then_some(d.name.as_str())),
                    _ => {
                        error = Some(
                            crate::language::pick(
                                "The device list has changed.",
                                "Список устройств изменился.",
                            )
                            .into(),
                        )
                    }
                }
                if error.is_none() {
                    error = s.order.save().err().map(|e| e.to_string());
                    s.order.apply(&mut s.connected);
                    redraw = true;
                    title_changed |= redraw;
                    devices = s.order.device_options(&s.connected);
                }
            }
            let readings = request.entries.into_iter().map(|e| s.reading(e)).collect();
            let preview = paint::Preview {
                readings,
                devices: s.connected.clone(),
                hidden: devices
                    .iter()
                    .filter(|d| !d.visible)
                    .map(|d| d.id.clone())
                    .collect(),
                light: s.light,
                dpi: s.dpi.max(96),
            };
            let _ = request
                .reply
                .send((devices, s.storage.clone(), preview, error));
        }
        if title_changed || redraw || metrics_changed || widths_changed {
            s.readings = s.widgets.entries.iter().map(|&e| s.reading(e)).collect();
        }
        let title = title_changed.then(|| {
            let visible = s
                .widgets
                .visible_battery_devices(&s.connected, |id| s.order.is_visible(id));
            let devices = if visible.is_empty() {
                s.empty_label().to_owned()
            } else {
                visible
                    .iter()
                    .map(|d| format!("{} {}", d.name, d.charge()))
                    .collect::<Vec<_>>()
                    .join(" · ")
            };
            let mut parts: Vec<_> = s
                .widgets
                .entries
                .iter()
                .zip(&s.readings)
                .filter(|(e, _)| {
                    e.enabled
                        && !matches!(
                            e.widget,
                            Widget::Batteries | Widget::Spacer | Widget::Fold | Widget::Divider
                        )
                })
                .map(|(_, r)| r.summary())
                .collect();
            if s.widgets
                .entries
                .iter()
                .any(|e| e.enabled && e.widget == Widget::Batteries)
            {
                parts.push(devices)
            }
            parts.join(" · ")
        });
        let screens = taskbar::screens();
        s.dpi = screens.first().map_or(96, |m| m.dpi);
        if redraw || widths_changed {
            s.widths.clear();
        }
        let now = Instant::now();
        let moving = s.edges.moving(now);
        if moving && !s.resize_timer {
            s.resize_timer = unsafe { SetTimer(hwnd, RESIZE_TIMER, 16, None) != 0 };
        } else if !moving && s.resize_timer {
            unsafe { KillTimer(hwnd, RESIZE_TIMER) };
            s.resize_timer = false;
        }
        let mut next = Vec::new();
        for (i, screen) in screens.into_iter().enumerate() {
            let dpi = screen.dpi;
            let (monitor, _) = screen.identity();
            let folds = s.folds.entry(monitor.clone()).or_default();
            let widths = s
                .widths
                .entry((dpi, folds.expanded.clone()))
                .or_insert_with(|| {
                    let groups =
                        paint::charge_tiles(&s.widgets, &s.connected, dpi, &folds.expanded, |id| {
                            s.order.is_visible(id)
                        });
                    let measured = paint::widths(&[], &s.readings, dpi, s.widgets.battery());
                    s.widgets.tiles(&measured, &groups)
                });
            let buttons = s.edges.sample(screen.bar, now);
            let positions = |closed| {
                let mut zones = [Vec::new(), Vec::new()];
                let mut sections = [Vec::new(), Vec::new()];
                for (p, tiles) in s.widgets.panels.iter().zip(widths.iter()) {
                    if !tiles.is_empty() && p.monitors.shows(&monitor, i == 0) {
                        let visible = fold::panel_tiles(
                            tiles,
                            &folds.folded,
                            folds.motion.map(|m| (m.id, closed)),
                        );
                        if visible.is_empty() {
                            continue;
                        }
                        sections[p.right as usize].push((visible.len(), p.align));
                        zones[p.right as usize].extend(visible);
                    }
                }
                taskbar::positions(screen, &sections, &zones, dpi, buttons, s.widgets.battery())
                    .unwrap_or_default()
            };
            let (left, right) = positions(false);
            let (folded_left, folded_right) =
                folds.motion.map(|_| positions(true)).unwrap_or_default();
            next.extend([
                (monitor.clone(), screen.bar, left, folded_left),
                (monitor, screen.bar, right, folded_right),
            ]);
        }
        let theme = std::mem::take(&mut s.theme_changed).then_some(s.light);
        (next, redraw, metrics_changed, s.notify_icon, title, theme)
    });
    unsafe {
        if let Some(light) = theme {
            TIPS.with(|tips| {
                for tip in tips.borrow().iter().flatten() {
                    tip.apply_theme(light);
                }
            });
        }
        if let Some(title) = title {
            SetWindowTextW(hwnd, wide(&title).as_ptr());
        }
        let count = layouts.len().max(2);
        let previous_count = STATE.with(|slot| slot.borrow().as_ref().unwrap().zones.len());
        for i in previous_count..count {
            let Ok(popup) = popup_window(
                GetModuleHandleW(null()),
                if i % 2 == 0 { Zone::Left } else { Zone::Right },
                true,
            ) else {
                break;
            };
            STATE.with(|slot| {
                slot.borrow_mut()
                    .as_mut()
                    .unwrap()
                    .zones
                    .push(ZoneWindow::new(popup))
            });
            TIPS.with(|tips| tips.borrow_mut().push(Some(Tooltips::new(popup))));
        }
        let removed = STATE.with(|slot| {
            let mut slot = slot.borrow_mut();
            let s = slot.as_mut().unwrap();
            if s.press.is_some_and(|p| p.zone >= count) {
                s.press = None;
            }
            s.zones.split_off(count.min(s.zones.len()))
        });
        TIPS.with(|tips| tips.borrow_mut().truncate(count));
        for z in removed {
            if !z.child.is_null() {
                DestroyWindow(z.child);
            }
            DestroyWindow(z.popup);
        }
        let windows = STATE.with(|slot| slot.borrow().as_ref().unwrap().zones.len());
        let mut layouts = layouts.into_iter();
        for i in 0..windows {
            let (monitor, bar, layout, folded) = layouts.next().unwrap_or_default();
            let frame = STATE.with(|slot| {
                let mut slot = slot.borrow_mut();
                let s = slot.as_mut().unwrap();
                let zone = &mut s.zones[i];
                zone.monitor = monitor;
                zone.fold_layouts = None;
                if let (Some(motion), Some(open), Some(closed)) = (
                    s.folds.get(&zone.monitor).and_then(|f| f.motion),
                    layout.as_ref(),
                    folded,
                ) && *open != closed
                {
                    let frame =
                        fold::frame(open, &closed, motion.id, motion.progress(Instant::now()));
                    zone.fold_layouts = Some((bar, open.clone(), closed));
                    return Some(frame);
                }
                layout
            });
            update_zone(i, bar, frame, redraw, metrics_changed);
        }
        sync_music_timer();
        if !tray_present && notification(hwnd, NIM_ADD) {
            STATE.with(|s| s.borrow_mut().as_mut().unwrap().notify_icon = true);
        }
    }
}

fn update_zone(
    index: usize,
    bar: HWND,
    mut next: Option<Layout>,
    redraw: bool,
    content_changed: bool,
) {
    let hwnd = STATE.with(|s| s.borrow().as_ref().unwrap().zones[index].popup);
    unsafe {
        let surface = display_window(index, bar, hwnd, next.as_ref());
        if surface == hwnd {
            if let Some(layout) = next.as_mut() {
                taskbar::avoid_flyout(layout, bar);
            }
        }
        let previous = STATE.with(|slot| {
            std::mem::replace(
                &mut slot.borrow_mut().as_mut().unwrap().zones[index].layout,
                next.clone(),
            )
        });
        let old_surface = STATE.with(|slot| {
            std::mem::replace(
                &mut slot.borrow_mut().as_mut().unwrap().zones[index].surface,
                surface,
            )
        });
        let switched = old_surface != surface;
        if switched {
            if !old_surface.is_null() {
                ShowWindow(old_surface, SW_HIDE);
            }
            TIPS.with(|tips| tips.borrow_mut()[index] = Some(Tooltips::new(surface)));
        }
        let changed = previous != next || switched;
        if redraw || changed {
            STATE.with(|slot| {
                let state = slot.borrow();
                let s = state.as_ref().unwrap();
                TIPS.with(|tips| {
                    if let Some(t) = tips.borrow_mut()[index].as_mut() {
                        t.update(
                            next.as_ref(),
                            &s.connected,
                            &s.readings,
                            &s.widgets,
                            s.folds.get(&s.zones[index].monitor),
                        );
                    }
                });
            });
        }
        if let Some(ref l) = next {
            if changed {
                let mut pos = POINT { x: l.x, y: l.y };
                let order = if surface == hwnd {
                    HWND_TOPMOST
                } else {
                    ScreenToClient(GetParent(surface), &mut pos);
                    HWND_TOP
                };
                SetWindowPos(
                    surface,
                    order,
                    pos.x,
                    pos.y,
                    l.width,
                    l.height,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            } else if taskbar::covers_strip(l, surface, bar) {
                SetWindowPos(
                    surface,
                    if surface == hwnd {
                        HWND_TOPMOST
                    } else {
                        HWND_TOP
                    },
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
            }
            if redraw || changed || content_changed {
                let mut pt = POINT::default();
                GetCursorPos(&mut pt);
                let under_pointer = WindowFromPoint(pt) == surface;
                STATE.with(|slot| {
                    let mut slot = slot.borrow_mut();
                    let s = slot.as_mut().unwrap();
                    s.zones[index].hovered = under_pointer
                        .then(|| hit(l, &s.widgets, &s.readings, pt.x - l.x, pt.y - l.y))
                        .flatten();
                });
                render(surface);
            }
        } else if previous.is_some() {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn hit(
    layout: &Layout,
    settings: &Settings,
    readings: &[paint::Reading],
    x: i32,
    y: i32,
) -> Option<paint::Hit> {
    if !(0..layout.width).contains(&x) || !(0..layout.height).contains(&y) {
        return None;
    }
    let index = layout
        .cells
        .iter()
        .position(|c| c.opacity == 255 && !matches!(c.tile, Tile::Spacer(_)) && c.contains(x, y))?;
    let cell = layout.cells[index];
    if settings.divider_for(cell.tile).is_some() {
        return Some(paint::Hit {
            cell: index,
            music: None,
        });
    }
    let music = if let Some(music) = cell
        .tile
        .entry()
        .and_then(|i| readings.get(i))
        .and_then(|r| r.music.as_ref())
    {
        let session = music.session()?;
        let geometry = music.geometry(cell, layout.dpi);
        let control = music::Control::ALL.into_iter().find(|&control| {
            let rect = geometry.button(control);
            (rect.left..rect.right).contains(&x) && (rect.top..rect.bottom).contains(&y)
        });
        let action = match control {
            Some(c) if music.playback().allows(c) => music::Action::Playback(c),
            Some(_) => return None,
            None => music::Action::OpenPlayer,
        };
        Some((session, action))
    } else {
        None
    };
    Some(paint::Hit { cell: index, music })
}

fn render(hwnd: HWND) {
    let frame = STATE.with(|slot| {
        let slot = slot.borrow();
        let s = slot.as_ref()?;
        let zone = s.zone(hwnd)?;
        let z = &s.zones[zone];
        Some((
            z.layout.clone()?,
            s.connected.clone(),
            s.readings.clone(),
            s.widgets.battery(),
            s.light,
            z.hovered,
            paint::MusicScrollTime {
                elapsed: s.music_scroll_start.elapsed(),
                paused_at: s.music_paused_at,
            },
        ))
    });
    if let Some((layout, devices, readings, prefs, light, hovered, elapsed)) = frame {
        let (presented, scrolls_music) = paint::present(
            hwnd, &layout, &devices, &readings, prefs, light, hovered, elapsed,
        );
        STATE.with(|slot| {
            let mut slot = slot.borrow_mut();
            let s = slot.as_mut().unwrap();
            if let Some(zone) = s.zone(hwnd) {
                s.zones[zone].scrolls_music = presented && scrolls_music;
            }
            s.repaint |= !presented;
        });
    }
}

fn animations_enabled() -> bool {
    let mut enabled = 1i32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        );
    }
    enabled != 0
}

fn toggle_fold(zone: usize, id: u64) {
    let hwnd = STATE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let s = slot.as_mut().unwrap();
        unsafe {
            let animated =
                animations_enabled() && SetTimer(s.controller, FOLD_TIMER, 16, None) != 0;
            if let Some(folds) = s.folds.get_mut(&s.zones[zone].monitor) {
                folds.toggle(id, animated, Instant::now());
                s.save_folds();
            }
        }
        s.controller
    });
    tick(hwnd);
}

fn animate_fold() {
    let frames = STATE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let s = slot.as_mut()?;
        let now = Instant::now();
        let mut frames = Vec::new();
        for (i, zone) in s.zones.iter_mut().enumerate() {
            if let Some((bar, open, closed)) = &zone.fold_layouts
                && let Some(motion) = s.folds.get(&zone.monitor).and_then(|f| f.motion)
            {
                let progress = motion.progress(now);
                frames.push((i, *bar, fold::frame(open, closed, motion.id, progress)));
                if motion.finished(progress) {
                    zone.fold_layouts = None;
                }
            }
        }
        for screen in s.folds.values_mut() {
            if screen.motion.is_some_and(|m| m.finished(m.progress(now))) {
                screen.motion = None;
            }
        }
        if s.folds.values().all(|f| f.motion.is_none()) {
            unsafe { KillTimer(s.controller, FOLD_TIMER) };
        }
        Some(frames)
    });
    for (i, bar, frame) in frames.unwrap_or_default() {
        update_zone(i, bar, Some(frame), false, false);
    }
    sync_music_timer();
}

fn sync_music_timer() {
    STATE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let s = slot.as_mut().unwrap();
        let needed = s
            .zones
            .iter()
            .any(|z| z.layout.is_some() && z.scrolls_music);
        if needed && !s.music_timer {
            s.music_timer = unsafe { SetTimer(s.controller, MUSIC_SCROLL_TIMER, 33, None) } != 0;
        } else if !needed && s.music_timer {
            unsafe { KillTimer(s.controller, MUSIC_SCROLL_TIMER) };
            s.music_timer = false;
        }
    });
}

fn scroll_music(hwnd: HWND) {
    let surfaces = STATE.with(|slot| {
        let slot = slot.borrow();
        let Some(s) = slot
            .as_ref()
            .filter(|s| s.controller == hwnd && s.press.is_none() && !s.menu_pending)
        else {
            return Vec::new();
        };
        s.zones
            .iter()
            .filter(|z| z.scrolls_music && z.layout.is_some())
            .map(|z| z.surface)
            .collect::<Vec<_>>()
    });
    for surface in surfaces {
        render(surface);
    }
}

fn item_at(hwnd: HWND, lparam: LPARAM) -> Option<paint::Hit> {
    STATE.with(|slot| {
        let slot = slot.borrow();
        let s = slot.as_ref()?;
        hit(
            s.zones[s.zone(hwnd)?].layout.as_ref()?,
            &s.widgets,
            &s.readings,
            lparam as i16 as i32,
            (lparam >> 16) as i16 as i32,
        )
    })
}

fn hover(hwnd: HWND, item: Option<paint::Hit>) {
    let changed = STATE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(s) = slot.as_mut() else { return false };
        let Some(z) = s.zone(hwnd) else { return false };
        std::mem::replace(&mut s.zones[z].hovered, item) != item
    });
    if changed {
        render(hwnd);
    }
}

#[derive(Copy, Clone)]
struct Press {
    zone: usize,
    from: paint::Hit,
    tile: Tile,
    start: (i32, i32),
}

// Crossing the Windows click tolerance cancels the gesture, even if the pointer returns.
fn cancel_moved_click(hwnd: HWND, lparam: LPARAM) {
    let moved = STATE.with(|slot| {
        let slot = slot.borrow();
        let s = slot.as_ref()?;
        let p = s.press?;
        if s.zone(hwnd)? != p.zone {
            return None;
        }
        let threshold = |metric| unsafe {
            GetSystemMetricsForDpi(
                metric,
                s.zones[p.zone].layout.as_ref().map_or(s.dpi, |l| l.dpi),
            )
            .max(1)
        };
        let x = lparam as i16 as i32;
        let y = (lparam >> 16) as i16 as i32;
        Some(
            (x - p.start.0).abs() >= threshold(SM_CXDRAG)
                || (y - p.start.1).abs() >= threshold(SM_CYDRAG),
        )
    });
    if moved == Some(true) {
        clear_press(hwnd);
    }
}

fn clear_press(hwnd: HWND) -> Option<Press> {
    let press = STATE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let s = slot.as_mut()?;
        if s.press?.zone != s.zone(hwnd)? {
            return None;
        };
        s.press.take()
    });
    if let Some(p) = press {
        TIPS.with(|tips| {
            if let Some(t) = tips.borrow()[p.zone].as_ref() {
                t.enable(true);
            }
        });
        unsafe {
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
        }
    }
    press
}

fn open_editor() {
    if let Some(sender) = STATE.with(|s| Some(s.borrow().as_ref()?.editor_sender.clone())) {
        editor::open(sender);
    }
}

fn open_bluetooth(hwnd: HWND) {
    unsafe {
        // The strip normally avoids activation. Transfer foreground permission
        // on this explicit click so the shell can show its dismiss-on-blur UI.
        let root = GetAncestor(hwnd, GA_ROOT);
        if IsWindowVisible(root) != 0 {
            SetForegroundWindow(root);
        }
        let opened = ShellExecuteW(
            hwnd,
            w!("open"),
            w!("ms-actioncenter:controlcenter/bluetooth"),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
        if opened as isize <= 32 {
            ShellExecuteW(
                hwnd,
                w!("open"),
                w!("ms-settings:bluetooth"),
                null(),
                null(),
                SW_SHOWNORMAL,
            );
        }
    }
}

fn request_menu(position: POINT) {
    let owner = STATE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let state = slot.as_mut()?;
        if state.menu_pending {
            return None;
        }
        state.menu_pending = true;
        Some(state.controller)
    });
    if let Some(owner) = owner {
        unsafe {
            PostMessageW(owner, OPEN_MENU, position.x as WPARAM, position.y as LPARAM);
        }
    }
}

fn menu(position: POINT) {
    use crate::popup::{Command, choose};
    unsafe {
        match choose(position) {
            Some(Command::Editor) => open_editor(),
            Some(Command::Refresh) => STATE.with(|s| {
                let state = s.borrow();
                let state = state.as_ref().unwrap();
                let _ = state.refresh.send(());
                for tx in &state.weather_refresh {
                    let _ = tx.send(());
                }
                let _ = state.storage_refresh.send(());
            }),
            Some(Command::Exit) => {
                if let Some(controller) = controller() {
                    PostMessageW(controller, WM_CLOSE, 0, 0);
                }
            }
            None => (),
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            editor::RELOAD_SETTINGS => {
                apply_widgets(Settings::load());
            }
            WM_COPYDATA if controller() == Some(hwnd) && lparam != 0 => {
                let packet =
                    &*(lparam as *const windows_sys::Win32::System::DataExchange::COPYDATASTRUCT);
                if packet.dwData == hardware::STORAGE_PACKET
                    && !packet.lpData.is_null()
                    && (1..=1024 * 1024).contains(&packet.cbData)
                    && let Some(storage) = hardware::Storage::parse(std::slice::from_raw_parts(
                        packet.lpData.cast(),
                        packet.cbData as usize,
                    ))
                {
                    STATE.with(|slot| {
                        if let Some(s) = slot.borrow_mut().as_mut() {
                            s.repaint |= s.storage != storage;
                            s.storage = storage;
                            s.elevated_storage = Some(Instant::now());
                        }
                    });
                    return 1;
                }
            }
            hardware::CPU_SAMPLE => {
                STATE.with(|slot| {
                    let mut state = slot.borrow_mut();
                    if let Some(s) = state.as_mut().filter(|s| s.controller == hwnd) {
                        let value =
                            (wparam == 1 && (-50..=150).contains(&lparam)).then_some(lparam as i32);
                        s.repaint |= s.cpu != value;
                        s.cpu = value;
                        s.cpu_seen = Some(Instant::now());
                    }
                });
            }
            BUTTONS_CHANGED | WM_TIMER if msg == BUTTONS_CHANGED || wparam == RESIZE_TIMER => {
                let ready = STATE.with(|slot| {
                    slot.try_borrow().ok().is_some_and(|s| {
                        s.as_ref().is_some_and(|s| {
                            s.controller == hwnd && !s.menu_pending && s.press.is_none()
                        })
                    })
                });
                if ready {
                    tick(hwnd);
                }
            }
            WM_TIMER if wparam == FOLD_TIMER => animate_fold(),
            WM_TIMER if wparam == MUSIC_SCROLL_TIMER => scroll_music(hwnd),
            WM_TIMER if wparam == 1 => {
                // A background taskbar child may miss the button-up outside its window.
                let pressed_surface = STATE.with(|slot| {
                    let slot = slot.borrow();
                    let s = slot.as_ref()?;
                    s.press.map(|p| s.zones[p.zone].surface)
                });
                if let Some(surface) = pressed_surface
                    && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(1) >= 0
                {
                    let mut point = POINT::default();
                    GetCursorPos(&mut point);
                    if WindowFromPoint(point) != surface {
                        clear_press(surface);
                    }
                }
                if !STATE.with(|s| {
                    s.borrow()
                        .as_ref()
                        .is_some_and(|s| s.menu_pending || s.press.is_some())
                }) {
                    tick(hwnd);
                }
            }
            WM_MOUSEMOVE => {
                TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                });
                if wparam & 1 == 0 {
                    clear_press(hwnd);
                } else {
                    cancel_moved_click(hwnd, lparam);
                }
                hover(hwnd, item_at(hwnd, lparam));
            }
            WM_MOUSELEAVE => hover(hwnd, None),
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
            WM_LBUTTONDOWN => {
                if let Some(from) = item_at(hwnd, lparam) {
                    let Some(zone) = STATE.with(|s| s.borrow().as_ref()?.zone(hwnd)) else {
                        return 0;
                    };
                    SetCapture(hwnd);
                    STATE.with(|slot| {
                        let mut slot = slot.borrow_mut();
                        let s = slot.as_mut().unwrap();
                        let tile = s.zones[zone].layout.as_ref().unwrap().cells[from.cell].tile;
                        s.press = Some(Press {
                            tile,
                            zone,
                            from,
                            start: (lparam as i16 as i32, (lparam >> 16) as i16 as i32),
                        })
                    });
                    TIPS.with(|tips| {
                        if let Some(t) = tips.borrow()[zone].as_ref() {
                            t.enable(false);
                        }
                    });
                }
            }
            WM_LBUTTONUP => {
                cancel_moved_click(hwnd, lparam);
                let Some(p) = clear_press(hwnd) else { return 0 };
                let Some(clicked) = item_at(hwnd, lparam).filter(|i| i.music == p.from.music)
                else {
                    return 0;
                };
                let tile = STATE.with(|slot| {
                    let s = slot.borrow();
                    Some(
                        s.as_ref()?.zones[p.zone]
                            .layout
                            .as_ref()?
                            .cells
                            .get(clicked.cell)?
                            .tile,
                    )
                });
                if !tile.is_some_and(|t| t.same_item(p.tile)) {
                    return 0;
                }
                let divider = tile.and_then(|tile| {
                    STATE.with(|slot| slot.borrow().as_ref()?.widgets.divider_for(tile))
                });
                if let Some(id) = divider {
                    toggle_fold(p.zone, id);
                    return 0;
                }
                if let Some((id, action)) = clicked.music {
                    STATE.with(|slot| {
                        let slot = slot.borrow();
                        let s = slot.as_ref().unwrap();
                        let _ = s.music_requests.send(music::Request::Act(id, action));
                    });
                    return 0;
                }
                if let Some(Tile::Fold(id, _)) = tile {
                    toggle_fold(p.zone, id);
                    return 0;
                }
                let entry = tile.and_then(|tile| {
                    STATE.with(|slot| {
                        let state = slot.borrow();
                        let entries = &state.as_ref()?.widgets.entries;
                        if let Some(group) = tile.group() {
                            entries.iter().find(|e| e.id == group).copied()
                        } else {
                            entries.get(tile.entry()?).copied()
                        }
                    })
                });
                if let Some(e) = entry {
                    if e.expands_battery() {
                        let controller = STATE.with(|slot| {
                            let mut state = slot.borrow_mut();
                            let s = state.as_mut().unwrap();
                            let expanded = &mut s
                                .folds
                                .entry(s.zones[p.zone].monitor.clone())
                                .or_default()
                                .expanded;
                            if !expanded.remove(&e.id) {
                                expanded.insert(e.id);
                            }
                            s.widths.clear();
                            s.controller
                        });
                        tick(controller);
                        return 0;
                    }
                    let action = match e.widget {
                        Widget::Network => e.prefs.key(Field::NetworkClick),
                        Widget::Weather => e.prefs.key(Field::WeatherClick),
                        Widget::Hardware => match e.prefs.key(Field::Component) {
                            "cpu" | "gpu" => e.prefs.key(Field::ProcessorClick),
                            "ram" | "vram" => e.prefs.key(Field::MemoryClick),
                            _ => "none",
                        },
                        Widget::Batteries => e.prefs.key(Field::BatteryClick),
                        Widget::Spacer | Widget::Music | Widget::Fold | Widget::Divider => "none",
                    };
                    if action == "bluetooth" {
                        open_bluetooth(hwnd);
                    }
                    if action == "taskmgr" {
                        crate::taskmgr::open(hwnd);
                    }
                    let url = match action {
                        "yandex" => STATE.with(|slot| {
                            Some(
                                slot.borrow().as_ref()?.weather[e.prefs.index(Field::Provider)]
                                    .yandex_url
                                    .clone(),
                            )
                        }),
                        "speedtest" => Some("https://www.speedtest.net/".into()),
                        _ => None,
                    };
                    if let Some(url) = url {
                        ShellExecuteW(
                            hwnd,
                            w!("open"),
                            wide(&url).as_ptr(),
                            null(),
                            null(),
                            SW_SHOWNORMAL,
                        );
                    }
                }
            }
            WM_CANCELMODE | WM_CAPTURECHANGED => {
                clear_press(hwnd);
            }
            WM_RBUTTONDOWN => {
                clear_press(hwnd);
                SetCapture(hwnd);
            }
            WM_RBUTTONUP => {
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                let mut pt = POINT {
                    x: lparam as i16 as i32,
                    y: (lparam >> 16) as i16 as i32,
                };
                windows_sys::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut pt);
                request_menu(pt);
            }
            WM_CONTEXTMENU => {
                let mut pt = POINT {
                    x: lparam as i16 as i32,
                    y: (lparam >> 16) as i16 as i32,
                };
                if lparam == -1 {
                    GetCursorPos(&mut pt);
                }
                request_menu(pt);
            }
            OPEN_MENU => {
                menu(POINT {
                    x: wparam as i32,
                    y: lparam as i32,
                });
                STATE.with(|s| {
                    if let Some(s) = s.borrow_mut().as_mut() {
                        s.menu_pending = false;
                    }
                });
            }
            TRAY_EVENT if lparam as u32 == WM_LBUTTONUP => open_editor(),
            TRAY_EVENT if matches!(lparam as u32, WM_RBUTTONUP | WM_CONTEXTMENU) => {
                let mut pt = POINT::default();
                GetCursorPos(&mut pt);
                request_menu(pt);
            }
            WM_ERASEBKGND => return 1,
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => {
                STATE.with(|s| {
                    if let Some(s) = s.borrow_mut().as_mut() {
                        if msg == WM_SETTINGCHANGE && s.widgets.language.activate() {
                            s.refresh_language();
                        }
                        s.light = paint::light_theme();
                        s.theme_changed = true;
                        s.repaint = true;
                    }
                });
            }
            WM_DESTROY => {
                if controller() == Some(hwnd) {
                    DeregisterShellHookWindow(hwnd);
                    let windows = STATE.with(|slot| {
                        let s = slot.borrow();
                        let z = &s.as_ref().unwrap().zones;
                        z.iter()
                            .flat_map(|w| [w.child, w.popup])
                            .filter(|&w| w != hwnd && !w.is_null())
                            .collect::<Vec<_>>()
                    });
                    for w in windows {
                        if !w.is_null() {
                            DestroyWindow(w);
                        }
                    }
                    notification(hwnd, NIM_DELETE);
                    PostQuitMessage(0);
                } else {
                    STATE.with(|slot| {
                        if let Some(s) = slot.borrow_mut().as_mut() {
                            for s in &mut s.zones {
                                if s.child == hwnd {
                                    s.child = null_mut();
                                }
                                if s.surface == hwnd {
                                    s.surface = null_mut();
                                }
                            }
                        }
                    });
                }
            }
            _ => {
                let handled = STATE.with(|slot| {
                    let Ok(mut state) = slot.try_borrow_mut() else {
                        return false;
                    };
                    let Some(s) = state.as_mut() else {
                        return false;
                    };
                    if s.explorer_restart != 0 && msg == s.explorer_restart {
                        s.notify_icon = false;
                        return true;
                    }
                    if s.controller == hwnd && s.shell_event != 0 && msg == s.shell_event {
                        if matches!(
                            wparam as u32,
                            HSHELL_WINDOWCREATED | HSHELL_WINDOWDESTROYED | HSHELL_WINDOWREPLACED
                        ) {
                            let _ = s.button_refresh.try_send(());
                        }
                        return true;
                    }
                    false
                });
                if !handled {
                    return DefWindowProcW(hwnd, msg, wparam, lparam);
                }
            }
        }
        0
    }
}

fn controller() -> Option<HWND> {
    STATE.with(|slot| slot.borrow().as_ref().map(|s| s.controller))
}

fn apply_widgets(value: Settings) {
    STATE.with(|slot| {
        slot.borrow_mut()
            .as_mut()
            .unwrap()
            .apply_widgets(value, false);
    });
    if let Some(hwnd) = controller() {
        tick(hwnd);
    }
}

fn needs_storage(settings: &Settings) -> bool {
    settings.entries.iter().any(|e| {
        e.widget == Widget::Hardware
            && (matches!(e.prefs.key(Field::Component), "ssd" | "hdd")
                || e.prefs.key(Field::Component) == "ram"
                    && e.prefs.key(Field::Reading) == "temperature")
    })
}

fn needs_music(settings: &Settings) -> bool {
    settings
        .entries
        .iter()
        .any(|e| e.enabled && e.widget == Widget::Music)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn music_body_opens_only_the_displayed_session_and_disabled_buttons_stay_inert() {
        let mut settings = Settings::default();
        let id = settings.add("music", None, 0).unwrap();
        let entry = *settings.entries.iter().find(|e| e.id == id).unwrap();
        let (cells, width, height) =
            taskbar::arrange_cells(&[(Tile::Widget(0), 240)], 40, 240, 96, settings.battery());
        let layout = Layout {
            x: 0,
            y: 0,
            width,
            height,
            cells,
            dpi: 96,
            on_bar: true,
        };
        let empty = [paint::Reading::music(entry, None)];
        assert!(hit(&layout, &settings, &empty, 1, 20).is_none());
        let active = [paint::Reading::music(
            entry,
            Some(music::Snapshot {
                id: 7,
                metadata: Default::default(),
                playback: Default::default(),
                progress: Default::default(),
            }),
        )];
        let geometry = active[0]
            .music
            .as_ref()
            .unwrap()
            .geometry(layout.cells[0], 96);
        for x in [
            1,
            geometry.track.left,
            geometry.track.right - 1,
            geometry.button(music::Control::Previous).right,
            width - 1,
        ] {
            assert_eq!(
                hit(&layout, &settings, &active, x, 20).unwrap().music,
                Some((7, music::Action::OpenPlayer))
            );
        }
        for button in music::Control::ALL {
            let rect = geometry.button(button);
            assert!(
                hit(
                    &layout,
                    &settings,
                    &active,
                    (rect.left + rect.right) / 2,
                    20
                )
                .is_none()
            );
        }
    }
}
