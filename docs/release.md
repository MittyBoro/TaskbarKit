# Preparing a Windows x64 release

**English** · [Русский](release.ru.md)

## Before building

- Choose the release version. Check the Rust package version in [Cargo.toml](../Cargo.toml), its entry in [Cargo.lock](../Cargo.lock) and both the numeric and string EXE versions in [assets/app.rc](../assets/app.rc). Describe user-visible changes and known hardware limitations in the release notes.
- Before the first public release, the owner should choose a license and check weather-provider terms, rights to included assets and third-party notices.
- The source distribution contains the Rust and WinUI sources, resources, documentation, build script and both lockfiles. Review the file list. Local EXEs, extracted editors, run logs, caches and personal settings belong on the development machine.

## Build and verify the archive

Install the [build tools](../CONTRIBUTING.md) and run these commands from the repository root in PowerShell. Continue after each command succeeds.

```powershell
$env:CARGO_HOME = Join-Path $PWD 'target\cargo-home'
cargo fmt --check
cargo test --locked
.\build.ps1
Get-FileHash -LiteralPath .\target\TaskbarKit-win-x64.zip -Algorithm SHA256
```

Publish `target\TaskbarKit-win-x64.zip` and record the SHA-256 of that exact file. Its root contains `TaskbarKit.exe` and `Editor\`. The editor needs its adjacent resources, including `resources.pri`, `App.xbf`, `MainWindow.xbf` and `WidgetCard.xbf`. The [packaging script](../build.ps1) checks that they exist.

## Test the extracted copy

| Action | Expected result |
| --- | --- |
| On Windows 11 x64, exit the previous copy, extract to a new folder and run the main EXE. | The tray icon appears and widgets occupy their configured taskbar zones. |
| With Windows App Runtime 2.7 x64 installed, open the editor from the tray, move a widget between strips, try top, bottom and full-height placement, disable it and restart. | The taskbar reflects changes, the layout survives a restart and the editor opens again. |
| Switch between English, Russian and System default in the editor. | Labels, menus and readings follow the selection. Device and custom panel names retain their spelling. The preference survives a restart. |
| Add two connections and two CPU cards. Choose different readings, disable one icon and change the size and side. | Each instance keeps its settings. Compact network mode has spaces around the slash. Full-height mode uses two lines. Removed widgets remain available in the library. |
| Check devices on available hardware, hide and restore one in the editor, then reconnect it. | It returns to its former position. Clicking performs the configured action. |
| Enable and disable startup, then choose **Exit**. | Startup reflects the current user’s registration. The tray icon and strips disappear on exit. |

For a first release, test the published package on a clean Windows 11 x64 installation with the runtime installed. Record the Windows builds, receivers and sensors actually tested. Include the ZIP filename, SHA-256 and [quick-start instructions](../README.md) with the download.
