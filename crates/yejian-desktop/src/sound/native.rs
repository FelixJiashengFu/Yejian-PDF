//! Core Audio / WASAPI. Device setup, teardown and retry stay off the UI thread.
//! The real-time callback needs no allocation, locks or filesystem access.

use super::{
    Cue,
    synth::{Cabin, Voice},
};
use cpal::{
    FromSample, SampleFormat, SizedSample, Stream,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
    mpsc::{self, Receiver, Sender},
};
use std::time::Duration;

struct Command {
    level: f32,
    cabin: f32,
    cue: Option<Cue>,
}

#[derive(Default)]
pub(super) struct Output {
    sender: Option<Sender<Command>>,
    failed: Arc<AtomicBool>,
}

impl Output {
    pub(super) fn apply(&mut self, level: f32, cabin: f32, cue: Option<Cue>) {
        if level == 0.0 {
            self.sender.take(); // Disconnect, fade and release the device.
            self.failed = Arc::default();
            return;
        }
        if self.sender.is_none() {
            if cabin == 0.0 && cue.is_none() {
                return;
            }
            let (sender, receiver) = mpsc::channel();
            let failed = self.failed.clone();
            if std::thread::Builder::new()
                .name("yejian-audio".into())
                .spawn(move || run(receiver, failed))
                .is_err()
            {
                self.failed.store(true, Relaxed);
                return;
            }
            self.sender = Some(sender);
        }
        if let Some(tx) = &self.sender
            && tx.send(Command { level, cabin, cue }).is_err()
        {
            self.failed.store(true, Relaxed);
            self.sender = None;
        }
    }

    pub(super) fn unavailable(&self) -> bool {
        self.failed.load(Relaxed)
    }
}

#[derive(Default)]
struct Controls {
    level: AtomicU32,
    cabin: AtomicU32,
    cues: AtomicU32,
}

fn run(rx: Receiver<Command>, failed: Arc<AtomicBool>) {
    let controls = Arc::new(Controls::default());
    let mut stream = None;
    loop {
        let cmd = if stream.is_some() && controls.cabin.load(Relaxed) == 0 {
            // Stop rendering after the longest bell decays, even if the reader is idle.
            match rx.recv_timeout(Duration::from_secs(3)) {
                Ok(cmd) => cmd,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    stream.take();
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else if let Ok(cmd) = rx.recv() {
            cmd
        } else {
            break;
        };
        if failed.load(Relaxed) {
            stream.take();
            controls.cues.store(0, Relaxed);
        }
        if stream.is_none() && cmd.cabin == 0.0 && cmd.cue.is_none() {
            continue;
        }
        controls.level.store(cmd.level.to_bits(), Relaxed);
        controls.cabin.store(cmd.cabin.to_bits(), Relaxed);
        if let Some(cue) = cmd.cue {
            controls.cues.fetch_or(1 << cue as u32, Relaxed);
        }
        if stream.is_none() {
            failed.store(false, Relaxed);
            stream = open(controls.clone(), failed.clone());
            if stream.is_none() {
                failed.store(true, Relaxed);
                continue;
            }
        }
    }
    if stream.is_some() {
        controls.level.store(0, Relaxed);
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn open(controls: Arc<Controls>, failed: Arc<AtomicBool>) -> Option<Stream> {
    let device = cpal::default_host().default_output_device()?;
    let config = device.default_output_config().ok()?;
    let stream = match config.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, config.into(), controls, failed),
        SampleFormat::I16 => build::<i16>(&device, config.into(), controls, failed),
        SampleFormat::I24 => build::<cpal::I24>(&device, config.into(), controls, failed),
        SampleFormat::I32 => build::<i32>(&device, config.into(), controls, failed),
        SampleFormat::U16 => build::<u16>(&device, config.into(), controls, failed),
        SampleFormat::F64 => build::<f64>(&device, config.into(), controls, failed),
        _ => None,
    }?;
    stream.play().ok()?;
    Some(stream)
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    controls: Arc<Controls>,
    failed: Arc<AtomicBool>,
) -> Option<Stream> {
    let channels = config.channels as usize;
    let mut mixer = Mixer::new(config.sample_rate as f32);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                mixer.sync(&controls);
                for frame in data.chunks_exact_mut(channels) {
                    let [left, right] = mixer.next();
                    frame[0] = T::from_sample(if channels == 1 {
                        (left + right) * 0.5
                    } else {
                        left
                    });
                    if channels >= 2 {
                        frame[1] = T::from_sample(right);
                        frame[2..].fill(T::EQUILIBRIUM);
                    }
                }
            },
            move |err| {
                use cpal::ErrorKind::{DeviceChanged, RealtimeDenied, Xrun};
                if !matches!(err.kind(), Xrun | RealtimeDenied | DeviceChanged) {
                    failed.store(true, Relaxed);
                }
            },
            None,
        )
        .ok()
}

struct Mixer {
    voices: [Option<Voice>; 6],
    air: Cabin,
    rate: f32,
    level: f32,
    cabin: f32,
    target: f32,
    bed: f32,
}

impl Mixer {
    fn new(rate: f32) -> Self {
        Self {
            voices: Default::default(),
            air: Cabin::new(rate),
            rate,
            level: 0.0,
            cabin: 0.0,
            target: 0.0,
            bed: 0.0,
        }
    }

    fn sync(&mut self, controls: &Controls) {
        self.target = f32::from_bits(controls.level.load(Relaxed));
        self.bed = f32::from_bits(controls.cabin.load(Relaxed));
        let pending = controls.cues.swap(0, Relaxed);
        for cue in Cue::ALL {
            if pending & (1 << cue as u32) != 0
                && let Some(slot) = self.voices.iter_mut().find(|v| v.is_none())
            {
                *slot = Some(Voice::new(cue, self.rate));
            }
        }
    }

    fn next(&mut self) -> [f32; 2] {
        self.level += (self.target - self.level) * (95.0 / self.rate);
        self.cabin += (self.bed - self.cabin) * (4.5 / self.rate);
        let mut sample = if self.cabin > 0.0001 {
            self.air.next().map(|s| s * self.cabin)
        } else {
            [0.0; 2]
        };
        for slot in &mut self.voices {
            if let Some(v) = slot {
                if let Some([l, r]) = v.next() {
                    sample[0] += l;
                    sample[1] += r;
                } else {
                    *slot = None;
                }
            }
        }
        sample.map(|c| (c * self.level).clamp(-1.0, 1.0))
    }
}

#[test]
fn flight_mix_has_headroom_and_fades_to_silence() {
    // To audition the real mixer without opening a device, set YEJIAN_AUDIO_PREVIEW
    // to a new .wav path before running this test.
    let mut mixer = Mixer::new(24000.0);
    let controls = Controls::default();
    let mut pcm = Vec::new();
    controls.level.store(1.0_f32.to_bits(), Relaxed);
    for (cue, cabin, ms) in [
        (Cue::Takeoff, 1.0_f32, 3300),
        (Cue::Cruise, 0.66, 1800),
        (Cue::Page, 0.66, 900),
        (Cue::Bookmark, 0.66, 1150),
        (Cue::Pause, 0.0, 1300),
        (Cue::Resume, 0.66, 1300),
        (Cue::Approach, 0.8, 1900),
        (Cue::Landing, 0.0, 2850),
        (Cue::Timer, 0.0, 2900),
    ] {
        controls.cabin.store(cabin.to_bits(), Relaxed);
        controls.cues.store(1 << cue as u32, Relaxed);
        mixer.sync(&controls);
        for _ in 0..ms * 24 {
            for x in mixer.next() {
                assert!(x.abs() < 0.8);
                pcm.extend_from_slice(&((x * 32767.0) as i16).to_le_bytes());
            }
        }
    }
    assert_eq!(mixer.next(), [0.0, 0.0]);
    if let Some(path) = std::env::var_os("YEJIAN_AUDIO_PREVIEW") {
        use std::io::Write;
        let mut file = std::fs::File::create_new(path).unwrap();
        let n = pcm.len() as u32;
        file.write_all(b"RIFF").unwrap();
        file.write_all(&(n + 36).to_le_bytes()).unwrap();
        file.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x02\0").unwrap();
        file.write_all(&24000_u32.to_le_bytes()).unwrap();
        file.write_all(&96000_u32.to_le_bytes()).unwrap();
        file.write_all(b"\x04\0\x10\0data").unwrap();
        file.write_all(&n.to_le_bytes()).unwrap();
        file.write_all(&pcm).unwrap();
    }
}
