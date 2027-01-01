//! What a new project starts with: one instrument that plays at once, its track and an
//! empty pattern.
use crate::{
    app::{phrase, starter},
    document::{Error, Workspace},
};
use perty_project::authoring::{
    operations::{AtomicEdit, ProjectOperation},
    save::LoadedProject,
};

pub(crate) fn new_project() -> Result<LoadedProject, Error> {
    let mut pattern = phrase::empty()?;
    pattern.name = "Pattern 1".into();
    Workspace::new_project(AtomicEdit::new(vec![
        ProjectOperation::CreateInstrument(Box::new(starter::instrument(&[])?)),
        ProjectOperation::CreatePattern(pattern),
    ]))
}

#[cfg(test)]
mod tests;
