//! Required external reference bindings, private to one captured copy plan.

use std::{
    collections::{BTreeMap, btree_map::Entry},
    sync::Arc,
};
use thiserror::Error;

use super::{
    CopyContext, CopyIdentityError,
    usage::{CopyUsageAudit, CopyUse},
};
use crate::{
    document::DocumentError,
    identity::{GraphId, PersistentId},
    identity_table::{EntityIdentity, IdentityTable, IdentityTableError},
};

/// Off-thread preparation, neither serialized input nor publication authority.
/// A binding explicitly interprets a local source ID in this plan's capture.
#[derive(Debug)]
#[must_use]
pub struct CopyReferenceBindings<'plan> {
    plan: &'plan CopyContext,
    destination: IdentityTable,
    external: BTreeMap<EntityIdentity, EntityIdentity>,
    audit: Option<Arc<CopyUsageAudit>>,
}

impl CopyContext {
    pub fn reference_bindings(&self) -> Result<CopyReferenceBindings<'_>, CopyReferenceError> {
        let destination = self
            .destination
            .document()
            .identity_table()
            .map_err(|error| CopyReferenceError::Destination(Box::new(error)))?;
        Ok(CopyReferenceBindings {
            plan: self,
            destination,
            external: BTreeMap::new(),
            audit: None,
        })
    }
}

impl CopyReferenceBindings<'_> {
    pub(super) fn audited(&self, audit: Arc<CopyUsageAudit>) -> Self {
        Self {
            plan: self.plan,
            destination: self.destination.clone(),
            external: self.external.clone(),
            audit: Some(audit),
        }
    }
    pub(super) fn explicit_sources(&self) -> impl Iterator<Item = EntityIdentity> + '_ {
        self.external.keys().copied()
    }
    pub(super) fn explicit_count(&self) -> usize {
        self.external.len()
    }

    /// Bind a non-owned source entity to a same-kind existing destination entity.
    /// In-document references retain their exact targets and cannot be overridden.
    /// Failed pair validation leaves every earlier preparation pair unchanged.
    ///
    /// ```compile_fail
    /// use perty_project::{authoring::copy::CopyReferenceBindings, identity::{SampleMapId, BusId}};
    /// fn wrong_kind(bindings: &mut CopyReferenceBindings<'_>, source: SampleMapId, target: BusId) {
    ///     bindings.bind(source, target).unwrap();
    /// }
    /// ```
    pub fn bind<I: PersistentId>(
        &mut self,
        source: I,
        destination: I,
    ) -> Result<(), CopyReferenceError> {
        self.plan.census.require(source)?;
        let source_identity = EntityIdentity::of(source);
        if self.plan.closure.contains(source) {
            return Err(CopyReferenceError::OwnedBinding(source_identity));
        }
        if self.plan.source_is_destination {
            return Err(CopyReferenceError::InDocumentBinding(source_identity));
        }
        self.require_destination(destination)?;
        match self.external.entry(source_identity) {
            Entry::Occupied(_) => Err(CopyReferenceError::DuplicateBinding(source_identity)),
            Entry::Vacant(entry) => {
                entry.insert(EntityIdentity::of(destination));
                Ok(())
            }
        }
    }

    pub(super) fn check_plan(&self, plan: &CopyContext) -> Result<(), CopyReferenceError> {
        if Arc::ptr_eq(&self.plan.token, &plan.token) {
            Ok(())
        } else {
            Err(CopyReferenceError::ForeignBindings)
        }
    }

    pub(super) fn require_destination<I: PersistentId>(
        &self,
        target: I,
    ) -> Result<(), CopyReferenceError> {
        self.destination
            .require(target)
            .map_err(|error| CopyReferenceError::DestinationTarget {
                target: EntityIdentity::of(target),
                error,
            })
    }

    /// Only trusted typed schema traversal may interpret raw local source fields.
    pub(super) fn required<I: PersistentId>(&self, source: I) -> Result<I, CopyReferenceError> {
        self.plan.census.require(source)?;
        if self.plan.closure.contains(source) {
            return Ok(self.plan.remap_owned(&self.plan.qualify_owned(source)?)?);
        }
        if self.plan.source_is_destination {
            self.require_destination(source)?;
            return Ok(source);
        }
        let source_identity = EntityIdentity::of(source);
        let target = self
            .external
            .get(&source_identity)
            .ok_or(CopyReferenceError::MissingBinding(source_identity))?;
        let destination =
            I::try_from(target.ordinal().as_u64()).map_err(CopyIdentityError::from)?;
        if let Some(audit) = &self.audit {
            audit.record(CopyUse::Reference(source_identity));
        }
        Ok(destination)
    }
}

#[derive(Debug, Error)]
pub enum CopyReferenceError {
    #[error("copy identity planning failed: {0}")]
    Plan(#[from] CopyIdentityError),
    #[error("source reference is invalid: {0}")]
    SourceIdentity(#[from] IdentityTableError),
    #[error("destination census failed: {0}")]
    Destination(#[source] Box<DocumentError>),
    #[error("destination target {target:?} is invalid: {error}")]
    DestinationTarget {
        target: EntityIdentity,
        #[source]
        error: IdentityTableError,
    },
    #[error("required source reference has no explicit import binding: {0:?}")]
    MissingBinding(EntityIdentity),
    #[error("source reference has more than one binding: {0:?}")]
    DuplicateBinding(EntityIdentity),
    #[error("owned source entity must use the staged map: {0:?}")]
    OwnedBinding(EntityIdentity),
    #[error("in-document external reference must retain its exact target: {0:?}")]
    InDocumentBinding(EntityIdentity),
    #[error("reference bindings belong to another copy plan")]
    ForeignBindings,
    #[error("source graph {0} is not a DSP graph")]
    NotDspGraph(GraphId),
}

impl super::CopyIdentityPlan {
    pub fn reference_bindings(&self) -> Result<CopyReferenceBindings<'_>, CopyReferenceError> {
        self.context.reference_bindings()
    }
}
