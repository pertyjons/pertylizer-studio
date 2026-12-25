//! Complete compiler product reservation. Native preparation needs its own
//! additional grant from this same ledger before taking an activation request.
mod grant;
mod managed;
mod quote;
use super::*;
#[cfg(all(test, feature = "mixed-source-rehearsal"))]
use grant::NativeCompilationSeal;
use grant::NativeCompilePayload;
pub(super) use grant::NativeCompilerGrant;
pub use managed::ManagedNativeProgram;
#[cfg(all(test, feature = "mixed-source-rehearsal"))]
use perty_project::authoring::compilation::{
    ActivationToken, CompilationSequence, CompilationTicket, ConfirmedActivation,
    RuntimeCompilationInput, RuntimeObservation, RuntimeOwnerIdentity, RuntimePreparedInput,
    RuntimeSessionId,
};
#[cfg(test)]
use perty_project::authoring::compilation::{
    RuntimeDiagnosticBuffer, RuntimeDiagnosticCode, RuntimeDiagnostics,
};
use perty_project::authoring::recording::{
    ProgramStorageReservation, RetainedRuntimeProgram, RuntimeBytes, RuntimeStorage,
    RuntimeStorageError,
};
#[cfg(test)]
use quote::plan_header;
use quote::price;
pub use quote::{NativeProgramStorageQuote, ProgramStorageError};

#[cfg(test)]
use perty_project::authoring::recording::RuntimeMemoryReservation;

fn add(a: RuntimeBytes, b: RuntimeBytes) -> StorageResult<RuntimeBytes> {
    a.as_u64()
        .checked_add(b.as_u64())
        .map(RuntimeBytes::new)
        .ok_or_else(|| source_storage::SourceStorageError::Layout("managed program sum").into())
}
fn bytes<T>(count: SourceStorageEntries, name: &'static str) -> StorageResult<RuntimeBytes> {
    let layout = std::alloc::Layout::array::<T>(count.get())
        .map_err(|_| source_storage::SourceStorageError::Layout(name))?;
    u64::try_from(layout.size())
        .map(RuntimeBytes::new)
        .map_err(|_| source_storage::SourceStorageError::Layout(name).into())
}
type StorageResult<T> = std::result::Result<T, ProgramStorageError>;

#[cfg(test)]
#[path = "../../../project/tests/support/owned_patch_program_storage_tests.rs"]
mod tests;
