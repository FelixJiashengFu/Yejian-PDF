//! Opt-in, output-only sound design shared by the desktop and web readers.
//! Muted sessions track flight transitions without opening an audio device.

use yejian_core::{FlightStage, current_unix_secs_f64};

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[path = "sound/native.rs"]
mod backend;
#[cfg(target_arch = "wasm32")]
#[path = "sound/web.rs"]
mod backend;
#[cfg(not(any(target_os = "macos", target_os = "windows", target_arch = "wasm32")))]
mod backend {
    // Other native targets, including the Linux CI preview, have no audio driver.
    #[derive(Default)]
    pub(super) struct Output(bool);
    impl Output {
        pub(super) fn apply(&mut self, level: f32, _: f32, _: Option<super::Cue>) {
            self.0 = level > 0.0;
        }
        pub(super) fn unavailable(&self) -> bool {
            self.0
        }
    }
}

#[cfg(any(
    test,
    target_os = "macos",
    target_os = "windows",
    target_arch = "wasm32"
))]
#[path = "sound/synth.rs"]
mod synth;
#[cfg(test)]
#[path = "sound/tests.rs"]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue {
    Boarding,
    Takeoff,
    Cruise,
    Approach,
    Landing,
    Pause,
    Resume,
    Page,
    Bookmark,
    Timer,
    Cabin,
}

#[cfg(any(test, target_os = "macos", target_os = "windows"))]
impl Cue {
    const ALL: [Cue; 11] = [
        Self::Boarding,
        Self::Takeoff,
        Self::Cruise,
        Self::Approach,
        Self::Landing,
        Self::Pause,
        Self::Resume,
        Self::Page,
        Self::Bookmark,
        Self::Timer,
        Self::Cabin,
    ];
}

type Flight = Option<(FlightStage, bool)>;

#[derive(Default)]
pub struct Soundscape {
    output: backend::Output,
    level: f32,
    cabin: f32,
    flight: Flight,
    last_page: Option<f64>,
}

impl Soundscape {
    /// Volume is normalized. The second member of the flight pair means paused.
    /// Call after the flight controller has handled this frame's actions.
    pub fn update(&mut self, volume: f32, ambience: bool, flight: Flight, landed: bool) {
        let level = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let cabin = if ambience && level > 0.0 {
            match flight {
                Some((FlightStage::Takeoff, false)) => 1.0,
                Some((FlightStage::Cruising, false)) => 0.66,
                Some((FlightStage::Descent, false)) => 0.8,
                _ => 0.0,
            }
        } else {
            0.0
        };
        let cue = transition(self.flight, flight, landed);
        self.flight = flight;
        if level == self.level && cabin == self.cabin && (cue.is_none() || level == 0.0) {
            return;
        }
        self.level = level;
        self.cabin = cabin;
        self.output.apply(level, cabin, cue.filter(|_| level > 0.0));
    }

    pub fn play(&mut self, cue: Cue) {
        if self.level == 0.0 {
            return;
        }
        if cue == Cue::Page {
            // One rustle per gesture, even when the user scrubs through a long PDF.
            let now = current_unix_secs_f64();
            if self
                .last_page
                .replace(now)
                .is_some_and(|t| (0.0..0.32).contains(&(now - t)))
            {
                return;
            }
        }
        self.output.apply(self.level, self.cabin, Some(cue));
    }

    pub fn unavailable(&self) -> bool {
        self.output.unavailable()
    }
}

fn transition(before: Flight, after: Flight, landed: bool) -> Option<Cue> {
    match (before, after) {
        (Some(_), None) if landed => Some(Cue::Landing),
        (None, Some((_, false))) => Some(Cue::Takeoff),
        (Some((_, false)), Some((_, true))) => Some(Cue::Pause),
        (Some((_, true)), Some((_, false))) => Some(Cue::Resume),
        (Some((a, false)), Some((b, false))) if a != b => match b {
            FlightStage::Cruising => Some(Cue::Cruise),
            FlightStage::Descent => Some(Cue::Approach),
            _ => None,
        },
        _ => None,
    }
}
