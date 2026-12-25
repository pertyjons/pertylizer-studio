//! Reads telemetry into meters and samples.
use super::*;

fn read_sample_count(read: TelemetryRead, buf_len: usize) -> usize {
    let frames = read.frames.as_usize().unwrap_or(0);
    let channels = read.metadata.layout.channels();
    frames.saturating_mul(channels).min(buf_len)
}

fn apply_read_to_targets(
    targets: &mut BTreeMap<ObservationTarget, TargetEntry>,
    slot: TapSlot,
    read: TelemetryRead,
    samples: &[f32],
) {
    for entry in targets.values_mut() {
        if entry.slot != Some(slot) {
            continue;
        }
        if !samples.is_empty() {
            match read.metadata.layout {
                ChannelLayout::Mono => entry.meter.push_mono(samples),
                ChannelLayout::Stereo => entry.meter.push_interleaved_stereo(samples),
            }
        }
        entry.status.plan = read.plan;
        entry.status.generation = read.generation;
        entry.status.metadata = read.metadata;
        entry.status.decimation = read.decimation;
        entry.status.ended = read.ended;
        entry.status.frames_read = FrameCount::new(
            entry
                .status
                .frames_read
                .as_u64()
                .saturating_add(read.frames.as_u64()),
        );
        entry.status.dropped_frames = FrameCount::new(
            entry
                .status
                .dropped_frames
                .as_u64()
                .saturating_add(read.dropped.as_u64()),
        );
        entry.status.behind_frames = read.behind;
    }
}

impl LiveObservationHub {
    /// Drain all active transport handles into the preallocated scratch buffer, update every
    /// subscribed target's [`LevelMeterAnalyzer`] and loss counters, and return snapshots in
    /// canonical [`ObservationTarget`] order.
    pub fn poll_meters(&mut self) -> Vec<TargetMeterSnapshot> {
        let slot_keys: Vec<(TapSlot, TelemetryHandle)> = self
            .slot_handles
            .iter()
            .map(|(key, shared)| (key.slot(), shared.handle))
            .collect();

        for (slot, handle) in slot_keys {
            let Some(read) = self.consumer.read(handle, &mut self.scratch) else {
                continue;
            };
            let sample_count = read_sample_count(read, self.scratch.len());
            // Split borrow: copy slice length and update every aliased target from `scratch`.
            let scratch_ptr = &self.scratch[..sample_count];
            apply_read_to_targets(&mut self.targets, slot, read, scratch_ptr);
        }

        self.targets
            .iter()
            .map(|(target, entry)| TargetMeterSnapshot {
                target: target.clone(),
                reading: entry.meter.reading(),
                status: entry.status,
            })
            .collect()
    }

    /// Drain raw or decimated samples for `target` directly into `into` (for off-thread
    /// oscilloscope, spectrum, spectrogram, vectorscope, or tuner analyzers) while keeping
    /// all targets aliased to that tap slot's level meters and loss counters up to date.
    pub fn poll_target_samples(
        &mut self,
        target: &ObservationTarget,
        into: &mut [f32],
    ) -> Option<TelemetryRead> {
        let slot = self.targets.get(target)?.slot?;
        let handle = self.slot_handles.get(&TapSlotKey(slot))?.handle;
        let read = self.consumer.read(handle, into)?;
        let sample_count = read_sample_count(read, into.len());
        apply_read_to_targets(&mut self.targets, slot, read, &into[..sample_count]);
        Some(read)
    }

    /// Borrow the latest metered snapshot for `target` without polling the transport.
    #[must_use]
    pub fn meter(&self, target: &ObservationTarget) -> Option<TargetMeterSnapshot> {
        let entry = self.targets.get(target)?;
        Some(TargetMeterSnapshot {
            target: target.clone(),
            reading: entry.meter.reading(),
            status: entry.status,
        })
    }

    /// Clear clip flags and peak-hold values across all subscribed meters.
    pub fn clear_peaks_and_clips(&mut self) {
        for entry in self.targets.values_mut() {
            entry.meter.clear_peaks_and_clips();
        }
    }
}
