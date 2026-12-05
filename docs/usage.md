# User guide

**English** · [Русский](usage.ru.md) · [Installation and quick start](../README.md)

## Application language

Open the editor from the tray and use **Language**. **System default** selects Russian for a Russian Windows display language and English otherwise. Select **English** or **Русский** to override it. The editor, tray and taskbar readings use the selected language. TaskbarKit saves the choice in `widgets.txt`. Panel names you enter and device names reported by Windows keep their original spelling.

## Device batteries

Every 15 seconds TaskbarKit checks connected Bluetooth Classic and Bluetooth LE devices and devices on compatible Logitech HID++ 2.0 receivers, including Logi Bolt. The taskbar shows only devices that report a charge. A reading of 0% counts. Percentages of 20% or less appear in muted red in either taskbar theme. Hover over a device to see its name and charge.

Open **Device batteries → Display** in the editor to choose a presentation.

| Mode | On the taskbar |
| --- | --- |
| Icons and percentages | Device icon with the charge beside it. |
| Icons only | Device icon. Hover for the percentage. |
| Battery fill | The fully opaque part of the icon grows from the bottom as charge increases. At 0% the entire icon is translucent. |
| Battery fill with percentage below | One row of device icons with the exact charge centered below each. |

Enable **Two rows** in any of the first three modes to stack the first two devices in one column, the next two in another, and so on. The default is one row. To mix presentations, add a second **Device batteries** widget and select its devices.

Under **Add widget → Batteries**, choose **Device batteries** for manual ordering or **Devices by charge** for automatic sorting. The sorted widget initially shows the device with the lowest charge. Choose **Lowest charge first** or **Highest charge first**, then set **Maximum devices** to a number from 1 to 10 or **Unlimited**. Expand **Select devices** to choose which devices to include. For example, **Lowest charge first** with a limit of **2** shows the two lowest readings among the selected devices. Under **On click**, choose **Bluetooth menu**, **Expand device list**, or **None**. Choose **Expand device list** to show every selected device with a charge reading on the clicked display. Click any device again to restore the limit.

In **Device batteries → Device order**, drag a device by its handle or name. The insertion line marks its destination. Turn the device switch off to hide it and on to restore it. Hidden and reconnected devices keep their positions after a restart. New devices go at the end.

Both battery widgets enable **Add new devices** by default. When TaskbarKit first discovers a device, the widget selects it automatically. Turn the switch off to select future devices yourself. Changing this setting preserves previous selections, including devices that are temporarily disconnected.

**On click** applies to all devices in a group. The default opens the Bluetooth menu in Windows Quick Settings. Select **None** to disable the action. Right-click a widget or the tray icon for **Widget editor…**, **Refresh** and **Exit**. The tray icon remains available with no devices connected. When space is tight, widgets fill the available width on their side of the taskbar and fade at the right edge. The strip resizes smoothly as apps open or close when Windows animations are enabled. Hidden widgets reappear as space becomes available. If Windows prevents embedding in Explorer, widgets appear above the taskbar and move aside for Quick Settings.

## Widget editor

Select a panel on the taskbar map to view its settings and widgets. The map includes panels assigned to disconnected monitors. The Windows icon and two app placeholders mark the **Start and apps** block. Double-click a panel to rename it. Drag panels to reorder them or move them across **Start and apps**. Moving that block to the left edge or center changes Windows taskbar alignment for the current user. The notification area and clock stay on the right.

**Add panel** creates an empty panel. Select **All displays**, **Primary display** or individual displays. To put the left panel on a second monitor only, select that display and clear the others. Monitor selections survive disconnection. Panel placement and widget order are shared across the selected displays. Adjacent left-aligned panels sit together at the left edge. Right-aligned panels group at the right edge in their configured order.

Each panel has its own alignment and **Add widget** menu. Right-click a panel on the map to clone or remove it. The clone appears beside the original with independent settings, widgets and device selections. Removing a panel that contains widgets requires confirmation.

Click a widget to configure it. Drag it within a strip or onto another panel on the map. Drop at the center height for a full-height column or near the top or bottom for a half-height widget. Drop on the upper or lower half of an existing widget to stack two readings. Drop at the side of a column to insert a separate one. Empty halves survive a restart. **Add widget → Spacer** inserts an 8-pixel gap at 100% scale across both rows. Drag the **↔** tile to place it.

Choose **Add widget → Collapse widgets** and drag the chevron in front of the first column you want to hide. Click the chevron on the taskbar to fold both rows to its right, up to the end of that panel. The left-pointing chevron folds the widgets and the right-pointing chevron opens them. TaskbarKit remembers the position of each chevron separately for each monitor and restores it on restart. If Windows animation effects are turned off, the change is immediate.

The **Invisible divider** takes up no space. Place it after the widgets you want to click. Clicking any of them toggles the widgets to its right in the same panel and overrides the clicked widget’s usual action. Each panel can contain one separator of either kind. Older layouts with several chevrons keep the first one in each panel.

A battery group moves as one widget. Switch **Show on taskbar** off to keep a hidden widget in the editor. **Remove from panel** or the **Remove widget** context command deletes that instance. Weather, network and hardware widgets have a separate icon switch. Choose **Open Task Manager** to launch Task Manager when you click the widget.

Use Tab to focus a widget. **Ctrl+←/→** reorders columns, **Ctrl+↑/↓** selects a half, **Ctrl+Enter** uses the full height and **Ctrl+Tab** moves the widget to another panel.

**Start TaskbarKit when I sign in** saves the running executable’s path for the current user. On the first manual launch, approve the administrator prompt to install the sensor collector in Program Files. TaskbarKit starts it through Task Scheduler on subsequent launches. To retry after cancelling or to update the collector, choose **Set up sensor access**. Installation requires an administrator account.

## Weather

For a full-height widget, select **Layout → One line** for a large temperature or **Two lines** for temperature and conditions. Half-height widgets show the temperature. The icon is optional. Widgets sharing a provider use the shortest interval selected for that provider.

The defaults are Tambov, Yandex Weather and a 15-minute refresh interval. Enter a city name in UTF-8 in `%LOCALAPPDATA%\TaskbarKit\weather-city.txt` and choose **Refresh**. TaskbarKit resolves the coordinates with Open-Meteo Geocoding and fetches current conditions from the selected provider. **On click** opens Yandex Weather for that location by default. Choose **None** to disable it. The reading provider is selected separately.

Available intervals are 5, 15, 30 and 60 minutes. After a failed request TaskbarKit retries in two minutes and can show the last reading for up to an hour. Its tooltip indicates that the refresh failed.

## Network speed

Each **Connection** widget tracks one adapter. Choose automatic VPN, Ethernet or Wi-Fi selection, or pin an adapter by name. TaskbarKit saves its Windows identifier. Compact mode shows download / upload, for example **17 / 7.9 KB/s**. Full-height mode shows download (↓) above upload (↑). Both use the same decimal unit (1 KB = 1,000 bytes), and the widget keeps a fixed width.

Counters update once a second. A dash appears while disconnected or before two samples are available. Zero means the adapter reported no traffic in the interval. Click actions include Speedtest, **Open Task Manager** and **None**.

## Music

In the widget editor, select a panel and choose **Add widget → Music**. The widget follows the current Windows media session. The cover appears first, followed by the artist and track title, then the playback buttons. If the description is too long to fit, it scrolls and fades out at the right edge. When you pause playback, the title finishes its current pass and stays at the beginning until playback resumes. A full-height widget shows elapsed time and total duration on the second line. A dash marks a time the player did not supply. Hover over the track to see the full description.

Use **Show cover** and **Show text** on the widget card to choose what appears beside the buttons. Turning off text hides the title and playback time.

Click anywhere outside the playback buttons to open the app for the current track. Use the buttons for the previous track, play or pause, and the next track. Windows reports which actions the player supports. When there is no active media session, the widget shows **No active media** and disables the controls.

## Hardware readings

Choose **CPU**, **GPU**, **RAM**, **VRAM**, **SSD** or **HDD** from **Add widget**, then select a reading. For example, add **CPU → Temperature** and **CPU → Load, %** as separate widgets. Each title identifies the component and reading. Drag to resize. Full-height widgets use a 16-pixel icon and 14-pixel text in logical pixels, scaled for Windows DPI. Memory temperature cards from older layouts are preserved.

| Component | Percentage | Current and maximum | Temperature |
| --- | --- | --- | --- |
| CPU | Windows CPU load | Average current logical processor clock and Windows-reported maximum, in GHz | AMD Ryzen collector with Ryzen Master SDK installed |
| GPU | Load on the first NVIDIA GPU | Graphics clock and maximum from NVML, in GHz | GPU core temperature from the NVIDIA driver |
| RAM | Share of usable Windows memory in use | Used memory and installed module capacity | Highest DIMM sensor reading published by Libre Hardware Monitor through WMI |
| VRAM | Dedicated NVIDIA memory in use | Used and total dedicated memory | Separate memory sensor when provided by NVML |
| SSD and HDD | Occupied space on the selected disk’s volumes | Used and total space across accessible formatted volumes | Storage reliability counter when provided by Windows |

For storage, choose the first available drive of the selected type or pin a specific drive. SSDs and HDDs share the same drive icon. The list refreshes after Windows is polled. When total capacity exceeds 1000 GB, both used and total space appear in TB (1 GB = 1024³ bytes, 1 TB = 1024 GB). For example, 512 GB used on a 2 TB drive appears as `0.5 TB` or `0.5/2 TB`. An actual zero is shown as a number and a missing reading as a dash.

## Device data sources

For Logitech receivers, TaskbarKit polls active devices directly over USB HID for their name, type and charge. For Bluetooth, it queries Windows.Devices.Bluetooth and matches Plug and Play battery properties by container ID or Bluetooth address. Headphones, mice, phones, keyboards and speakers use a Segoe Fluent Icons outline for their Windows category. Other devices use the system thumbnail from DeviceInformation.GetGlyphThumbnailAsync. If an icon is unavailable, the first letter of the device name is shown. Icons and percentages follow the taskbar theme on a transparent background.

## Settings, updates and removal

In the widget editor, choose **Settings → Export JSON** to save your panels, widgets, language, device order and visibility, and weather city. TaskbarKit creates `TaskbarKit-YYYY-MM-DD.json` in **Documents\TaskbarKit** using the current date. If the file already exists, TaskbarKit adds a number to the new filename and shows where it saved the copy.

Choose **Settings → Import JSON…**, select a TaskbarKit backup, and confirm to replace the current settings with the ones in the file. The dialog opens in **Documents\TaskbarKit**. The editor and taskbar update immediately. Set Windows startup on each PC in the editor.

The active settings files are in `%LOCALAPPDATA%\TaskbarKit`. To back them up directly, copy them after exiting the application.

| File | Contents |
| --- | --- |
| `widgets.txt` | Language preference, panels, visibility, widget order, card options and adapter selection. |
| `order.txt` | Device identifiers, order and hidden devices. An older WirelessChargeStatus list can be imported on first launch. |
| `weather-city.txt` | UTF-8 city name. The first nonempty line is used. |

When opening an older layout, TaskbarKit converts its two network rows and selected CPU, GPU and memory readings into separate cards with their original side and visibility. The first edit saves the new layout format. Layouts without a language preference use **System default**.

When upgrading from ToolarKit or TaskBarBoe, exit the previous version first. TaskbarKit copies the three settings files into its profile while preserving existing files there. An enabled startup entry moves to the new EXE and a disabled entry stays disabled.

To **update**, close the editor, choose **Exit** in the tray, extract the new package into the application folder and run the updated EXE. If you move it, enable startup again from the new location. The current user’s registration is named `TaskbarKit` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

To **uninstall**, disable startup in the editor, exit via the tray and delete the extracted folder. To reset personal settings, also remove `%LOCALAPPDATA%\TaskbarKit`.

## Troubleshooting

- **Editor will not open.** Keep `TaskbarKit.Editor.exe` and the archive’s XAML resources together inside `Editor\` next to the main EXE. Install Windows App Runtime 2.7 x64, then open the editor from the tray. [Microsoft downloads](https://learn.microsoft.com/windows/apps/windows-app-sdk/downloads).
- **Missing device.** Check its selection under **Device batteries** and choose **Refresh**. In PowerShell, run `.\TaskbarKit.exe --list | Out-String` from the application folder to list devices that pass the saved visibility settings.
- **Network displays a dash.** Check the adapter and wait for two samples after connection.
- **Missing CPU temperature or GPU readings.** For Ryzen, check the AMD Ryzen Master SDK installation and sensor access in the editor. NVIDIA readings require a driver with NVML and use the first NVIDIA adapter. Other widgets operate independently.
- **Weather does not update.** Check the city file, internet access and selected provider. TaskbarKit uses the system `curl.exe` to resolve the city and request current weather.
