//! Places keys played over a loop on the audio that was playing when they arrived.
//!
//! The time is the number of loop frames the device callback has taken, so it
//! advances by one device period at a time. It is no measure of when the sound
//! leaves the speaker. ADR-0022 owns that mapping.
use super::*;
use crate::app::playback::output::Gate;
use perty_engine::time::SampleTime;
use perty_project::notes::TickSpan;
use perty_render::owned_patch::jobs::{LoopClock, LoopPassIndex};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

/// Loop frames that have been played, readable from the thread that receives keys.
#[derive(Default)]
pub(in crate::app::playback) struct Played {
    running: AtomicBool,
    // Used without a device, where the worker paces itself.
    frames: AtomicU64,
}

impl Played {
    /// Starts placing keys. Until then nothing has been heard to play along with.
    pub fn start(&self) {
        self.running.store(true, Ordering::Release);
    }

    pub fn advance(&self, consumed: FrameCount) {
        self.frames.store(consumed.as_u64(), Ordering::Release);
    }

    pub fn now(&self, device: Option<&Gate>) -> Option<FrameCount> {
        self.running.load(Ordering::Acquire).then(|| {
            device.map_or_else(
                || FrameCount::new(self.frames.load(Ordering::Acquire)),
                Gate::consumed,
            )
        })
    }
}

/// Where a played key begins in the loop, and how long it was held once released.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app::playback) struct Heard {
    pub key: MidiNote,
    pub velocity: NoteVelocity,
    pub pass: LoopPassIndex,
    pub start: ClipTick,
    pub held: Option<TickSpan>,
}

/// Pairs the presses and releases of the keys played over one loop.
#[derive(Default)]
pub(super) struct Placement {
    down: BTreeMap<(Option<MidiSlot>, MidiNote), Heard>,
    waiting: VecDeque<Heard>,
    /// A key was dropped from the display, until it has been told.
    pub lost: bool,
}

impl Placement {
    /// Ends the held keys where the loop is now, before a seek or when all
    /// keys are released at once.
    pub fn end(&mut self, clock: &LoopClock) -> Result<(), JobError> {
        let at = clock.audible_position()?.map(|at| (at.pass(), at.tick()));
        for heard in std::mem::take(&mut self.down).into_values() {
            self.release(clock, heard, at);
        }
        Ok(())
    }

    /// The oldest key that the UI has not received.
    pub fn next(&self) -> Option<Heard> {
        self.waiting.front().copied()
    }

    pub fn delivered(&mut self) {
        let _sent = self.waiting.pop_front();
    }

    // A stalled UI loses the oldest keys of this display, never the sound.
    fn report(&mut self, heard: Heard) {
        if self.waiting.len() >= MONITOR_CAPACITY {
            let _oldest = self.waiting.pop_front();
            self.lost = true;
        }
        self.waiting.push_back(heard);
    }

    pub fn place(&mut self, clock: &LoopClock, input: &Input) {
        // A key from before the retained history, such as just before a seek, has no place.
        let at = input
            .at
            .and_then(|at| clock.map_input_timestamp(SampleTime::new(at.as_u64())).ok())
            .map(|at| (at.projected_pass(), at.tick()));
        if let Some(velocity) = input.velocity {
            self.down.remove(&(input.lane, input.key));
            if let Some((pass, start)) = at {
                let heard = Heard {
                    key: input.key,
                    velocity,
                    pass,
                    start,
                    held: None,
                };
                self.down.insert((input.lane, input.key), heard);
                self.report(heard);
            }
        } else if let Some(heard) = self.down.remove(&(input.lane, input.key)) {
            self.release(clock, heard, at);
        }
    }

    fn release(&mut self, clock: &LoopClock, heard: Heard, at: Option<(LoopPassIndex, ClipTick)>) {
        let ticks = |pass: LoopPassIndex, tick: ClipTick| {
            pass.as_u64()
                .checked_mul(clock.window().length().as_u64())?
                .checked_add(tick.as_u64())
        };
        // The device can be ahead of the clock that ends every key. A key never ends
        // before it began.
        let Some(held) = at.and_then(|(pass, end)| {
            Some(ticks(pass, end)?.saturating_sub(ticks(heard.pass, heard.start)?))
        }) else {
            return;
        };
        self.report(Heard {
            held: Some(TickSpan::new(held)),
            ..heard
        });
    }
}
