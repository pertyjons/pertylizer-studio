//! The closed vocabulary of authored operations.
use super::*;

/// No caller-supplied creation identity or nested automation declarations.
/// Both track roles append to authored track order; sends/targets must resolve
/// in the final candidate. New tracks start with empty owned automation.
#[derive(Debug, Clone, PartialEq)]
pub enum CreateTrack {
    Instrument {
        metadata: TrackMetadata,
        instrument: Option<InstrumentId>,
        mix: TrackPerformanceMix,
        sends: Vec<TrackSendBinding>,
    },
    Automation {
        metadata: TrackMetadata,
        enabled: bool,
        target: Option<TargetOwner>,
    },
}

/// A new return, appended after the existing ones, with its effects in processing
/// order. It starts without sends and without a sender. The committed result names
/// its identity, so a send to it belongs to a later edit.
#[derive(Debug, Clone, PartialEq)]
pub struct ReturnDraft {
    pub metadata: TrackMetadata,
    pub mix: TrackPerformanceMix,
    pub effects: Vec<NodeDraft>,
}

/// An earlier CreateTrack or instrument factory with an explicit bound track.
/// Forward, self and non-track outputs refuse; positions are not persisted IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackTarget {
    Existing(TrackId),
    CreatedBy(OperationPosition),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ClipSource {
    LocalPattern {
        pattern: OperationPosition,
        transpose: Transpose,
        gain: LinearGain,
    },
    Pattern {
        pattern: PatternId,
        transpose: Transpose,
        gain: LinearGain,
    },
    Automation(ClipId),
}

/// Explicit source binding map, including unbound slots; no inferred binding.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaceClip {
    pub source: ClipSource,
    pub track: TrackTarget,
    pub start: SongTick,
    pub length_override: Option<TickSpan>,
    pub loop_mode: LoopMode,
    pub node_bindings: Vec<NodeBinding>,
}

/// Initial native descriptor vocabulary. Values carry their own checked units;
/// a mismatching node kind refuses rather than converting or ignoring a field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParameterBaseValue {
    AmplifierLevel(LinearGain),
    AmplifierPan(Pan),
    OscillatorFrequency(Frequency),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ProjectOperation {
    Grid(GridEdit),
    InsertRecordedSampler(Box<InsertRecordedSampler>),
    CommitNotes(NoteCommit),
    LocalGraph(LocalGraphEdit),
    BindInstrument {
        track: TrackTarget,
        instrument: Option<InstrumentTarget>,
    },
    Editor(EditorEdit),
    Musical(MusicalEdit),
    /// Replace the complete native configuration without changing node identity or description.
    SetNodeConfiguration {
        graph: GraphTarget,
        node: NodeTarget,
        configuration: NativeNodeFactory,
    },
    /// Change a registered native field on the latest same-node configuration.
    SetParameterField {
        node: NodeId,
        change: super::super::parameter_fields::FieldChange,
    },
    /// Change a grid-owned field without replacing its node or hosted DSP.
    SetGridField {
        node: NodeId,
        change: super::super::parameter_fields::FieldChange,
    },
    /// Change one active Script declaration, preserving siblings and retired overrides.
    SetDeclaredScriptParameter {
        node: NodeId,
        parameter: crate::scripts::ScriptParameterId,
        value: crate::script_parameters::ScriptKnobValue,
    },
    SetNodeDescription {
        graph: GraphTarget,
        node: NodeTarget,
        description: String,
    },
    /// Replace sparse overrides by explicitly reserved names; omitted values are removed,
    /// while state identity and the complete name history remain retained.
    SetScriptValues {
        graph: GraphTarget,
        node: NodeTarget,
        values: Vec<ScriptValue>,
    },
    CreateInstrument(Box<InstrumentDraft>),
    /// Replace patch content while preserving instrument, patch, graph and channel identity.
    /// References to removed nodes must be explicitly removed in the same atomic edit.
    ReplaceInstrumentPatch {
        instrument: InstrumentId,
        draft: Box<PatchDraft>,
    },
    /// Set the seed of note probability, Note Grid processing and Scripts. Notes and
    /// Scripts that play by chance then play another way. It cannot be taken away
    /// again, except by undoing the edit that set the first one.
    SetProjectSeed(crate::values::ProjectSeed),
    /// First operation of a song replacement transaction; append factories and placements
    /// in the same AtomicEdit. Instruments and sample assets remain project-owned.
    ResetSong(SongReset),
    AddNode {
        graph: GraphTarget,
        draft: NodeDraft,
    },
    CreatePattern(PatternDraft),
    AddNote {
        pattern: PatternTarget,
        draft: NoteDraft,
    },
    /// Adds a note and gives it a Tracker voice, which `SetNoteLane` can only give to a
    /// note that is there already.
    AddNoteInLane {
        pattern: PatternTarget,
        draft: NoteDraft,
        lane: crate::editor::VoiceLaneIndex,
    },
    SetScriptSource {
        graph: GraphTarget,
        node: NodeTarget,
        source: crate::scripts::ScriptSourceText,
        reserve_names: Vec<crate::values::ParameterKey>,
    },
    /// Replace a root Script's binding table. The document checks that a
    /// signal or native parameter target names a root node of the Script's
    /// graph, that a Script parameter target names a reserved parameter of a
    /// root Script or of a Script hosted in a Mod Matrix slot of that graph,
    /// and that a parameter address matches its node's kind. A constant names
    /// no node. It does not check that a port or a native parameter key exists
    /// on the node; a caller offers only targets the node declares. A binding
    /// the source does not read is kept.
    SetScriptBindings {
        graph: GraphTarget,
        node: NodeTarget,
        bindings: crate::script_bindings::ScriptBindingTable,
    },
    CreateTrack(CreateTrack),
    CreateReturn(ReturnDraft),
    SetParameterBase {
        graph: GraphId,
        node: NodeId,
        value: ParameterBaseValue,
    },
    PlaceClip(PlaceClip),
    SetNotePitch {
        pattern: PatternId,
        note: NoteId,
        pitch: perty_core::MidiNote,
    },
    Graph(GraphEdit),
    Track(TrackEdit),
    Routing(RoutingEdit),
    Instrument(InstrumentEdit),
    Automation(AutomationEdit),
    Delete(DeleteEntity),
    ImportPcmSample(PcmSampleImport),
    SetSampleDefaults {
        sample: crate::identity::SampleId,
        defaults: crate::sampling::SampleDefaults,
    },
    EditSampleMap {
        map: crate::identity::SampleMapId,
        action: crate::authoring::sample_map_editor::SampleMapAction,
    },
    ForkInstrument(ForkInstrument),
    BindSamplerMap {
        graph: GraphId,
        node: NodeId,
        map: SampleMapTarget,
    },
}

/// One ordered final-candidate transaction; no partial mode or per-item results.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct AtomicEdit(pub(super) Vec<ProjectOperation>);
impl AtomicEdit {
    pub(in crate::authoring) fn operations(&self) -> &[ProjectOperation] {
        &self.0
    }
    pub fn new(operations: Vec<ProjectOperation>) -> Self {
        Self(operations)
    }
    pub fn single(operation: ProjectOperation) -> Self {
        Self(vec![operation])
    }
}
