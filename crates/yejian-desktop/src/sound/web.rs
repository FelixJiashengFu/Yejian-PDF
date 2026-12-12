//! Native browser playback. The Web Audio graph owns the continuous bed so
//! scrolling, rendering a heavy PDF or suspending animation frames won't chop it.

use super::{
    Cue,
    synth::{Cabin, Voice},
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AudioBuffer, AudioBufferSourceNode, AudioContext, AudioContextState, AudioScheduledSourceNode,
    GainNode,
};

// Closing while a gesture is still resuming an interrupted context rejects
// the pending promise. Consume it here, and report output availability from
// the live context state (a rejected resume leaves the context suspended).
fn settle(promise: js_sys::Promise) {
    spawn_local(async move {
        let _ = JsFuture::from(promise).await;
    });
}

const RATE: usize = 24000;
const GESTURES: [&str; 3] = ["pointerup", "touchend", "keydown"];

#[derive(Default)]
pub(super) struct Output {
    graph: Option<Graph>,
    failed: bool,
}

impl Output {
    pub(super) fn apply(&mut self, level: f32, cabin: f32, cue: Option<Cue>) {
        if level == 0.0 {
            self.graph = None;
            self.failed = false;
            return;
        }
        if self.graph.is_none() {
            if cabin == 0.0 && cue.is_none() {
                return;
            }
            self.graph = Graph::new().ok();
        }
        self.failed = self
            .graph
            .as_mut()
            .is_none_or(|graph| graph.play(level, cabin, cue).is_err());
        if self.failed {
            self.graph = None;
        }
    }

    pub(super) fn unavailable(&self) -> bool {
        self.failed
            || self
                .graph
                .as_ref()
                .is_some_and(|g| g.context.state() != AudioContextState::Running)
    }
}

struct Graph {
    context: AudioContext,
    master: GainNode,
    cabin: Option<(AudioBufferSourceNode, GainNode)>,
    pending: Option<AudioBufferSourceNode>,
    unlock: Closure<dyn FnMut()>,
}

impl Graph {
    fn new() -> Result<Self, JsValue> {
        let context = AudioContext::new()?;
        let master = context.create_gain()?;
        master.gain().set_value(0.0);
        master.connect_with_audio_node(&context.destination())?;

        // Some mobile browsers require resume() synchronously in a real user
        // gesture. egui paints later on requestAnimationFrame.
        let audio = context.clone();
        let unlock = Closure::wrap(Box::new(move || {
            if audio.state() == AudioContextState::Suspended {
                let _ = audio.resume().map(settle);
            }
        }) as Box<dyn FnMut()>);
        if let Some(window) = web_sys::window() {
            for event in GESTURES {
                let _ =
                    window.add_event_listener_with_callback(event, unlock.as_ref().unchecked_ref());
            }
        }
        Ok(Self {
            context,
            master,
            cabin: None,
            pending: None,
            unlock,
        })
    }

    fn play(&mut self, level: f32, cabin: f32, cue: Option<Cue>) -> Result<(), JsValue> {
        let ctx = &self.context;
        let suspended = ctx.state() == AudioContextState::Suspended;
        if suspended {
            settle(ctx.resume()?);
        }
        self.master
            .gain()
            .set_target_at_time(level, ctx.current_time(), 0.011)?;
        if let Some(cue) = cue {
            if suspended && let Some(old) = self.pending.take() {
                // Don't play a backlog of blocked sounds once the browser unlocks audio.
                let _ = AudioScheduledSourceNode::stop(&old);
            }
            let mut voice = Voice::new(cue, RATE as f32);
            let frames = std::iter::from_fn(|| voice.next()).collect::<Vec<_>>();
            let source = ctx.create_buffer_source()?;
            source.set_buffer(Some(&buffer(ctx, &frames)?));
            source.connect_with_audio_node(&self.master)?;
            source.start()?;
            self.pending = suspended.then_some(source);
        }
        if cabin > 0.0 {
            if self.cabin.is_none() {
                let node = ctx.create_buffer_source()?;
                node.set_buffer(Some(&buffer(ctx, &cabin_loop())?));
                node.set_loop(true);
                let gain = ctx.create_gain()?;
                gain.gain().set_value(0.0);
                node.connect_with_audio_node(&gain)?;
                gain.connect_with_audio_node(&self.master)?;
                node.start()?;
                self.cabin = Some((node, gain));
            }
            if let Some((_, gain)) = &self.cabin {
                gain.gain()
                    .set_target_at_time(cabin, ctx.current_time(), 0.22)?;
            }
        } else if let Some((node, gain)) = self.cabin.take() {
            let now = ctx.current_time();
            gain.gain().set_target_at_time(0.0, now, 0.16)?;
            AudioScheduledSourceNode::stop_with_when(&node, now + 1.0)?;
        }
        Ok(())
    }
}

impl Drop for Graph {
    fn drop(&mut self) {
        if let Some(window) = web_sys::window() {
            for event in GESTURES {
                let _ = window.remove_event_listener_with_callback(
                    event,
                    self.unlock.as_ref().unchecked_ref(),
                );
            }
            if self.context.state() == AudioContextState::Running {
                let ctx = self.context.clone();
                let _ = self
                    .master
                    .gain()
                    .set_target_at_time(0.0, ctx.current_time(), 0.011);
                let close = Closure::once_into_js(move || {
                    let _ = ctx.close().map(settle);
                });
                if window
                    .set_timeout_with_callback_and_timeout_and_arguments_0(
                        close.unchecked_ref(),
                        110,
                    )
                    .is_ok()
                {
                    return;
                }
            }
        }
        let _ = self.context.close().map(settle);
    }
}

fn buffer(ctx: &AudioContext, frames: &[[f32; 2]]) -> Result<AudioBuffer, JsValue> {
    let sound = ctx.create_buffer(2, frames.len() as u32, RATE as f32)?;
    for channel in 0..2 {
        let pcm: Vec<_> = frames.iter().map(|s| s[channel]).collect();
        sound.copy_to_channel(&pcm, channel as i32)?;
    }
    Ok(sound)
}

fn cabin_loop() -> Vec<[f32; 2]> {
    let mut air = Cabin::new(RATE as f32);
    let mut frames: Vec<_> = (0..RATE * 16).map(|_| air.next()).collect();
    // Engine cycles are periodic. Crossfade the first 40 ms of filtered noise.
    let count = RATE / 25;
    for (i, frame) in frames[..count].iter_mut().enumerate() {
        let t = i as f32 / count as f32;
        let tail = air.next();
        for k in 0..2 {
            frame[k] = frame[k] * t + tail[k] * (1.0 - t);
        }
    }
    frames
}
