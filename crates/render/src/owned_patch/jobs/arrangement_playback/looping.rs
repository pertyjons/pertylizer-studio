//! Going around in a part of the song.
use super::*;

/// The part of the song that playback goes around in, with the clock of one plan.
pub(super) struct Around {
    region: Option<TransportLoop>,
    /// Its first frame and the one after its last. None if it is off or too short.
    frames: Option<(u64, u64)>,
    /// A seek went past the loop, so the song plays on from there.
    past: bool,
}

/// A new plan comes in between two blocks, and a loop that ends with each of them would keep it
/// out. This is longer than a block, and 11 ms at 48 kHz.
const LEAST: u64 = 8 * QUANTUM_FRAMES as u64;

impl Around {
    pub(super) fn new(region: Option<TransportLoop>, clock: &TempoMap) -> Self {
        // The clock refuses only what lies too far away to be played.
        let frame = |at: SongTick| clock.position_of(MusicalTick::new(at.as_u64())).ok();
        let frames = region
            .filter(|region| region.enabled)
            .and_then(|region| Some((frame(region.start)?.as_u64(), frame(region.end)?.as_u64())))
            .filter(|(start, end)| end.saturating_sub(*start) >= LEAST);
        Self {
            region,
            frames,
            past: false,
        }
    }

    /// The same part in another plan.
    pub(super) fn carried(&self, clock: &TempoMap) -> Self {
        Self {
            past: self.past,
            ..Self::new(self.region, clock)
        }
    }

    /// Where playback begins.
    pub(super) fn start(&self) -> u64 {
        self.frames.map_or(0, |(start, _)| start)
    }

    /// Notes that playback jumps to `frame`.
    pub(super) fn jumped(&mut self, frame: u64) {
        self.past = self.frames.is_some_and(|(_, end)| frame >= end);
    }

    /// The frame that playback does not reach: the end of the loop, or else of the song.
    pub(super) fn turn(&self, end_frame: FrameCount) -> u64 {
        match self.frames {
            Some((_, end)) if !self.past => end,
            _ => end_frame.as_u64(),
        }
    }

    /// Where playback goes on from [`Self::turn`], if it does.
    fn back(&self, repeat: bool) -> Option<u64> {
        match self.frames {
            Some((start, _)) if !self.past => Some(start),
            _ => repeat.then_some(0),
        }
    }
}

impl ArrangementPlayback {
    /// Goes around in another part of the song from now on, or in none. Playback that is
    /// past its end goes to its start.
    pub fn set_loop(&mut self, region: Option<TransportLoop>) {
        self.around = Around::new(region, &self.clock);
        if let Some(pending) = &mut self.pending_replacement {
            pending.around = Around::new(region, &pending.clock);
        }
    }

    /// Whether playback stands at the end of the loop or the song, with nothing on its way.
    pub(super) fn at_turn(&self) -> bool {
        self.pending_replacement.is_none()
            && self.pending_jump.is_none()
            && self.requested_seek.is_none()
            // The last jump is taken with the next quantum, and only then can another follow.
            && !self.control.has_outstanding()
            && self.audio_frames_pulled >= self.active_origin_output
            && self.current_musical_frame(self.audio_frames_pulled)
                >= self.around.turn(self.end_frame)
    }

    pub(super) fn goes_on_at(&self, repeat: bool) -> Option<u64> {
        self.around.back(repeat)
    }

    /// The end of what a seek can go to: of the song, or of a loop that ends later.
    pub fn reach(&self) -> SongTick {
        self.last().1
    }

    /// The last place that can play. A loop can lie after the last clip.
    pub(super) fn last(&self) -> (u64, SongTick) {
        match (self.around.frames, self.around.region) {
            (Some((_, end)), Some(region)) if end > self.end_frame.as_u64() => (end, region.end),
            _ => (self.end_frame.as_u64(), self.end_tick),
        }
    }
}
