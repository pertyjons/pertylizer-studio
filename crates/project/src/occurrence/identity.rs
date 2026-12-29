//! Note origins, emission steps and logical occurrences.
use super::*;

macro_rules! coordinate {
    ($name:ident, $raw:ty) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        #[must_use]
        pub struct $name($raw);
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

coordinate!(PlacementPass, u64);
coordinate!(TransportPass, u64);
coordinate!(EmissionOrdinal, u32);
// Signed derived local time; timing admission later checks renderer range.
coordinate!(LocalNoteTick, i128);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NoteHost {
    Pattern(PatternId),
    Note(NoteId),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NoteOrigin {
    Authored(NoteId),
    Generated {
        host: NoteHost,
        node: NodeId,
        trigger: LocalNoteTick,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EmissionRole {
    ChordTone(EmissionOrdinal),
    /// The produced step's local output tick, never the held input's onset.
    ArpeggiatorVoice {
        step_tick: LocalNoteTick,
        voice: EmissionOrdinal,
    },
    DelayEcho(EmissionOrdinal),
    RatchetHit(EmissionOrdinal),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EmissionStep {
    Ornament {
        hit: EmissionOrdinal,
    },
    Node {
        host: NoteHost,
        node: NodeId,
        role: EmissionRole,
    },
}

/// Namespace-qualified, unreduced logical occurrence. Equality/order compare the
/// entire value. Storage order, played key and execution handles are absent.
///
/// ```compile_fail
/// use perty_project::occurrence::LogicalNoteOccurrence;
/// fn persist(value: &LogicalNoteOccurrence) -> Result<String, serde_json::Error> {
///     serde_json::to_string(value)
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct LogicalNoteOccurrence {
    pub(super) namespace: ProjectNamespace,
    pub(super) placement: Option<PlacementId>,
    pub(super) pattern: PatternId,
    pub(super) placement_pass: PlacementPass,
    pub(super) transport_pass: TransportPass,
    pub(super) origin: NoteOrigin,
    pub(super) path: Vec<EmissionStep>,
}
impl LogicalNoteOccurrence {
    pub const fn namespace(&self) -> ProjectNamespace {
        self.namespace
    }
    pub const fn placement(&self) -> Option<PlacementId> {
        self.placement
    }
    pub const fn pattern(&self) -> PatternId {
        self.pattern
    }
    pub const fn placement_pass(&self) -> PlacementPass {
        self.placement_pass
    }
    pub const fn transport_pass(&self) -> TransportPass {
        self.transport_pass
    }
    pub const fn origin(&self) -> NoteOrigin {
        self.origin
    }
    pub fn path(&self) -> &[EmissionStep] {
        &self.path
    }
    pub(super) fn with_step(&self, step: EmissionStep) -> Self {
        let mut next = self.clone();
        next.path.push(step);
        next
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum OccurrenceError {
    #[error("placement is missing or is not a pattern placement")]
    Placement,
    #[error("pattern is missing")]
    Pattern,
    #[error("note does not belong to the placed pattern")]
    NoteOwner,
    #[error("logical source belongs to another project namespace or placement source")]
    SourceContext,
    #[error("node does not belong to the host's bound note graph")]
    NodeOwner,
    #[error("node is not the requested kind of generator/emitter")]
    NodeKind,
    #[error("source note has no multi-hit ornament")]
    Ornament,
    #[error("emission path is not canonical in this snapshot")]
    NonCanonicalPath,
    #[error("note-scoped host does not own this source")]
    Host,
    #[error("emission ordinal is outside the declared source operation")]
    Ordinal,
    #[error("emission step violates note-before-pattern source staging")]
    Stage,
}
