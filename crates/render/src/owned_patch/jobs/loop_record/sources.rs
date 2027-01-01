//! Binds recording sources and follows the keys they monitor.
use super::*;

/// A key that is played over the loop. One from the user interface has no channel.
pub(crate) type MonitoredKey = (Option<MidiChannel>, MidiNote);

#[derive(Debug, Clone)]
pub(super) struct BoundSource {
    pub(super) generation: RecordedSourceGeneration,
    pub(super) initial_held_keys: BTreeSet<MidiNote>,
    pub(super) initial_sustain: bool,
    pub(super) latest_event_at: Option<SampleTime>,
    pub(super) next_serial: u64,
    /// The occurrence and first pass of each key that is held, to match its release.
    pub(super) live_held: BTreeMap<MidiNote, (RecordedOccurrence, usize)>,
    /// The time of the last recorded onset or release of each key.
    pub(super) key_edges: BTreeMap<MidiNote, SampleTime>,
    /// The time of the last pedal change in the count-in.
    pub(super) pedal_edge: Option<SampleTime>,
    pub(super) live_pre_held: BTreeSet<MidiNote>,
    /// Keys currently auditioning on the player's monitor lane from this source, drained
    /// immediately on auto-seal so no monitor voice is ever stranded.
    pub(super) monitored_held: BTreeMap<MonitoredKey, usize>,
}

impl ActiveLoopRecorder {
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

    /// Record that a live monitor voice was queued/released for `source_id` so
    /// auto-sealing can release any still-sounding monitor voices cleanly.
    pub(crate) fn note_monitor_dispatched(
        &mut self,
        source_id: RecordingSourceId,
        key: MonitoredKey,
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
    pub(crate) fn drain_all_monitored_keys(&mut self) -> Vec<MonitoredKey> {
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
}
