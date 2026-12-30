//! Unpublished native root for a fresh project, with ordinary 12-TET.
use crate::{
    authoring::{AllocationAuthority, AllocationBatch},
    document::{MasterBus, ProjectCandidate, ProjectMetadata},
    editor::{EditorMetadata, EditorRowCount, EditorRowGrid, EditorTicksPerRow},
    graph::GraphDefinition,
    identity::{AllocationError, AllocationState, ProjectNamespace},
    sampling::{SamplingData, SamplingError},
    transport::{BeatDenominator, BeatsPerBar, Meter, TempoBpm, Transport, TransportError},
    tuning::{
        KeyboardMapping, ReferenceFrequency, ScaleCents, ScaleDefinition, ScaleDegree,
        ScaleInterval, TuningDefinition, TuningError,
    },
    values::{GlideTime, LinearGain, ValueError},
};
use perty_core::{
    midi::MidiNote,
    units::{Cents, Gain, Hertz, Seconds},
};

#[derive(Debug, thiserror::Error)]
pub enum FreshProjectRootError {
    #[error(transparent)]
    Allocation(#[from] AllocationError),
    #[error(transparent)]
    Tuning(#[from] TuningError),
    #[error(transparent)]
    Value(#[from] ValueError),
    #[error(transparent)]
    Sampling(#[from] SamplingError),
    #[error(transparent)]
    Transport(#[from] TransportError),
}

/// No authority has been committed. Continue `allocation` when reserving source
/// owners, then update the candidate floor after every remaining allocation.
#[derive(Debug)]
#[must_use]
pub struct PreparedProjectRoot {
    pub candidate: ProjectCandidate,
    pub authority: AllocationAuthority,
    pub allocation: AllocationBatch,
}

/// The Application owns namespace freshness/reservation and protected opening.
/// This cold constructor has no incumbent, saved path, runtime or publication.
pub fn prepare_fresh_project_root(
    namespace: ProjectNamespace,
) -> Result<PreparedProjectRoot, FreshProjectRootError> {
    let authority = AllocationAuthority::open(AllocationState::new(namespace));
    let mut allocation = authority.begin();
    let tuning_id = allocation.allocate()?;
    let mapping_id = allocation.allocate()?;
    let mut keys = [ScaleDegree::new(0); 128];
    for (key, degree) in (0_i32..128).zip(&mut keys) {
        *degree = ScaleDegree::new(key - i32::from(MidiNote::A4.as_u8()));
    }
    let mut degrees = Vec::with_capacity(12);
    for semitone in 0_u16..12 {
        let cents = Cents::new(f32::from(semitone) * 100.0).map_err(|_| ValueError::Range)?;
        degrees.push(ScaleInterval::Cents {
            value: ScaleCents::try_from(cents)?,
        });
    }
    let scale = ScaleDefinition::new(
        ScaleInterval::Cents {
            value: ScaleCents::try_from(Cents::OCTAVE)?,
        },
        degrees,
    )?;
    let tuning = TuningDefinition::new(
        tuning_id,
        "12-TET".into(),
        scale,
        KeyboardMapping::new(mapping_id, keys),
        MidiNote::A4,
        ReferenceFrequency::try_from(Hertz::A4)?,
        None,
    )?;
    let master_gain = Gain::new(0.8).map_err(|_| ValueError::Range)?;
    let master = MasterBus {
        id: allocation.allocate()?,
        volume: LinearGain::try_from(master_gain)?,
        effects: GraphDefinition {
            id: allocation.allocate()?,
            nodes: Vec::new(),
            edges: Vec::new(),
            output: None,
        },
        effect_order: Vec::new(),
    };
    let candidate = ProjectCandidate {
        allocation: allocation.candidate_snapshot(&authority)?,
        seed: None,
        metadata: ProjectMetadata {
            name: String::new(),
            description: String::new(),
            song_author: String::new(),
            author: None,
        },
        default_glide: GlideTime::try_from(Seconds::ZERO)?,
        default_tuning: tuning_id,
        tunings: vec![tuning],
        sampling: SamplingData::new(Vec::new(), Vec::new())?,
        patterns: Vec::new(),
        note_graphs: Vec::new(),
        mod_grids: Vec::new(),
        automation_clips: Vec::new(),
        placements: Vec::new(),
        transport: Transport {
            default_tempo: TempoBpm::try_from(120.0)?,
            tempo_changes: Vec::new(),
            default_meter: Meter {
                numerator: BeatsPerBar::try_from(4)?,
                denominator: BeatDenominator::try_from(4)?,
            },
            meter_changes: Vec::new(),
            loop_region: None,
            sections: Vec::new(),
        },
        instruments: Vec::new(),
        tracks: Vec::new(),
        master,
        returns: Vec::new(),
        automation: Vec::new(),
        editor: EditorMetadata {
            focused_instrument: None,
            layouts: Vec::new(),
            row_grid: EditorRowGrid {
                rows: EditorRowCount::try_from(64)?,
                ticks_per_row: EditorTicksPerRow::try_from(240)?,
            },
            note_lanes: Vec::new(),
        },
    };
    Ok(PreparedProjectRoot {
        candidate,
        authority,
        allocation,
    })
}
