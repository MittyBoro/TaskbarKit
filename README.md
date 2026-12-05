<p align="center"><img src="assets/taskbarkit.png" width="96" height="96" alt=""></p>

<h1 align="center">TaskbarKit</h1>

**English** · [Русский](README.ru.md)

TaskbarKit puts weather, network speeds, CPU and GPU readings, memory, disk usage and wireless device batteries on the Windows 11 taskbar. Use the widget editor to arrange panels on either side of Start and choose which displays show them.

TaskbarKit was developed with AI using OpenAI Codex.

![Taskbar showing weather, two network adapters, CPU and GPU readings, and memory usage](docs/images/taskbar-en.png)

![Weather and battery levels for a phone, headphones, mouse and keyboard](docs/images/weather-and-charge-en.png)

## Quick start

1. Extract the entire `TaskbarKit-win-x64.zip` archive to a permanent folder. Keep `TaskbarKit.exe` and the `Editor\` folder together.
2. Run `TaskbarKit.exe` and click its notification area icon to open the editor. The editor requires **Windows App Runtime 2.7 x64**. Use the x64 installer listed under version 2.7.0. [Microsoft downloads](https://learn.microsoft.com/windows/apps/windows-app-sdk/downloads).
3. Select a panel and choose **Add widget**. Drag a widget to the top or bottom half of the strip, or to the middle for full height. Click it to edit its settings. To launch at sign-in, enable **Start TaskbarKit when I sign in**.

Right-click the tray icon to open the widget editor, refresh readings or exit.

![TaskbarKit tray menu in English with commands for the editor, refresh and exit](docs/images/tray-menu-en.png)

## Language

The editor’s **Language** setting defaults to **System default**. TaskbarKit uses Russian when the Windows display language is Russian and English for other languages. Choose **English** or **Русский** to override it. The setting takes effect immediately and is saved for the next launch.

## Widgets

| Widget | Readings |
| --- | --- |
| Weather | Temperature alone or temperature and a description. Supports Yandex Weather and Open-Meteo. |
| Connection | Download / upload for one adapter, side by side or on separate lines. |
| CPU and GPU | Load, temperature, clock speed or current / maximum clock speed. |
| RAM, VRAM, SSD and HDD | Used capacity, percentage, used / total capacity or temperature when a sensor is available. |
| Device batteries | Show Bluetooth and Logitech USB receiver devices that report their charge. Sort by charge and limit the device count in the editor. Percentages of 20% or less appear in red. |

To change the weather location, edit `%LOCALAPPDATA%\TaskbarKit\weather-city.txt` and choose **Refresh** in the tray menu. For device support, click actions, updates and troubleshooting, see the [user guide](docs/usage.md).

## Build and contribute

Run `.\build.ps1` from PowerShell on Windows x64. The distribution is written to `target\TaskbarKit-win-x64.zip`.

- [Development and build instructions](CONTRIBUTING.md)
- [Project conventions](AGENTS.md)
- [Release checklist](docs/release.md)

## License

TaskbarKit is distributed under the [MIT License](LICENSE). Third-party components retain their own licenses.
