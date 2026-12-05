use crate::{
    taskbar::Layout,
    widgets::{Settings, Tile},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
    time::Instant,
};

pub const FILE_NAME: &str = "folds.json";
pub type Screens = BTreeMap<String, ScreenFolds>;

pub fn load(dir: &Path, settings: &Settings) -> Screens {
    let saved: BTreeMap<String, BTreeSet<u64>> = fs::read(dir.join(FILE_NAME))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let mut screens = saved
        .into_iter()
        .map(|(key, folded)| {
            (
                key,
                ScreenFolds {
                    folded,
                    ..Default::default()
                },
            )
        })
        .collect();
    if reconcile(&mut screens, settings) {
        let _ = save(dir, &screens);
    }
    screens
}

pub fn save(dir: &Path, screens: &Screens) -> io::Result<()> {
    let saved: BTreeMap<_, _> = screens
        .iter()
        .filter(|(_, s)| !s.folded.is_empty())
        .map(|(key, s)| (key, &s.folded))
        .collect();
    fs::create_dir_all(dir)?;
    let temp = dir.join("folds.tmp");
    fs::write(&temp, serde_json::to_vec(&saved)?)?;
    fs::rename(temp, dir.join(FILE_NAME))
}

pub fn reconcile(screens: &mut Screens, settings: &Settings) -> bool {
    let mut changed = false;
    for screen in screens.values_mut() {
        screen.expanded.retain(|id| {
            settings
                .entries
                .iter()
                .any(|e| e.enabled && e.id == *id && e.expands_battery())
        });
        let before = screen.folded.len();
        screen.folded.retain(|id| {
            settings
                .entries
                .iter()
                .any(|e| e.enabled && e.widget.separator() && e.id == *id)
        });
        changed |= screen.folded.len() != before;
        screen.motion = None;
    }
    changed
}

#[derive(Default)]
pub struct ScreenFolds {
    pub folded: BTreeSet<u64>,
    pub expanded: BTreeSet<u64>,
    pub motion: Option<Motion>,
}

impl ScreenFolds {
    pub fn toggle(&mut self, id: u64, animate: bool, now: Instant) {
        let closed = self.folded.insert(id);
        if !closed {
            self.folded.remove(&id);
        }
        self.motion = animate.then(|| Motion::new(id, closed, self.motion, now));
    }
}

#[derive(Clone, Copy)]
pub struct Motion {
    pub id: u64,
    start: Instant,
    from: f32,
    closed: bool,
}

impl Motion {
    pub fn new(id: u64, closed: bool, previous: Option<Self>, now: Instant) -> Self {
        let from = previous
            .filter(|m| m.id == id)
            .map_or(if closed { 0.0 } else { 1.0 }, |m| m.progress(now));
        Self {
            id,
            start: now,
            from,
            closed,
        }
    }

    pub fn progress(self, now: Instant) -> f32 {
        let distance = now.duration_since(self.start).as_secs_f32() / 0.24;
        if self.closed {
            (self.from + distance).min(1.0)
        } else {
            (self.from - distance).max(0.0)
        }
    }

    pub fn finished(self, progress: f32) -> bool {
        progress == if self.closed { 1.0 } else { 0.0 }
    }
}

/// Consume invisible boundaries before measuring columns or distributing free space.
pub fn panel_tiles(
    tiles: &[(Tile, i32)],
    folded: &BTreeSet<u64>,
    moving: Option<(u64, bool)>,
) -> Vec<(Tile, i32)> {
    let mut visible = Vec::with_capacity(tiles.len());
    for &(tile, width) in tiles {
        if let Tile::Fold(id, _) | Tile::Divider(id) = tile {
            let closed = moving
                .filter(|&(key, _)| key == id)
                .map_or_else(|| folded.contains(&id), |(_, closed)| closed);
            if matches!(tile, Tile::Fold(..)) {
                visible.push((Tile::Fold(id, if closed { 255 } else { 0 }), width));
            } else if visible
                .iter()
                .all(|(item, _)| matches!(item, Tile::Spacer(_)))
            {
                // A disconnected or hidden prefix must never strand a folded panel.
                continue;
            }
            if closed {
                break;
            }
        } else {
            visible.push((tile, width));
        }
    }
    visible
}

fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// Fade the suffix at its natural size, then move the remaining columns to their
/// final alignment. Traversing the same frames backwards also handles reversals.
pub fn frame(open: &Layout, closed: &Layout, id: u64, progress: f32) -> Layout {
    let mut layout = if progress < 0.5 {
        let mut layout = open.clone();
        let opacity = ((1.0 - ease(progress * 2.0)) * 255.0).round() as u8;
        let mut kept = closed.cells.iter().peekable();
        for cell in &mut layout.cells {
            if kept.next_if(|c| c.tile.same_item(cell.tile)).is_none() {
                cell.opacity = opacity;
            }
        }
        layout
    } else {
        let mut layout = closed.clone();
        let t = ease(progress * 2.0 - 1.0);
        let lerp = |a: i32, b: i32| a + ((b - a) as f32 * t).round() as i32;
        layout.x = lerp(open.x, closed.x);
        layout.width = lerp(open.width, closed.width);
        let mut original = open.cells.iter();
        for cell in &mut layout.cells {
            if let Some(old) = original.find(|c| c.tile.same_item(cell.tile)) {
                let right = lerp(old.x + old.width, cell.x + cell.width);
                cell.x = lerp(old.x, cell.x);
                cell.width = right - cell.x;
            }
        }
        layout
    };
    for cell in &mut layout.cells {
        if matches!(cell.tile, Tile::Fold(key, _) if key == id) {
            cell.tile = Tile::Fold(id, (ease(progress) * 255.0).round() as u8);
        }
    }
    layout
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        taskbar::arrange_cells,
        widgets::{Preferences, Slot},
    };
    use std::time::Duration;

    #[test]
    fn restart_restores_each_monitors_last_click_without_resuming_animation() {
        let dir = std::env::temp_dir().join(format!("taskbarkit-fold-test-{}", std::process::id()));
        let mut settings = Settings::default();
        let outer = settings.add("fold", None, 0).unwrap();
        let inner = settings.add("divider", None, 1).unwrap();
        let mut screens = load(&dir, &settings);
        assert!(screens.is_empty());
        let now = Instant::now();
        let primary = screens.entry("primary".into()).or_default();
        primary.toggle(inner, true, now);
        primary.toggle(outer, true, now);
        let secondary = screens.entry("secondary".into()).or_default();
        secondary.toggle(outer, true, now);
        secondary.toggle(outer, true, now);
        save(&dir, &screens).unwrap();

        let mut restored = load(&dir, &settings);
        assert_eq!(restored["primary"].folded, BTreeSet::from([outer, inner]));
        assert!(restored["primary"].motion.is_none());
        assert!(!restored.contains_key("secondary"));
        settings.entries.retain(|entry| entry.id != inner);
        restored
            .get_mut("primary")
            .unwrap()
            .toggle(outer, false, now);
        save(&dir, &restored).unwrap();
        assert!(load(&dir, &settings)["primary"].folded.is_empty());
        assert!(load(&dir, &settings).is_empty());
        fs::remove_file(dir.join(FILE_NAME)).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn mirrored_panel_can_be_opened_while_the_other_display_is_still_closing() {
        let panel = [(Tile::Fold(7, 0), 32), (Tile::Widget(1), 80)];
        let now = Instant::now();
        let mut primary = ScreenFolds::default();
        let mut secondary = ScreenFolds::default();
        primary.toggle(7, true, now);
        assert_eq!(panel_tiles(&panel, &secondary.folded, None), panel);
        assert!(secondary.motion.is_none());
        secondary.toggle(7, false, now);
        secondary.toggle(7, true, now + Duration::from_millis(40));
        assert_eq!(
            panel_tiles(&panel, &primary.folded, None),
            [(Tile::Fold(7, 255), 32)]
        );
        assert_eq!(panel_tiles(&panel, &secondary.folded, None), panel);
        let later = now + Duration::from_millis(120);
        assert!(primary.motion.unwrap().progress(later) > primary.motion.unwrap().progress(now));
        assert!(secondary.motion.unwrap().progress(later) < 1.0);
    }

    #[test]
    fn invisible_divider_fades_the_suffix_and_keeps_stacked_triggers() {
        let panel = [
            (Tile::Compact(1, Slot::Upper), 64),
            (Tile::Compact(2, Slot::Joined), 80),
            (Tile::Divider(7), 0),
            (Tile::Device(0, None), 24),
        ];
        let folded = BTreeSet::from([7]);
        let compact = panel_tiles(&panel, &folded, None);
        assert_eq!(compact, panel[..2]);
        let expanded = panel_tiles(&panel, &folded, Some((7, false)));
        assert_eq!(expanded, [panel[0], panel[1], panel[3]]);
        assert_eq!(panel_tiles(&panel[2..], &folded, None), [panel[3]]);
        let layout = |tiles: &[(Tile, i32)]| {
            let (cells, width, height) = arrange_cells(tiles, 40, 1000, 96, Preferences::default());
            Layout {
                x: 400 - width,
                y: 0,
                width,
                height,
                cells,
                dpi: 96,
                on_bar: true,
            }
        };
        let (open, closed) = (layout(&expanded), layout(&compact));
        assert_eq!(frame(&open, &closed, 7, 0.0), open);
        assert_eq!(frame(&open, &closed, 7, 1.0), closed);
        let fading = frame(&open, &closed, 7, 0.25);
        assert_eq!(fading.cells[1].opacity, 255);
        assert_eq!(fading.cells[2].opacity, 128);
        let sliding = frame(&open, &closed, 7, 0.75);
        assert_eq!(sliding.cells.len(), 2);
        assert!(open.x < sliding.x && sliding.x < closed.x);
        assert_eq!(sliding.x + sliding.width, 400);
        let now = Instant::now();
        let closing = Motion::new(7, true, None, now);
        let reverse = now + Duration::from_millis(80);
        let opening = Motion::new(7, false, Some(closing), reverse);
        assert_eq!(closing.progress(reverse), opening.progress(reverse));
        assert!(opening.finished(opening.progress(reverse + Duration::from_millis(90))));
    }
}
