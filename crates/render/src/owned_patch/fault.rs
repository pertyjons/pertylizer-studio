//! Refusals and reported differences.
use super::*;
use perty_project::identity::PlacementId;

#[derive(Debug, Error)]
pub enum Fault {
    #[error("Script {script:?} compilation failed: {diagnostics:?}")]
    ScriptCompilation {
        script: NodeId,
        diagnostics: Vec<perty_script::diag::Diagnostic>,
    },
    #[error("native project IR assembly failed: {0}")]
    ProjectGraph(&'static str),
    #[error("the samples need {} MiB, and a song can play {} MiB", required.get().div_ceil(1 << 20), limit.get() >> 20)]
    ProjectPcmUpperBound {
        required: PreparedBytes,
        limit: PreparedBytes,
    },
    #[error("the samples need {} MiB, and a song can play {} MiB", required.get().div_ceil(1 << 20), limit.get() >> 20)]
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
    #[error("automation needs more than {limit:?} events")]
    AutomationEvents {
        limit: perty_engine::schedule::exact::notes::ExactNoteEventCount,
    },
    #[error("{owner} cannot be played yet · {field}")]
    Unsupported {
        owner: EntityIdentity,
        field: &'static str,
    },
    #[error("The project cannot be played yet · {field}")]
    Project {
        namespace: ProjectNamespace,
        field: &'static str,
    },
    #[error("Mod Grid {graph:?} node {node:?} {refusal}")]
    ModGrid {
        graph: perty_project::identity::GraphId,
        node: NodeId,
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
        placement: PlacementId,
        #[source]
        source: perty_project::placement_source::PlacementSourceError,
    },
    #[error("time projection: {0}")]
    Projection(#[from] perty_engine::tempo::projection::IntervalProjectionError),
    /// A part of the project that the rest can play without.
    #[error("{source}")]
    Part { part: Part, source: Box<Self> },
    #[error("exact note admission: {0}")]
    Notes(#[from] perty_engine::schedule::exact::notes::ExactNoteBuildError),
    #[error("Core admission: {0}")]
    Core(#[from] CompileError),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Instrument(InstrumentId),
    Clip(PlacementId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Disposition {
    /// Something that cannot be played, in words for the user. The rest plays.
    LeftOut(String),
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
    DormantEffectField {
        node: NodeId,
        field: &'static str,
    },
    V1InertPlacementGain(PlacementId),
}

impl Fault {
    pub(super) fn in_part(self, part: Part) -> Self {
        match self {
            Self::Part { .. } => self,
            _ => Self::Part {
                part,
                source: Box::new(self),
            },
        }
    }
}

impl Disposition {
    /// Tells what is missing and why.
    pub(super) fn left_out(snapshot: &ProjectSnapshot, what: &str, fault: &Fault) -> Self {
        let reason = match jobs::explain(snapshot, fault) {
            super::jobs::JobError::Preparation(reason) => reason,
            error => error.to_string(),
        };
        Self::LeftOut(format!("{what}: {reason}"))
    }
}

/// Adds a disposition that is not there yet.
pub(super) fn note(dispositions: &mut Vec<Disposition>, item: Disposition) {
    if !dispositions.contains(&item) {
        dispositions.push(item);
    }
}

/// Keep earlier diagnostics when several stages contribute to one report.
pub(super) fn append_warning(report: &mut Option<String>, warning: String) {
    if let Some(text) = report {
        if !text.is_empty() {
            text.push_str(" · ");
        }
        text.push_str(&warning);
    } else {
        *report = Some(warning);
    }
}

pub(super) fn missing(dispositions: &[Disposition]) -> Option<String> {
    let mut report = None;
    for item in dispositions {
        if let Disposition::LeftOut(text) = item {
            append_warning(&mut report, format!("Plays without {text}"));
        }
    }
    report
}
