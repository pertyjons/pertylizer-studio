//! Shared source-qualified identity planning and current-schema copy preparation.

use std::{collections::BTreeMap, sync::Arc};

use thiserror::Error;

use super::{
    AllocationAuthority, AllocationBatch,
    revision::{DocumentRevisionOwner, ProjectSnapshot},
};
use crate::{
    document::DocumentError,
    identity::{
        self, AllocationError, AllocationState, EntityKind, IdentityEncodingError, PersistentId,
    },
    identity_table::{EntityIdentity, IdentityTable, IdentityTableError, OwnedEntityClosure},
};

/// A local entity explicitly interpreted in one captured copy plan's source.
/// There is no conversion from a destination ID or another plan's token.
#[derive(Debug, Clone)]
#[must_use]
pub struct CopySourceId<I: PersistentId> {
    local: I,
    plan: Arc<()>,
}

/// Immutable preparation data. It owns no live allocator and cannot publish.
/// Materializers share one source-qualified context. Final preparation reconciles
/// assets and checks custody before the owner's serialized commit.
#[derive(Debug)]
#[must_use]
pub struct CopyIdentityPlan {
    context: CopyContext,
    source: ProjectSnapshot,
    destination: ProjectSnapshot,
}

#[derive(Debug)]
struct CopyContext {
    source: source::CopySource,
    destination: CopyDestination,
    census: IdentityTable,
    closure: OwnedEntityClosure,
    mappings: BTreeMap<EntityIdentity, EntityIdentity>,
    allocation: AllocationState,
    token: Arc<()>,
    source_is_destination: bool,
}

#[derive(Debug)]
enum CopyDestination {
    Existing(ProjectSnapshot),
    NewDocument(Box<super::revision::InitialDocument>),
}
impl CopyDestination {
    fn document(&self) -> &crate::document::ProjectDocument {
        match self {
            Self::Existing(snapshot) => snapshot.document(),
            Self::NewDocument(data) => data.document(),
        }
    }
    fn assets(&self) -> &crate::assets::CanonicalAssets {
        match self {
            Self::Existing(snapshot) => snapshot.assets(),
            Self::NewDocument(data) => data.assets(),
        }
    }
    fn encoded_length(&self) -> usize {
        match self {
            Self::Existing(snapshot) => snapshot.encoded_length(),
            Self::NewDocument(data) => data.encoded_length(),
        }
    }
}

impl DocumentRevisionOwner {
    /// Capture the current destination and derive the closure from the exact
    /// supplied immutable source, which may be an older/history snapshot.
    pub fn plan_copy_identities(
        &self,
        source: ProjectSnapshot,
        selected: impl IntoIterator<Item = EntityIdentity>,
    ) -> Result<CopyIdentityPlan, CopyIdentityError> {
        let destination = self.snapshot();
        let source_is_destination = self.is_current(&source);
        let census = source
            .document()
            .identity_table()
            .map_err(|error| CopyIdentityError::Source(Box::new(error)))?;
        let closure = census.owned_closure(selected)?;
        let (mappings, allocation) = stage_mapping(
            &closure,
            &source.document().data().allocation,
            &destination.document().data().allocation,
        )?;
        Ok(CopyIdentityPlan {
            source: source.clone(),
            destination: destination.clone(),
            context: CopyContext {
                source: source::CopySource::Project(source),
                destination: CopyDestination::Existing(destination),
                census,
                closure,
                mappings,
                allocation,
                token: Arc::new(()),
                source_is_destination,
            },
        })
    }
}

mod admission;
mod package;
mod source;
pub use admission::{
    CopyAdmissionError, CopyByteCount, CopyChoiceCount, CopyEntityCount, CopyLimits,
};
pub use package::{
    BarePatchCreationSettings, BarePatchImportPlan, ChainInsertionPoint,
    IdentityRemapQualification, PackageCopyPlan, PackageImportReport, PreparedPackageImport,
    PreparedTemplateInsertion, PresetImportSource, TemplateDestination, TemplateImportReport,
    TemplateInsertionError, TemplateInsertionOptions, TemplateInsertionPlan, TemplateOutputPolicy,
};
mod independent;
pub use independent::IndependentCopyError;
mod composite;
pub use composite::{CopyPolicies, MasterBusCopy, RootProjectIntentCopy};
mod references;
mod usage;
pub use references::{CopyReferenceBindings, CopyReferenceError};
mod graph;
pub use graph::CopiedDspGraph;
mod model;
pub use model::{
    CopyModelBindings, CopyModelError, DefaultTuningCopy, DefaultTuningResolution,
    InheritedGlideCopy,
};
mod instrument;
pub use instrument::CopiedInstrument;
mod editor;
pub use editor::EditorProjectIntentCopy;
mod sampling;
pub use sampling::CopiedSampling;
mod tuning;
pub use tuning::CopiedTunings;
mod timeline;
pub use timeline::CopiedTimeline;
mod mod_grid;
mod note_grid;
pub use note_grid::CopiedNoteGrids;
mod bus;
pub use bus::CopiedBus;
mod transport;
pub use transport::TransportClockCopy;

impl CopyIdentityPlan {
    pub const fn source(&self) -> &ProjectSnapshot {
        &self.source
    }
    pub const fn destination(&self) -> &ProjectSnapshot {
        &self.destination
    }
    pub const fn closure(&self) -> &OwnedEntityClosure {
        &self.context.closure
    }
    /// Plain candidate record; this neither reserves nor commits allocation.
    pub const fn candidate_allocation(&self) -> &AllocationState {
        &self.context.allocation
    }
    pub fn mappings(&self) -> impl Iterator<Item = (EntityIdentity, EntityIdentity)> + '_ {
        self.context
            .mappings
            .iter()
            .map(|(source, destination)| (*source, *destination))
    }
    /// Interpret a local ID in this captured source; ordinals alone are not provenance.
    pub fn qualify_owned<I: PersistentId>(
        &self,
        source: I,
    ) -> Result<CopySourceId<I>, CopyIdentityError> {
        self.context.qualify_owned(source)
    }
    /// Accept only a source token qualified by this plan, never a destination ID.
    ///
    /// ```compile_fail
    /// use perty_project::{authoring::copy::CopyIdentityPlan, identity::NodeId};
    /// fn destination_is_not_a_source(plan: &CopyIdentityPlan, destination: NodeId) {
    ///     let _: NodeId = plan.remap_owned(&destination).unwrap();
    /// }
    /// ```
    pub fn remap_owned<I: PersistentId>(
        &self,
        source: &CopySourceId<I>,
    ) -> Result<I, CopyIdentityError> {
        self.context.remap_owned(source)
    }
    /// Required immediately before later serialized candidate publication.
    /// Pointer custody rejects distinct owners even with coincident raw tokens.
    pub fn check_destination(
        &self,
        owner: &DocumentRevisionOwner,
    ) -> Result<(), CopyIdentityError> {
        if owner.is_current(&self.destination) {
            Ok(())
        } else {
            Err(CopyIdentityError::DestinationNotCurrent)
        }
    }
}

impl CopyContext {
    pub fn mappings(&self) -> impl Iterator<Item = (EntityIdentity, EntityIdentity)> + '_ {
        self.mappings
            .iter()
            .map(|(source, destination)| (*source, *destination))
    }
    /// Interpret a local ID as a member of this captured source's owned closure.
    /// Caller provenance is not inferred from an equal ordinal or namespace.
    pub fn qualify_owned<I: PersistentId>(
        &self,
        source: I,
    ) -> Result<CopySourceId<I>, CopyIdentityError> {
        self.census.require(source)?;
        if !self.closure.contains(source) {
            return Err(CopyIdentityError::External(EntityIdentity::of(source)));
        }
        Ok(CopySourceId {
            local: source,
            plan: Arc::clone(&self.token),
        })
    }
    pub fn remap_owned<I: PersistentId>(
        &self,
        source: &CopySourceId<I>,
    ) -> Result<I, CopyIdentityError> {
        if !Arc::ptr_eq(&self.token, &source.plan) {
            return Err(CopyIdentityError::ForeignSourceToken);
        }
        let source_identity = EntityIdentity::of(source.local);
        let destination = self
            .mappings
            .get(&source_identity)
            .ok_or(CopyIdentityError::External(source_identity))?;
        Ok(I::try_from(destination.ordinal().as_u64())?)
    }
}

#[derive(Debug, Error)]
pub enum CopyIdentityError {
    #[error("this copy operation requires an actual project source")]
    ProjectSourceRequired,
    #[error("copy source JSON size measurement failed: {0}")]
    SourceEncoding(#[source] serde_json::Error),
    #[error("copy source census failed: {0}")]
    Source(#[source] Box<DocumentError>),
    #[error("copy source identity is invalid: {0}")]
    Identity(#[from] IdentityTableError),
    #[error("copy identity allocation failed: {0}")]
    Allocation(#[from] AllocationError),
    #[error("copy identity encoding failed: {0}")]
    Encoding(#[from] IdentityEncodingError),
    #[error("entity {0:?} is external to the selected owned closure")]
    External(EntityIdentity),
    #[error("copy source token was qualified by another plan")]
    ForeignSourceToken,
    #[error("captured copy destination belongs to another owner or is no longer current")]
    DestinationNotCurrent,
}

fn stage_mapping(
    closure: &OwnedEntityClosure,
    source: &AllocationState,
    destination: &AllocationState,
) -> Result<(BTreeMap<EntityIdentity, EntityIdentity>, AllocationState), AllocationError> {
    if closure.entities().next().is_none() {
        return Ok((BTreeMap::new(), destination.clone()));
    }
    let (mappings, allocation, ()) = stage_mapping_with(closure, source, destination, |_| Ok(()))?;
    Ok((mappings, allocation))
}

/// Source remaps and explicit destination creations share one provisional batch.
fn stage_mapping_with<T>(
    closure: &OwnedEntityClosure,
    source: &AllocationState,
    destination: &AllocationState,
    create: impl FnOnce(&mut AllocationBatch) -> Result<T, AllocationError>,
) -> Result<(BTreeMap<EntityIdentity, EntityIdentity>, AllocationState, T), AllocationError> {
    let floor = if source.namespace() == destination.namespace() {
        source.high_water().max(destination.high_water())
    } else {
        destination.high_water()
    };
    let authority = AllocationAuthority::open(destination.with_high_water(floor));
    let mut batch = authority.begin();
    let mut mappings = BTreeMap::new();
    for entity in closure.entities() {
        mappings.insert(entity, allocate_kind(&mut batch, entity.kind())?);
    }
    let created = create(&mut batch)?;
    Ok((mappings, batch.candidate_snapshot(&authority)?, created))
}

fn allocate_kind(
    batch: &mut AllocationBatch,
    kind: EntityKind,
) -> Result<EntityIdentity, AllocationError> {
    macro_rules! allocate {
        ($id:ident) => {
            batch.allocate::<identity::$id>().map(EntityIdentity::of)
        };
    }
    match kind {
        EntityKind::ScriptState => allocate!(ScriptStateId),
        EntityKind::Patch => allocate!(PatchId),
        EntityKind::Instrument => allocate!(InstrumentId),
        EntityKind::Node => allocate!(NodeId),
        EntityKind::Edge => allocate!(EdgeId),
        EntityKind::Track => allocate!(TrackId),
        EntityKind::Placement => allocate!(PlacementId),
        EntityKind::Pattern => allocate!(PatternId),
        EntityKind::Clip => allocate!(ClipId),
        EntityKind::AutomationLane => allocate!(AutomationLaneId),
        EntityKind::Channel => allocate!(ChannelId),
        EntityKind::Bus => allocate!(BusId),
        EntityKind::Sample => allocate!(SampleId),
        EntityKind::SampleMap => allocate!(SampleMapId),
        EntityKind::SampleZone => allocate!(SampleZoneId),
        EntityKind::Graph => allocate!(GraphId),
        EntityKind::Mapping => allocate!(MappingId),
        EntityKind::KeyboardMapping => allocate!(KeyboardMappingId),
        EntityKind::EditorLayout => allocate!(EditorLayoutId),
        EntityKind::Group => allocate!(GroupId),
        EntityKind::Tuning => allocate!(TuningId),
        EntityKind::Section => allocate!(SectionId),
        EntityKind::Note => allocate!(NoteId),
        EntityKind::NodeBindingSlot => allocate!(NodeBindingSlotId),
    }
}

#[cfg(test)]
mod tests;
