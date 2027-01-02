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

/// A named part of the song. It marks a span of time and changes nothing that is heard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionDraft {
    pub name: String,
    pub kind: crate::transport::SectionKind,
    pub start: SongTick,
    pub length: crate::transport::SectionLength,
    pub color: crate::values::ProjectColor,
}
impl From<&crate::transport::Section> for SectionDraft {
    fn from(section: &crate::transport::Section) -> Self {
        Self {
            name: section.name.clone(),
            kind: section.kind,
            start: section.start,
            length: section.length,
            color: section.color,
        }
    }
}
impl SectionDraft {
    pub(super) fn with_id(self, id: crate::identity::SectionId) -> crate::transport::Section {
        crate::transport::Section {
            id,
            name: self.name,
            kind: self.kind,
            start: self.start,
            length: self.length,
            color: self.color,
        }
    }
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

#[derive(Debug, Clone, PartialEq)]
pub enum ProjectOperation {
    Grid(GridEdit),
    CommitNotes(NoteCommit),
    LocalGraph(LocalGraphEdit),
    Editor(EditorEdit),
    Musical(MusicalEdit),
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
    CreateInstrument(Box<InstrumentDraft>),
    /// Set the seed of note probability, Note Grid processing and Scripts. Notes and
    /// Scripts that play by chance then play another way. It cannot be taken away
    /// again, except by undoing the edit that set the first one.
    SetProjectSeed(crate::values::ProjectSeed),
    SetSongName(String),
    /// Set the tempo that the song starts with. Later tempo changes keep theirs.
    SetSongTempo(crate::transport::TempoBpm),
    /// Set every tempo of the song, in order. The first one must be at the start.
    SetTempoPoints(Vec<crate::transport::TempoChange>),
    /// Set every meter of the song, in order. The first one must be at the start.
    SetMeterPoints(Vec<crate::transport::MeterChange>),
    /// Set the part of the song that playback goes around in, or take it away.
    SetLoop(Option<crate::transport::TransportLoop>),
    CreateSection(SectionDraft),
    SetSection {
        section: crate::identity::SectionId,
        draft: SectionDraft,
    },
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
    /// Set the source of a Script, also of one in a Mod Matrix row.
    SetScriptSource {
        graph: GraphTarget,
        node: NodeTarget,
        source: crate::scripts::ScriptSourceText,
        reserve_names: Vec<crate::values::ParameterKey>,
    },
    /// Let a new control Script be the source of a Mod Matrix row, in place of the source
    /// that the row has. A row at zero gets the full amount.
    AddRowScript {
        graph: GraphTarget,
        matrix: NodeTarget,
        row: crate::mod_matrix::ModMatrixPosition,
        source: crate::scripts::ScriptSourceText,
        reserve_names: Vec<crate::values::ParameterKey>,
    },
    /// Remove a row of a Mod Matrix, with its Script.
    RemoveRow {
        graph: GraphTarget,
        matrix: NodeTarget,
        row: crate::mod_matrix::ModMatrixPosition,
    },
    /// Replace a Script's binding table. The document checks that a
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
    PlaceClip(PlaceClip),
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
    pub fn new(operations: Vec<ProjectOperation>) -> Self {
        Self(operations)
    }
    pub fn single(operation: ProjectOperation) -> Self {
        Self(vec![operation])
    }
}
