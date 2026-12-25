//! Authored tuning catalog copies, never persisted prepared frequency tables.

use super::{CopyContext, CopyModelBindings, CopyModelError, graph::owned};
use crate::{
    identity::EntityKind,
    identity_table::{EntityIdentity, IdentityTable},
    tuning::TuningDefinition,
};
use std::collections::BTreeSet;

/// Combined captured destination catalog plus selected independent definitions.
#[derive(Debug)]
#[must_use]
pub struct CopiedTunings {
    definitions: Vec<TuningDefinition>,
}
impl CopiedTunings {
    pub fn definitions(&self) -> &[TuningDefinition] {
        &self.definitions
    }
    #[must_use]
    pub fn into_definitions(self) -> Vec<TuningDefinition> {
        self.definitions
    }
}
impl CopyContext {
    pub fn copy_tunings(
        &self,
        bindings: &CopyModelBindings<'_>,
    ) -> Result<CopiedTunings, CopyModelError> {
        bindings.check_plan(self)?;
        let generated = self
            .source
            .tunings()
            .iter()
            .filter(|tuning| self.closure.contains(tuning.id()))
            .map(|tuning| {
                Ok(tuning.copied_with_identities(
                    owned(self, tuning.id())?,
                    owned(self, tuning.mapping().id())?,
                )?)
            })
            .collect::<Result<Vec<_>, CopyModelError>>()?;
        verify_coverage(self, &generated)?;
        let mut definitions = self
            .destination
            .document()
            .data()
            .tunings
            .iter()
            .cloned()
            .chain(generated)
            .collect::<Vec<_>>();
        definitions.sort_by_key(TuningDefinition::id);
        let _census = IdentityTable::validate(
            &self.allocation,
            definitions
                .iter()
                .flat_map(TuningDefinition::identity_declarations),
        )
        .map_err(CopyModelError::TuningCatalog)?;
        Ok(CopiedTunings { definitions })
    }
}
fn verify_coverage(
    plan: &CopyContext,
    generated: &[TuningDefinition],
) -> Result<(), CopyModelError> {
    let mut remaining: BTreeSet<_> = plan
        .mappings()
        .filter(|(source, _)| {
            matches!(
                source.kind(),
                EntityKind::Tuning | EntityKind::KeyboardMapping
            )
        })
        .map(|(_, destination)| destination)
        .collect();
    for tuning in generated {
        for identity in [
            EntityIdentity::of(tuning.id()),
            EntityIdentity::of(tuning.mapping().id()),
        ] {
            if !remaining.remove(&identity) {
                return Err(CopyModelError::TuningCoverage(identity));
            }
        }
    }
    if let Some(missing) = remaining.first() {
        return Err(CopyModelError::TuningCoverage(*missing));
    }
    Ok(())
}

impl super::CopyIdentityPlan {
    pub fn copy_tunings(
        &self,
        bindings: &CopyModelBindings<'_>,
    ) -> Result<CopiedTunings, CopyModelError> {
        self.context.copy_tunings(bindings)
    }
}
