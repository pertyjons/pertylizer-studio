//! A compiled program that owns its reservation.
use super::*;

/// Non-cloneable cold compiler owner. It is not an adoption or PCM certificate.
#[repr(transparent)]
#[must_use]
pub struct ManagedNativeProgram(pub(super) RetainedRuntimeProgram<NativeCompilePayload>);

impl ManagedNativeProgram {
    pub fn compile(
        storage: &RuntimeStorage,
        snapshot: &ProjectSnapshot,
        requests: &[PlacementSourceRequest],
        host: HostProfile,
        limits: NativeLimits,
        policy: MixPolicy,
    ) -> StorageResult<Self> {
        Self::compile_with_ownership(
            storage,
            snapshot,
            requests,
            host,
            limits,
            policy,
            VoiceOwnership::Exclusive,
        )
    }
    pub(in super::super) fn compile_with_ownership(
        storage: &RuntimeStorage,
        snapshot: &ProjectSnapshot,
        requests: &[PlacementSourceRequest],
        host: HostProfile,
        limits: NativeLimits,
        policy: MixPolicy,
        ownership: VoiceOwnership,
    ) -> StorageResult<Self> {
        Ok(NativeCompilerGrant::reserve(
            storage, snapshot, requests, host, limits, policy, ownership,
        )?
        .compile())
    }
    pub fn charged_bytes(&self) -> RuntimeBytes {
        self.0.charged_bytes()
    }
    pub fn outcome(&self) -> &Result<NativeProgram> {
        &self.0.payload().outcome
    }
    pub fn capture(&self) -> &ProjectSnapshot {
        &self.0.payload().capture
    }
    pub fn requests(&self) -> &[PlacementSourceRequest] {
        &self.0.payload().requests
    }
    pub fn plan_view_backing_bound(&self) -> RuntimeBytes {
        self.0.payload().quote.plan_view
    }
    #[cfg(test)]
    pub(in super::super) fn reserve_native(
        &self,
        bytes: RuntimeBytes,
    ) -> std::result::Result<RuntimeMemoryReservation, RuntimeStorageError> {
        self.0.reserve_native(bytes)
    }
    #[cfg(test)]
    pub(in super::super) fn check_activation_slot(
        &self,
    ) -> std::result::Result<(), RuntimeStorageError> {
        self.0.check_activation_slot()
    }
    #[cfg(test)]
    pub(in super::super) fn promote_live(
        &mut self,
    ) -> std::result::Result<(), RuntimeStorageError> {
        self.0.promote_live()
    }
    #[cfg(all(test, feature = "mixed-source-rehearsal"))]
    pub(in super::super) fn matches_runtime(
        &self,
        token: &ActivationToken,
        current: &RuntimeObservation,
    ) -> bool {
        self.0.payload().seal.as_ref().is_some_and(|seal| {
            &seal.owner == current.owner_identity()
                && seal.session == current.session()
                && seal.session == token.session()
                && seal.sequence == token.sequence()
                && self.capture().revision() == token.revision()
                && self.outcome().is_ok()
        })
    }
    #[cfg(all(test, feature = "mixed-source-rehearsal"))]
    pub(in super::super) fn matches_prepared(
        input: &RuntimePreparedInput<'_, Self>,
        current: &RuntimeObservation,
    ) -> bool {
        let program = input.program();
        program.0.payload().seal.as_ref().is_some_and(|seal| {
            &seal.owner == current.owner_identity()
                && seal.session == current.session()
                && seal.sequence == input.sequence()
                && program.capture().revision() == input.revision()
                && program.outcome().is_ok()
        })
    }
    #[cfg(all(test, feature = "mixed-source-rehearsal"))]
    pub(in super::super) fn matches_confirmation(&self, notice: &ConfirmedActivation) -> bool {
        self.0.payload().seal.as_ref().is_some_and(|seal| {
            &seal.owner == notice.owner_identity()
                && seal.session == notice.session()
                && seal.sequence == notice.sequence()
                && self.capture().revision() == notice.revision()
                && self.outcome().is_ok()
        })
    }
}
