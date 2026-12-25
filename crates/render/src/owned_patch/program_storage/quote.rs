//! Prices the storage of a compiled program.
use super::*;

#[derive(Debug, Error)]
pub enum ProgramStorageError {
    #[error(transparent)]
    Snapshot(#[from] perty_project::snapshot_storage::SnapshotStorageError),
    #[error(transparent)]
    Layout(#[from] source_storage::SourceStorageError),
    #[error(transparent)]
    Sampler(#[from] sampler_core_bridge::BridgeError),
    #[error(transparent)]
    Reservation(#[from] RuntimeStorageError),
}

// Same supported-build Arc layout model as captured source storage. The inline
// CompiledPlan moves to this body; its nested arrays/PCM are already composed.
pub(super) fn plan_header() -> StorageResult<RuntimeBytes> {
    let layout = std::alloc::Layout::new::<[std::sync::atomic::AtomicUsize; 2]>()
        .extend(std::alloc::Layout::new::<CompiledPlan>())
        .map_err(|_| source_storage::SourceStorageError::Layout("shared plan header"))?
        .0
        .pad_to_align();
    u64::try_from(layout.size())
        .map(RuntimeBytes::new)
        .map_err(|_| source_storage::SourceStorageError::Layout("shared plan header").into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NativeProgramStorageQuote {
    pub(super) construction: RuntimeBytes,
    pub(super) retained: RuntimeBytes,
    pub(super) plan_view: RuntimeBytes,
    pub(super) input_view: RuntimeBytes,
}

impl NativeProgramStorageQuote {
    /// Borrowed, allocation-free price of the same exclusive compiler input.
    /// Ordinary prefix failures are still compilation results, not grant errors.
    pub fn for_input(
        snapshot: &ProjectSnapshot,
        requests: &[PlacementSourceRequest],
        limits: NativeLimits,
        policy: MixPolicy,
    ) -> StorageResult<Self> {
        Ok(price(
            snapshot,
            requests,
            limits,
            policy,
            VoiceOwnership::Exclusive,
        )?
        .quote)
    }
    pub const fn construction_backing_bound(self) -> RuntimeBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> RuntimeBytes {
        self.retained
    }
    pub(super) fn check_views(self, program: &NativeProgram) -> Result<()> {
        let required = RuntimeBytes::new(program.plan().retained_view_backing_bytes()?.get());
        if required.as_u64() > self.plan_view.as_u64() {
            return Err(Fault::PlanViewUnderquoted {
                required,
                reserved: self.plan_view,
            });
        }
        let required = RuntimeBytes::new(program.notes().stream().retained_backing_bytes()?.get());
        if required.as_u64() > self.input_view.as_u64() {
            return Err(Fault::InputViewUnderquoted {
                required,
                reserved: self.input_view,
            });
        }
        Ok(())
    }
    /// Includes the actual inline Result, metadata, reservation and wrapper.
    pub fn reservation_bytes(self) -> StorageResult<RuntimeBytes> {
        add(
            self.construction,
            bytes::<RetainedRuntimeProgram<NativeCompilePayload>>(
                SourceStorageEntries::new(1),
                "managed program header",
            )?,
        )
    }
}

pub(super) struct Priced {
    pub(super) quote: NativeProgramStorageQuote,
    pub(super) refused: Option<Fault>,
}

enum CompilerStorage {
    Single(
        SourceAssemblyStorageQuote,
        NativeGraphArrayStorageQuote,
        NativeCoreStorageQuote,
    ),
    Project(SourceAssemblyStorageQuote, project_graph::ProjectGraphQuote),
}

// Preserve the single-instrument allocation-free prefix order. The project
// branch adds borrowed aggregate pricing, never source preparation or settings
// execution. Both pricing and compilation use the same typed binding selection.
fn prefix(
    snapshot: &ProjectSnapshot,
    requests: &[PlacementSourceRequest],
    limits: &NativeLimits,
    policy: MixPolicy,
    ownership: VoiceOwnership,
) -> Result<CompilerStorage> {
    let bindings = compiler_bindings(snapshot, requests, limits)?;
    let timing = TimingSiteStorageQuote::for_requests(snapshot, requests, limits)?;
    let binding = match bindings {
        CompilerBindings::Single(binding) => binding,
        CompilerBindings::Project(input) => {
            let graph =
                project_graph::ProjectGraphQuote::for_compiler(input, limits, policy, ownership)?;
            let sources =
                SourceAssemblyStorageQuote::for_project(snapshot, requests, limits, timing, graph)?;
            return Ok(CompilerStorage::Project(sources, graph));
        }
    };
    let sources = SourceAssemblyStorageQuote::for_binding(
        snapshot, &binding, requests, limits, timing, ownership,
    )?;
    let _ = BindingTableQuote::for_binding(snapshot, &binding, limits, policy)?;
    let _ = GraphAuxiliaryStorageQuote::for_binding(snapshot, &binding)?;
    let graph = NativeGraphArrayStorageQuote::for_binding(snapshot, &binding, policy, ownership)?;
    let core = NativeCoreStorageQuote::for_binding(snapshot, &binding, graph, ownership)?;
    Ok(CompilerStorage::Single(sources, graph, core))
}

pub(super) fn price(
    snapshot: &ProjectSnapshot,
    requests: &[PlacementSourceRequest],
    limits: NativeLimits,
    policy: MixPolicy,
    ownership: VoiceOwnership,
) -> StorageResult<Priced> {
    // These copied graph records must never acquire unpriced owned descendants.
    fn copy_record<T: Copy>() {}
    copy_record::<IrNode>();
    copy_record::<IrNodeKind>();
    copy_record::<LoweredModulation>();
    let pin = RuntimeBytes::new(snapshot.retained_storage_bytes()?.as_u64());
    let request_bytes = bytes::<PlacementSourceRequest>(
        SourceStorageEntries::new(requests.len()),
        "managed requests",
    )?;
    // Two permanent pins: compiler output and management capture. The bank
    // temporarily adds a third. Per-request context pins are in the source quote.
    let retained = add(add(pin, pin)?, request_bytes)?;
    let construction = add(
        add(retained, pin)?,
        bytes::<NativeCompilerGrant>(SourceStorageEntries::new(1), "compiler grant header")?,
    )?;
    let mut quote = NativeProgramStorageQuote {
        construction,
        retained,
        plan_view: RuntimeBytes::new(0),
        input_view: RuntimeBytes::new(0),
    };
    let (sources, graph, core) = match prefix(snapshot, requests, &limits, policy, ownership) {
        Ok(CompilerStorage::Single(sources, graph, core)) => (sources, graph, core),
        Ok(CompilerStorage::Project(sources, graph)) => {
            let edges = sources
                .input_entries()
                .get()
                .min(limits.projection.inputs.get())
                .checked_mul(2)
                .ok_or(source_storage::SourceStorageError::Layout(
                    "native exact input edges",
                ))?;
            quote.input_view = bytes::<perty_engine::schedule::exact::ExactPlanEvent>(
                SourceStorageEntries::new(edges),
                "native exact input view",
            )?;
            quote.plan_view = add(
                add(
                    RuntimeBytes::new(graph.core.retained_backing_bound().get()),
                    graph.pcm,
                )?,
                plan_header()?,
            )?;
            // The legacy base already includes a temporary bank pin. The complete
            // project quote includes its own full pin too; retaining both is a
            // conservative sum, with no sharing discount or late credit.
            for term in [
                sources.construction_backing_bound(),
                graph.construction,
                plan_header()?,
                bytes::<GraphProduct<sources::InstrumentTargets>>(
                    SourceStorageEntries::new(1),
                    "project source graph header",
                )?,
            ] {
                quote.construction = add(quote.construction, term)?;
            }
            for term in [
                sources.retained_backing_bound(),
                graph.retained,
                plan_header()?,
            ] {
                quote.retained = add(quote.retained, term)?;
            }
            return Ok(Priced {
                quote,
                refused: None,
            });
        }
        Err(refused) => {
            return Ok(Priced {
                quote,
                refused: Some(refused),
            });
        }
    };
    // Binding was successfully established by the prefix. Reborrowing it does
    // not construct a resource bank or mint an identity.
    let binding = binding(snapshot, requests, &limits)
        .map_err(|_| source_storage::SourceStorageError::Layout("changed native binding"))?;
    let bank = sampler_core_bridge::SamplerProgramStorageQuote::for_nodes(
        snapshot,
        &binding.instance.patch.graph.nodes,
        limits.pcm_profile,
    )?;
    let pcm = RuntimeBytes::new(bank.pcm_backing_bound().get());
    // The projected-note builder emits at most two exact edges per input,
    // using this same min(material, projection inputs) pre-plan capacity.
    let edges = sources
        .input_entries()
        .get()
        .min(limits.projection.inputs.get())
        .checked_mul(2)
        .ok_or(source_storage::SourceStorageError::Layout(
            "native exact input edges",
        ))?;
    quote.input_view = bytes::<perty_engine::schedule::exact::ExactPlanEvent>(
        SourceStorageEntries::new(edges),
        "native exact input view",
    )?;

    quote.plan_view = add(
        add(RuntimeBytes::new(core.retained_backing_bound().get()), pcm)?,
        plan_header()?,
    )?;
    for term in [
        sources.construction_backing_bound(),
        graph.construction_backing_bound(),
        RuntimeBytes::new(core.construction_backing_bound().get()),
        RuntimeBytes::new(bank.construction_backing_bound().get()),
        plan_header()?,
        pcm,
        pcm, // IR and compiled plan handles, independently charged.
    ] {
        quote.construction = add(quote.construction, term)?;
    }
    for term in [
        sources.retained_backing_bound(),
        graph.returned_backing_bound(),
        RuntimeBytes::new(core.retained_backing_bound().get()),
        plan_header()?,
        pcm,
    ] {
        quote.retained = add(quote.retained, term)?;
    }
    Ok(Priced {
        quote,
        refused: None,
    })
}
