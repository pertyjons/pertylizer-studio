//! Off-thread validation of the document-wide entity and ownership census.
//!
//! This is derived validation data, never an additional persisted authority.
//! The canonical schema must enumerate every declaration and reference and check
//! its permitted owner kinds. This table checks the common identity laws only;
//! it cannot infer missing schema traversal or authorize an ownership relation.

use std::collections::{BTreeMap, BTreeSet};

use thiserror::Error;

use crate::identity::{AllocationState, EntityKind, EntityOrdinal, PersistentId, ProjectNamespace};

/// Kind-preserving erased identity for exhaustive heterogeneous traversals.
/// There are no implicit conversions into typed IDs. External raw ordinal
/// constructors still require kind-checked resolution through the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct EntityIdentity {
    ordinal: EntityOrdinal,
    kind: EntityKind,
}

impl EntityIdentity {
    pub fn of<I: PersistentId>(id: I) -> Self {
        Self {
            ordinal: id.ordinal(),
            kind: I::KIND,
        }
    }

    pub const fn ordinal(self) -> EntityOrdinal {
        self.ordinal
    }

    pub const fn kind(self) -> EntityKind {
        self.kind
    }
}

/// The entity as a message names it, `Node 42`.
impl std::fmt::Display for EntityIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.kind.name(), self.ordinal.as_u64())
    }
}

/// An entity has one owner; document-owned entities are traversal roots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityOwner {
    Document,
    Entity(EntityIdentity),
}

/// Unvalidated census input, constructed from typed schema fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct EntityDeclaration {
    identity: EntityIdentity,
    owner: EntityOwner,
}

impl EntityDeclaration {
    pub fn root<I: PersistentId>(id: I) -> Self {
        Self {
            identity: EntityIdentity::of(id),
            owner: EntityOwner::Document,
        }
    }

    pub fn owned<I: PersistentId, O: PersistentId>(id: I, owner: O) -> Self {
        Self {
            identity: EntityIdentity::of(id),
            owner: EntityOwner::Entity(EntityIdentity::of(owner)),
        }
    }

    pub(crate) const fn identity(&self) -> EntityIdentity {
        self.identity
    }

    pub(crate) const fn owner(&self) -> EntityOwner {
        self.owner
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum IdentityTableError {
    #[error("ordinal is declared more than once: {first:?}, {second:?}")]
    Duplicate {
        first: EntityIdentity,
        second: EntityIdentity,
    },
    #[error("entity exceeds the committed allocation high-water mark: {0:?}")]
    BeyondHighWater(EntityIdentity),
    #[error("reference has no declared target: {0:?}")]
    Missing(EntityIdentity),
    #[error("reference expects {expected:?}, but the ordinal declares {actual:?}")]
    KindMismatch {
        expected: EntityIdentity,
        actual: EntityIdentity,
    },
    #[error("entity ownership contains a cycle through {0:?}")]
    OwnershipCycle(EntityIdentity),
    #[error("entity {entity:?} has owner {actual:?}, expected {expected:?}")]
    OwnerMismatch {
        entity: EntityIdentity,
        expected: EntityOwner,
        actual: EntityOwner,
    },
}

/// Complete validated identity census for one candidate document namespace.
/// Membership does not imply the document's musical/schema validation passed.
#[derive(Debug, Clone)]
#[must_use]
pub struct IdentityTable {
    namespace: ProjectNamespace,
    entries: BTreeMap<EntityOrdinal, EntityDeclaration>,
}

impl IdentityTable {
    pub fn identities(&self) -> impl Iterator<Item = EntityIdentity> + '_ {
        self.entries.values().map(|entry| entry.identity)
    }
    /// Build privately. Duplicate declarations, even identical ones, are errors.
    /// Owner targets may appear later; traversal order cannot change validity.
    /// When several defects exist, diagnostics may depend on traversal order.
    pub fn validate(
        allocation: &AllocationState,
        declarations: impl IntoIterator<Item = EntityDeclaration>,
    ) -> Result<Self, IdentityTableError> {
        let mut entries = BTreeMap::new();
        for declaration in declarations {
            let identity = declaration.identity;
            if identity.ordinal.as_u64() > allocation.high_water().as_u64() {
                return Err(IdentityTableError::BeyondHighWater(identity));
            }
            if let Some(first) = entries.insert(identity.ordinal, declaration) {
                return Err(IdentityTableError::Duplicate {
                    first: first.identity,
                    second: identity,
                });
            }
        }
        let table = Self {
            namespace: allocation.namespace(),
            entries,
        };
        for declaration in table.entries.values() {
            if let EntityOwner::Entity(owner) = declaration.owner {
                table.find(owner)?;
            }
        }
        table.validate_acyclic()?;
        Ok(table)
    }

    pub const fn namespace(&self) -> ProjectNamespace {
        self.namespace
    }

    /// Resolve by both ordinal and declared kind, never by ordinal alone.
    pub fn require<I: PersistentId>(&self, id: I) -> Result<(), IdentityTableError> {
        self.find(EntityIdentity::of(id)).map(|_| ())
    }

    pub(crate) fn require_erased(
        &self,
        identity: EntityIdentity,
        owner: Option<EntityOwner>,
    ) -> Result<(), IdentityTableError> {
        let actual = self.find(identity)?.owner;
        if let Some(expected) = owner
            && actual != expected
        {
            return Err(IdentityTableError::OwnerMismatch {
                entity: identity,
                expected,
                actual,
            });
        }
        Ok(())
    }

    pub(crate) fn owner_of(
        &self,
        identity: EntityIdentity,
    ) -> Result<EntityOwner, IdentityTableError> {
        self.find(identity).map(|declaration| declaration.owner)
    }

    /// Validate a schema-specific exact owner after its owner-kind checks.
    pub fn require_owner<I: PersistentId>(
        &self,
        id: I,
        expected: EntityOwner,
    ) -> Result<(), IdentityTableError> {
        let identity = EntityIdentity::of(id);
        let actual = self.find(identity)?.owner;
        if actual != expected {
            return Err(IdentityTableError::OwnerMismatch {
                entity: identity,
                expected,
                actual,
            });
        }
        Ok(())
    }

    fn find(&self, identity: EntityIdentity) -> Result<&EntityDeclaration, IdentityTableError> {
        let declaration = self
            .entries
            .get(&identity.ordinal)
            .ok_or(IdentityTableError::Missing(identity))?;
        if declaration.identity.kind != identity.kind {
            return Err(IdentityTableError::KindMismatch {
                expected: identity,
                actual: declaration.identity,
            });
        }
        Ok(declaration)
    }

    fn validate_acyclic(&self) -> Result<(), IdentityTableError> {
        let mut completed = BTreeSet::new();
        for start in self.entries.values() {
            let mut path = BTreeSet::new();
            let mut current = start.identity;
            while !completed.contains(&current) {
                if !path.insert(current) {
                    return Err(IdentityTableError::OwnershipCycle(current));
                }
                match self.find(current)?.owner {
                    EntityOwner::Document => break,
                    EntityOwner::Entity(owner) => current = owner,
                }
            }
            completed.extend(path);
        }
        Ok(())
    }
}
