//! Finite Note Grid transforms, before window/admission qualification.
//! Unsupported active stages refuse; no shipping saved-input consumer is enabled.

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use perty_core::midi::MidiNote;
use thiserror::Error;

use crate::{
    document::ProjectDocument,
    identity::{GraphId, NodeId, NoteId, PatternId, PlacementId},
    note_arpeggiator::{ArpProcessor, ArpeggiatorError},
    note_clock::{NoteClockSegmentCount, PreparedProjectNoteClock, SignedSongTick},
    note_controls::{ControlSource, NoteControlError},
    note_generation::GeneratorWindow,
    note_grid::{
        NoteGridAnalysisError, NoteGridAnalysisLimits, NoteGridConfig, NoteGridSeedInput,
        PitchClass, ScaleMask, StrumDirection,
    },
    note_placement_clock::{NoteClockBinding, PlacementNoteClockError},
    note_random::{NodeRandomDomain, NoteRandomContext},
    note_script::{NoteScriptDiagnostic, NoteScriptError, PreparedScript},
    note_sources::{NoteSourceCount, NoteSourceError, NoteSourceRecord, PreparedNoteSources},
    notes::{NoteVelocity, TickSpan},
    occurrence::{
        EmissionOrdinal, EmissionRole, EmissionStep, LocalNoteTick, NoteHost, NoteOrigin,
        OccurrenceError, PlacementPass, TransportPass,
    },
    placement_source::{NoteStreamBoundary, NoteStreamRejection},
    sampling::UnitValue,
    timeline::Placement,
};

macro_rules! count {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        #[must_use]
        pub struct $name(usize);
        impl $name {
            pub const fn new(value: usize) -> Self {
                Self(value)
            }
            pub const fn get(self) -> usize {
                self.0
            }
        }
    };
}

mod entry;
mod error;
pub use error::*;
mod generation;
mod ledger;
pub(crate) use ledger::*;
mod material;
mod prepared;
pub use prepared::*;
mod run;
#[cfg(test)]
use run::*;
mod scripted;
count!(NoteMaterialCount);
count!(NoteTransformWork);

/// Caller-owned preparation budgets, not renderer capacity or byte charges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteTransformLimits {
    pub graph: NoteGridAnalysisLimits,
    pub sources: NoteSourceCount,
    pub material: NoteMaterialCount,
    pub work: NoteTransformWork,
}

struct Program<'a> {
    stages: Vec<(NodeId, &'a NoteGridConfig)>,
    controls: ControlGraph<'a>,
    generator: Option<(NodeId, &'a NoteGridConfig)>,
    requires_seeded: bool,
    scripts: Option<&'a ScriptCache<'a>>,
}

#[must_use]
pub struct CheckedImportedNoteSources {
    pub diagnostics: Vec<NoteScriptDiagnostic>,
    pub inactive_scripts: Vec<crate::note_script::InactiveNoteScript>,
}

struct ScriptCache<'a> {
    programs: BTreeMap<NodeId, PreparedScript<'a>>,
    work: NoteTransformWork,
}
#[derive(Clone, Copy)]
struct ProgramCapabilities<'a> {
    seeded: bool,
    generation: bool,
    arpeggiation: bool,
    scripts: Option<&'a ScriptCache<'a>>,
}

type ControlGraph<'a> = BTreeMap<NodeId, ControlSource<'a>>;
type ControlCache<'a> = BTreeMap<GraphId, ControlGraph<'a>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotePipelineTarget {
    Placement(PlacementId),
    Pattern {
        pattern: PatternId,
        origin: SignedSongTick,
        local_end: LocalNoteTick,
    },
}

#[derive(Clone, Copy)]
pub(crate) struct NoteTransformRequest {
    pub(crate) target: NotePipelineTarget,
    pub(crate) placement_pass: PlacementPass,
    pub(crate) transport_pass: TransportPass,
    pub(crate) window: GeneratorWindow,
    pub(crate) limits: NoteTransformLimits,
    pub(crate) clock_capacity: NoteClockSegmentCount,
    pub(crate) stream_domain: Option<GeneratorWindow>,
}

#[derive(Default)]
struct Preparation<'a> {
    stream_domain: Option<GeneratorWindow>,
    random: Option<NoteRandomContext>,
    sources: Option<PreparedNoteSources>,
    controls: Option<&'a ControlCache<'a>>,
    scripts: Option<&'a ScriptCache<'a>>,
    generation: Option<GenerationContext>,
    arpeggiation: Option<ArpeggiationContext<'a>>,
}

#[derive(Clone, Copy)]
struct ArpeggiationContext<'a> {
    binding: NoteClockBinding,
    clock: Option<&'a PreparedProjectNoteClock>,
}

#[derive(Clone, Copy)]
struct GenerationContext {
    target: NotePipelineTarget,
    placement_pass: PlacementPass,
    transport_pass: TransportPass,
    window: GeneratorWindow,
}

impl ProjectDocument {
    fn resolve_target_pattern(
        &self,
        target: NotePipelineTarget,
    ) -> Result<&crate::patterns::Pattern, NoteTransformError> {
        match target {
            NotePipelineTarget::Placement(placement) => {
                let Some(Placement::Pattern(placed)) =
                    self.data().placements.iter().find(|p| p.id() == placement)
                else {
                    return Err(NoteTransformError::Placement);
                };
                self.data()
                    .patterns
                    .iter()
                    .find(|pattern| pattern.id == placed.pattern)
                    .ok_or(NoteTransformError::Placement)
            }
            NotePipelineTarget::Pattern { pattern, .. } => self
                .data()
                .patterns
                .iter()
                .find(|candidate| candidate.id == pattern)
                .ok_or(NoteTransformError::Pattern),
        }
    }
}

#[cfg(test)]
mod random_duration_tests;

fn graph_config(
    graph: &crate::note_grid::NoteGrid,
    node: NodeId,
) -> Result<&NoteGridConfig, NoteTransformError> {
    let index = graph
        .nodes
        .binary_search_by_key(&node, |candidate| candidate.id)
        .map_err(|_| NoteGridAnalysisError::MissingNode(node))?;
    graph
        .nodes
        .get(index)
        .map(|node| &node.config)
        .ok_or_else(|| NoteGridAnalysisError::MissingNode(node).into())
}

fn prepare_raw_onsets(sources: &PreparedNoteSources, enabled: bool) -> Vec<LocalNoteTick> {
    let mut onsets = Vec::new();
    if enabled {
        onsets.extend(sources.raw().iter().map(NoteSourceRecord::onset));
    }
    onsets.sort_unstable();
    onsets
}

#[cfg(test)]
mod material_tests;

/// Sorts by onset. Notes with the same onset keep the order they were made in.
pub(crate) fn in_onset_order(mut notes: Vec<NoteSourceRecord>) -> Vec<NoteSourceRecord> {
    notes.sort_by_key(NoteSourceRecord::onset);
    notes
}

#[cfg(test)]
mod script_cache_tests;
