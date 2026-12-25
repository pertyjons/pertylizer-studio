//! Refusals and reported differences.
use super::*;

#[derive(Debug, Error)]
pub enum Fault {
    #[error("Script {script:?} compilation failed: {diagnostics:?}")]
    ScriptCompilation {
        script: NodeId,
        diagnostics: Vec<perty_script::diag::Diagnostic>,
    },
    #[error("native project IR assembly failed: {0}")]
    ProjectGraph(&'static str),
    #[error(transparent)]
    SnapshotStorage(#[from] perty_project::snapshot_storage::SnapshotStorageError),
    #[error("project prepared PCM payload upper bound requires {required:?}, limit {limit:?}")]
    ProjectPcmUpperBound {
        required: PreparedBytes,
        limit: PreparedBytes,
    },
    #[error("project decoded PCM requires {required:?}, limit {limit:?}")]
    ProjectPcmLimit {
        required: PreparedBytes,
        limit: PreparedBytes,
    },
    #[error(transparent)]
    Quantity(#[from] perty_engine::quantities::QuantityError),
    #[error(transparent)]
    Unit(#[from] perty_engine::quantities::UnitError),
    #[error(transparent)]
    Articulation(#[from] perty_engine::articulation::ArticulationError),
    #[error(transparent)]
    EnvelopeTimeScale(#[from] perty_engine::voice::EnvelopeTimeScaleError),
    #[error(transparent)]
    Identity(#[from] perty_engine::logical::LogicalIdentityError),
    #[error(transparent)]
    OwnerIdentity(#[from] perty_engine::logical::LogicalOwnerIdentityError),
    #[error(transparent)]
    DerivedIdentity(#[from] perty_engine::logical::DerivedIdentityError),
    #[error(transparent)]
    Selector(#[from] perty_engine::sample::selection::SelectionError),
    #[error(transparent)]
    SampleStorage(#[from] perty_engine::sample::SampleStorageError),
    #[error(transparent)]
    Ir(#[from] perty_engine::ir::IrError),
    #[error(transparent)]
    VoiceGroup(#[from] perty_engine::ir::VoiceGroupError),
    #[error(transparent)]
    Tempo(#[from] perty_engine::tempo::TempoError),
    #[error(transparent)]
    PlacementClock(#[from] perty_project::note_placement_clock::PlacementNoteClockError),
    #[error(transparent)]
    Environment(#[from] perty_script::PortableNoteEvaluationError),
    #[error(transparent)]
    ProjectionInterval(#[from] perty_engine::tempo::projection::InvalidProjectionInterval),
    #[error(transparent)]
    NoteGraph(#[from] perty_project::note_grid::NoteGridAnalysisError),
    #[cfg(test)]
    #[error(transparent)]
    LegacyJson(#[from] serde_json::Error),
    #[error(transparent)]
    Tuning(#[from] sampler_core_bridge::BridgeError),
    #[error(transparent)]
    CoreStorage(#[from] perty_engine::compile::storage::CompilationStorageError),
    #[error(transparent)]
    PlanViewBacking(#[from] perty_engine::compile::storage::PreparationStorageError),
    #[error(transparent)]
    InputViewBacking(#[from] perty_engine::schedule::ScheduleStorageError),
    #[error("native plan view requires {required:?}, reserved {reserved:?}")]
    PlanViewUnderquoted {
        required: perty_project::authoring::recording::RuntimeBytes,
        reserved: perty_project::authoring::recording::RuntimeBytes,
    },
    #[error("native exact input view requires {required:?}, reserved {reserved:?}")]
    InputViewUnderquoted {
        required: perty_project::authoring::recording::RuntimeBytes,
        reserved: perty_project::authoring::recording::RuntimeBytes,
    },
    #[error(transparent)]
    IrStorage(#[from] perty_engine::ir::IrStorageError),
    #[error(transparent)]
    SourceStorage(#[from] source_storage::SourceStorageError),
    #[error("native binding table layout overflow")]
    BindingLayout,
    #[error("{name} binding table allocation refused: {source}")]
    BindingAllocation {
        name: &'static str,
        source: std::collections::TryReserveError,
    },
    #[error("{name} binding table requested {requested:?} entries but got {granted:?}")]
    BindingGranted {
        name: &'static str,
        requested: BindingEntries,
        granted: BindingEntries,
    },
    #[error("{name} binding table exceeds {limit:?}")]
    BindingCapacity {
        name: &'static str,
        limit: BindingEntries,
    },
    #[error("{owner:?}.{field} is not qualified by this development compiler")]
    Unsupported {
        owner: EntityIdentity,
        field: &'static str,
    },
    #[error("project {namespace:?}.{field} is not qualified by this development compiler")]
    Project {
        namespace: ProjectNamespace,
        field: &'static str,
    },
    #[error("Mod Grid {graph:?} node {node:?} {refusal}")]
    ModGrid {
        graph: perty_project::identity::GraphId,
        /// Absent when the reason concerns the whole grid.
        node: Option<NodeId>,
        refusal: mod_grids::ModGridRefusal,
    },
    #[error("source requests need {required:?}, capacity {limit:?}")]
    Passes {
        required: SourcePassCount,
        limit: SourcePassCount,
    },
    #[error("authored graph needs {required:?}, capacity {limit:?}")]
    Graph {
        required: NodeCount,
        limit: NodeCount,
    },
    #[error("authored graph edges need {required:?}, capacity {limit:?}")]
    GraphEdges {
        required: EdgeCount,
        limit: EdgeCount,
    },
    #[error("raw plus ornamented sources need {required:?}, capacity {limit:?}")]
    Sources {
        required: NoteSourceCount,
        limit: NoteSourceCount,
    },
    #[error("source material needs {required:?}, capacity {limit:?}")]
    Material {
        required: NoteMaterialCount,
        limit: NoteMaterialCount,
    },
    #[error("source work needs {required:?}, capacity {limit:?}")]
    Work {
        required: NoteTransformWork,
        limit: NoteTransformWork,
    },
    #[error("checked {0} preflight is unrepresentable")]
    Overflow(&'static str),
    #[cfg(all(test, feature = "mixed-source-rehearsal"))]
    #[error("invalid host voice split {compiled:?}/{live:?}")]
    InvalidMixedVoiceSplit {
        compiled: HeldNoteCount,
        live: HeldNoteCount,
    },
    #[cfg(all(test, feature = "mixed-source-rehearsal"))]
    #[error("host split total {total:?} differs from authored voices {authored:?}")]
    MixedVoiceTotal {
        total: HeldNoteCount,
        authored: VoiceCount,
    },
    #[error("{field}: needs {required}, capacity {available}")]
    Preflight {
        field: ResourceField,
        required: ResourceAmount,
        available: ResourceAmount,
    },
    #[error("node {node}: {source}")]
    Sampler {
        node: NodeId,
        #[source]
        source: sampler_core_bridge::BridgeError,
    },
    #[error("tempo needs {} segments, capacity {limit:?}", .required.get())]
    ClockSegments {
        required: NoteClockSegmentCount,
        limit: NoteClockSegmentCount,
    },
    #[error("placement {placement}: {source}")]
    Source {
        placement: perty_project::identity::PlacementId,
        #[source]
        source: perty_project::placement_source::PlacementSourceError,
    },
    #[error("time projection: {0}")]
    Projection(#[from] perty_engine::tempo::projection::IntervalProjectionError),
    #[error("exact note admission: {0}")]
    Notes(#[from] perty_engine::schedule::exact::notes::ExactNoteBuildError),
    #[error("Core admission: {0}")]
    Core(#[from] CompileError),
}

impl Fault {
    // Called by synth_v1_import's v1_owned_patch_bridge parameter_domains suite.
    #[allow(dead_code)]
    pub(crate) fn is_named_parameter_refusal(&self) -> bool {
        match self {
            Self::Unsupported { field, .. } => !field.is_empty(),
            Self::Core(CompileError::NodeNotPreparable { .. }) => true,
            _ => false,
        }
    }
}

pub(super) fn unsupported<I: PersistentId>(owner: I, field: &'static str) -> Fault {
    Fault::Unsupported {
        owner: EntityIdentity::of(owner),
        field,
    }
}

pub(super) fn checked<T, E: Into<Fault>>(result: std::result::Result<T, E>) -> Result<T> {
    result.map_err(Into::into)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Disposition {
    /// This program deliberately makes no complete V1 performance claim.
    UnqualifiedWholePerformance,
    /// Compiler policy, not a claim that an inert node emitted: full configured
    /// native timing/history; no V1 gain/product/depth/tick-buffer truncation.
    /// Explicit source and exact-note capacities refuse the whole program.
    NativeConfiguredNoteResources,
    /// This native selection resolves to the oldest eligible voice.
    OldestEligibleStealing {
        instrument: InstrumentId,
        authored: StealingStrategy,
    },
    /// Admitted native full-window timing; V1 single-note timing is dry-only.
    NativeNoteScopeTiming {
        note: NoteId,
        graph: GraphId,
        node: NodeId,
    },
    InertNode(NodeId),
    ModulationContainer(NodeId),
    /// V1-derived static destination law under either output policy. A newly
    /// captured program is required to change its base fader or Macro value.
    StaticMasterModGrid {
        graph: GraphId,
        target: NodeId,
    },
    DormantEffectField {
        node: NodeId,
        field: &'static str,
    },
    V1InertPlacementGain(perty_project::identity::PlacementId),
}
