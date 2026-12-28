//! Explicit route and effect capability grants (`MCP-INV-002`).
//!
//! Default is [`ServiceGrants::NONE`] (fail closed). No effect grant implies a route, and no
//! route grant implies an effect. Every [`ProjectOperation`] — including every nested variant
//! of `DeleteEntity` and `MusicalEdit` and every multi-effect compound operation such as
//! `CreatePattern` (with notes) or `ForkInstrument` (with `rebind_tracks`) — is exhaustively
//! checked against every consequence. Asset transfer operations are refused unconditionally
//! while asset custody is disabled (`MCP-INV-003`).

use super::ServiceError;
use perty_project::{
    authoring::operations::{
        AffectedReference, AutomationEdit, CommittedChange, DeleteEntity, MusicalEdit,
        OperationOrigin, ProjectOperation,
    },
    identity::EntityKind,
};

/// Closed route capabilities selectable by the local operator (`MCP-INV-002`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub struct RouteGrants {
    pub discover: bool,
    pub read: bool,
    pub analyze: bool,
    pub direct_edit: bool,
    pub batch_edit: bool,
    pub render_offline: bool,
    pub visualize: bool,
    pub jobs: bool,
}

impl RouteGrants {
    pub const NONE: Self = Self {
        discover: false,
        read: false,
        analyze: false,
        direct_edit: false,
        batch_edit: false,
        render_offline: false,
        visualize: false,
        jobs: false,
    };

    pub const READ_ONLY: Self = Self {
        discover: true,
        read: true,
        analyze: true,
        direct_edit: false,
        batch_edit: false,
        render_offline: false,
        visualize: false,
        jobs: false,
    };
}

/// Closed effect capabilities required alongside a matching route (`MCP-INV-002`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub struct EffectGrants {
    pub edit_notes: bool,
    pub edit_patterns: bool,
    pub edit_grids: bool,
    pub edit_arrangement: bool,
    pub edit_instruments: bool,
    pub edit_tracks: bool,
    pub edit_editor: bool,
    pub undo_redo: bool,
    pub measure_audio: bool,
    pub render_svg: bool,
    pub read_job_results: bool,
    pub manage_jobs: bool,
    pub export_wav: bool,
}

impl EffectGrants {
    pub const NONE: Self = Self {
        edit_notes: false,
        edit_patterns: false,
        edit_grids: false,
        edit_arrangement: false,
        edit_instruments: false,
        edit_tracks: false,
        edit_editor: false,
        undo_redo: false,
        measure_audio: false,
        render_svg: false,
        read_job_results: false,
        manage_jobs: false,
        export_wav: false,
    };
}

/// Combined operator-selected grants for a single local service session.
/// Defaults to [`Self::NONE`] so nothing is enabled until explicitly granted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub struct ServiceGrants {
    pub routes: RouteGrants,
    pub effects: EffectGrants,
}

impl ServiceGrants {
    pub const NONE: Self = Self {
        routes: RouteGrants::NONE,
        effects: EffectGrants::NONE,
    };

    /// Read-only discovery and symbolic pattern inspection (no mutations or offline rendering).
    pub const READ_ONLY_INSPECTION: Self = Self {
        routes: RouteGrants::READ_ONLY,
        effects: EffectGrants::NONE,
    };

    /// Intersect this grant set with `mask` (used for live operator revocation).
    pub const fn restrict(self, mask: Self) -> Self {
        Self {
            routes: RouteGrants {
                discover: self.routes.discover && mask.routes.discover,
                read: self.routes.read && mask.routes.read,
                analyze: self.routes.analyze && mask.routes.analyze,
                direct_edit: self.routes.direct_edit && mask.routes.direct_edit,
                batch_edit: self.routes.batch_edit && mask.routes.batch_edit,
                render_offline: self.routes.render_offline && mask.routes.render_offline,
                visualize: self.routes.visualize && mask.routes.visualize,
                jobs: self.routes.jobs && mask.routes.jobs,
            },
            effects: EffectGrants {
                edit_notes: self.effects.edit_notes && mask.effects.edit_notes,
                edit_patterns: self.effects.edit_patterns && mask.effects.edit_patterns,
                edit_grids: self.effects.edit_grids && mask.effects.edit_grids,
                edit_arrangement: self.effects.edit_arrangement && mask.effects.edit_arrangement,
                edit_instruments: self.effects.edit_instruments && mask.effects.edit_instruments,
                edit_tracks: self.effects.edit_tracks && mask.effects.edit_tracks,
                edit_editor: self.effects.edit_editor && mask.effects.edit_editor,
                undo_redo: self.effects.undo_redo && mask.effects.undo_redo,
                measure_audio: self.effects.measure_audio && mask.effects.measure_audio,
                render_svg: self.effects.render_svg && mask.effects.render_svg,
                read_job_results: self.effects.read_job_results && mask.effects.read_job_results,
                manage_jobs: self.effects.manage_jobs && mask.effects.manage_jobs,
                export_wav: self.effects.export_wav && mask.effects.export_wav,
            },
        }
    }

    fn require(granted: bool) -> Result<(), ServiceError> {
        if granted {
            Ok(())
        } else {
            Err(ServiceError::Denied(
                "missing effect grant for project operation",
            ))
        }
    }

    /// Exhaustively verify every consequence of `operation` against this grant set
    /// (`MCP-INV-002`, `MCP-INV-003`).
    pub(crate) fn check_operation(self, operation: &ProjectOperation) -> Result<(), ServiceError> {
        match operation {
            // Binary PCM asset transfer & sample asset mutations are disabled until
            // separately qualified under `MCP-INV-003`.
            ProjectOperation::ImportPcmSample(_)
            | ProjectOperation::SetSampleDefaults { .. }
            | ProjectOperation::EditSampleMap { .. }
            | ProjectOperation::InsertRecordedSampler(_)
            | ProjectOperation::Delete(DeleteEntity::Sample(_)) => {
                Err(ServiceError::UnsupportedOperation(
                    "asset transfer and sample asset mutation are disabled under MCP-INV-003",
                ))
            }
            ProjectOperation::AddNoteInLane { .. } => {
                Self::require(self.effects.edit_notes && self.effects.edit_editor)
            }
            ProjectOperation::AddNote { .. }
            | ProjectOperation::SetNotePitch { .. }
            | ProjectOperation::CommitNotes(_)
            | ProjectOperation::Musical(
                MusicalEdit::ReplaceNote { .. } | MusicalEdit::SetNoteOrder { .. },
            )
            | ProjectOperation::Delete(DeleteEntity::Note { .. }) => {
                Self::require(self.effects.edit_notes)
            }
            ProjectOperation::CreatePattern(draft) => {
                Self::require(self.effects.edit_patterns)?;
                if !draft.notes.is_empty() {
                    Self::require(self.effects.edit_notes)?;
                }
                Ok(())
            }
            ProjectOperation::Musical(MusicalEdit::SetPatternProperties { .. })
            | ProjectOperation::Delete(DeleteEntity::Pattern(_)) => {
                Self::require(self.effects.edit_patterns)
            }
            ProjectOperation::Grid(_) | ProjectOperation::SetGridField { .. } => {
                Self::require(self.effects.edit_grids)
            }
            // These change the pattern as well as its placements and lanes.
            ProjectOperation::Automation(
                AutomationEdit::CreateSlot(_) | AutomationEdit::DeleteSlot { .. },
            ) => Self::require(
                self.effects.edit_arrangement
                    && (self.effects.edit_patterns || self.effects.edit_notes),
            ),
            ProjectOperation::PlaceClip(_)
            | ProjectOperation::Automation(_)
            | ProjectOperation::Musical(MusicalEdit::SetPlacement { .. })
            | ProjectOperation::Delete(
                DeleteEntity::Placement(_) | DeleteEntity::AutomationLane { .. },
            ) => Self::require(self.effects.edit_arrangement),
            ProjectOperation::SetProjectSeed(_) => self.check_seed(),
            ProjectOperation::ResetSong(_) => Self::require(
                self.effects.edit_arrangement
                    && self.effects.edit_patterns
                    && self.effects.edit_tracks
                    && self.effects.edit_notes
                    && self.effects.edit_instruments
                    && self.effects.edit_grids,
            ),
            ProjectOperation::CreateReturn(draft) => {
                Self::require(self.effects.edit_tracks)?;
                if !draft.effects.is_empty() {
                    Self::require(self.effects.edit_instruments)?;
                }
                Ok(())
            }
            ProjectOperation::CreateTrack(_)
            | ProjectOperation::Track(_)
            | ProjectOperation::Routing(_)
            | ProjectOperation::BindInstrument { .. }
            | ProjectOperation::Delete(DeleteEntity::Track(_) | DeleteEntity::Return(_)) => {
                Self::require(self.effects.edit_tracks)
            }
            ProjectOperation::ForkInstrument(fork) => {
                Self::require(self.effects.edit_instruments)?;
                if !fork.rebind_tracks.is_empty() {
                    Self::require(self.effects.edit_tracks)?;
                }
                Ok(())
            }
            ProjectOperation::Instrument(_)
            | ProjectOperation::CreateInstrument(_)
            | ProjectOperation::ReplaceInstrumentPatch { .. }
            | ProjectOperation::BindSamplerMap { .. }
            | ProjectOperation::AddNode { .. }
            | ProjectOperation::Graph(_)
            | ProjectOperation::LocalGraph(_)
            | ProjectOperation::SetNodeConfiguration { .. }
            | ProjectOperation::SetNodeDescription { .. }
            | ProjectOperation::SetParameterBase { .. }
            | ProjectOperation::SetParameterField { .. }
            | ProjectOperation::SetDeclaredScriptParameter { .. }
            | ProjectOperation::SetScriptValues { .. }
            | ProjectOperation::SetScriptSource { .. }
            | ProjectOperation::SetScriptBindings { .. }
            | ProjectOperation::Delete(
                DeleteEntity::Instrument(_)
                | DeleteEntity::SampleMap(_)
                | DeleteEntity::Node { .. }
                | DeleteEntity::Edge { .. },
            ) => Self::require(self.effects.edit_instruments),
            ProjectOperation::Editor(_)
            | ProjectOperation::Delete(DeleteEntity::EditorLayout(_)) => {
                Self::require(self.effects.edit_editor)
            }
        }
    }

    /// The seed decides how notes, Note Grids and Scripts play by chance.
    fn check_seed(self) -> Result<(), ServiceError> {
        let effects = self.effects;
        Self::require(effects.edit_notes && effects.edit_grids && effects.edit_instruments)
    }

    /// Authorize undoing or redoing a specific committed history entry (`MCP-INV-002`):
    /// - A session may only undo/redo `OperationOrigin::External` commits, never the local
    ///   GUI operator's own edits.
    /// - Every affected entity class in the history entry must remain authorized by the
    ///   session's current effect grants (and sample assets remain unconditionally refused).
    pub(crate) fn check_history_entry(self, entry: &CommittedChange) -> Result<(), ServiceError> {
        if entry.origin() != OperationOrigin::External {
            return Err(ServiceError::Denied(
                "cannot undo or redo local operator history entries",
            ));
        }
        for affected in entry.affected() {
            match affected {
                AffectedReference::ProjectEditor => Self::require(self.effects.edit_editor)?,
                AffectedReference::Song => Self::require(self.effects.edit_arrangement)?,
                AffectedReference::Seed => self.check_seed()?,
                AffectedReference::Entity(entity) => match entity.kind() {
                    EntityKind::Sample => {
                        return Err(ServiceError::UnsupportedOperation(
                            "sample asset history restoration is disabled under MCP-INV-003",
                        ));
                    }
                    EntityKind::Note => Self::require(self.effects.edit_notes)?,
                    EntityKind::Pattern => {
                        Self::require(self.effects.edit_patterns || self.effects.edit_notes)?;
                    }
                    EntityKind::Placement
                    | EntityKind::Clip
                    | EntityKind::AutomationLane
                    | EntityKind::NodeBindingSlot
                    | EntityKind::Section => Self::require(self.effects.edit_arrangement)?,
                    EntityKind::Track | EntityKind::Channel | EntityKind::Bus => {
                        Self::require(self.effects.edit_tracks)?;
                    }
                    EntityKind::Graph | EntityKind::Mapping | EntityKind::KeyboardMapping => {
                        Self::require(self.effects.edit_grids || self.effects.edit_instruments)?;
                    }
                    EntityKind::Instrument
                    | EntityKind::Patch
                    | EntityKind::Node
                    | EntityKind::Edge
                    | EntityKind::ScriptState
                    | EntityKind::SampleMap
                    | EntityKind::SampleZone
                    | EntityKind::Tuning => Self::require(self.effects.edit_instruments)?,
                    EntityKind::EditorLayout | EntityKind::Group => {
                        Self::require(self.effects.edit_editor)?;
                    }
                },
            }
        }
        Ok(())
    }
}
