//! Brings the views that mirror the project's graphs in step with an edit.
use crate::{
    app::{Session, SongOwner, grids, patch::canvas, samples},
    document::Error,
};
use pert_ui::prelude::*;
use perty_project::authoring::{
    operations::{AtomicEdit, ProjectOperation},
    revision::ProjectSnapshot,
};
use std::rc::Rc;

#[cfg(test)]
thread_local! {
    /// Makes the next projection fail once, after the views have changed.
    pub(in crate::app) static FAIL_NEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The patch canvases, the parameter browser, the samples and the grids. They need the
/// runtime to change, so they do not follow the document by themselves.
#[derive(Clone)]
pub(in crate::app) struct Views {
    owner: SongOwner,
    canvases: Rc<canvas::Palette>,
    samples: Rc<samples::Editor>,
    grids: Rc<grids::Editors>,
    objects: super::objects::Browser,
}

pub(in crate::app) struct Selected {
    objects: super::objects::Selected,
    module: Option<String>,
}

impl Session {
    pub(in crate::app) fn views(&self) -> Views {
        Views {
            owner: self.owner.clone(),
            canvases: self.projection.clone(),
            samples: self.samples.clone(),
            grids: self.nav.grids.clone(),
            objects: self.nav.objects.clone(),
        }
    }
}

impl Views {
    /// What is selected, to bring back when an edit is taken back.
    pub fn selected(&self) -> Result<Selected, RuntimeError> {
        Ok(Selected {
            objects: self.objects.selected()?,
            module: self.canvases.module()?,
        })
    }

    /// Shows a document that was taken back from `failed`, with its former selection.
    pub fn recover(
        &self,
        ui: &mut Runtime,
        failed: &ProjectSnapshot,
        selected: Selected,
    ) -> Result<(), Error> {
        // The grid editors are built for what is selected.
        self.objects.restore(&selected.objects)?;
        self.project(ui, failed)?;
        Ok(self.canvases.restore_module(selected.module)?)
    }

    pub fn owner(&self) -> &SongOwner {
        &self.owner
    }

    pub fn snapshot(&self) -> ProjectSnapshot {
        self.owner.borrow().core.snapshot()
    }

    /// Shows what changed since `old`.
    pub fn project(&self, ui: &mut Runtime, old: &ProjectSnapshot) -> Result<(), Error> {
        self.canvases.project_history(ui, &self.owner, old)?;
        if old.document().data().sampling != self.snapshot().document().data().sampling {
            self.samples.refresh(ui)?;
        }
        self.grids.history(ui, old)?;
        #[cfg(test)]
        if FAIL_NEXT.take() {
            return Err("A view failed".into());
        }
        Ok(())
    }

    /// Applies one edit and shows it. A view that cannot show it takes the edit back.
    pub fn apply(&self, ui: &mut Runtime, edits: Vec<ProjectOperation>) -> Result<(), Error> {
        if edits.is_empty() {
            return Ok(());
        }
        let old = self.snapshot();
        let selected = self.selected()?;
        self.owner.borrow_mut().apply_all(AtomicEdit::new(edits))?;
        let new = self.snapshot();
        if new.revision() == old.revision() {
            return Ok(());
        }
        let Err(error) = self.project(ui, &old) else {
            return Ok(());
        };
        let restored = crate::song::restore(&mut self.owner.borrow_mut(), new.revision());
        let repaired = restored.and_then(|()| self.recover(ui, &new, selected));
        if let Err(repair) = repaired {
            return Err(format!("{error}. The edit could not be taken back: {repair}").into());
        }
        Err(error)
    }
}
