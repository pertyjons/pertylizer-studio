//! Binds, monitors and fences recording sources.
use super::*;

pub(crate) struct FenceOutcome {
    pub(crate) all_fenced: bool,
    pub(crate) monitor_release_keys: Vec<MidiNote>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct SourceFence {
    pub(super) at: SampleTime,
    /// `None` when fenced before `capture_origin` (closes before pass 0 with no notes captured).
    pub(super) pass_offset: Option<usize>,
    pub(super) tick: SongTick,
}

#[derive(Debug, Clone)]
pub(super) struct BoundSource {
    pub(super) generation: RecordedSourceGeneration,
    pub(super) initial_held_keys: BTreeSet<MidiNote>,
    pub(super) initial_sustain: bool,
    pub(super) fence: Option<SourceFence>,
    pub(super) latest_event_at: Option<SampleTime>,
    pub(super) next_serial: u64,
    /// Live capture-occurrence tracking (`key -> (occurrence, start_pass_offset)`); preserved
    /// across `fence` so delayed in-window `NoteOff` events (`at < fence`) still match and
    /// close their recorded notes accurately while reclaiming unused pass-segment reservations.
    pub(super) live_held: BTreeMap<MidiNote, (RecordedOccurrence, usize)>,
    /// The time of the last recorded onset or release of each key.
    pub(super) key_edges: BTreeMap<MidiNote, SampleTime>,
    /// The time of the last pedal change in the count-in.
    pub(super) pedal_edge: Option<SampleTime>,
    pub(super) live_pre_held: BTreeSet<MidiNote>,
    /// Keys currently auditioning on the player's monitor lane from this source, drained
    /// immediately on fence or auto-seal so no monitor voice is ever stranded.
    pub(super) monitored_held: BTreeMap<MidiNote, usize>,
}

impl ActiveLoopRecorder {
    pub(crate) fn is_source_fenced(&self, source_id: RecordingSourceId) -> bool {
        self.sources
            .get(&source_id)
            .is_some_and(|s| s.fence.is_some())
    }

    /// Bind an independent source with a session-unique `generation_raw` so successive takes
    /// on the same playback session never mint colliding `RecordedOccurrence` identities.
    pub(crate) fn bind_source(
        &mut self,
        generation_raw: u64,
        initial: CaptureSourceInitialState,
    ) -> Result<RecordingSourceId, JobError> {
        let (held_keys, sustain_pressed) = match initial {
            CaptureSourceInitialState::Known {
                held_keys,
                sustain_pressed,
            } => (held_keys, sustain_pressed),
            CaptureSourceInitialState::Unknown => {
                return Err(preparation(
                    "Cannot bind recording source with unknown held-key or pedal state",
                ));
            }
        };
        let id = RecordingSourceId::try_new(generation_raw)?;
        let generation = RecordedSourceGeneration::try_new(generation_raw).map_err(preparation)?;
        if self.sources.contains_key(&id) {
            return Err(preparation("Duplicate recording source identity"));
        }
        self.sources.insert(
            id,
            BoundSource {
                generation,
                initial_held_keys: held_keys.clone(),
                initial_sustain: sustain_pressed,
                fence: None,
                latest_event_at: None,
                next_serial: 1,
                live_held: BTreeMap::new(),
                key_edges: BTreeMap::new(),
                pedal_edge: None,
                live_pre_held: held_keys,
                monitored_held: BTreeMap::new(),
            },
        );
        Ok(id)
    }

    /// Record that a live monitor voice was queued/released for `source_id` so fencing or
    /// auto-sealing can release any still-sounding monitor voices cleanly.
    pub(crate) fn note_monitor_dispatched(
        &mut self,
        source_id: RecordingSourceId,
        key: MidiNote,
        is_note_on: bool,
    ) {
        let Some(source) = self.sources.get_mut(&source_id) else {
            return;
        };
        if is_note_on {
            *source.monitored_held.entry(key).or_insert(0) += 1;
        } else if let Some(count) = source.monitored_held.get_mut(&key) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                source.monitored_held.remove(&key);
            }
        }
    }

    /// Drain every still-monitored key across all bound sources (for clean monitor release on
    /// auto-seal or panic).
    pub(crate) fn drain_all_monitored_keys(&mut self) -> Vec<MidiNote> {
        let mut keys = Vec::new();
        for source in self.sources.values_mut() {
            for (key, count) in std::mem::take(&mut source.monitored_held) {
                for _ in 0..count {
                    keys.push(key);
                }
            }
        }
        keys
    }

    pub(crate) fn fence_source(
        &mut self,
        source_id: RecordingSourceId,
        at: SampleTime,
        clock: &LoopClock,
    ) -> Result<FenceOutcome, JobError> {
        let max_passes = u64::try_from(self.config.arm.max_passes.get())
            .map_err(|_| JobError::Limit("max passes conversion"))?;
        let source_start = self.config.arm.source.start();
        let source_end = self.config.arm.source.end();

        // Validate source presence, double-fence, and monotonic fence >= latest captured event
        // BEFORE mutating any state.
        {
            let Some(source) = self.sources.get(&source_id) else {
                return Err(preparation("Unknown recording source ID"));
            };
            if source.fence.is_some() {
                return Err(preparation("Recording source is already fenced"));
            }
            if source.latest_event_at.is_some_and(|last| at < last) {
                return Err(preparation(
                    "Fence timestamp cannot precede an already-captured event on this source",
                ));
            }
        }

        // Map `at` strictly when at or after `capture_origin`; never swallow mapping errors.
        let fence = if at.as_u64() < self.capture_origin.as_u64() {
            SourceFence {
                at,
                pass_offset: None,
                tick: source_start,
            }
        } else {
            let mapped = clock.map_input_timestamp(at)?;
            let base = self.base_pass(clock)?;
            // Both last-half-tick wrap roundings (`projected_pass > capture_pass`) AND exact
            // frame-0 wraps (`frame_in_pass == 0 && tick == window.start && capture_pass > base`)
            // close held notes cleanly at the prior pass's `source_end` without a phantom
            // one-tick carry-in in the next pass.
            let (raw_pass, tick) = if mapped.projected_pass() > mapped.capture_pass() {
                (mapped.capture_pass(), source_end)
            } else if mapped.frame_in_pass().as_u64() == 0
                && mapped.tick() == clock.window().start()
                && mapped.capture_pass() > base
            {
                (
                    LoopPassIndex::new(mapped.capture_pass().as_u64().saturating_sub(1)),
                    source_end,
                )
            } else {
                let tick = SongTick::new(
                    clock
                        .anchor()
                        .as_u64()
                        .checked_add(mapped.tick().as_u64())
                        .ok_or(JobError::Limit("fence tick overflow"))?,
                );
                (mapped.projected_pass(), tick)
            };
            if raw_pass < base {
                SourceFence {
                    at,
                    pass_offset: None,
                    tick: source_start,
                }
            } else {
                let offset_u64 = raw_pass.as_u64() - base.as_u64();
                let clamped_offset_u64 = offset_u64.min(max_passes.saturating_sub(1));
                let clamped_tick = if offset_u64 >= max_passes {
                    source_end
                } else {
                    tick
                };
                let pass_offset = usize::try_from(clamped_offset_u64)
                    .map_err(|_| JobError::Limit("fence pass offset overflow"))?;
                // The fence can be the first to tell of its pass, as an input can.
                self.base_loop_pass = Some(base);
                self.captured_pass_count = self.captured_pass_count.max(pass_offset + 1);
                SourceFence {
                    at,
                    pass_offset: Some(pass_offset),
                    tick: clamped_tick,
                }
            }
        };

        let mut monitor_release_keys = Vec::new();
        if let Some(source) = self.sources.get_mut(&source_id) {
            source.fence = Some(fence);
            for (key, count) in std::mem::take(&mut source.monitored_held) {
                for _ in 0..count {
                    monitor_release_keys.push(key);
                }
            }
        }
        let all_fenced =
            !self.sources.is_empty() && self.sources.values().all(|entry| entry.fence.is_some());
        Ok(FenceOutcome {
            all_fenced,
            monitor_release_keys,
        })
    }
}
