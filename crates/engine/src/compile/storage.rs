//! Checked cold preparation backing, shared by latency and arena passes.
pub use super::compilation_storage::{
    CompilationStorageError, CompilationStorageQuote, NativeCompilationStorageQuote,
    NativeCompilationStorageShape, NativeSamplerStorageShape,
};
pub use super::input_work::{InputWorkShape, InputWorkStorageQuote};
pub use super::lookup::{LoweringLookupShape, LoweringLookupStorageQuote};
pub use super::lowering_schedule::{LoweringScheduleShape, LoweringScheduleStorageQuote};
pub use super::lowering_tables::{
    BindingTableShape, LoweringTableShape, LoweringTableStorageQuote,
};
pub use super::modulation_work::{ModulationWorkShape, ModulationWorkStorageQuote};
pub use super::note_binding::{NoteBindingShape, NoteBindingStorageQuote};
pub use super::post_lowering::PostLoweringStorageQuote;
pub use super::routing::{RoutingShape, RoutingStorageQuote};
pub use super::sample_selection::SampleSelectionStorageQuote;
pub use super::warning_storage::CompilerWarningStorageQuote;
pub use crate::arena::storage::ArenaStorageQuote;
pub use crate::plan::step_storage::NodeStepStorageQuote;
pub use crate::producer_programs::storage::{ProducerRuntimeStorageQuote, ProducerStorageQuote};
use crate::quantities::PreparedBytes;
use std::alloc::Layout;
use thiserror::Error;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreparationStage {
    Compilation,
    Latency,
    Arena,
    Report,
    Finalization,
    ProducerRuntime,
    Lowering,
    LoweringLookup,
    SampleSelection,
    NoteBinding,
    Routing,
    LoweringTables,
    LoweringSchedule,
    LoweringModulation,
    LoweringInputs,
    Warnings,
    Renderer,
    MixedTargetBinding,
    MixedStream,
    Ingress,
    MixedOccurrence,
    MixedArm,
    PlanView,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PreparationStorageError {
    #[error("{stage:?} backing layout overflows")]
    Layout { stage: PreparationStage },
    #[error("{stage:?} backing allocation refused for {role}")]
    Allocation {
        stage: PreparationStage,
        role: &'static str,
    },
    #[error("{stage:?} backing capacity violated for {role}")]
    Capacity {
        stage: PreparationStage,
        role: &'static str,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub struct PreparationEntries(usize);
impl PreparationEntries {
    pub const fn new(n: usize) -> Self {
        Self(n)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}
#[derive(Clone, Copy)]
pub(crate) struct StorageContext {
    stage: PreparationStage,
}
impl StorageContext {
    pub(crate) const fn new(stage: PreparationStage) -> Self {
        Self { stage }
    }
    pub(crate) const fn capacity(self, role: &'static str) -> PreparationStorageError {
        PreparationStorageError::Capacity {
            stage: self.stage,
            role,
        }
    }
    pub(crate) fn bytes<T>(self, n: usize) -> Result<PreparedBytes, PreparationStorageError> {
        let layout = Layout::array::<T>(n)
            .map_err(|_| PreparationStorageError::Layout { stage: self.stage })?;
        u64::try_from(layout.size())
            .map(PreparedBytes::measured)
            .map_err(|_| PreparationStorageError::Layout { stage: self.stage })
    }
    pub(crate) fn add(
        self,
        a: PreparedBytes,
        b: PreparedBytes,
    ) -> Result<PreparedBytes, PreparationStorageError> {
        a.get()
            .checked_add(b.get())
            .map(PreparedBytes::measured)
            .ok_or(PreparationStorageError::Layout { stage: self.stage })
    }
    pub(crate) fn reserve<T>(
        self,
        n: usize,
        role: &'static str,
    ) -> Result<Vec<T>, PreparationStorageError> {
        self.reserve_with(n, role, |out, n| out.try_reserve_exact(n))
    }
    pub(crate) fn reserve_with<T>(
        self,
        n: usize,
        role: &'static str,
        allocate: impl FnOnce(&mut Vec<T>, usize) -> Result<(), std::collections::TryReserveError>,
    ) -> Result<Vec<T>, PreparationStorageError> {
        let _layout = self.bytes::<T>(n)?;
        #[cfg(test)]
        if n > 0 && faults::refuse(self.stage) {
            return Err(PreparationStorageError::Allocation {
                stage: self.stage,
                role,
            });
        }
        let mut out = Vec::new();
        allocate(&mut out, n).map_err(|_| PreparationStorageError::Allocation {
            stage: self.stage,
            role,
        })?;
        if !out.is_empty() || (size_of::<T>() != 0 && out.capacity() != n) {
            return Err(self.capacity(role));
        }
        Ok(out)
    }
    pub(crate) fn push<T>(
        self,
        out: &mut Vec<T>,
        value: T,
        role: &'static str,
    ) -> Result<(), PreparationStorageError> {
        if out.len() == out.capacity() {
            return Err(self.capacity(role));
        }
        out.push(value);
        Ok(())
    }
    pub(crate) fn copy<T: Copy>(
        self,
        values: &[T],
        role: &'static str,
    ) -> Result<Vec<T>, PreparationStorageError> {
        let mut out = self.reserve(values.len(), role)?;
        for value in values {
            self.push(&mut out, *value, role)?;
        }
        Ok(out)
    }
    pub(crate) fn filled<T: Copy>(
        self,
        n: usize,
        value: T,
        role: &'static str,
    ) -> Result<Vec<T>, PreparationStorageError> {
        let mut out = self.reserve(n, role)?;
        for _ in 0..n {
            self.push(&mut out, value, role)?;
        }
        Ok(out)
    }
}
#[cfg(test)]
pub(crate) mod faults {
    use super::PreparationStage;
    use std::cell::Cell;
    thread_local! {static LEFT:Cell<Option<(PreparationStage,usize,bool)>>=const{Cell::new(None)};}
    struct Reset(Option<(PreparationStage, usize, bool)>);
    impl Drop for Reset {
        fn drop(&mut self) {
            LEFT.with(|v| v.set(self.0));
        }
    }
    pub(super) fn refuse(stage: PreparationStage) -> bool {
        LEFT.with(|v| match v.get() {
            Some((wanted, n, once)) if wanted == stage => {
                if n == 0 {
                    if once {
                        v.set(None);
                    }
                    true
                } else {
                    v.set(Some((stage, n - 1, once)));
                    false
                }
            }
            _ => false,
        })
    }
    pub(crate) fn after<T>(stage: PreparationStage, n: usize, body: impl FnOnce() -> T) -> T {
        run(stage, n, false, body)
    }
    pub(crate) fn once_after<T>(stage: PreparationStage, n: usize, body: impl FnOnce() -> T) -> T {
        run(stage, n, true, body)
    }
    fn run<T>(stage: PreparationStage, n: usize, once: bool, body: impl FnOnce() -> T) -> T {
        let reset = Reset(LEFT.with(|v| v.replace(Some((stage, n, once)))));
        let out = body();
        drop(reset);
        out
    }
}
