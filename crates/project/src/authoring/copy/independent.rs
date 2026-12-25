//! Independent current-schema copies using the same typed rewrite kernel.

use std::sync::Arc;
use thiserror::Error;

use super::{
    CopyContext, CopyDestination, CopyLimits, CopyModelError, CopyPolicies, DefaultTuningCopy,
    EditorProjectIntentCopy, MasterBusCopy, RootProjectIntentCopy, TransportClockCopy,
    admission::{admit_input, admit_result, admit_source_length},
    composite::{check_identity_delta, master_removals, materialize},
    stage_mapping,
};
use crate::{
    assets::CanonicalAssets,
    authoring::{
        AllocationAuthority, NamespaceGenerationError, NamespaceGenerator,
        revision::{
            DocumentRevisionOwner, InitialDocument, OpenInstanceRegistry, ProjectSnapshot,
            RevisionError,
        },
    },
    document::{DocumentError, MasterBus, ProjectCandidate},
    editor::EditorMetadata,
    graph::GraphDefinition,
    identity::{
        AllocationError, AllocationState, BusId, GraphId, KeyboardMappingId, ProjectNamespace,
        TuningId,
    },
    identity_table::{EntityIdentity, IdentityTableError},
    sampling::{SamplingData, SamplingError},
    tuning::{TuningError, TuningSelection},
};

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum IndependentCopyError {
    #[error("independent copy model preparation failed: {0}")]
    Model(#[from] CopyModelError),
    #[error("independent copy namespace generation failed: {0}")]
    Namespace(#[from] NamespaceGenerationError),
    #[error("independent copy allocation failed: {0}")]
    Allocation(#[from] AllocationError),
    #[error("independent copy census failed: {0}")]
    Census(#[from] IdentityTableError),
    #[error("independent copy document failed: {0}")]
    Document(#[source] Box<DocumentError>),
    #[error("independent copy tuning failed: {0}")]
    Tuning(#[from] TuningError),
    #[error("independent copy sampling failed: {0}")]
    Sampling(#[from] SamplingError),
    #[error("independent copy document preparation failed: {0}")]
    Preparation(#[from] RevisionError),
    #[error("independent copy final opening failed: {0}")]
    Open(#[source] RevisionError),
}

impl OpenInstanceRegistry {
    /// Copy the exact captured source into a fresh namespace and revision-zero
    /// lifetime. The caller maintains admitted namespace exclusions and must add
    /// the returned namespace to that set. The source is always excluded here.
    /// This neither saves a file nor changes the application's active project.
    pub fn copy_independent(
        &mut self,
        source: ProjectSnapshot,
        excluded: &[ProjectNamespace],
        limits: CopyLimits,
    ) -> Result<DocumentRevisionOwner, IndependentCopyError> {
        self.copy_independent_with(source, excluded, limits, getrandom::fill, getrandom::fill)
    }

    /// Trusted entropy injection. Production callers must use OS randomness.
    /// Source byte admission precedes namespace entropy and provisional cloning;
    /// final instance entropy is requested only after complete result admission.
    /// Choices generated for ProjectDefault instruments count against the policy
    /// limit. Captured bytes include the plain provisional document as well as
    /// the source. These are data-volume limits, not heap or time bounds.
    pub fn copy_independent_with(
        &mut self,
        source: ProjectSnapshot,
        excluded: &[ProjectNamespace],
        limits: CopyLimits,
        namespace_fill: impl FnMut(&mut [u8]) -> Result<(), getrandom::Error>,
        instance_fill: impl FnMut(&mut [u8]) -> Result<(), getrandom::Error>,
    ) -> Result<DocumentRevisionOwner, IndependentCopyError> {
        admit_source_length(source.encoded_length(), limits)?;
        let exclusions: Vec<_> = excluded
            .iter()
            .copied()
            .chain([source.document().data().allocation.namespace()])
            .collect();
        let namespace = NamespaceGenerator::generate_with(&exclusions, namespace_fill)?;
        let target = provisional(&source, namespace)?;
        let census = source
            .document()
            .identity_table()
            .map_err(|e| IndependentCopyError::Document(Box::new(e)))?;
        let closure = census.owned_closure(census.identities())?;
        let (mappings, allocation) = stage_mapping(
            &closure,
            &source.document().data().allocation,
            &target.document().data().allocation,
        )?;
        let context = CopyContext {
            source: super::source::CopySource::Project(source),
            destination: CopyDestination::NewDocument(Box::new(target)),
            census,
            closure,
            mappings,
            allocation,
            token: Arc::new(()),
            source_is_destination: false,
        };
        let mut bindings = context.model_bindings()?;
        for instrument in context.source.instruments() {
            match instrument.performance.tuning {
                TuningSelection::ProjectDefault {} => bindings.bind_default_tuning(
                    instrument.id,
                    DefaultTuningCopy::FollowDestinationDefault,
                )?,
                TuningSelection::Definition { .. } => {}
            }
        }
        admit_input(&context, &bindings, limits)?;
        let before = context
            .destination
            .document()
            .identity_table()
            .map_err(|e| IndependentCopyError::Document(Box::new(e)))?;
        let (layouts, mut removed) =
            master_removals(&context, MasterBusCopy::ReplaceSelectedSource, &before)?;
        let provisional_tuning = context.destination.document().data().default_tuning;
        let tuning_closure = before.owned_closure([EntityIdentity::of(provisional_tuning)])?;
        removed.extend(tuning_closure.entities());
        let (audited, audit) = bindings.audited();
        let (mut candidate, assets) = materialize(
            &context,
            &audited,
            CopyPolicies {
                project: RootProjectIntentCopy::CopySource,
                master: MasterBusCopy::ReplaceSelectedSource,
                clock: TransportClockCopy::CopySource,
                editor: EditorProjectIntentCopy::CopySource,
            },
            &layouts,
        )?;
        // Exactly this private baseline definition and its mapping are removed.
        candidate.tunings.retain(|t| t.id() != provisional_tuning);
        audit.finish(&bindings.expected_uses())?;
        let prepared = InitialDocument::prepare(candidate, assets)?;
        check_identity_delta(&context, &before, prepared.document(), &removed)?;
        admit_result(prepared.encoded_length(), prepared.assets(), limits)?;
        // No runtime instance, registry admission or origin map existed earlier.
        // Historical sources intentionally retain their captured Script history;
        // fresh node identities do not inherit another lifetime's later floors.
        self.open_prepared(prepared, instance_fill)
            .map_err(IndependentCopyError::Open)
    }
}

fn provisional(
    source: &ProjectSnapshot,
    namespace: ProjectNamespace,
) -> Result<InitialDocument, IndependentCopyError> {
    let data = source.document().data();
    let authority = AllocationAuthority::open(AllocationState::new(namespace));
    let mut batch = authority.begin();
    let bus = batch.allocate::<BusId>()?;
    let graph = batch.allocate::<GraphId>()?;
    let tuning = batch.allocate::<TuningId>()?;
    let mapping = batch.allocate::<KeyboardMappingId>()?;
    let source_tuning = data
        .tunings
        .iter()
        .find(|t| t.id() == data.default_tuning)
        .ok_or(CopyModelError::MissingCopiedEntity(EntityIdentity::of(
            data.default_tuning,
        )))?;
    let definition = source_tuning.copied_with_identities(tuning, mapping)?;
    // Reuse authored scale/mapping content rather than invent a synthetic scale.
    // This literal makes new root fields require a deliberate baseline decision.
    let candidate = ProjectCandidate {
        allocation: batch.candidate_snapshot(&authority)?,
        seed: data.seed,
        metadata: data.metadata.clone(),
        default_glide: data.default_glide,
        default_tuning: tuning,
        tunings: vec![definition],
        sampling: SamplingData::new(vec![], vec![])?,
        patterns: vec![],
        note_graphs: vec![],
        mod_grids: vec![],
        automation_clips: vec![],
        placements: vec![],
        transport: crate::transport::Transport {
            default_tempo: data.transport.default_tempo,
            tempo_changes: vec![],
            default_meter: data.transport.default_meter,
            meter_changes: vec![],
            loop_region: None,
            sections: vec![],
        },
        instruments: vec![],
        tracks: vec![],
        master: MasterBus {
            id: bus,
            volume: data.master.volume,
            effects: GraphDefinition {
                id: graph,
                nodes: vec![],
                edges: vec![],
                output: None,
            },
            effect_order: vec![],
        },
        returns: vec![],
        automation: vec![],
        editor: EditorMetadata {
            focused_instrument: None,
            layouts: vec![],
            row_grid: data.editor.row_grid,
            note_lanes: vec![],
        },
    };
    Ok(InitialDocument::prepare(
        candidate,
        CanonicalAssets::default(),
    )?)
}
