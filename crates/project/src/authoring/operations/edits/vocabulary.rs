//! Typed graph, track, instrument, routing and automation edits.
use super::*;

/// A new independently identified edge. Parallel edges and summed inputs are
/// retained authoring intent; structural admission is not DSP compilation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphConnection {
    pub graph: GraphId,
    pub from: GraphEndpoint,
    pub to: GraphEndpoint,
}
#[derive(Debug, Clone, PartialEq)]
pub enum GraphEdit {
    Connect(GraphConnection),
    Disconnect {
        graph: GraphId,
        edge: EdgeId,
    },
    SetOutput {
        graph: GraphId,
        output: Option<GraphEndpoint>,
    },
    SetEffectOrder {
        graph: GraphId,
        order: Vec<NodeId>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum TrackEdit {
    SetMetadata {
        track: TrackId,
        metadata: TrackMetadata,
    },
    SetMix {
        track: TrackId,
        mix: TrackPerformanceMix,
    },
    BindInstrument {
        track: TrackId,
        instrument: Option<InstrumentId>,
    },
    SetSends {
        track: TrackId,
        sends: Vec<TrackSendBinding>,
    },
    SetAutomationTarget {
        track: TrackId,
        target: Option<TargetOwner>,
    },
    SetAutomationEnabled {
        track: TrackId,
        enabled: bool,
    },
}
/// One authored instrument setting. Each edit leaves every sibling unchanged.
/// Mix, trim and sidechain belong to [`RoutingEdit`].
#[derive(Debug, Clone, PartialEq)]
pub enum InstrumentProperty {
    Name(String),
    Description(String),
    Category(InstrumentCategory),
    /// `None` removes the authored color.
    Color(Option<ProjectColor>),
    MidiChannel(MidiChannelSelection),
    KeyRange(KeyRange),
    Transpose(Transpose),
    MaxVoices(VoiceLimit),
    AllocationMode(AllocationMode),
    StealingStrategy(StealingStrategy),
    Oversampling(Oversampling),
    UnisonDetune(AuthoredCents),
    UnisonSpread(UnitValue),
    VelocityAmpSensitivity(UnitValue),
    VelocityFilterSensitivity(UnitValue),
    Tuning(TuningSelection),
    PreviewOctave(PreviewOctave),
    /// `None` follows the project's default glide.
    GlideOverride(Option<GlideTime>),
}
#[derive(Debug, Clone, PartialEq)]
pub enum InstrumentEdit {
    SetProperty {
        instrument: InstrumentId,
        property: InstrumentProperty,
    },
    /// Replace the credit and notes that travel with the instrument's patch.
    SetPatchMetadata {
        instrument: InstrumentId,
        patch: PatchId,
        metadata: PatchMetadata,
    },
}
#[derive(Debug, Clone, PartialEq)]
pub enum RoutingEdit {
    SetChannelMix {
        instrument: InstrumentId,
        channel: ChannelId,
        mix: ChannelMix,
    },
    SetInstanceTrim {
        instrument: InstrumentId,
        trim: LinearGain,
    },
    SetPatchTrim {
        instrument: InstrumentId,
        patch: PatchId,
        trim: LinearGain,
    },
    SetSidechain {
        instrument: InstrumentId,
        tap: Option<AudioTap>,
    },
    SetMasterVolume {
        master: BusId,
        volume: LinearGain,
    },
    SetReturnMetadata {
        bus: BusId,
        metadata: TrackMetadata,
    },
    SetReturnMix {
        bus: BusId,
        mix: TrackPerformanceMix,
    },
    SetReturnSends {
        bus: BusId,
        sends: Vec<ReturnSend>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutomationLaneOwner {
    Project,
    Track(TrackId),
    Pattern(PatternId),
    Clip(ClipId),
}
/// Creation has no caller-supplied lane identity. Update keeps an existing ID
/// under its original owner; changing owners requires an explicit new creation.
#[derive(Debug, Clone, PartialEq)]
pub enum AutomationLaneDraft {
    Project {
        target: AbsoluteTarget,
        points: Vec<AutomationPoint>,
    },
    Track {
        track: TrackTarget,
        target: TrackLaneTarget,
        points: Vec<AutomationPoint>,
    },
    Pattern {
        pattern: PatternId,
        target: RelativeTarget,
        points: Vec<ClipPoint>,
    },
    Clip {
        clip: ClipId,
        target: RelativeTarget,
        points: Vec<ClipPoint>,
    },
}
#[derive(Debug, Clone, PartialEq)]
pub enum AutomationEdit {
    Create(AutomationLaneDraft),
    Update {
        lane: AutomationLaneId,
        draft: AutomationLaneDraft,
    },
    /// Add a node slot to a pattern together with its first lane.
    CreateSlot(NodeSlotDraft),
    /// Choose the module that one clip of a pattern gives a slot. `None` unbinds it.
    BindSlot {
        placement: PlacementId,
        slot: NodeBindingSlotId,
        node: Option<NodeId>,
    },
    /// Remove a slot and what every clip binds to it. The same edit has to delete or
    /// retarget the lanes that use it.
    DeleteSlot {
        pattern: PatternId,
        slot: NodeBindingSlotId,
    },
}
/// What one placement of a pattern gives a new slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotBinding {
    pub placement: PlacementId,
    pub node: Option<NodeId>,
}
/// A new node slot, whose identity comes with the result. `bindings` names every
/// placement of the pattern once, so none is left unbound without saying so.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeSlotDraft {
    pub pattern: PatternId,
    pub name: String,
    pub bindings: Vec<SlotBinding>,
    pub parameter: ParameterSelector,
    pub points: Vec<ClipPoint>,
}

/// Ordinary deletion removes owned content only. It never silently cleans up
/// graph outputs, connections, editor intent or other non-owning references.
/// Explicit companion edits may resolve dependencies in this same transaction;
/// full final-candidate validation otherwise refuses the entire edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteEntity {
    Instrument(InstrumentId),
    Pattern(PatternId),
    Note {
        pattern: PatternId,
        note: NoteId,
    },
    EditorLayout(crate::identity::EditorLayoutId),
    Sample(crate::identity::SampleId),
    SampleMap(crate::identity::SampleMapId),
    Track(TrackId),
    /// A return with its effects. Sends to it must go in the same edit.
    Return(BusId),
    Placement(PlacementId),
    Node {
        graph: GraphId,
        node: NodeId,
    },
    Edge {
        graph: GraphId,
        edge: EdgeId,
    },
    AutomationLane {
        owner: AutomationLaneOwner,
        lane: AutomationLaneId,
    },
}
