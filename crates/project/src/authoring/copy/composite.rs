//! Current-schema merge preparation and shared independent-copy model checks.
//! Low-level owner.prepare remains privileged; 10B must provide its facade.

use super::{
    CopiedBus, CopiedNoteGrids, CopiedTimeline, CopyContext, CopyIdentityPlan, CopyLimits,
    CopyModelBindings, CopyModelError, EditorProjectIntentCopy, TransportClockCopy,
    admission::{admit_input, admit_result},
};
use crate::{
    authoring::revision::{DocumentRevisionOwner, PreparedDocumentSnapshot},
    document::{Author, DocumentError, ProjectCandidate, ProjectMetadata},
    identity::EditorLayoutId,
    identity_table::{EntityIdentity, IdentityTable},
};
use std::collections::BTreeSet;

/// Global values deliberately affect existing destination defaults and seed-based
/// rendering too. This is not a promise of unchanged destination sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootProjectIntentCopy {
    KeepDestination,
    CopySource,
}
/// Replacement removes the old master closure and its associated layout/groups.
/// Other incoming references are left alone and must still validate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MasterBusCopy {
    KeepDestination,
    ReplaceSelectedSource,
}
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct CopyPolicies {
    pub project: RootProjectIntentCopy,
    pub master: MasterBusCopy,
    pub clock: TransportClockCopy,
    pub editor: EditorProjectIntentCopy,
}

impl DocumentRevisionOwner {
    /// Admit and prepare one current-schema merge. Only commit publishes it.
    /// All usage tracking, model work, serialization and locks are off audio.
    /// Admission does not cover earlier plan/input-binding allocation or bypasses
    /// through the privileged low-level prepare API.
    pub fn prepare_copy(
        &self,
        plan: &CopyIdentityPlan,
        bindings: &CopyModelBindings<'_>,
        policies: CopyPolicies,
        limits: CopyLimits,
    ) -> Result<PreparedDocumentSnapshot, CopyModelError> {
        plan.check_destination(self)?;
        let destination = plan.destination();
        let plan = &plan.context;
        bindings.check_plan(plan)?;
        admit_input(plan, bindings, limits)?;
        check_master_selection(plan, policies.master)?;
        let before = plan
            .destination
            .document()
            .identity_table()
            .map_err(|e| CopyModelError::CopyCensus(Box::new(e)))?;
        let (removed_layouts, removed_entities) = master_removals(plan, policies.master, &before)?;
        let (audited, audit) = bindings.audited();
        let expected_uses = bindings.expected_uses();
        let (candidate, assets) = materialize(plan, &audited, policies, &removed_layouts)?;
        audit.finish(&expected_uses)?;
        let prepared = self
            .prepare(destination.revision().expected(), candidate, assets)
            .map_err(|e| CopyModelError::Publication(Box::new(e)))?;
        check_identity_delta(plan, &before, prepared.candidate(), &removed_entities)?;
        admit_result(prepared.encoded_length(), prepared.assets(), limits)?;
        Ok(prepared)
    }
}
fn check_master_selection(plan: &CopyContext, policy: MasterBusCopy) -> Result<(), CopyModelError> {
    let id = plan.source.project()?.data().master.id;
    match (policy, plan.closure.contains(id)) {
        (MasterBusCopy::KeepDestination, true) => {
            Err(CopyModelError::MasterReplacementRequired(id))
        }
        (MasterBusCopy::ReplaceSelectedSource, false) => Err(CopyModelError::MasterNotSelected(id)),
        (MasterBusCopy::KeepDestination, false) | (MasterBusCopy::ReplaceSelectedSource, true) => {
            Ok(())
        }
    }
}
pub(super) fn master_removals(
    plan: &CopyContext,
    policy: MasterBusCopy,
    before: &IdentityTable,
) -> Result<(BTreeSet<EditorLayoutId>, BTreeSet<EntityIdentity>), CopyModelError> {
    if policy == MasterBusCopy::KeepDestination {
        return Ok((BTreeSet::new(), BTreeSet::new()));
    }
    let data = plan.destination.document().data();
    let layouts: BTreeSet<_> = data
        .editor
        .layouts
        .iter()
        .filter(|l| l.scope.graph() == Some(data.master.effects.id))
        .map(|l| l.id)
        .collect();
    let roots = std::iter::once(EntityIdentity::of(data.master.id))
        .chain(layouts.iter().copied().map(EntityIdentity::of));
    let closure = before
        .owned_closure(roots)
        .map_err(|e| CopyModelError::CopyCensus(Box::new(DocumentError::Identity(e))))?;
    Ok((layouts, closure.entities().collect()))
}
pub(super) fn materialize(
    plan: &CopyContext,
    bindings: &CopyModelBindings<'_>,
    policies: CopyPolicies,
    removed_layouts: &BTreeSet<EditorLayoutId>,
) -> Result<(ProjectCandidate, crate::assets::CanonicalAssets), CopyModelError> {
    let mut candidate = plan.destination.document().candidate();
    candidate.allocation = plan.allocation.clone();
    root_intent(plan, bindings, policies.project, &mut candidate)?;
    candidate.tunings = plan.copy_tunings(bindings)?.into_definitions();
    let (sampling, assets) = plan.copy_sampling(bindings)?.into_parts();
    candidate.sampling = sampling;
    let CopiedTimeline {
        patterns,
        automation_clips,
        tracks,
        placements,
        automation,
    } = plan.copy_timeline(bindings)?;
    candidate.patterns = patterns;
    candidate.automation_clips = automation_clips;
    candidate.tracks = tracks;
    candidate.placements = placements;
    candidate.automation = automation;
    let CopiedNoteGrids {
        graphs,
        layouts: _note_grid_layout_delta,
    } = plan.copy_note_grids(bindings)?;
    candidate.note_graphs = graphs;
    candidate.mod_grids = plan.copy_mod_grids(bindings)?;
    candidate.transport = plan.copy_transport(bindings, policies.clock)?;
    for source in plan
        .source
        .project()?
        .data()
        .instruments
        .iter()
        .filter(|i| plan.closure.contains(i.id))
    {
        let (instrument, _associated_layout_delta) =
            plan.copy_instrument(source.id, bindings)?.into_parts();
        candidate.instruments.push(instrument);
    }
    for source in plan
        .source
        .project()?
        .data()
        .returns
        .iter()
        .filter(|b| plan.closure.contains(b.id))
    {
        let CopiedBus::Return {
            bus,
            layouts: _associated_layout_delta,
        } = plan.copy_bus(source.id, bindings)?
        else {
            return Err(CopyModelError::UnexpectedBusRole(source.id));
        };
        candidate.returns.push(bus);
    }
    if policies.master == MasterBusCopy::ReplaceSelectedSource {
        let source = plan.source.project()?.data().master.id;
        let CopiedBus::Master {
            bus,
            layouts: _associated_layout_delta,
        } = plan.copy_bus(source, bindings)?
        else {
            return Err(CopyModelError::UnexpectedBusRole(source));
        };
        candidate.master = bus;
    }
    // All discarded per-model layout conveniences contain only owned references.
    // The aggregate is attached once; no discarded external use is audited.
    candidate.editor = plan.copy_editor_excluding(bindings, policies.editor, removed_layouts)?;
    Ok((candidate, assets))
}
fn root_intent(
    plan: &CopyContext,
    bindings: &CopyModelBindings<'_>,
    policy: RootProjectIntentCopy,
    candidate: &mut ProjectCandidate,
) -> Result<(), CopyModelError> {
    let ProjectCandidate {
        allocation: _,
        seed,
        metadata,
        default_glide,
        default_tuning,
        tunings: _,
        sampling: _,
        patterns: _,
        note_graphs: _,
        mod_grids: _,
        automation_clips: _,
        placements: _,
        transport: _,
        instruments: _,
        tracks: _,
        master: _,
        returns: _,
        automation: _,
        editor: _,
    } = plan.source.project()?.data();
    let ProjectMetadata {
        name: _,
        description: _,
        song_author: _,
        author,
    } = metadata;
    if let Some(author) = author {
        let Author {
            name: _,
            email: _,
            website: _,
            license: _,
        } = author;
    }
    match policy {
        RootProjectIntentCopy::KeepDestination => {}
        RootProjectIntentCopy::CopySource => {
            candidate.metadata = metadata.clone();
            candidate.seed = *seed;
            candidate.default_glide = *default_glide;
            candidate.default_tuning = bindings.references().required(*default_tuning)?;
        }
    }
    Ok(())
}
pub(super) fn check_identity_delta(
    plan: &CopyContext,
    before: &IdentityTable,
    document: &crate::document::ProjectDocument,
    removed: &BTreeSet<EntityIdentity>,
) -> Result<(), CopyModelError> {
    check_identity_delta_with_creations(plan, before, document, removed, &BTreeSet::new())
}

/// Only operation-owned typed creation records may supply extra destination IDs.
pub(super) fn check_identity_delta_with_creations(
    plan: &CopyContext,
    before: &IdentityTable,
    document: &crate::document::ProjectDocument,
    removed: &BTreeSet<EntityIdentity>,
    created: &BTreeSet<EntityIdentity>,
) -> Result<(), CopyModelError> {
    let after = document
        .identity_table()
        .map_err(|e| CopyModelError::CopyCensus(Box::new(e)))?;
    let before: BTreeSet<_> = before.identities().collect();
    let after: BTreeSet<_> = after.identities().collect();
    let expected: BTreeSet<_> = plan
        .mappings()
        .map(|(_, d)| d)
        .chain(created.iter().copied())
        .collect();
    let added: BTreeSet<_> = after.difference(&before).copied().collect();
    if let Some(missing) = expected.difference(&added).next() {
        return Err(CopyModelError::MissingCopiedEntity(*missing));
    }
    if let Some(extra) = added.difference(&expected).next() {
        return Err(CopyModelError::UnexpectedCopiedEntity(*extra));
    }
    let actual_removed: BTreeSet<_> = before.difference(&after).copied().collect();
    if let Some(extra) = actual_removed.difference(removed).next() {
        return Err(CopyModelError::UnexpectedRemoval(*extra));
    }
    if let Some(retained) = removed.difference(&actual_removed).next() {
        return Err(CopyModelError::RetainedReplacedEntity(*retained));
    }
    Ok(())
}
