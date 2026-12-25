//! Neutral reusable musical patterns and their explicit authored note order.
//!
//! Relative automation and placement bindings are integrated into the root.
//! Saved Note Grid data remains unfinished; there is no native event consumer.

#[path = "snapshot_storage/patterns.rs"]
mod snapshot_backing;

use std::{collections::BTreeSet, num::NonZeroU64};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    document::DocumentWalk,
    identity::{GraphId, NoteId, PatternId},
    identity_table::{EntityIdentity, EntityOwner},
    notes::{Note, NoteError},
};

/// Positive repeat period. Notes may extend beyond it and remain authored data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct ClipLength(NonZeroU64);
impl ClipLength {
    pub const fn as_u64(self) -> u64 {
        self.0.get()
    }
}
impl TryFrom<u64> for ClipLength {
    type Error = PatternError;
    fn try_from(value: u64) -> Result<Self, Self::Error> {
        NonZeroU64::new(value)
            .map(Self)
            .ok_or(PatternError::ZeroLength)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pattern {
    pub id: PatternId,
    pub name: String,
    pub description: String,
    pub length: ClipLength,
    /// Unordered pool canonicalized by stable identity when validating the root.
    pub notes: Vec<Note>,
    /// Full permutation of owned notes; determines authored tie order, never
    /// occurrence identity or random seed. Storage order has no musical meaning.
    pub note_order: Vec<NoteId>,
    pub node_slots: Vec<crate::timeline::NodeBindingSlot>,
    pub automation: Vec<crate::timeline::ClipLane>,
    #[serde(deserialize_with = "crate::schema::required_option")]
    pub note_graph: Option<GraphId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PatternError {
    #[error("clip repeat length must be positive")]
    ZeroLength,
    #[error("note order must name each owned note exactly once")]
    NoteOrder,
    #[error("invalid authored note: {0}")]
    Note(#[from] NoteError),
    #[error("invalid clip automation: {0}")]
    Automation(#[from] crate::timeline::TimelineError),
}
impl Pattern {
    pub(crate) fn canonicalize(&mut self) {
        self.notes.sort_by_key(|note| note.id);
        self.node_slots.sort_by_key(|slot| slot.id);
    }
    pub(crate) fn walk(&self, walk: &mut DocumentWalk) {
        walk.root(self.id);
        if let Some(graph) = self.note_graph {
            walk.note_graph_reference(graph, "pattern.note_graph");
        }
        crate::timeline::walk_relative(self.id, &self.node_slots, &self.automation, walk);
        for note in &self.notes {
            walk.owned(note.id, self.id);
            if let Some(graph) = note.note_graph {
                walk.note_graph_reference(graph, "note.note_graph");
            }
        }
        for id in &self.note_order {
            walk.owned_reference(
                *id,
                EntityOwner::Entity(EntityIdentity::of(self.id)),
                "pattern.note_order",
            );
        }
    }
    pub(crate) fn validate_structure(&self) -> Result<(), PatternError> {
        let notes: BTreeSet<_> = self.notes.iter().map(|note| note.id).collect();
        let order: BTreeSet<_> = self.note_order.iter().copied().collect();
        if notes.len() != self.notes.len() || order.len() != self.note_order.len() || notes != order
        {
            return Err(PatternError::NoteOrder);
        }
        crate::timeline::validate_lanes(&self.automation)?;
        if self
            .automation
            .iter()
            .any(|lane| matches!(lane.target, crate::timeline::RelativeTarget::ThisTarget(_)))
        {
            return Err(crate::timeline::TimelineError::PatternTarget.into());
        }
        for note in &self.notes {
            note.validate()?;
        }
        Ok(())
    }
}
