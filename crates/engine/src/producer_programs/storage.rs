//! Producer-only preparation and runtime backing; source owners are separate.
use super::*;
use crate::{
    compile::storage::{PreparationEntries, PreparationStorageError},
    quantities::PreparedBytes,
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ProducerStorageQuote {
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl ProducerStorageQuote {
    pub fn for_declarations(
        d: &PlanDeclarations,
        scheduled: PreparationEntries,
    ) -> Result<Self, PreparationStorageError> {
        if d.runtime_parameters.is_empty() && d.internal_producers.is_empty() {
            return Ok(Self {
                construction: PreparedBytes::NONE,
                retained: PreparedBytes::NONE,
            });
        }
        let a = d.runtime_parameters.len();
        let i = d.internal_producers.len();
        let mut retained = STORAGE.add(
            STORAGE.bytes::<ParameterProgram>(a)?,
            STORAGE.bytes::<InternalProgram>(i)?,
        )?;
        let mut scratch = STORAGE.add(
            STORAGE.bytes::<&RuntimeParameterProgram>(a)?,
            STORAGE.bytes::<&InternalProducerDeclaration>(i)?,
        )?;
        scratch = STORAGE.add(scratch, STORAGE.bytes::<NodeSlot>(scheduled.get())?)?;
        scratch = STORAGE.add(
            scratch,
            STORAGE.bytes::<(crate::plan::BufferSlot, NodeSlot)>(scheduled.get())?,
        )?;
        let entries = d
            .runtime_parameters
            .iter()
            .try_fold(0_usize, |n, p| n.checked_add(p.entries().len()))
            .ok_or(PreparationStorageError::Layout {
                stage: PreparationStage::Finalization,
            })?;
        scratch = STORAGE.add(scratch, STORAGE.bytes::<ParameterSlot>(entries)?)?;
        for p in &d.runtime_parameters {
            let e = p.entries().len();
            for term in [
                STORAGE.bytes::<crate::ir::RuntimeParameterEntry>(e)?,
                STORAGE.bytes::<ParameterSlot>(e)?,
                STORAGE.bytes::<usize>(e)?,
            ] {
                retained = STORAGE.add(retained, term)?;
            }
            // Sum rather than max: conservative even across nested target handoffs.
            scratch = STORAGE.add(scratch, STORAGE.bytes::<usize>(e)?)?;
        }
        Ok(Self {
            construction: STORAGE.add(retained, scratch)?,
            retained,
        })
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ProducerRuntimeStorageQuote {
    pub(super) authored: PreparationEntries,
    pub(super) events: PreparationEntries,
    backing: PreparedBytes,
}
impl ProducerRuntimeStorageQuote {
    pub fn for_counts(
        authored: PreparationEntries,
        bound: EventCount,
    ) -> Result<Self, PreparationStorageError> {
        let events = PreparationEntries::new(usize::try_from(bound.get()).map_err(|_| {
            PreparationStorageError::Layout {
                stage: PreparationStage::ProducerRuntime,
            }
        })?);
        let backing = RUNTIME_STORAGE.add(
            RUNTIME_STORAGE.bytes::<EventCount>(authored.get())?,
            RUNTIME_STORAGE.bytes::<Option<InternalEvent>>(events.get())?,
        )?;
        Ok(Self {
            authored,
            events,
            backing,
        })
    }
    pub const fn backing_bound(self) -> PreparedBytes {
        self.backing
    }
}
impl ProducerPrograms {
    pub(crate) fn storage_backing_bytes(&self) -> Result<PreparedBytes, PreparationStorageError> {
        let mut bytes = STORAGE.add(
            STORAGE.bytes::<ParameterProgram>(self.authored.len())?,
            STORAGE.bytes::<InternalProgram>(self.internal.len())?,
        )?;
        for p in &self.authored {
            for term in [
                STORAGE.bytes::<crate::ir::RuntimeParameterEntry>(p.declaration.entries().len())?,
                STORAGE.bytes::<ParameterSlot>(p.slots.len())?,
                STORAGE.bytes::<usize>(p.targets.len())?,
            ] {
                bytes = STORAGE.add(bytes, term)?;
            }
        }
        Ok(bytes)
    }
}
impl ProducerRuntime {
    pub(crate) fn storage_backing_bytes(&self) -> Result<PreparedBytes, PreparationStorageError> {
        RUNTIME_STORAGE.add(
            RUNTIME_STORAGE.bytes::<EventCount>(self.authored_counts.len())?,
            RUNTIME_STORAGE.bytes::<Option<InternalEvent>>(self.arena.len())?,
        )
    }
}
