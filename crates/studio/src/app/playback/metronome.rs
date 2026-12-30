//! Clicks on every beat of a loop, mixed on the worker after the project audio.
use perty_engine::time::FrameCount;
use perty_project::{automation::SongTick, notes::ClipTick};
use perty_render::owned_patch::jobs::JobError;
use perty_render::owned_patch::jobs::LoopClock;

const SECONDS: f32 = 0.04;
/// The output lowers everything to an eighth, so a click peaks near -18 dBFS.
const LEVEL: f32 = 1.;
const DECAY: f32 = 120.;
const BAR_HZ: f32 = 1760.;
const BEAT_HZ: f32 = 1175.;
const BEATS_PER_BAR: usize = 4;

pub(super) struct Metronome {
    /// Where each beat starts within a pass, in rising order.
    beats: Vec<u64>,
    loop_frames: u64,
    rate: f32,
    /// The pitch of the sounding click and the frames since it began.
    click: Option<(f32, u32)>,
}

impl Metronome {
    pub fn new(clock: &LoopClock) -> Result<Self, JobError> {
        let window = clock.window();
        let mut beats = Vec::new();
        let mut tick = window.start().as_u64();
        while tick < window.end().as_u64() {
            beats.push(clock.tick_to_frame(ClipTick::new(tick))?.as_u64());
            tick = tick.saturating_add(SongTick::TICKS_PER_QUARTER);
        }
        Ok(Self {
            beats,
            loop_frames: clock.loop_frames().as_u64(),
            rate: clock.rate().as_f32(),
            click: None,
        })
    }

    /// Adds the clicks to interleaved stereo that starts `at` frames into a pass. A click
    /// begins only within the first `on` frames.
    pub fn mix(&mut self, samples: &mut [f32], at: FrameCount, on: u64) {
        let mut position = at.as_u64();
        for (index, frame) in (0..).zip(samples.as_chunks_mut::<2>().0) {
            if position >= self.loop_frames {
                position = 0;
            }
            if index < on
                && let Ok(beat) = self.beats.binary_search(&position)
            {
                let pitch = if beat.is_multiple_of(BEATS_PER_BAR) {
                    BAR_HZ
                } else {
                    BEAT_HZ
                };
                self.click = Some((pitch, 0));
            }
            if let Some((pitch, age)) = &mut self.click {
                let seconds = *age as f32 / self.rate;
                let phase = std::f32::consts::TAU * *pitch * seconds;
                let value = LEVEL * phase.sin() * (-DECAY * seconds).exp();
                for sample in frame {
                    *sample += value;
                }
                *age += 1;
                if seconds >= SECONDS {
                    self.click = None;
                }
            }
            position += 1;
        }
    }
}

#[cfg(test)]
mod tests;
