//! Full logical note provenance for saved-input compilation. These values are
//! neither persisted entities nor compact execution handles or admission proofs.

use crate::{
    document::ProjectDocument,
    identity::{GraphId, NodeId, NoteId, PatternId, PlacementId, ProjectNamespace},
    note_grid::{ArpMode, NoteGridConfig},
    notes::OrnamentPlacement,
    timeline::Placement,
};
use thiserror::Error;

mod identity;
pub use identity::*;
enum EmissionAction {
    Preserve,
    Append,
}

impl ProjectDocument {
    /// Describe the source coordinate, including hidden notes. Construction is
    /// not a claim that this source emits in a requested playback window.
    pub fn note_occurrence(
        &self,
        placement: PlacementId,
        note: NoteId,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
    ) -> Result<LogicalNoteOccurrence, OccurrenceError> {
        let pattern = self.occurrence_pattern(placement)?;
        if !pattern.notes.iter().any(|source| source.id == note) {
            return Err(OccurrenceError::NoteOwner);
        }
        Ok(LogicalNoteOccurrence {
            namespace: self.data().allocation.namespace(),
            placement: Some(placement),
            pattern: pattern.id,
            placement_pass,
            transport_pass,
            origin: NoteOrigin::Authored(note),
            path: vec![],
        })
    }
    /// Describe an authored note occurrence directly on an unplaced pattern.
    pub(crate) fn pattern_note_occurrence(
        &self,
        pattern: PatternId,
        note: NoteId,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
    ) -> Result<LogicalNoteOccurrence, OccurrenceError> {
        let pattern = self.direct_pattern(pattern)?;
        if !pattern.notes.iter().any(|source| source.id == note) {
            return Err(OccurrenceError::NoteOwner);
        }
        Ok(LogicalNoteOccurrence {
            namespace: self.data().allocation.namespace(),
            placement: None,
            pattern: pattern.id,
            placement_pass,
            transport_pass,
            origin: NoteOrigin::Authored(note),
            path: vec![],
        })
    }
    pub fn generated_occurrence(
        &self,
        placement: PlacementId,
        host: NoteHost,
        node: NodeId,
        trigger: LocalNoteTick,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
    ) -> Result<LogicalNoteOccurrence, OccurrenceError> {
        let pattern = self.occurrence_pattern(placement)?;
        let config = self.occurrence_node(pattern, host, node)?;
        if !matches!(config, NoteGridConfig::Euclidean { .. }) {
            return Err(OccurrenceError::NodeKind);
        }
        Ok(LogicalNoteOccurrence {
            namespace: self.data().allocation.namespace(),
            placement: Some(placement),
            pattern: pattern.id,
            placement_pass,
            transport_pass,
            origin: NoteOrigin::Generated {
                host,
                node,
                trigger,
            },
            path: vec![],
        })
    }
    /// Describe a generated note occurrence directly on an unplaced pattern.
    pub(crate) fn pattern_generated_occurrence(
        &self,
        pattern: PatternId,
        host: NoteHost,
        node: NodeId,
        trigger: LocalNoteTick,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
    ) -> Result<LogicalNoteOccurrence, OccurrenceError> {
        let pattern = self.direct_pattern(pattern)?;
        let config = self.occurrence_node(pattern, host, node)?;
        if !matches!(config, NoteGridConfig::Euclidean { .. }) {
            return Err(OccurrenceError::NodeKind);
        }
        Ok(LogicalNoteOccurrence {
            namespace: self.data().allocation.namespace(),
            placement: None,
            pattern: pattern.id,
            placement_pass,
            transport_pass,
            origin: NoteOrigin::Generated {
                host,
                node,
                trigger,
            },
            path: vec![],
        })
    }
    /// Append a semantic creation branch. Ornament main hits preserve the
    /// incoming identity; their duplicate representation is normalized away.
    /// Non-creating transforms (including Script) pass the identity through.
    /// Timing is separate; arpeggiator roles identify the actual output step.
    /// A qualified compiler creates one note record and carries this same value
    /// to its on and release edges rather than independently renaming an off.
    pub fn append_note_emission(
        &self,
        source: &LogicalNoteOccurrence,
        step: EmissionStep,
    ) -> Result<LogicalNoteOccurrence, OccurrenceError> {
        self.check_occurrence(source)?;
        if matches!(
            self.check_emission(source, &source.path, step)?,
            EmissionAction::Preserve
        ) {
            return source.copy_with_step(None);
        }
        source.copy_with_step(Some(step))
    }
    fn occurrence_pattern(
        &self,
        placement: PlacementId,
    ) -> Result<&crate::patterns::Pattern, OccurrenceError> {
        let Some(Placement::Pattern(placement)) =
            self.data().placements.iter().find(|p| p.id() == placement)
        else {
            return Err(OccurrenceError::Placement);
        };
        self.data()
            .patterns
            .iter()
            .find(|pattern| pattern.id == placement.pattern)
            .ok_or(OccurrenceError::Placement)
    }
    fn direct_pattern(
        &self,
        pattern: PatternId,
    ) -> Result<&crate::patterns::Pattern, OccurrenceError> {
        self.data()
            .patterns
            .iter()
            .find(|candidate| candidate.id == pattern)
            .ok_or(OccurrenceError::Pattern)
    }
    fn occurrence_pattern_for(
        &self,
        placement: Option<PlacementId>,
        pattern: PatternId,
    ) -> Result<&crate::patterns::Pattern, OccurrenceError> {
        match placement {
            Some(placement) => {
                let resolved = self.occurrence_pattern(placement)?;
                if resolved.id != pattern {
                    return Err(OccurrenceError::SourceContext);
                }
                Ok(resolved)
            }
            None => self.direct_pattern(pattern),
        }
    }
    fn occurrence_node(
        &self,
        pattern: &crate::patterns::Pattern,
        host: NoteHost,
        node: NodeId,
    ) -> Result<&NoteGridConfig, OccurrenceError> {
        let graph: Option<GraphId> = match host {
            NoteHost::Pattern(id) if id == pattern.id => pattern.note_graph,
            NoteHost::Pattern(_) => return Err(OccurrenceError::Host),
            NoteHost::Note(id) => {
                pattern
                    .notes
                    .iter()
                    .find(|note| note.id == id)
                    .ok_or(OccurrenceError::NoteOwner)?
                    .note_graph
            }
        };
        self.data()
            .note_graphs
            .iter()
            .find(|candidate| Some(candidate.id) == graph)
            .and_then(|graph| graph.nodes.iter().find(|candidate| candidate.id == node))
            .map(|node| &node.config)
            .ok_or(OccurrenceError::NodeOwner)
    }
    fn check_occurrence(&self, source: &LogicalNoteOccurrence) -> Result<(), OccurrenceError> {
        if source.namespace != self.data().allocation.namespace() {
            return Err(OccurrenceError::SourceContext);
        }
        let pattern = self.occurrence_pattern_for(source.placement, source.pattern)?;
        match source.origin {
            NoteOrigin::Authored(note) => {
                if !pattern.notes.iter().any(|candidate| candidate.id == note) {
                    return Err(OccurrenceError::NoteOwner);
                }
            }
            NoteOrigin::Generated { host, node, .. } => {
                if !matches!(
                    self.occurrence_node(pattern, host, node)?,
                    NoteGridConfig::Euclidean { .. }
                ) {
                    return Err(OccurrenceError::NodeKind);
                }
            }
        }
        // Recheck the full prefix against this snapshot: old metadata cannot
        // smuggle a removed node or changed operation into a new compilation.
        for (end, step) in source.path.iter().enumerate() {
            // enumerate proves end < path.len(); this is the original prefix.
            if matches!(
                self.check_emission(source, &source.path[..end], *step)?,
                EmissionAction::Preserve
            ) {
                return Err(OccurrenceError::NonCanonicalPath);
            }
        }
        Ok(())
    }
    fn check_emission(
        &self,
        source: &LogicalNoteOccurrence,
        prefix: &[EmissionStep],
        step: EmissionStep,
    ) -> Result<EmissionAction, OccurrenceError> {
        let pattern = self.occurrence_pattern_for(source.placement, source.pattern)?;
        match step {
            EmissionStep::Ornament { hit, .. } => {
                if !prefix.is_empty() {
                    return Err(OccurrenceError::Stage);
                }
                let NoteOrigin::Authored(id) = source.origin else {
                    return Err(OccurrenceError::NodeKind);
                };
                let ornament = pattern
                    .notes
                    .iter()
                    .find(|note| note.id == id)
                    .and_then(|note| note.ornament.as_ref())
                    .ok_or(OccurrenceError::Ornament)?;
                let count = ornament.count.as_u32();
                if count <= 1 {
                    return Err(OccurrenceError::Ornament);
                }
                if hit.get() >= count {
                    return Err(OccurrenceError::Ordinal);
                }
                let main = match ornament.placement {
                    OrnamentPlacement::LeadIn => count - 1,
                    OrnamentPlacement::OnBeat => 0,
                };
                if hit.get() == main {
                    return Ok(EmissionAction::Preserve);
                }
            }
            EmissionStep::Node {
                host, node, role, ..
            } => {
                if let NoteHost::Note(note) = host {
                    let owner = match source.origin {
                        NoteOrigin::Authored(id) => Some(id),
                        NoteOrigin::Generated {
                            host: NoteHost::Note(id),
                            ..
                        } => Some(id),
                        _ => None,
                    };
                    if owner != Some(note) {
                        return Err(OccurrenceError::Host);
                    }
                    if prefix.iter().any(|step| {
                        matches!(
                            step,
                            EmissionStep::Node {
                                host: NoteHost::Pattern(_),
                                ..
                            }
                        )
                    }) {
                        return Err(OccurrenceError::Stage);
                    }
                }
                let config = self.occurrence_node(pattern, host, node)?;
                let valid = match (config, role) {
                    (
                        NoteGridConfig::Chord {
                            intervals,
                            selection,
                            ..
                        },
                        EmissionRole::ChordTone(index),
                    ) => usize::try_from(index.get())
                        .is_ok_and(|index| index < selection.active_intervals(intervals).len()),
                    (
                        NoteGridConfig::Arpeggiator(arp),
                        EmissionRole::ArpeggiatorVoice { voice: index, .. },
                    ) => arp.mode == ArpMode::Chord || index.get() == 0,
                    (
                        NoteGridConfig::Delay { delay, repeats, .. },
                        EmissionRole::DelayEcho(index),
                    ) => {
                        delay.effective_spacing().is_some()
                            && index.get() > 0
                            && index.get() <= repeats.effective().get()
                    }
                    (
                        NoteGridConfig::Ratchet {
                            step_length, count, ..
                        },
                        EmissionRole::RatchetHit(index),
                    ) => step_length.as_u64() > 0 && count.get() > 1 && index.get() < count.get(),
                    _ => return Err(OccurrenceError::NodeKind),
                };
                if !valid {
                    return Err(OccurrenceError::Ordinal);
                }
            }
        }
        Ok(EmissionAction::Append)
    }
}

#[cfg(test)]
mod random_profile_tests;

#[cfg(test)]
pub(crate) mod original;

fn path_layout(count: usize) -> Result<std::alloc::Layout, OccurrenceError> {
    std::alloc::Layout::array::<EmissionStep>(count).map_err(|_| OccurrenceError::StorageLayout)
}
#[cfg(test)]
mod storage_tests;
