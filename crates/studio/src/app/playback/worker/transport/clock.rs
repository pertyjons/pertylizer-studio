//! Follows submitted blocks until they are heard.
use super::*;

pub(super) const REPORT_INTERVAL: Duration = Duration::from_millis(32);

/// A rendered block the device has not finished playing.
struct Block {
    /// The number of submitted frames up to and including this block.
    end: usize,
    position: SongTick,
}

pub(super) struct Clock {
    period: Duration,
    /// When the next block is due without a device.
    deadline: Instant,
    next_report: Instant,
    submitted: usize,
    /// The number of submitted frames that holds the whole arrangement.
    end: Option<usize>,
    blocks: VecDeque<Block>,
    /// End of the sampled window in submitted device frames. Accumulation
    /// continues in the renderer while the device or mailbox catches up.
    pending_meter: Option<(usize, Arc<crate::app::playback::MixerLevels>)>,
}

fn after_block(frames: usize) -> Result<usize, JobError> {
    frames
        .checked_add(BLOCK)
        .ok_or(JobError::Limit("playback frames"))
}

impl Clock {
    pub(super) fn new(now: Instant, period: Duration) -> Self {
        Self {
            period,
            deadline: now,
            next_report: now,
            submitted: 0,
            end: None,
            blocks: VecDeque::new(),
            pending_meter: None,
        }
    }

    pub(super) fn stage_meter(&mut self, player: &mut ArrangementPlayback) {
        // A window waits for the device and the mailbox. Only the last one joins
        // it, since nothing asks for another after the end.
        if self.pending_meter.is_some() && !self.ended() {
            return;
        }
        let Some(levels) = player.mixer_levels() else {
            return;
        };
        player.clear_mixer_levels();
        let end = self.end.unwrap_or(self.submitted);
        match &mut self.pending_meter {
            Some((heard_at, waiting)) => {
                Arc::make_mut(waiting).append(&levels);
                *heard_at = end;
            }
            None => self.pending_meter = Some((end, Arc::new(levels))),
        }
    }

    pub(super) fn meter(&self, heard: usize, generation: SeekGeneration) -> Option<Event> {
        let (end, levels) = self.pending_meter.as_ref()?;
        (*end <= heard).then(|| Event::Meters(generation, levels.clone()))
    }

    pub(super) fn clear_meter(&mut self) {
        self.pending_meter = None;
    }

    /// Keeps the master of a waiting window whose plan has been replaced.
    pub(super) fn retire_meter(&mut self) {
        if let Some((_, levels)) = &mut self.pending_meter {
            Arc::make_mut(levels).retire_sources();
        }
    }

    /// Whether the last block of the arrangement has been rendered.
    pub(super) fn ended(&self) -> bool {
        self.end.is_some()
    }

    /// Marks the block about to be submitted as the last one.
    pub(super) fn end_with_next_block(&mut self) -> Result<(), JobError> {
        self.end = Some(after_block(self.submitted)?);
        Ok(())
    }

    /// Counts a block. Silence after the end has no position.
    pub(super) fn submit(&mut self, position: Option<SongTick>) -> Result<(), JobError> {
        self.submitted = after_block(self.submitted)?;
        if let Some(position) = position {
            self.blocks.push_back(Block {
                end: self.submitted,
                position,
            });
        }
        Ok(())
    }

    /// The frames heard when `queued` frames still wait in the device.
    pub(super) fn heard(&self, queued: usize) -> usize {
        self.submitted.saturating_sub(queued)
    }

    /// Only rendered frames have telemetry. Exclude silence sent to drain the device.
    pub(super) fn queued_audio(&self, heard: usize) -> Result<FrameCount, JobError> {
        let queued = self.end.unwrap_or(self.submitted).saturating_sub(heard);
        Ok(FrameCount::new(
            u64::try_from(queued).map_err(|_| JobError::State)?,
        ))
    }

    /// Waits out one block without a device. Everything submitted counts as heard.
    pub(super) fn pace(&mut self) -> usize {
        self.deadline += self.period;
        std::thread::sleep(self.deadline.saturating_duration_since(Instant::now()));
        self.submitted
    }

    /// Leaves the block being heard first.
    /// Between device advances the front block is still playing.
    pub(super) fn advance(&mut self, heard: usize) {
        while self.blocks.len() > 1 && self.blocks.front().is_some_and(|block| block.end <= heard) {
            self.blocks.pop_front();
        }
    }

    /// Whether the end and the device's `margin` of silence after it have been heard.
    pub(super) fn drained(
        &self,
        heard: usize,
        margin: impl FnOnce() -> Result<usize, JobError>,
    ) -> Result<bool, JobError> {
        match self.end.and_then(|end| heard.checked_sub(end)) {
            Some(past) => Ok(past >= margin()?),
            None => Ok(false),
        }
    }

    /// Reports the next position without waiting for the interval.
    pub(super) fn report_soon(&mut self, now: Instant) {
        self.next_report = now;
    }

    /// The position to show, when a report is due.
    pub(super) fn due(&self, now: Instant) -> Option<SongTick> {
        if self.ended() || now < self.next_report {
            return None;
        }
        self.blocks.front().map(|block| block.position)
    }

    /// Starts the next interval, whether or not the report was delivered.
    pub(super) fn reported(&mut self, now: Instant) {
        self.next_report = now + REPORT_INTERVAL;
    }
}
