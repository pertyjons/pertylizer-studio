//! Splits voices between compiled and live notes.
use super::*;

/// A host resource partition; never canonical instrument data.
#[cfg(all(test, feature = "mixed-source-rehearsal"))]
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct MixedVoiceSplit {
    pub(super) compiled: HeldNoteCount,
    pub(super) live: HeldNoteCount,
}

#[cfg(all(test, feature = "mixed-source-rehearsal"))]
impl MixedVoiceSplit {
    pub fn new(compiled: HeldNoteCount, live: HeldNoteCount) -> Result<Self> {
        if compiled.get() == 0
            || live.get() == 0
            || compiled.get().checked_add(live.get()).is_none()
        {
            return Err(Fault::InvalidMixedVoiceSplit { compiled, live });
        }
        Ok(Self { compiled, live })
    }
}

#[derive(Clone, Copy)]
pub(crate) enum VoiceOwnership {
    Exclusive,
    #[cfg(all(test, feature = "mixed-source-rehearsal"))]
    Mixed(MixedVoiceSplit),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProducerShape {
    Exclusive([HeldNoteCount; 1]),
    #[cfg(all(test, feature = "mixed-source-rehearsal"))]
    Mixed([HeldNoteCount; 2]),
}

impl ProducerShape {
    pub(super) fn ranges(&self) -> &[HeldNoteCount] {
        match self {
            Self::Exclusive(ranges) => ranges,
            #[cfg(all(test, feature = "mixed-source-rehearsal"))]
            Self::Mixed(ranges) => ranges,
        }
    }
    pub(super) fn compiled(self) -> HeldNoteCount {
        match self {
            Self::Exclusive([compiled]) => compiled,
            #[cfg(all(test, feature = "mixed-source-rehearsal"))]
            Self::Mixed([compiled, _]) => compiled,
        }
    }
}

impl VoiceOwnership {
    pub(super) fn producer_shape(self, voices: VoiceCount) -> ProducerShape {
        match self {
            Self::Exclusive => ProducerShape::Exclusive([HeldNoteCount::measured(voices.get())]),
            #[cfg(all(test, feature = "mixed-source-rehearsal"))]
            Self::Mixed(split) => ProducerShape::Mixed([split.compiled, split.live]),
        }
    }
    pub(super) fn declarations(
        self,
        voices: VoiceCount,
        stealing: StealingPolicy,
    ) -> Result<PlanDeclarations> {
        let compiled = |count| NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: count,
            simultaneous_holds: EventCount::NONE,
        };
        let producers = match self.producer_shape(voices) {
            ProducerShape::Exclusive([capacity]) => {
                let mut producers =
                    source_storage::reserve(SourceStorageEntries::new(1), "note producers")?;
                source_storage::push(&mut producers, compiled(capacity), "note producers")?;
                producers
            }
            #[cfg(all(test, feature = "mixed-source-rehearsal"))]
            ProducerShape::Mixed([compiled_capacity, live_capacity]) => {
                let total = compiled_capacity
                    .get()
                    .checked_add(live_capacity.get())
                    .ok_or(Fault::InvalidMixedVoiceSplit {
                        compiled: compiled_capacity,
                        live: live_capacity,
                    })?;
                if total != voices.get() {
                    return Err(Fault::MixedVoiceTotal {
                        total: HeldNoteCount::measured(total),
                        authored: voices,
                    });
                }
                let mut producers =
                    source_storage::reserve(SourceStorageEntries::new(2), "note producers")?;
                source_storage::push(
                    &mut producers,
                    compiled(compiled_capacity),
                    "note producers",
                )?;
                source_storage::push(
                    &mut producers,
                    NoteProducerDeclaration {
                        compiled: false,
                        simultaneous_notes: live_capacity,
                        simultaneous_holds: EventCount::measured(live_capacity.get()),
                    },
                    "note producers",
                )?;
                producers
            }
        };
        Ok(PlanDeclarations {
            note_producers: producers,
            held_notes: HeldNoteCount::measured(voices.get()),
            voices_per_instrument: voices,
            stealing,
            ..PlanDeclarations::default()
        })
    }
}

#[cfg(test)]
pub(super) fn require_no_stealing(instance: &InstrumentInstance) -> Result<()> {
    if instance.performance.stealing_strategy != StealingStrategy::None {
        return Err(unsupported(instance.id, "allocation/stealing policy"));
    }
    Ok(())
}

pub(super) fn stealing_disposition(instance: &InstrumentInstance) -> Option<Disposition> {
    let authored = instance.performance.stealing_strategy;
    matches!(
        authored,
        StealingStrategy::Quietest | StealingStrategy::LowestPriority
    )
    .then_some(Disposition::OldestEligibleStealing {
        instrument: instance.id,
        authored,
    })
}

pub(super) fn stealing_policy(
    instance: &InstrumentInstance,
    _ownership: VoiceOwnership,
) -> Result<StealingPolicy> {
    let fade = perty_engine::time::FrameCount::new(128);
    Ok(match instance.performance.stealing_strategy {
        StealingStrategy::None => StealingPolicy::None,
        // ADR-0058: releasing indices are already free. Among held voices
        // these three strategies take the earliest admitted onset.
        StealingStrategy::Oldest
        | StealingStrategy::Quietest
        | StealingStrategy::LowestPriority => StealingPolicy::Oldest { fade },
        StealingStrategy::SameNote => StealingPolicy::SameNote { fade },
    })
}

pub(super) fn voice_allocation(
    instance: &perty_project::document::InstrumentInstance,
) -> perty_engine::ir::VoiceAllocation {
    use perty_engine::ir::{UnisonSettings, VoiceAllocation};
    match instance.performance.allocation_mode {
        AllocationMode::Mono => VoiceAllocation::Mono,
        AllocationMode::Legato => VoiceAllocation::Legato,
        AllocationMode::Unison => VoiceAllocation::Unison(UnisonSettings::new(
            instance.performance.unison_detune.as_cents(),
            instance.performance.unison_spread.as_normalized(),
        )),
        AllocationMode::Polyphonic => VoiceAllocation::Polyphonic,
    }
}
