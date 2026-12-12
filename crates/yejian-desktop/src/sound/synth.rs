//! Original procedural stereo foley and chimes. No files or network requests.
//! A Voice runs sample by sample on native audio threads. Web Audio renders the
//! same voice to a short buffer, so playback doesn't depend on UI frame timing.

use super::Cue;
use std::f32::consts::TAU;

type Stereo = [f32; 2];

/// A very soft mallet, a pair of slightly detuned reeds, and a glass partial.
/// The small pitch difference between channels opens out the tail in stereo.
fn bell(time: f32, hz: f32, decay: f32, gain: f32) -> Stereo {
    if time <= 0.0 {
        return [0.0; 2];
    }
    let phase = TAU * hz * time;
    let env = (-time * decay).exp();
    let head = gain * (1.0 - (-time * 155.0).exp()) * env;
    let harmonics = env * (0.19 * (phase * 2.004).sin() + 0.06 * (phase * 3.06).sin());
    let body = 0.74 * phase.sin() + harmonics;
    [0.9991, 1.0009].map(|detune| head * (body + 0.26 * (phase * detune).sin()))
}

struct Air {
    seed: u32,
    low: f32,
    high: f32,
    rates: [f32; 2],
}

impl Air {
    fn new(seed: u32, rate: f32, low: f32, high: f32) -> Self {
        Self {
            seed,
            low: 0.0,
            high: 0.0,
            rates: [low, high].map(|hz| 1.0 - (-TAU * hz / rate).exp()),
        }
    }

    fn sample(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        let white = (self.seed as i32) as f32 / i32::MAX as f32;
        self.high += self.rates[1] * (white - self.high);
        self.low += self.rates[0] * (self.high - self.low);
        self.high - self.low
    }
}

pub(super) struct Voice {
    cue: Cue,
    air: Air,
    preview: Option<Cabin>,
    frame: usize,
    rate: f32,
    duration: f32,
}

impl Voice {
    pub(super) fn new(cue: Cue, rate: f32) -> Self {
        let duration = match cue {
            Cue::Cabin => 2.8,
            Cue::Page => 0.27,
            Cue::Bookmark => 0.58,
            Cue::Pause | Cue::Resume => 0.72,
            Cue::Boarding | Cue::Cruise | Cue::Approach => 1.85,
            Cue::Takeoff | Cue::Landing | Cue::Timer => 2.65,
        };
        let air = if cue == Cue::Page {
            Air::new(731, rate, 540.0, 5400.0)
        } else {
            Air::new(1723, rate, 65.0, 960.0)
        };
        Self {
            cue,
            air,
            preview: (cue == Cue::Cabin).then(|| Cabin::new(rate)),
            frame: 0,
            rate,
            duration,
        }
    }

    pub(super) fn next(&mut self) -> Option<Stereo> {
        let t = self.frame as f32 / self.rate;
        if t >= self.duration {
            return None;
        }
        self.frame += 1;
        let mut out = [0.0; 2];
        let notes: &[(f32, f32, f32, f32)] = match self.cue {
            Cue::Cabin => {
                if let Some(air) = &mut self.preview {
                    let fade = (t / 0.36).min(1.0) * ((self.duration - t) / 0.65).min(1.0);
                    out = air.next().map(|x| x * fade);
                }
                &[]
            }
            Cue::Page => {
                // Friction as the sheet lifts, then a smaller, drier brush as it settles.
                let brush = |at: f32, width: f32| (-((t - at) / width).powi(2)).exp();
                let noise =
                    self.air.sample() * (0.17 * brush(0.081, 0.037) + 0.08 * brush(0.16, 0.023));
                let tap = 0.038 * brush(0.178, 0.012) * (TAU * 156.0 * t).sin();
                out = [
                    noise * (1.2 - 3.0 * t) + tap,
                    noise * (0.55 + 3.0 * t) + tap,
                ];
                &[]
            }
            Cue::Boarding | Cue::Takeoff => {
                &[(0.0, 659.26, 3.8, 0.178), (0.29, 493.88, 3.45, 0.17)]
            }
            Cue::Cruise => &[(0.0, 329.63, 3.25, 0.103), (0.19, 493.88, 3.6, 0.092)],
            Cue::Approach => &[(0.0, 493.88, 3.8, 0.113), (0.25, 329.63, 3.6, 0.126)],
            Cue::Landing => &[
                (0.0, 329.63, 3.6, 0.16),
                (0.20, 493.88, 3.5, 0.142),
                (0.41, 622.25, 3.3, 0.118),
                (0.7, 659.26, 2.75, 0.164),
            ],
            Cue::Pause => &[(0.0, 415.30, 8.5, 0.117), (0.105, 329.63, 9.0, 0.104)],
            Cue::Resume => &[(0.0, 329.63, 8.5, 0.104), (0.105, 415.30, 9.0, 0.117)],
            Cue::Bookmark => &[(0.0, 622.25, 14.0, 0.09), (0.058, 932.33, 12.0, 0.071)],
            Cue::Timer => &[
                (0.0, 493.88, 3.7, 0.182),
                (0.26, 659.26, 3.6, 0.161),
                (0.55, 830.61, 2.9, 0.136),
                (0.55, 415.30, 2.9, 0.083),
            ],
        };
        for &(onset, pitch, decay, gain) in notes {
            let [l, r] = bell(t - onset, pitch, decay, gain);
            out[0] += l;
            out[1] += r;
        }
        if self.cue == Cue::Takeoff {
            let x = (t - 0.43).max(0.0);
            let spool = (x * std::f32::consts::PI / 2.22).sin().powi(2)
                * (0.14 * self.air.sample() + 0.024 * (TAU * x * (69.0 + x * 17.0)).sin());
            out = out.map(|c| c + spool);
        }
        let fade = (t / 0.005).min(1.0) * ((self.duration - t) / 0.047).min(1.0);
        Some(out.map(|c| c * fade))
    }
}

/// Shared low rumble and slightly different filtered ventilation on each side.
pub(super) struct Cabin {
    rumble: Air,
    vents: [Air; 2],
    frame: u32,
    period: u32,
}

impl Cabin {
    pub(super) fn new(rate: f32) -> Self {
        Self {
            rumble: Air::new(1167, rate, 35.0, 250.0),
            vents: [1427, 72].map(|seed| Air::new(seed, rate, 120.0, 1210.0)),
            frame: 0,
            period: (16.0 * rate) as u32,
        }
    }

    pub(super) fn next(&mut self) -> Stereo {
        let p = TAU * self.frame as f32 / self.period as f32;
        self.frame = (self.frame + 1) % self.period;
        let engine =
            0.015 * (p * 1221.0 + 0.39 * (p * 3.0).sin()).sin() + 0.006 * (p * 2450.0).sin();
        let common = (0.265 * self.rumble.sample() + engine) * (1.0 + 0.078 * (2.0 * p).sin());
        self.vents
            .each_mut()
            .map(|air| common + 0.091 * air.sample())
    }
}
