# Developing TaskbarKit

**English** · [Русский](CONTRIBUTING.ru.md)

## Build environment

Use Windows x64, stable Rust targeting `x86_64-pc-windows-msvc`, Visual Studio C++ x64 Build Tools and the Windows SDK. The Rust package uses edition 2024. Put `cargo` on `PATH`. If the linker cannot be found, start PowerShell from the x64 Native Tools Command Prompt. The build looks for `rc.exe` on `PATH` and then in the installed Windows SDK.

Run the following command from the repository root. The first full build requires access to Cargo, NuGet and the .NET SDK download server.

```powershell
.\build.ps1
```

The script builds Rust with `--release --locked`, restores the C# packages with `--locked-mode` and publishes the editor with Native AOT. It downloads the pinned .NET SDK into `target\build-tools`, checks its SHA-512 hash and keeps the .NET and NuGet caches there. Cargo uses `target\cargo-home` and intermediate editor files go into `target\winui`. [Build script and pinned versions](build.ps1).

The Windows ZIP includes the repository's `LICENSE` alongside `TaskbarKit.exe` and the `Editor` folder.

## Verify a change

```powershell
$env:CARGO_HOME = Join-Path $PWD 'target\cargo-home'
cargo fmt --check
cargo test --locked
```

With the cache populated, tests can run with `cargo test --locked --offline`. They cover layout migration, language selection, adapter selection, device order, reading formats and startup registration. For UI checks, extract the ZIP to a separate folder. Exit any running instance using its tray menu, run the extracted EXE and open the editor from the tray so it receives the application state. [Distribution checks](docs/release.md).

## Source map

| Area | Entry points |
| --- | --- |
| Widgets, settings and migration | [widgets.rs](src/widgets.rs) defines stable keys, field order, choices and layouts. [language.rs](src/language.rs) resolves the saved language preference. |
| Tray events, clicks and readings | [ui.rs](src/ui.rs) consumes background updates, [taskbar.rs](src/taskbar.rs) places strips and [paint.rs](src/paint.rs) measures and draws cells. |
| Menus, tooltips and system actions | [popup.rs](src/popup.rs), [tooltips.rs](src/tooltips.rs), [taskmgr.rs](src/taskmgr.rs) and [startup.rs](src/startup.rs). |
| Weather, network and hardware counters | [weather.rs](src/weather.rs), [network.rs](src/network.rs) and [hardware.rs](src/hardware.rs). |
| Devices and order | [devices.rs](src/devices.rs) combines Bluetooth, [PnP](src/pnp.rs) and [Logitech HID++](src/logitech.rs) results. [order.rs](src/order.rs) persists ordering and visibility. |
| WinUI 3 editor | [editor.rs](src/editor.rs) launches the editor and handles commands. [Session.cs](ui/Session.cs) describes the protocol. [MainWindow](ui/MainWindow.xaml) and [WidgetCard](ui/WidgetCard.xaml) present the cards. |

Rust sends the initial state to the child process on stdin. The editor writes commands to stdout as UTF-8 JSON, one object per line. After each command Rust returns the current state and an optional error. Coordinate new fields with the C# types and Native AOT serialization. Editor diagnostics written to stdout would enter this protocol.

Keep widget and preference keys compatible across releases. When changing the schema, load an older saved layout, save the active selections and read it again. [Settings and upgrades](docs/usage.md).

For bug reports, include the Windows and TaskbarKit versions, display scale, steps to reproduce and expected result. For missing hardware readings, include the device model and connection type. For layout problems, include a taskbar screenshot at the affected scale.
