//! Reserves storage and compiles inside it.
use super::*;

// The payload, including failures and all pins, drops before its entitlement.
pub(super) struct NativeCompilePayload {
    pub(super) outcome: Result<NativeProgram>,
    pub(super) capture: ProjectSnapshot,
    pub(super) requests: Vec<PlacementSourceRequest>,
    pub(super) quote: NativeProgramStorageQuote,
    #[cfg(all(test, feature = "mixed-source-rehearsal"))]
    pub(super) seal: Option<NativeCompilationSeal>,
}

#[cfg(all(test, feature = "mixed-source-rehearsal"))]
pub(super) struct NativeCompilationSeal {
    pub(super) owner: RuntimeOwnerIdentity,
    pub(super) session: RuntimeSessionId,
    pub(super) sequence: CompilationSequence,
}

#[derive(Clone, Copy)]
pub(super) struct CompilerConfiguration {
    host: HostProfile,
    limits: NativeLimits,
    policy: MixPolicy,
    ownership: VoiceOwnership,
}

/// Cold input captured under the pending grant before a coordinator ticket.
/// Every owned field is destroyed before the last field returns its credit.
#[must_use]
pub(in super::super) struct NativeCompilerGrant {
    pub(super) capture: ProjectSnapshot,
    pub(super) requests: Vec<PlacementSourceRequest>,
    pub(super) failure: Option<Fault>,
    pub(super) configuration: CompilerConfiguration,
    pub(super) quote: NativeProgramStorageQuote,
    #[cfg(all(test, feature = "mixed-source-rehearsal"))]
    pub(super) seal: Option<NativeCompilationSeal>,
    pub(super) reservation: ProgramStorageReservation<NativeCompilePayload>,
}

impl NativeCompilerGrant {
    pub(in super::super) fn reserve(
        storage: &RuntimeStorage,
        snapshot: &ProjectSnapshot,
        requests: &[PlacementSourceRequest],
        host: HostProfile,
        limits: NativeLimits,
        policy: MixPolicy,
        ownership: VoiceOwnership,
    ) -> StorageResult<Self> {
        if sampler_core_bridge::preparation_profile(host)? != limits.pcm_profile {
            return Err(sampler_core_bridge::BridgeError::Unsupported(
                "compiler PCM profile mismatch",
            )
            .into());
        }
        let priced = price(snapshot, requests, limits, policy, ownership)?;
        let reservation = storage.reserve_program(priced.quote.construction)?;
        // This is the first owned input copy. A failed copy is still a bounded
        // compiler result, retained through the eventual managed result's Drop.
        let mut selected = Vec::new();
        let copied = (|| {
            selected = source_storage::reserve(
                SourceStorageEntries::new(requests.len()),
                "managed requests",
            )?;
            for request in requests {
                source_storage::push(&mut selected, *request, "managed requests")?;
            }
            Ok(())
        })();
        Ok(Self {
            capture: snapshot.clone(),
            requests: selected,
            failure: copied.err().or(priced.refused),
            configuration: CompilerConfiguration {
                host,
                limits,
                policy,
                ownership,
            },
            quote: priced.quote,
            #[cfg(all(test, feature = "mixed-source-rehearsal"))]
            seal: None,
            reservation,
        })
    }
    #[cfg(all(test, feature = "mixed-source-rehearsal"))]
    pub(in super::super) fn reserve_runtime(
        storage: &RuntimeStorage,
        input: RuntimeCompilationInput<'_>,
        requests: &[PlacementSourceRequest],
        host: HostProfile,
        limits: NativeLimits,
        policy: MixPolicy,
        ownership: VoiceOwnership,
    ) -> StorageResult<Self> {
        let mut grant = Self::reserve(
            storage,
            input.snapshot(),
            requests,
            host,
            limits,
            policy,
            ownership,
        )?;
        // Both inline seal headers are already included in the real grant and
        // retained-payload layouts. Charge its shared identity body before clone.
        grant
            .reservation
            .reserve_more_heap(RuntimeOwnerIdentity::backing_bytes()?)?;
        grant.seal = Some(NativeCompilationSeal {
            owner: input.owner_identity(),
            session: input.session(),
            sequence: input.sequence(),
        });
        Ok(grant)
    }
    #[cfg(all(test, feature = "mixed-source-rehearsal"))]
    pub(in super::super) fn reserve_wrapper(
        &mut self,
        bytes: RuntimeBytes,
    ) -> std::result::Result<(), RuntimeStorageError> {
        self.reservation.reserve_more_heap(bytes)
    }
    fn run(&mut self) -> Result<NativeProgram> {
        // Keep the grant intact across every fallible compiler call. In
        // particular, do not destructure it into locals with reversed Drop order.
        if let Some(failure) = self.failure.take() {
            Err(failure)
        } else {
            let config = self.configuration;
            let program = sources::compile(
                &self.capture,
                &self.requests,
                config.host,
                config.limits,
                config.policy,
                config.ownership,
            )?;
            // The original Pending grant remains alive through inspection and
            // through dropping any underpriced artifact. Never acquire late credit.
            self.quote.check_views(&program)?;
            Ok(program)
        }
    }
    pub(super) fn retain(self, outcome: Result<NativeProgram>) -> ManagedNativeProgram {
        let payload = NativeCompilePayload {
            outcome,
            capture: self.capture,
            requests: self.requests,
            quote: self.quote,
            #[cfg(all(test, feature = "mixed-source-rehearsal"))]
            seal: self.seal,
        };
        ManagedNativeProgram(self.reservation.retain(payload))
    }
    pub(in super::super) fn compile(mut self) -> ManagedNativeProgram {
        let outcome = self.run();
        self.retain(outcome)
    }
    /// The selected managed host reserves diagnostics before taking its ticket.
    /// An actual Fault is formatted while the original compiler grant still
    /// owns it; failed compilation never becomes a prepared program payload.
    #[cfg(test)]
    pub(in super::super) fn compile_runtime(
        mut self,
        diagnostics: RuntimeDiagnosticBuffer,
    ) -> std::result::Result<ManagedNativeProgram, RuntimeDiagnostics> {
        match self.run() {
            Ok(program) => {
                drop(diagnostics);
                Ok(self.retain(Ok(program)))
            }
            Err(failure) => {
                let diagnostics =
                    diagnostics.finish(RuntimeDiagnosticCode::CompilationFailed, &failure);
                drop(failure);
                // All captured/request/input owners precede the reservation in
                // self, so the Pending credit is returned only after cold Drop.
                drop(self);
                Err(diagnostics)
            }
        }
    }
    #[cfg(all(test, feature = "mixed-source-rehearsal"))]
    pub(in super::super) fn compile_checked(
        self,
        ticket: &CompilationTicket,
        diagnostics: RuntimeDiagnosticBuffer,
    ) -> std::result::Result<ManagedNativeProgram, RuntimeDiagnostics> {
        let valid = self.seal.as_ref().is_some_and(|seal| {
            ticket.is_owned_by(&seal.owner)
                && seal.session == ticket.session()
                && seal.sequence == ticket.sequence()
                && self.capture.revision() == ticket.snapshot().revision()
        });
        if !valid {
            let diagnostics = diagnostics.finish(
                RuntimeDiagnosticCode::AdmissionRefused,
                &"Native compiler grant does not match the actual compilation ticket",
            );
            drop(self);
            return Err(diagnostics);
        }
        self.compile_runtime(diagnostics)
    }
}
