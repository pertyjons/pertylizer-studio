//! Voice counts, stealing and allocation of one instrument.
use super::*;

pub(super) fn declarations(voices: VoiceCount, stealing: StealingPolicy) -> PlanDeclarations {
    PlanDeclarations {
        note_producers: vec![NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(voices.get()),
            simultaneous_holds: EventCount::NONE,
        }],
        held_notes: HeldNoteCount::measured(voices.get()),
        voices_per_instrument: voices,
        stealing,
        ..PlanDeclarations::default()
    }
}

pub(super) fn stealing_policy(instance: &InstrumentInstance) -> StealingPolicy {
    let fade = perty_engine::time::FrameCount::new(128);
    match instance.performance.stealing_strategy {
        StealingStrategy::None => StealingPolicy::None,
        StealingStrategy::Oldest => StealingPolicy::Oldest { fade },
        StealingStrategy::SameNote => StealingPolicy::SameNote { fade },
    }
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
