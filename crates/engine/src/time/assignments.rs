use super::QuantumOffset;

/// Sample offsets of voice assignments within one render quantum.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[must_use]
pub(crate) struct AssignmentOffsets(u64);

impl AssignmentOffsets {
    pub(crate) fn mark_assignment(&mut self, offset: QuantumOffset) {
        self.0 |= 1_u64 << offset.as_usize();
    }

    /// Whether there is one after the first sample.
    pub(crate) const fn any_later(self) -> bool {
        self.0 & !1 != 0
    }

    pub(crate) fn contains(self, frame: usize) -> bool {
        frame < u64::BITS as usize && self.0 & (1_u64 << frame) != 0
    }
}

/// Assignments on a physical lane. Each grouped producer has disjoint
/// instrument subranges, so all valid assignments on one lane share a scope.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct VoiceAssignments {
    instrument: Option<crate::logical::LogicalInstrumentIdentity>,
    offsets: AssignmentOffsets,
}

impl VoiceAssignments {
    pub(crate) fn mark_assignment(
        &mut self,
        instrument: Option<crate::logical::LogicalInstrumentIdentity>,
        offset: QuantumOffset,
    ) {
        if self.instrument != instrument {
            self.offsets = AssignmentOffsets::default();
        }
        self.instrument = instrument;
        self.offsets.mark_assignment(offset);
    }

    pub(crate) fn for_scope(self, scope: Option<crate::ir::ExecutionScope>) -> AssignmentOffsets {
        let owner = self.instrument.map_or(
            crate::ir::ExecutionScope::Voice,
            crate::ir::ExecutionScope::InstrumentVoice,
        );
        if scope == Some(owner) {
            self.offsets
        } else {
            AssignmentOffsets::default()
        }
    }
}
