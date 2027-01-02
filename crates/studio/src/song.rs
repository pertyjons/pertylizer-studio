//! Studio document editing and native file operations.
mod connections;
pub(crate) use connections::check_cable;
pub(crate) mod drafts;
mod fields;
mod followers;
mod io;
mod labs;
pub(crate) use connections::{ConnectionCase, Connections, VOICE_PORTS_REQUIRED};
use drafts::NoteDrafts;
pub(crate) use followers::{FieldSync, follow_field, follow_node, restore};
use followers::{Follower, Followers};
pub(crate) use io::SaveOutcome;
#[cfg(test)]
pub(crate) use labs::saw_project;
mod module_fields;
mod note_labs;
use crate::document::Error;
use perty_project::{
    archive::{self, ArchiveLimits, DecodedArchive},
    authoring::{
        parameter_fields::{self, ParameterOwner},
        revision::ExpectedRevision,
    },
    identity::{GraphId, NodeId},
};
use serde_json::Value;
use std::{cell::RefCell, path::Path, rc::Rc};

use perty_project::{
    authoring::operations::{AtomicEdit, GraphConnection, GraphEdit, ProjectOperation},
    document::ProjectCandidate,
    graph::GraphDefinition,
};

/// Temporary control values go to the preview owner, never to document history.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum LiveGesture {
    Preview(perty_render::owned_patch::jobs::ParameterValue),
    Invalid,
    End,
}

impl LiveGesture {
    pub(crate) fn preview(value: f32) -> Self {
        perty_render::owned_patch::jobs::ParameterValue::new(value)
            .map_or(Self::Invalid, Self::Preview)
    }
}

pub(crate) type DialPreview = Rc<
    dyn Fn(
        &perty_render::owned_patch::jobs::LiveParameterTarget,
        &pert_ui::parameter::EditToken,
        LiveGesture,
    ),
>;

pub(crate) struct Song {
    pub(crate) dial_preview: Option<DialPreview>,
    /// Follows every edit while a window shows the document.
    pub(crate) revision:
        Option<pert_ui::ReadSignal<perty_project::authoring::revision::ProjectRevision>>,
    pub(crate) history_warning: Option<crate::console::Status>,
    // A view rollback must never become an available redo. The id remains
    // unique across prefix trimming and branch replacement.
    rejected: Option<perty_project::authoring::operations::OperationId>,
    followers: std::cell::RefCell<Followers>,
    pub(crate) note_drafts: NoteDrafts,
    pub(crate) script_draft: std::cell::RefCell<Option<drafts::ScriptDraft>>,
    bindings:
        std::cell::RefCell<std::collections::HashMap<pert_ui::ParameterId, pert_ui::ParameterId>>,
    pub case: Option<ConnectionCase>,
    pub core: crate::document::Document,
}
use perty_project::authoring::save::{SaveError, SaveIntent, SavePath};

impl Song {
    pub(crate) fn editor_status(&self, ui: &pert_ui::Runtime) -> crate::console::EditorStatus {
        match &self.core.status {
            Some(status) => status.editor(ui),
            None => crate::console::EditorStatus::new(ui, None, crate::console::Source::Project),
        }
    }

    pub(crate) fn can_redo(&self) -> Result<bool, Error> {
        Ok(self
            .core
            .next_redo()?
            .is_some_and(|id| Some(id) != self.rejected))
    }

    pub(crate) fn apply(&mut self, operation: ProjectOperation) -> Result<(), Error> {
        self.apply_all(AtomicEdit::single(operation))
    }

    /// Commits operations as one edit and reports a history warning.
    pub(crate) fn apply_all(&mut self, edit: AtomicEdit) -> Result<(), Error> {
        let Some(warning) = self.core.edit(edit)? else {
            return Ok(());
        };
        if let Some(status) = &self.history_warning {
            if let Err(display) = status.set(warning.clone()) {
                eprintln!("{warning}. Cannot update Studio status: {display}");
            }
        } else {
            eprintln!("{warning}");
        }
        Ok(())
    }

    /// A document outside any file, as a fixture or a new project provides it.
    pub(crate) fn of(project: ProjectCandidate) -> Result<Self, Error> {
        Ok(Self {
            bindings: Default::default(),
            revision: None,
            history_warning: None,
            dial_preview: None,
            rejected: None,
            followers: Default::default(),
            note_drafts: Default::default(),
            script_draft: Default::default(),

            case: None,
            core: crate::document::open_core(project, Default::default())?,
        })
    }
}

#[cfg(test)]
mod tests;
