# TaskbarKit project instructions

**English** · [Русский](AGENTS.ru.md)

These instructions cover source code and documentation throughout the project. Build and test commands are in [CONTRIBUTING.md](CONTRIBUTING.md).

## Component boundaries

- The Rust process owns state, data collection, taskbar strips and the tray menu. Poll devices and make network requests off the window message thread.
- The WinUI 3 editor launches on demand. When adding a widget setting, start with `Widget`, `Field` and `Preferences` in [widgets.rs](src/widgets.rs). The editor receives labels, choices and selected values through [editor.rs](src/editor.rs). For a new field type, check both sides of the protocol against [Session.cs](ui/Session.cs).
- Use WinUI 3 `ToggleSwitch` for all on/off settings in the editor, including device visibility, display selection and startup. Applying a settings snapshot must not send an edit.
- Preserve the meaning of existing `widgets.txt` keys and `order.txt` identifiers. Hidden devices keep their positions and new devices go at the end. Move a battery widget as a whole. Widget and device drag-and-drop belongs in the editor.
- In [paint.rs](src/paint.rs), measurement and drawing must use the same geometry at every DPI. Network readings have fixed width and one ordinary space on either side of `/`. Left-align CPU/GPU percentages. Selected columns appear in load, frequency, temperature order. Display a dash for an unavailable reading and a number for an actual zero.
- Edit editor sources in `ui/`. Building or extracting generates `Editor/` and `target/`. The user’s working settings live outside the project.

## Verification

- After Rust changes, run `cargo fmt --check` and `cargo test --locked`. Test settings changes with a saved layout from the previous version.
- After rendering changes, check short and long values, both rows, light and dark themes and fractional Windows scaling. After editor or packaging changes, build with `.\build.ps1` and open the editor from the extracted EXE.
- Record which devices and sensors were verified on real hardware. Document user settings in the [user guide](docs/usage.md) and build process changes in [CONTRIBUTING.md](CONTRIBUTING.md).
