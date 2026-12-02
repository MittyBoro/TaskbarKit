use crate::{
    devices::{Apartment, Device, Reader, Source},
    hardware::{self, Sensors},
    network::{self, Speed},
    order::Order,
    paint,
    taskbar::{self, Layout},
    tooltips::Tooltips,
    weather::{self, Weather},
};
use crate::{
    editor,
    widgets::{Settings, Tile, Widget},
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

const TRAY_EVENT: u32 = WM_APP + 1;
const OPEN_MENU: u32 = WM_APP + 2;
enum Update {
    Devices(Result<Vec<Device>, String>),
    Buttons(Option<(i32, i32)>),
    Weather(&'static str, Weather),
    Speed(Speed),
    Sensors(Sensors),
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
    hovered: Option<usize>,
}
impl ZoneWindow {
    fn new(popup: HWND) -> Self {
        Self {
            popup,
            surface: popup,
            child: null_mut(),
            retry_child: Instant::now(),
            layout: None,
            hovered: None,
        }
    }
}
struct State {
    updates: Receiver<Update>,
    editor_requests: Receiver<editor::DeviceRequest>,
    editor_sender: Sender<editor::DeviceRequest>,
    refresh: Sender<()>,
    weather_refresh: Sender<()>,
    weather: Weather,
    speed: Speed,
    sensors: Sensors,
    cpu: Option<i32>,
    cpu_seen: Option<Instant>,
    connected: Vec<Device>,
    devices: Vec<Device>,
    order: Order,
    widgets: Settings,
    press: Option<Press>,
    status: String,
    edge: Option<(i32, i32)>,
    zones: [ZoneWindow; 2],
    widths: Vec<i32>,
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
    fn zone(&self, hwnd: HWND) -> Option<Zone> {
        [Zone::Left, Zone::Right]
            .into_iter()
            .find(|&z| self.zones[z as usize].surface == hwnd)
    }

    fn update_visible(&mut self) -> bool {
        self.order.apply(&mut self.connected);
        let devices: Vec<_> = self
            .connected
            .iter()
            .filter(|d| self.order.is_visible(&d.id))
            .cloned()
            .collect();
        let _ = self.order.save();
        if self.devices == devices {
            return false;
        }
        self.devices = devices;
        true
    }

    fn empty_label(&self) -> &str {
        if self.connected.is_empty() {
            &self.status
        } else {
            "Все подключённые устройства скрыты"
        }
    }
}

thread_local! { static STATE: RefCell<Option<State>> = const { RefCell::new(None) }; }
thread_local! { static TIPS: RefCell<[Option<Tooltips>;2]> = const { RefCell::new([None,None]) }; }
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
    let mut next_scan = Instant::now();
    loop {
        if Instant::now() >= next_scan {
            let data = reader.scan().map_err(|e| e.to_string());
            if updates.send(Update::Devices(data)).is_err() {
                break;
            }
            next_scan = Instant::now() + Duration::from_secs(15);
        }
        if updates
            .send(Update::Buttons(taskbar::button_bounds()))
            .is_err()
        {
            break;
        }
        match requests.recv_timeout(Duration::from_secs(3)) {
            Ok(()) => next_scan = Instant::now(),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => (),
        }
    }
}

fn popup_window(instance: HINSTANCE, zone: Zone) -> std::io::Result<HWND> {
    unsafe {
        let class = zone.class();
        let wc = WNDCLASSW {
            hInstance: instance,
            lpszClassName: class,
            lpfnWndProc: Some(wnd_proc),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: LoadIconW(instance, 1usize as *const u16),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED,
            class,
            if zone == Zone::Left {
                w!("Погода TaskbarKit")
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
        let hwnd = popup_window(instance, Zone::Right)?;
        let left = popup_window(instance, Zone::Left)?;
        let (send, updates) = mpsc::channel();
        let (editor_sender, editor_requests) = mpsc::channel();
        let (refresh, requests) = mpsc::channel();
        let (weather_refresh, weather_requests) = mpsc::channel();
        STATE.with(|s| {
            *s.borrow_mut() = Some(State {
                updates,
                editor_sender,
                editor_requests,
                refresh,
                weather_refresh,
                weather: Weather::default(),
                speed: Speed::default(),
                sensors: Sensors::default(),
                cpu: None,
                cpu_seen: None,
                connected: Vec::new(),
                devices: Vec::new(),
                order: Order::load(),
                widgets: Settings::load(),
                press: None,
                status: "Поиск устройств…".into(),
                edge: None,
                zones: [ZoneWindow::new(left), ZoneWindow::new(hwnd)],
                widths: Vec::new(),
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
            *tips.borrow_mut() = [Some(Tooltips::new(left)), Some(Tooltips::new(hwnd))]
        });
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
        let weather_updates = send.clone();
        thread::Builder::new()
            .name("Weather".into())
            .spawn(move || {
                weather::run(weather_requests, |source, value| {
                    weather_updates.send(Update::Weather(source, value)).is_ok()
                })
            })?;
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

fn notification(hwnd: HWND, add: bool) -> bool {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: TRAY_EVENT,
        ..Default::default()
    };
    let tip = wide("TaskbarKit — индикаторы панели задач");
    data.szTip[..tip.len()].copy_from_slice(&tip);
    unsafe {
        if add {
            data.hIcon = LoadIconW(GetModuleHandleW(null()), 1usize as *const u16);
        }
        let ok = Shell_NotifyIconW(if add { NIM_ADD } else { NIM_DELETE }, &data) != 0;
        ok
    }
}

fn display_window(zone: Zone, controller: HWND, layout: Option<&Layout>) -> HWND {
    if !layout.is_some_and(|l| l.on_bar) {
        return controller;
    }
    unsafe {
        let bar = taskbar::shell();
        if bar.is_null() {
            return controller;
        }
        let (child, retry) = STATE.with(|slot| {
            let slot = slot.borrow();
            let s = slot.as_ref().unwrap();
            (
                s.zones[zone as usize].child,
                s.zones[zone as usize].retry_child,
            )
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
            zone.class(),
            if zone == Zone::Left {
                w!("Погода TaskbarKit")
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
            let s = &mut s.zones[zone as usize];
            s.child = child;
            if child.is_null() {
                s.retry_child = Instant::now() + Duration::from_secs(10);
            }
        });
        if child.is_null() { controller } else { child }
    }
}

fn tick(hwnd: HWND) {
    let (layouts, redraw, metrics_changed, tray_present, title, theme) =
        STATE.with(|slot| {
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
                    metrics_changed = true;
                    title_changed = true;
                }
            }
            while let Ok(update) = s.updates.try_recv() {
                match update {
                    Update::Speed(speed) => {
                        if speed != s.speed {
                            let old = s.speed.rows(s.widgets.network);
                            let new = speed.rows(s.widgets.network);
                            redraw |= old.iter().zip(&new).any(|(a, b)| a.name != b.name);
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
                    Update::Buttons(edge) => s.edge = edge,
                    Update::Weather(source, value) => {
                        if source == s.widgets.preferences.weather().0 && value != s.weather {
                            s.weather = value;
                            redraw = true;
                            title_changed = true;
                        }
                    }
                    Update::Devices(data) => {
                        let (devices, status) = match data {
                            Ok(v) => (v, "Нет подключённых беспроводных устройств".into()),
                            Err(e) => (Vec::new(), format!("Ошибка чтения устройств: {e}")),
                        };
                        let was_empty = s.connected.is_empty();
                        s.connected = devices;
                        if s.update_visible()
                            || was_empty != s.connected.is_empty()
                            || status != s.status
                        {
                            s.status = status;
                            title_changed = true;
                            redraw = true;
                        }
                    }
                }
            }
            while let Ok(request) = s.editor_requests.try_recv() {
                let mut error = None;
                if let Some((id, target)) = request.movement {
                    if [id.as_str(), target.as_str()]
                        .into_iter()
                        .all(|key| s.connected.iter().any(|d| d.id == key))
                    {
                        s.order.move_to(&id, &target);
                        error = s.order.save().err().map(|e| e.to_string());
                        redraw |= s.update_visible();
                        title_changed |= redraw;
                    } else {
                        error = Some("Список устройств изменился.".into());
                    }
                }
                let devices = s
                    .connected
                    .iter()
                    .map(|d| (d.id.clone(), d.name.clone()))
                    .collect();
                let _ = request.reply.send((devices, error));
            }
            let title = title_changed.then(|| {
            let devices = if s.devices.is_empty() {
                s.empty_label().to_owned()
            } else {
                s.devices
                    .iter()
                    .map(|d| format!("{} {}", d.name, d.charge()))
                    .collect::<Vec<_>>()
                    .join(" · ")
            };
            let [top, bottom] = s.speed.rows(s.widgets.network);
            let [ram, vram] = s.sensors.memory_rows(s.widgets.preferences);
            let columns: Vec<_> = s
                .widgets
                .preferences
                .columns()
                .map(|metric| s.sensors.processor_column(metric, s.cpu))
                .collect();
            let row = |index: usize| {
                columns
                    .iter()
                    .map(|c| c[index].as_str())
                    .collect::<Vec<_>>()
                    .join("  ")
            };
            format!(
                "{} · {} · {} {} · {} {} · CPU {} · GPU {} · ОЗУ {ram} · VRAM NVIDIA {vram} · {}",
                s.weather.temperature,
                s.weather.condition,
                top.name, top.rate, bottom.name, bottom.rate,
                row(0),
                row(1),
                devices
            )
        });
            let dpi = taskbar::dpi();
            if redraw || widths_changed || dpi != s.dpi {
                s.widths = paint::widths(
                    &s.devices,
                    &s.weather,
                    s.sensors,
                    dpi,
                    s.widgets.preferences,
                );
                s.dpi = dpi;
            }
            let next = taskbar::positions(&s.widgets.tiles(&s.widths), dpi, s.edge);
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
        let (left, right) = match layouts {
            Some(pair) => pair,
            None => (None, None),
        };
        update_zone(Zone::Left, left, redraw, metrics_changed);
        update_zone(Zone::Right, right, redraw, metrics_changed);
        if !tray_present && notification(hwnd, true) {
            STATE.with(|s| s.borrow_mut().as_mut().unwrap().notify_icon = true);
        }
    }
}

fn update_zone(zone: Zone, mut next: Option<Layout>, redraw: bool, content_changed: bool) {
    let index = zone as usize;
    let hwnd = STATE.with(|s| s.borrow().as_ref().unwrap().zones[index].popup);
    unsafe {
        let surface = display_window(zone, hwnd, next.as_ref());
        if surface == hwnd {
            if let Some(layout) = next.as_mut() {
                taskbar::avoid_flyout(layout);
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
            let (devices, weather_tip, network_tip) = STATE.with(|slot| {
                let s = slot.borrow();
                let s = s.as_ref().unwrap();
                let [top, bottom] = s.speed.rows(s.widgets.network);
                let network_tip = format!(
                    "Исходящий / входящий трафик\nСверху — {}\nСнизу — {}",
                    top.name, bottom.name
                );
                (s.devices.clone(), s.weather.tooltip.clone(), network_tip)
            });
            TIPS.with(|tips| {
                if let Some(t) = tips.borrow_mut()[index].as_mut() {
                    t.update(next.as_ref(), &devices, &weather_tip, &network_tip);
                }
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
            } else if taskbar::covers_strip(l, surface) {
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
                let under_pointer = (WindowFromPoint(pt) == surface)
                    .then(|| hit(l, pt.x - l.x, pt.y - l.y))
                    .flatten();
                STATE.with(|slot| {
                    slot.borrow_mut().as_mut().unwrap().zones[index].hovered = under_pointer
                });
                render(surface);
            }
        } else if previous.is_some() {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn hit(layout: &Layout, x: i32, y: i32) -> Option<usize> {
    layout.cells.iter().position(|c| c.contains(x, y))
}

fn render(hwnd: HWND) {
    let frame = STATE.with(|slot| {
        let slot = slot.borrow();
        let s = slot.as_ref()?;
        let zone = s.zone(hwnd)?;
        let z = &s.zones[zone as usize];
        Some((
            z.layout.clone()?,
            s.devices.clone(),
            Some((
                s.weather.clone(),
                s.speed.rows(s.widgets.network),
                s.cpu,
                s.sensors,
            )),
            s.widgets.preferences,
            s.light,
            z.hovered,
        ))
    });
    if let Some((layout, devices, weather, prefs, light, hovered)) = frame {
        if !paint::present(
            hwnd,
            &layout,
            &devices,
            weather
                .as_ref()
                .map(|(weather, speed, cpu, sensors)| (weather, speed, *cpu, *sensors)),
            prefs,
            light,
            hovered,
        ) {
            STATE.with(|slot| slot.borrow_mut().as_mut().unwrap().repaint = true);
        }
    }
}

fn item_at(hwnd: HWND, lparam: LPARAM) -> Option<usize> {
    STATE.with(|slot| {
        let slot = slot.borrow();
        let s = slot.as_ref()?;
        hit(
            s.zones[s.zone(hwnd)? as usize].layout.as_ref()?,
            lparam as i16 as i32,
            (lparam >> 16) as i16 as i32,
        )
    })
}

fn hover(hwnd: HWND, item: Option<usize>) {
    let changed = STATE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(s) = slot.as_mut() else { return false };
        let Some(z) = s.zone(hwnd) else { return false };
        std::mem::replace(&mut s.zones[z as usize].hovered, item) != item
    });
    if changed {
        render(hwnd);
    }
}

#[derive(Copy, Clone)]
struct Press {
    zone: Zone,
    from: usize,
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
        let threshold = |metric| unsafe { GetSystemMetricsForDpi(metric, s.dpi).max(1) };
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
            if let Some(t) = tips.borrow()[p.zone as usize].as_ref() {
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
    const FIRST_DEVICE: usize = 10;
    struct MenuDevice {
        id: String,
        name: String,
        detail: String,
        checked: bool,
    }

    let (items, empty_label) = STATE.with(|slot| {
        let slot = slot.borrow();
        let s = slot.as_ref().unwrap();
        let mut items: Vec<_> = s
            .connected
            .iter()
            .map(|d| MenuDevice {
                id: d.id.clone(),
                name: d.name.clone(),
                detail: d
                    .level
                    .map(|n| format!("{n}%"))
                    .unwrap_or_else(|| "заряд неизвестен".into()),
                checked: s.order.is_visible(&d.id),
            })
            .collect();
        for (id, name) in s.order.hidden() {
            if !s.connected.iter().any(|d| d.id == id) {
                items.push(MenuDevice {
                    id: id.into(),
                    name: name.into(),
                    detail: "не подключено".into(),
                    checked: false,
                });
            }
        }
        (items, s.empty_label().to_owned())
    });
    unsafe {
        use crate::popup::{Row, choose};
        let mut rows = Vec::new();
        if items.is_empty() {
            let mut row = Row::new(0, empty_label, "");
            row.disabled = true;
            rows.push(row);
        }
        for (i, item) in items.iter().enumerate() {
            let mut row = Row::new(FIRST_DEVICE + i, &item.name, "");
            row.checked = item.checked;
            row.detail = item.detail.clone();
            rows.push(row);
        }
        rows.extend([
            Row::separator(),
            Row::new(3, "Редактор виджетов…", "\u{e713}"),
            Row::new(1, "Обновить", "\u{e72c}"),
            Row::new(2, "Выход", "\u{e7e8}"),
        ]);
        let command = choose(position, &rows, 255, taskbar::dpi());
        if let Some(item) = (command as usize)
            .checked_sub(FIRST_DEVICE)
            .and_then(|i| items.get(i))
        {
            STATE.with(|slot| {
                let mut slot = slot.borrow_mut();
                let s = slot.as_mut().unwrap();
                s.order
                    .set_hidden(&item.id, item.checked.then_some(item.name.as_str()));
                s.update_visible();
                s.repaint = true;
            });
            if let Some(owner) = controller() {
                tick(owner);
            }
        }
        match command {
            3 => open_editor(),
            1 => STATE.with(|s| {
                let state = s.borrow();
                let state = state.as_ref().unwrap();
                let _ = state.refresh.send(());
                let _ = state.weather_refresh.send(());
            }),
            2 => {
                if let Some(controller) = controller() {
                    PostMessageW(controller, WM_CLOSE, 0, 0);
                }
            }
            _ => (),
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
            WM_TIMER if wparam == 1 => {
                // A background taskbar child may miss the button-up outside its window.
                let pressed_surface = STATE.with(|slot| {
                    let slot = slot.borrow();
                    let s = slot.as_ref()?;
                    s.press.map(|p| s.zones[p.zone as usize].surface)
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
                        slot.borrow_mut().as_mut().unwrap().press = Some(Press {
                            zone,
                            from,
                            start: (lparam as i16 as i32, (lparam >> 16) as i16 as i32),
                        })
                    });
                    TIPS.with(|tips| {
                        if let Some(t) = tips.borrow()[zone as usize].as_ref() {
                            t.enable(false);
                        }
                    });
                }
            }
            WM_LBUTTONUP => {
                cancel_moved_click(hwnd, lparam);
                let Some(p) = clear_press(hwnd) else { return 0 };
                let clicked = item_at(hwnd, lparam).filter(|&i| i == p.from);
                let tile = STATE.with(|slot| {
                    let s = slot.borrow();
                    Some(
                        s.as_ref()?.zones[p.zone as usize]
                            .layout
                            .as_ref()?
                            .cells
                            .get(clicked?)?
                            .tile,
                    )
                });
                if let Some(Tile::Widget(kind)) = tile {
                    use crate::widgets::Field;
                    let prefs = STATE.with(|s| s.borrow().as_ref().unwrap().widgets.preferences);
                    let action = match kind {
                        Widget::Network => prefs.key(Field::NetworkClick),
                        Widget::Processors => prefs.key(Field::ProcessorClick),
                        Widget::Memory => prefs.key(Field::MemoryClick),
                        _ => "none",
                    };
                    if action == "taskmgr" {
                        crate::taskmgr::open(hwnd, kind);
                    }
                    let url = match kind {
                        Widget::Weather if prefs.key(Field::WeatherClick) == "yandex" => STATE
                            .with(|slot| Some(slot.borrow().as_ref()?.weather.yandex_url.clone())),
                        Widget::Network if action == "speedtest" => {
                            Some("https://www.speedtest.net/".into())
                        }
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
                let source = tile.and_then(Tile::device).and_then(|i| {
                    STATE.with(|slot| Some(slot.borrow().as_ref()?.devices.get(i)?.source))
                });
                match source {
                    Some(Source::Bluetooth) => open_bluetooth(hwnd),
                    Some(Source::Receiver(app)) => app.open(),
                    None => (),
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
                        s.light = paint::light_theme();
                        s.theme_changed = true;
                        s.repaint = true;
                    }
                });
            }
            WM_DESTROY => {
                if controller() == Some(hwnd) {
                    let windows = STATE.with(|slot| {
                        let s = slot.borrow();
                        let z = &s.as_ref().unwrap().zones;
                        [z[0].child, z[1].child, z[0].popup]
                    });
                    for w in windows {
                        if !w.is_null() {
                            DestroyWindow(w);
                        }
                    }
                    notification(hwnd, false);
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
                let restarted = STATE.with(|s| {
                    s.try_borrow().ok().is_some_and(|s| {
                        s.as_ref()
                            .is_some_and(|s| s.explorer_restart != 0 && s.explorer_restart == msg)
                    })
                });
                if restarted {
                    STATE.with(|s| s.borrow_mut().as_mut().unwrap().notify_icon = false);
                } else {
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
        let mut slot = slot.borrow_mut();
        let s = slot.as_mut().unwrap();
        if s.widgets.preferences.weather().0 != value.preferences.weather().0 {
            s.weather = Weather::default();
        }
        if s.widgets.preferences.weather() != value.preferences.weather() {
            let _ = s.weather_refresh.send(());
        }
        s.widgets = value;
        s.repaint = true;
    });
    if let Some(hwnd) = controller() {
        tick(hwnd);
    }
}
