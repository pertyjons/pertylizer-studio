//! Saved Note Grid authoring data, independent of VM programs and runtime buffers.
//! Topology analysis does not admit an event source or qualify V1 conversion.

#[path = "snapshot_storage/note_grid.rs"]
mod snapshot_backing;

mod analysis;
pub(crate) use analysis::check_topology;
mod delay;
pub use analysis::{
    GraphEdgeCapacity, GraphNodeCapacity, NoteGridAnalysis, NoteGridAnalysisError,
    NoteGridAnalysisLimits, NoteGridRead, NoteGridReadSource, NoteGridSeedInput,
    NoteGridStorageBytes, NoteGridStorageQuote, PatternNoteGridAnalysis,
    PatternNoteGridStorageQuote, SeededNoteSource,
};
pub use delay::{DelayRepeatRequest, DelayTickRequest, NoteDelayVersion, NoteDelayVersionError};

use perty_core::MidiNote;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    document::DocumentWalk,
    identity::{EdgeId, GraphId, NodeId},
    identity_table::{EntityIdentity, EntityOwner},
    notes::{NoteVelocity, TickSpan},
    sampling::UnitValue,
    schema::required_option,
    values::{PortKey, ProjectColor, ProjectSeed},
};

macro_rules! bounded {
    ($name:ident, $raw:ty, $raw_name:literal, $valid:expr) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(try_from = $raw_name, into = $raw_name)]
        #[must_use]
        pub struct $name($raw);
        crate::snapshot_storage::scalar!($name);
        impl $name {
            pub const fn get(self) -> $raw {
                self.0
            }
        }
        impl TryFrom<$raw> for $name {
            type Error = NoteGridDataError;
            fn try_from(value: $raw) -> Result<Self, Self::Error> {
                if !($valid)(value) {
                    return Err(NoteGridDataError::Range {
                        domain: stringify!($name),
                        value: u64::from(value),
                    });
                }
                Ok(Self(value))
            }
        }
        impl From<$name> for $raw {
            fn from(value: $name) -> Self {
                value.0
            }
        }
    };
}
bounded!(PitchClass, u8, "u8", |v| v < 12);
bounded!(ScaleMask, u16, "u16", |v| v <= 4095);
bounded!(ArpOctaves, u8, "u8", |v| (1..=4).contains(&v));
bounded!(DelayTicks, u64, "u64", |v| v <= 7680);
bounded!(DelayRepeats, u32, "u32", |v| v <= 16);

/// Authored octave request retained exactly, independently of its effective count.
/// All u8 values are valid intent: execution deliberately saturates to 1..4,
/// matching the existing saved arpeggiator law without rewriting stored input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct ArpOctaveRequest(u8);
impl ArpOctaveRequest {
    pub const fn new(requested: u8) -> Self {
        Self(requested)
    }
    pub const fn requested(self) -> u8 {
        self.0
    }
    pub const fn effective(self) -> ArpOctaves {
        // Construct only a proven in-range effective value, without discarding
        // the independently retained request or adding a fallible runtime path.
        ArpOctaves(match self.0 {
            0 => 1,
            1..=4 => self.0,
            _ => 4,
        })
    }
}

macro_rules! integer_value {
    ($name:ident, $raw:ty) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(transparent)]
        #[must_use]
        pub struct $name($raw);
        crate::snapshot_storage::scalar!($name);
        impl $name {
            pub const fn new(value: $raw) -> Self {
                Self(value)
            }
            pub const fn get(self) -> $raw {
                self.0
            }
        }
    };
}
integer_value!(ChromaticInterval, i8);
integer_value!(EuclideanStepCount, u32);
integer_value!(EuclideanPulseCount, u32);
integer_value!(EuclideanRotation, u32);
integer_value!(RatchetCount, u32);
integer_value!(ArpMilliHertz, u32);
integer_value!(ChordPrefixCount, u32);

/// Active selection in an ordered authored bank. Prefix stores the requested
/// count unchanged; only its effective view saturates at the bank's length.
/// All retains native all-active intent without deriving a persisted count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[must_use]
pub enum ChordSelection {
    All,
    Prefix(ChordPrefixCount),
}
impl ChordSelection {
    /// Stored count and inactive intervals are preserved. A request beyond the
    /// platform's index range necessarily selects its complete addressable bank.
    pub fn active_intervals(self, bank: &[ChromaticInterval]) -> &[ChromaticInterval] {
        let count = match self {
            Self::All => bank.len(),
            Self::Prefix(count) => usize::try_from(count.get())
                .unwrap_or(usize::MAX)
                .min(bank.len()),
        };
        // Both branches prove count <= bank.len().
        &bank[..count]
    }
}

/// Processor-local random salt, distinct from the root project seed and entity
/// identity. Uses the same canonical decimal encoding, never a JSON float.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct NoteRandomSeed(ProjectSeed);
impl NoteRandomSeed {
    pub const fn new(value: u64) -> Self {
        Self(ProjectSeed::new(value))
    }
    pub const fn as_u64(self) -> u64 {
        self.0.as_u64()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrumDirection {
    Up,
    Down,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArpMode {
    Up,
    Down,
    UpDown,
    DownUp,
    AsPlayed,
    Random,
    Chord,
    Custom,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArpVelocity {
    AsPlayed,
    RampUp,
    RampDown,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ArpRate {
    Quarter,
    QuarterDotted,
    QuarterTriplet,
    Eighth,
    EighthDotted,
    EighthTriplet,
    Sixteenth,
    SixteenthDotted,
    SixteenthTriplet,
    ThirtySecond,
    ThirtySecondDotted,
    ThirtySecondTriplet,
    /// Stored zero retains V1's minimum-one-tick interpretation.
    Ticks(TickSpan),
    /// Stored zero retains V1's minimum-one-millihertz interpretation.
    MilliHertz(ArpMilliHertz),
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arpeggiator {
    pub mode: ArpMode,
    pub rate: ArpRate,
    pub octaves: ArpOctaveRequest,
    pub gate: UnitValue,
    pub swing: UnitValue,
    pub velocity: ArpVelocity,
    pub latch: bool,
    pub legato: bool,
    pub continuous_phase: bool,
    /// Authored ordered offsets, never truncated to the current node capacity.
    pub custom: Vec<ChromaticInterval>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LfoShape {
    Sine,
    Triangle,
    Saw,
    Square,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvelopeTrigger {
    SourceOnset,
    StreamOnset,
}

/// Externally tagged so strict scalar decoders see the original JSON lexeme.
/// Every retained V1 node kind has an authored configuration; none embeds its
/// compiled script or cached evaluator state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum NoteGridConfig {
    ScaleQuantize {
        root: PitchClass,
        mask: ScaleMask,
    },
    Chord {
        intervals: Vec<ChromaticInterval>,
        selection: ChordSelection,
        strum: TickSpan,
        direction: StrumDirection,
    },
    Arpeggiator(Arpeggiator),
    Humanize {
        velocity: UnitValue,
        gate: UnitValue,
        seed: NoteRandomSeed,
    },
    Euclidean {
        steps: EuclideanStepCount,
        pulses: EuclideanPulseCount,
        rotation: EuclideanRotation,
        step_length: TickSpan,
        #[serde(with = "crate::units_serde::midi_note")]
        pitch: MidiNote,
        velocity: NoteVelocity,
    },
    ProbabilityGate {
        probability: UnitValue,
        seed: NoteRandomSeed,
    },
    NoteLfo {
        shape: LfoShape,
        period: TickSpan,
        phase: UnitValue,
        depth: UnitValue,
    },
    StepLfo {
        steps: Vec<UnitValue>,
        step_length: TickSpan,
    },
    Envelope {
        attack: TickSpan,
        decay: TickSpan,
        peak: UnitValue,
        trigger: EnvelopeTrigger,
    },
    Script {
        source: String,
    },
    Delay {
        version: NoteDelayVersion,
        delay: DelayTickRequest,
        repeats: DelayRepeatRequest,
        feedback: UnitValue,
    },
    Ratchet {
        step_length: TickSpan,
        count: RatchetCount,
        decay: UnitValue,
    },
}
impl NoteGridConfig {
    /// Non-edge note/time views used by the native finite evaluators. Random
    /// context and occurrence identity are explicit preparation inputs.
    pub(crate) fn native_external_reads(&self) -> &'static [NoteGridReadSource] {
        match self {
            Self::Arpeggiator(arp) => match arp.rate {
                ArpRate::MilliHertz(_) => &[NoteGridReadSource::Tempo],
                ArpRate::Quarter
                | ArpRate::QuarterDotted
                | ArpRate::QuarterTriplet
                | ArpRate::Eighth
                | ArpRate::EighthDotted
                | ArpRate::EighthTriplet
                | ArpRate::Sixteenth
                | ArpRate::SixteenthDotted
                | ArpRate::SixteenthTriplet
                | ArpRate::ThirtySecond
                | ArpRate::ThirtySecondDotted
                | ArpRate::ThirtySecondTriplet
                | ArpRate::Ticks(_) => &[],
            },
            Self::Envelope {
                trigger: EnvelopeTrigger::SourceOnset,
                ..
            } => &[NoteGridReadSource::RawNotes],
            Self::Envelope {
                trigger: EnvelopeTrigger::StreamOnset,
                ..
            } => &[NoteGridReadSource::FinalStream],
            Self::ScaleQuantize { .. }
            | Self::Chord { .. }
            | Self::Humanize { .. }
            | Self::Euclidean { .. }
            | Self::ProbabilityGate { .. }
            | Self::NoteLfo { .. }
            | Self::StepLfo { .. }
            | Self::Script { .. }
            | Self::Delay { .. }
            | Self::Ratchet { .. } => &[],
        }
    }

    /// Original V1-oriented inventory. Keep final-stream declarations in full
    /// topology validation; native execution uses native_external_reads().
    pub(crate) fn external_reads(&self) -> &'static [NoteGridReadSource] {
        match self {
            Self::Arpeggiator(arp) => {
                if matches!(arp.rate, ArpRate::MilliHertz(_)) {
                    &[
                        NoteGridReadSource::RawNotes,
                        NoteGridReadSource::UpstreamPitchView,
                        NoteGridReadSource::Tempo,
                    ]
                } else {
                    &[
                        NoteGridReadSource::RawNotes,
                        NoteGridReadSource::UpstreamPitchView,
                    ]
                }
            }
            Self::Chord { strum, .. } if strum.as_u64() > 0 => &[
                NoteGridReadSource::RawNotes,
                NoteGridReadSource::UpstreamPitchView,
            ],
            Self::Envelope {
                trigger: EnvelopeTrigger::SourceOnset,
                ..
            } => &[NoteGridReadSource::RawNotes],
            Self::Envelope {
                trigger: EnvelopeTrigger::StreamOnset,
                ..
            } => &[NoteGridReadSource::FinalStream],
            _ => &[],
        }
    }
    pub const fn stream_input(&self) -> bool {
        !matches!(
            self,
            Self::Euclidean { .. }
                | Self::NoteLfo { .. }
                | Self::StepLfo { .. }
                | Self::Envelope { .. }
        )
    }
    pub const fn stream_output(&self) -> bool {
        !self.value_output()
    }
    pub const fn value_output(&self) -> bool {
        matches!(
            self,
            Self::NoteLfo { .. } | Self::StepLfo { .. } | Self::Envelope { .. }
        )
    }
    /// Named scalar inputs in card order. Both Value and Gate edges target
    /// these keys. The note-stream input is separate and has no port key.
    #[must_use]
    pub const fn control_inputs(&self) -> &'static [&'static str] {
        match self {
            Self::ProbabilityGate { .. } => &["threshold"],
            Self::Script { .. } => &["in1", "in2", "in3", "in4"],
            _ => &[],
        }
    }

    pub(crate) fn control_input(&self, key: &PortKey) -> bool {
        self.control_inputs().contains(&key.as_str())
    }

    fn validate(&self) -> Result<(), NoteGridDataError> {
        match self {
            Self::Envelope { attack, decay, .. } => {
                attack
                    .as_u64()
                    .checked_add(decay.as_u64())
                    .ok_or(NoteGridDataError::Span)?;
            }
            Self::Chord {
                intervals,
                selection,
                strum,
                ..
            } => {
                let active = selection.active_intervals(intervals);
                let gaps = u64::try_from(active.len().saturating_sub(1))
                    .map_err(|_| NoteGridDataError::Span)?;
                gaps.checked_mul(strum.as_u64())
                    .ok_or(NoteGridDataError::Span)?;
            }
            Self::Ratchet {
                step_length, count, ..
            } if count.get() > 1 => {
                u64::from(count.get() - 1)
                    .checked_mul(step_length.as_u64())
                    .ok_or(NoteGridDataError::Span)?;
            }
            Self::Euclidean {
                steps, step_length, ..
            } => {
                u64::from(steps.get())
                    .checked_mul(step_length.as_u64())
                    .ok_or(NoteGridDataError::Span)?;
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NoteGridNode {
    pub id: NodeId,
    pub description: String,
    pub config: NoteGridConfig,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteSignal {
    Notes,
    Value,
    Gate,
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum NoteInput {
    Notes,
    Control(PortKey),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteGridEdge {
    pub id: EdgeId,
    pub from: NodeId,
    pub to: NodeId,
    pub signal: NoteSignal,
    pub input: NoteInput,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum NoteGridOutput {
    Source,
    Node(NodeId),
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteGrid {
    pub id: GraphId,
    pub name: String,
    pub description: String,
    #[serde(deserialize_with = "required_option")]
    pub color: Option<ProjectColor>,
    pub nodes: Vec<NoteGridNode>,
    pub edges: Vec<NoteGridEdge>,
    pub output: NoteGridOutput,
}
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum NoteGridDataError {
    #[error("saved value {value} is outside the domain of {domain}")]
    Range { domain: &'static str, value: u64 },
    #[error("invalid configuration on note node {node}: {cause}")]
    Node {
        node: NodeId,
        #[source]
        cause: Box<Self>,
    },
    #[error("authored note-processor span exceeds relative musical time")]
    Span,
}
impl NoteGrid {
    pub(crate) fn canonicalize(&mut self) {
        self.nodes.sort_by_key(|node| node.id);
        self.edges.sort_by_key(|edge| edge.id);
    }
    pub(crate) fn walk(&self, walk: &mut DocumentWalk) {
        walk.root(self.id);
        walk.register_note_graph(self.id);
        let owner = EntityOwner::Entity(EntityIdentity::of(self.id));
        for node in &self.nodes {
            walk.owned(node.id, self.id);
        }
        for edge in &self.edges {
            walk.owned(edge.id, self.id);
            walk.owned_reference(edge.from, owner, "note_grid.edge.from");
            walk.owned_reference(edge.to, owner, "note_grid.edge.to");
        }
        if let NoteGridOutput::Node(node) = self.output {
            walk.owned_reference(node, owner, "note_grid.output");
        }
    }
    pub fn validate_structure(&self) -> Result<(), NoteGridDataError> {
        for node in &self.nodes {
            node.config
                .validate()
                .map_err(|cause| NoteGridDataError::Node {
                    node: node.id,
                    cause: Box::new(cause),
                })?;
        }
        Ok(())
    }
}

// Decode configuration directly from its JSON lexeme, retaining exact scalar
// checks while adding the globally stable node ID to boundary diagnostics.
impl<'de> Deserialize<'de> for NoteGridNode {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Boundary {
            id: NodeId,
            description: String,
            config: Box<serde_json::value::RawValue>,
        }
        let boundary = Boundary::deserialize(deserializer)?;
        let config = crate::schema::json::from_str(boundary.config.get()).map_err(|error| {
            serde::de::Error::custom(format!("note node {}: {error}", boundary.id))
        })?;
        Ok(Self {
            id: boundary.id,
            description: boundary.description,
            config,
        })
    }
}

impl EuclideanPulseCount {
    /// Euclidean pulse count intrinsically saturates at the number of steps,
    /// including silence for zero steps. Stored raw pulses are never rewritten.
    pub const fn effective_for_steps(self, steps: EuclideanStepCount) -> Self {
        Self(if self.0 > steps.0 { steps.0 } else { self.0 })
    }
}
