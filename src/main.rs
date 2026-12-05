#![windows_subsystem = "windows"]

mod backup;
mod devices;
mod editor;
mod fold;
mod hardware;
mod language;
mod logitech;
mod music;
mod network;
mod order;
mod paint;
mod pnp;
mod popup;
mod profile;
mod startup;
mod taskbar;
mod taskmgr;
mod tooltips;
mod ui;
mod weather;
mod widgets;

fn main() {
    widgets::Settings::load().language.activate();
    let mut args = std::env::args_os().skip(1);
    let mode = args.next();
    if mode.as_ref().is_some_and(|arg| arg == "--install-sensors") {
        if let Err(e) = hardware::install_sensor_task() {
            let msg: Vec<_> = format!(
                "{}: {e}\0",
                crate::language::pick(
                    "Could not configure sensor startup",
                    "Не удалось настроить запуск датчиков"
                )
            )
            .encode_utf16()
            .collect();
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                    std::ptr::null_mut(),
                    msg.as_ptr(),
                    windows_sys::core::w!("TaskbarKit"),
                    0x10,
                );
            }
        }
        return;
    }
    if mode.as_ref().is_some_and(|arg| arg == "--sensor-worker") {
        hardware::sensor_worker();
        return;
    }
    if mode.as_ref().is_some_and(|a| a == "--taskmgr-graph") {
        if let Some(pid) = args.next().and_then(|n| n.to_str()?.parse().ok())
            && let Some(graph) = args.next()
            && let Some(graph) = graph.to_str()
        {
            taskmgr::helper(pid, graph);
        }
        return;
    }
    if mode.is_some_and(|arg| arg == "--ryzen-sensor") {
        if let Some(pid) = args
            .next()
            .and_then(|n| n.to_str()?.parse::<u32>().ok())
            .filter(|&n| n != 0)
        {
            hardware::cpu_helper(pid);
        }
        return;
    }
    if !std::env::args_os().skip(1).any(|arg| arg == "--list") {
        if let Err(e) = ui::run() {
            let message: Vec<u16> = format!(
                "{}: {e}\0",
                crate::language::pick(
                    "Could not start the taskbar indicator",
                    "Не удалось запустить индикатор"
                )
            )
            .encode_utf16()
            .collect();
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                    std::ptr::null_mut(),
                    message.as_ptr(),
                    windows_sys::core::w!("TaskbarKit"),
                    0x10,
                );
            }
            std::process::exit(1);
        }
        return;
    }
    let _ = profile::migrate();
    let result = devices::Apartment::new().and_then(|_apartment| devices::Reader::default().scan());
    match result {
        Ok(mut list) => {
            let mut order = order::Order::load();
            let mut settings = widgets::Settings::load();
            settings.initialize_device_history(&order);
            order.apply(&mut list);
            let list = settings.visible_battery_devices(&list, |id| order.is_visible(id));
            println!(
                "{}: {}",
                crate::language::pick("Visible devices", "Отображается устройств"),
                list.len()
            );
            for d in list {
                println!(
                    "{}  {}  | {}",
                    d.name,
                    d.charge(),
                    match d.source {
                        devices::Source::Receiver => "USB Logitech",
                        devices::Source::Bluetooth => "Bluetooth",
                    }
                );
            }
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}
