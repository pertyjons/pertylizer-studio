//! Notes carried to the engine.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceFilter {
    KeyRange,
    InstanceTranspose,
}

#[derive(Debug)]
pub struct NativeIntent {
    pub(super) source: NoteIntervalDisposition,
    pub(super) target: Option<ExactNoteTarget>,
    pub(super) filter: Option<VoiceFilter>,
}

impl NativeIntent {
    pub const fn source(&self) -> &NoteIntervalDisposition {
        &self.source
    }
    pub const fn voice_filter(&self) -> Option<VoiceFilter> {
        self.filter
    }
}

impl NativeIntent {
    pub(super) fn prepare(
        source: NoteIntervalDisposition,
        placed: &PatternPlacement,
        instance: &InstrumentInstance,
        target: NoteSlot,
        lane: NoteLane,
    ) -> Result<Self> {
        let mut filter = None;
        let target = if let NoteIntervalDisposition::Interval(note) = &source {
            // V1's
            // arrangement fallback differs from the instance's rejecting transpose.
            let placed_key = transpose_note(note.pitch(), placed.transpose.as_semitones())
                .unwrap_or(note.pitch());
            if !instance.performance.key_range.holds(placed_key) {
                filter = Some(VoiceFilter::KeyRange);
                None
            } else if let Some(key) =
                transpose_note(placed_key, instance.performance.transpose.as_semitones())
            {
                let articulation = build_note_articulation(
                    note,
                    Some(placed.transpose.as_semitones()),
                    instance.performance.transpose.as_semitones(),
                )
                .map_err(|err| match err {
                    ArticulationMappingError::PlacementGlidePitchOutOfRange => unsupported(
                        placed.id,
                        "glide source pitch out of MIDI range after placement transpose",
                    ),
                    ArticulationMappingError::InstrumentGlidePitchOutOfRange => unsupported(
                        placed.id,
                        "glide source pitch out of MIDI range after instrument transpose",
                    ),
                    ArticulationMappingError::Quantity(e) => e.into(),
                    ArticulationMappingError::Articulation(e) => e.into(),
                })?;
                Some(
                    ExactNoteTarget::new(
                        target,
                        checked(MidiNote::new(key.as_u8()))?,
                        checked(Velocity::new(
                            note.velocity()
                                .as_velocity()
                                .as_unit()
                                .as_normalized()
                                .as_f32(),
                        ))?,
                    )
                    .with_articulation(NoteArticulation {
                        lane,
                        ..articulation
                    }),
                )
            } else {
                filter = Some(VoiceFilter::InstanceTranspose);
                None
            }
        } else {
            None
        };
        Ok(Self {
            source,
            target,
            filter,
        })
    }
}

impl ProjectedNoteIntent for NativeIntent {
    const ADMITS_MONOPHONIC: bool = true;
    type LogicalKey = LogicalNoteOccurrence;
    fn logical_key(&self) -> &Self::LogicalKey {
        self.source.shaped_intent().occurrence()
    }
    fn target(&self) -> Option<ExactNoteTarget> {
        self.target
    }
}
