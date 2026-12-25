//! Checked single-record step backing; all other lowering owners are separate.
use super::*;
use crate::{
    compile::storage::{
        PreparationEntries, PreparationStage, PreparationStorageError, StorageContext,
    },
    quantities::PreparedBytes,
};
const STORAGE: StorageContext = StorageContext::new(PreparationStage::Lowering);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NodeStepStorageQuote {
    steps: PreparationEntries,
    backing: PreparedBytes,
}
impl NodeStepStorageQuote {
    pub fn for_steps(steps: PreparationEntries) -> Result<Self, PreparationStorageError> {
        Ok(Self {
            steps,
            backing: STORAGE.bytes::<StepInputs>(steps.get())?,
        })
    }
    pub const fn steps(self) -> PreparationEntries {
        self.steps
    }
    pub const fn backing_bound(self) -> PreparedBytes {
        self.backing
    }
}
pub(super) fn prepare(
    inputs: [Option<BufferSlot>; MAX_INPUTS],
) -> Result<Box<[StepInputs; 1]>, PreparationStorageError> {
    let mut records = STORAGE.reserve(1, "step input bindings")?;
    STORAGE.push(
        &mut records,
        StepInputs {
            auxiliary: [None; MAX_AUXILIARY_OUTPUTS],
            inputs,
            bindings: [InputBinding::Unpatched; MAX_INPUTS],
            order: [u8::MAX; MAX_INPUTS + 1 + MAX_AUXILIARY_OUTPUTS],
        },
        "step input bindings",
    )?;
    records
        .into_boxed_slice()
        .try_into()
        .map_err(|_| STORAGE.capacity("step input bindings"))
}
impl NodeStep {
    /// Actual single-record backing; other step and plan owners are separate.
    pub fn input_storage_bytes(&self) -> Result<PreparedBytes, PreparationStorageError> {
        let layout = std::alloc::Layout::for_value(&*self.io);
        u64::try_from(layout.size())
            .map(PreparedBytes::measured)
            .map_err(|_| PreparationStorageError::Layout {
                stage: PreparationStage::Lowering,
            })
    }
}
