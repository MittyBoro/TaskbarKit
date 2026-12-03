use crate::devices::Apartment;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, RecvTimeoutError},
};
use std::time::{Duration, Instant};
use windows::{
    Foundation::TypedEventHandler,
    Graphics::Imaging::*,
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionMediaProperties as Properties,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    core::Result,
};
use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;

pub const COVER_SIZE: u32 = 64;
const TICKS_PER_SECOND: i64 = 10_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Control {
    Previous,
    PlayPause,
    Next,
}

impl Control {
    pub const ALL: [Self; 3] = [Self::Previous, Self::PlayPause, Self::Next];

    pub fn label(self, playing: bool) -> &'static str {
        use crate::language::pick;
        match self {
            Self::Previous => pick("Previous track", "Предыдущий трек"),
            Self::PlayPause if playing => pick("Pause", "Пауза"),
            Self::PlayPause => pick("Play", "Воспроизвести"),
            Self::Next => pick("Next track", "Следующий трек"),
        }
    }

    pub fn glyph(self, playing: bool) -> &'static str {
        match self {
            Self::Previous => "\u{e892}",
            Self::PlayPause if playing => "\u{e769}",
            Self::PlayPause => "\u{e768}",
            Self::Next => "\u{e893}",
        }
    }
}

pub enum Request {
    Enable(bool),
    Act(u64, Action),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    OpenPlayer,
    Playback(Control),
}

mod player;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Metadata {
    pub title: String,
    pub artist: String,
    pub cover: Option<Arc<[u8]>>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Playback {
    pub playing: bool,
    available: [bool; 3],
    toggle: bool,
}

impl Playback {
    fn read(session: &Session) -> Result<(Self, f64)> {
        let info = session.GetPlaybackInfo()?;
        let playing = info.PlaybackStatus()? == Status::Playing;
        let controls = info.Controls()?;
        let toggle = controls.IsPlayPauseToggleEnabled()?;
        let play_pause = toggle
            || if playing {
                controls.IsPauseEnabled()?
            } else {
                controls.IsPlayEnabled()?
            };
        let rate = if playing {
            info.PlaybackRate()
                .and_then(|rate| rate.Value())
                .ok()
                .filter(|rate| rate.is_finite())
                .unwrap_or(1.0)
        } else {
            0.0
        };
        Ok((
            Self {
                playing,
                toggle,
                available: [
                    controls.IsPreviousEnabled()?,
                    play_pause,
                    controls.IsNextEnabled()?,
                ],
            },
            rate,
        ))
    }

    pub fn allows(self, control: Control) -> bool {
        self.available[control as usize]
    }

    fn send(self, session: &Session, control: Control) -> Result<()> {
        if self.allows(control) {
            match control {
                Control::Previous => session.TrySkipPreviousAsync(),
                Control::PlayPause if self.toggle => session.TryTogglePlayPauseAsync(),
                Control::PlayPause if self.playing => session.TryPauseAsync(),
                Control::PlayPause => session.TryPlayAsync(),
                Control::Next => session.TrySkipNextAsync(),
            }?
            .join()?;
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub id: u64,
    pub metadata: Arc<Metadata>,
    pub playback: Playback,
    pub progress: Progress,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    elapsed: Option<u64>,
    duration: Option<u64>,
}

impl std::fmt::Display for Progress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fn write_time(f: &mut std::fmt::Formatter<'_>, seconds: Option<u64>) -> std::fmt::Result {
            match seconds {
                Some(s) if s >= 3600 => write!(f, "{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60),
                Some(s) => write!(f, "{}:{:02}", s / 60, s % 60),
                None => f.write_str("—"),
            }
        }
        write_time(f, self.elapsed)?;
        f.write_str(" / ")?;
        write_time(f, self.duration)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Timeline {
    start: i64,
    end: i64,
    position: i64,
    updated: i64,
}

impl Timeline {
    fn read(session: &Session) -> Result<Self> {
        let data = session.GetTimelineProperties()?;
        Ok(Self {
            start: data.StartTime()?.Duration,
            end: data.EndTime()?.Duration,
            position: data.Position()?.Duration,
            updated: data.LastUpdatedTime()?.UniversalTime,
        })
    }

    fn duration(self) -> Option<i64> {
        (self.end > self.start && self.end != i64::MAX).then(|| self.end.saturating_sub(self.start))
    }
}

struct Clock {
    timeline: Timeline,
    position: i64,
    observed: Instant,
    rate: f64,
}

impl Clock {
    fn new(timeline: Timeline, rate: f64, observed: Instant, utc: i64) -> Self {
        let age = if timeline.updated > 0 {
            utc.saturating_sub(timeline.updated).max(0)
        } else {
            0
        };
        let position = timeline
            .position
            .saturating_sub(timeline.start)
            .saturating_add((age as f64 * rate) as i64);
        Self {
            timeline,
            position,
            observed,
            rate,
        }
    }

    fn position_at(&self, now: Instant) -> i64 {
        let ticks = now.saturating_duration_since(self.observed).as_secs_f64()
            * TICKS_PER_SECOND as f64
            * self.rate;
        let position = self.position.saturating_add(ticks as i64);
        position.clamp(0, self.timeline.duration().unwrap_or(i64::MAX))
    }

    fn update_rate(&mut self, rate: f64, now: Instant) {
        if self.rate != rate {
            // Some players change playback state without publishing a new position.
            self.position = self.position_at(now);
            self.observed = now;
            self.rate = rate;
        }
    }

    fn progress(&self, now: Instant) -> Progress {
        let duration = self.timeline.duration();
        Progress {
            elapsed: (duration.is_some() || self.timeline.position > self.timeline.start)
                .then(|| (self.position_at(now) / TICKS_PER_SECOND) as u64),
            duration: duration.map(|ticks| (ticks / TICKS_PER_SECOND) as u64),
        }
    }
}

fn utc_ticks() -> i64 {
    let mut time = windows_sys::Win32::Foundation::FILETIME::default();
    unsafe { GetSystemTimeAsFileTime(&mut time) };
    (i64::from(time.dwHighDateTime) << 32) | i64::from(time.dwLowDateTime)
}

fn cover(properties: &Properties) -> Result<Option<Arc<[u8]>>> {
    let stream = properties.Thumbnail()?.OpenReadAsync()?.join()?;
    let decoder = BitmapDecoder::CreateAsync(&stream)?.join()?;
    let (width, height) = (decoder.PixelWidth()?, decoder.PixelHeight()?);
    let short_side = width.min(height);
    if short_side == 0 || width.max(height) / short_side > 16 {
        return Ok(None);
    }
    let scaled = |side| (u64::from(side) * u64::from(COVER_SIZE) / u64::from(short_side)) as u32;
    let (width, height) = (scaled(width), scaled(height));
    let transform = BitmapTransform::new()?;
    transform.SetScaledWidth(width)?;
    transform.SetScaledHeight(height)?;
    transform.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    transform.SetBounds(BitmapBounds {
        X: (width - COVER_SIZE) / 2,
        Y: (height - COVER_SIZE) / 2,
        Width: COVER_SIZE,
        Height: COVER_SIZE,
    })?;
    let pixels = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &transform,
            ExifOrientationMode::IgnoreExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )?
        .join()?
        .DetachPixelData()?;
    Ok((pixels.len() == (COVER_SIZE * COVER_SIZE * 4) as usize).then(|| pixels.to_vec().into()))
}

struct Active {
    session: Session,
    changed: Arc<AtomicBool>,
    event: Option<i64>,
    snapshot: Snapshot,
    clock: Option<Clock>,
}

impl Active {
    fn new(session: Session, id: u64) -> Self {
        let changed = Arc::new(AtomicBool::new(true));
        let flag = changed.clone();
        let event = session
            .MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                flag.store(true, Ordering::Relaxed);
                Ok(())
            }))
            .ok();
        Self {
            session,
            changed,
            event,
            snapshot: Snapshot {
                id,
                metadata: Arc::default(),
                playback: Playback::default(),
                progress: Progress::default(),
            },
            clock: None,
        }
    }

    fn sample(&mut self, command: Option<(u64, Action)>) -> Snapshot {
        let (mut playback, mut rate) = Playback::read(&self.session).unwrap_or_default();
        if let Some((_, action)) = command.filter(|(id, _)| *id == self.snapshot.id) {
            match action {
                Action::OpenPlayer => {
                    if let Ok(source) = self.session.SourceAppUserModelId() {
                        player::open(&source.to_string_lossy());
                    }
                }
                Action::Playback(control) => {
                    let _ = playback.send(&self.session, control);
                    (playback, rate) = Playback::read(&self.session).unwrap_or_default();
                }
            }
        }
        self.snapshot.playback = playback;
        if self.changed.swap(false, Ordering::Relaxed) || self.event.is_none() {
            match self
                .session
                .TryGetMediaPropertiesAsync()
                .and_then(|op| op.join())
            {
                Ok(properties) => {
                    self.snapshot.metadata = Arc::new(Metadata {
                        title: properties
                            .Title()
                            .map(|s| s.to_string_lossy())
                            .unwrap_or_default(),
                        artist: properties
                            .Artist()
                            .map(|s| s.to_string_lossy())
                            .unwrap_or_default(),
                        cover: cover(&properties).ok().flatten(),
                    });
                }
                Err(_) => self.changed.store(true, Ordering::Relaxed),
            }
        }
        self.snapshot.progress = self.progress(rate);
        self.snapshot.clone()
    }

    fn progress(&mut self, rate: f64) -> Progress {
        let Ok(timeline) = Timeline::read(&self.session) else {
            self.clock = None;
            return Progress::default();
        };
        let now = Instant::now();
        if let Some(clock) = self
            .clock
            .as_mut()
            .filter(|clock| clock.timeline == timeline)
        {
            clock.update_rate(rate, now);
            clock.progress(now)
        } else {
            let clock = Clock::new(timeline, rate, now, utc_ticks());
            let progress = clock.progress(now);
            self.clock = Some(clock);
            progress
        }
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        if let Some(event) = self.event {
            let _ = self.session.RemoveMediaPropertiesChanged(event);
        }
    }
}

pub fn run(
    enabled: bool,
    requests: Receiver<Request>,
    mut publish: impl FnMut(Option<Snapshot>) -> bool,
) {
    let Ok(_apartment) = Apartment::new() else {
        return;
    };
    let mut enabled = enabled;
    let mut manager = None;
    let mut active: Option<Active> = None;
    let mut sequence = 0;
    let mut last = None;
    let mut command = None;
    loop {
        let next = if enabled {
            if manager.is_none() {
                manager = Manager::RequestAsync().and_then(|op| op.join()).ok();
            }
            let session = manager.as_ref().and_then(|m| m.GetCurrentSession().ok());
            if session.as_ref() != active.as_ref().map(|a| &a.session) {
                sequence += 1;
                active = session.map(|s| Active::new(s, sequence));
            }
            active.as_mut().map(|a| a.sample(command.take()))
        } else {
            active = None;
            manager = None;
            None
        };
        if last != next {
            last = next;
            if !publish(last.clone()) {
                break;
            }
        }
        let request = if enabled {
            requests.recv_timeout(Duration::from_secs(1))
        } else {
            requests.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        command = match request {
            Ok(Request::Enable(value)) => {
                enabled = value;
                None
            }
            Ok(Request::Act(id, action)) => Some((id, action)),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_advances_at_playback_rate_and_preserves_position_across_pause() {
        let now = Instant::now();
        let sec = TICKS_PER_SECOND;
        let timeline = Timeline {
            start: 5 * sec,
            end: 225 * sec,
            position: 65 * sec,
            updated: 100 * sec,
        };
        let mut clock = Clock::new(timeline, 2.0, now, 101 * sec);
        assert_eq!(clock.progress(now).to_string(), "1:02 / 3:40");
        let paused = now + Duration::from_secs(2);
        clock.update_rate(0.0, paused);
        let resumed = paused + Duration::from_secs(15);
        assert_eq!(clock.progress(resumed).to_string(), "1:06 / 3:40");
        clock.update_rate(1.0, resumed);
        assert_eq!(
            clock.progress(resumed + Duration::from_secs(3)).to_string(),
            "1:09 / 3:40"
        );
        assert_eq!(
            clock
                .progress(resumed + Duration::from_secs(365))
                .to_string(),
            "3:40 / 3:40"
        );

        let timeline = Timeline {
            position: 5 * sec,
            ..timeline
        };
        assert_eq!(
            Clock::new(timeline, 0.0, now, 101 * sec)
                .progress(now)
                .to_string(),
            "0:00 / 3:40"
        );
        let timeline = Timeline { end: 0, ..timeline };
        assert_eq!(
            Clock::new(timeline, 1.0, now, 101 * sec)
                .progress(now)
                .to_string(),
            "— / —"
        );
        assert_eq!(
            Progress {
                elapsed: Some(3601),
                duration: None
            }
            .to_string(),
            "1:00:01 / —"
        );
    }
}
