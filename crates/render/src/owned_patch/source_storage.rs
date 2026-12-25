//! Native source pipeline and assembly backing; graph/Core/host owners are separate.
#[cfg(test)]
#[path = "../../../project/tests/support/owned_patch_source_quote_original.rs"]
mod pipeline_parent;

use super::*;
use perty_engine::{
    compile::storage::PreparationEntries,
    identity::{IdentityGroupStorageQuote, IdentityProducerCount, IdentityStorageError},
    schedule::{ScheduleStorageError, exact::notes::ProjectedNoteStorageQuote},
    tempo::{
        MusicalTick, TempoChange, TempoMapStorageQuote, TempoStorageError,
        projection::{
            IntervalProjectionInput, IntervalProjectionStorageQuote, ProjectionInputCount,
        },
    },
};
use perty_project::authoring::recording::RuntimeBytes;
use std::{alloc::Layout, collections::TryReserveError};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SourceStorageEntries(usize);
impl SourceStorageEntries {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Error)]
pub enum SourceStorageError {
    #[error(transparent)]
    Placement(#[from] perty_project::placement_source::PlacementSourceStorageError),
    #[error("native source backing layout overflows for {0}")]
    Layout(&'static str),
    #[error("native source allocation refused for {name}: {source}")]
    Allocation {
        name: &'static str,
        source: TryReserveError,
    },
    #[error("native source {name} requested {requested:?} entries, got {granted:?}")]
    Granted {
        name: &'static str,
        requested: SourceStorageEntries,
        granted: SourceStorageEntries,
    },
    #[error("native source {name} exceeds {limit:?} entries")]
    Capacity {
        name: &'static str,
        limit: SourceStorageEntries,
    },
    #[error("compiled producer metadata differs from the native pre-plan shape")]
    ProducerMetadata,
    #[error(transparent)]
    Tempo(#[from] TempoStorageError),
    #[error(transparent)]
    Notes(#[from] ScheduleStorageError),
    #[error(transparent)]
    Identity(#[from] IdentityStorageError),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SourceAssemblyStorageQuote {
    contexts: SourceStorageEntries,
    inputs: SourceStorageEntries,
    dispositions: SourceStorageEntries,
    changes: SourceStorageEntries,
    own: RuntimeBytes,
    construction: RuntimeBytes,
    retained: RuntimeBytes,
    shape: ProducerShape,
    stealing: StealingPolicy,
    automation: automation::AutomationStorageQuote,
}
impl SourceAssemblyStorageQuote {
    pub(super) fn for_binding(
        snapshot: &ProjectSnapshot,
        binding: &Binding<'_>,
        requests: &[PlacementSourceRequest],
        limits: &NativeLimits,
        timing: TimingSiteStorageQuote,
        ownership: VoiceOwnership,
    ) -> Result<Self> {
        #[cfg(test)]
        if pipeline_reference::active() {
            return Self::for_binding_parent(
                snapshot, binding, requests, limits, timing, ownership,
            );
        }
        let data = snapshot.document().data();
        let shape = ownership.producer_shape(VoiceCount::measured(
            binding.instance.performance.max_voices.as_u32(),
        ));
        let dispositions = 1usize
            .checked_add(1)
            .and_then(|n| {
                n.checked_add(usize::from(
                    stealing_disposition(binding.instance).is_some(),
                ))
            })
            .and_then(|n| n.checked_add(binding.instance.channel.inserts.nodes.len()))
            .and_then(|n| n.checked_add(data.master.effects.nodes.len()))
            .and_then(|n| n.checked_add(binding.instance.patch.graph.nodes.len()))
            .and_then(|n| n.checked_add(requests.len()))
            .and_then(|n| n.checked_add(1))
            .and_then(|n| n.checked_add(timing.global_entries().get()))
            .ok_or(SourceStorageError::Layout("dispositions"))?;
        Self::for_shape(
            snapshot,
            requests,
            limits,
            timing,
            (shape, stealing_policy(binding.instance, ownership)?),
            SourceStorageEntries::new(dispositions),
        )
    }
    pub(super) fn for_project(
        snapshot: &ProjectSnapshot,
        requests: &[PlacementSourceRequest],
        limits: &NativeLimits,
        timing: TimingSiteStorageQuote,
        graph: project_graph::ProjectGraphQuote,
    ) -> Result<Self> {
        let dispositions = graph
            .dispositions
            .get()
            .checked_add(requests.len())
            .and_then(|n| n.checked_add(1))
            .and_then(|n| n.checked_add(timing.global_entries().get()))
            .ok_or(SourceStorageError::Layout("project source dispositions"))?;
        let shape = VoiceOwnership::Exclusive.producer_shape(graph.voices);
        let mut quote = Self::for_shape(
            snapshot,
            requests,
            limits,
            timing,
            (shape, graph.stealing),
            SourceStorageEntries::new(dispositions),
        )?;
        if graph.groups.get() != 0 {
            // Producer-only projected pricing excludes the fresh policy used by
            // exact admission. A playable IR node creates at most one target;
            // instrument count alone would miss additional playable islands.
            let policy = IdentityGroupStorageQuote::for_shape(
                PreparationEntries::new(graph.shape.nodes.get()),
                PreparationEntries::new(graph.groups.get()),
                IdentityProducerCount::new(shape.ranges().len()),
            )
            .map_err(SourceStorageError::from)?;
            // Exact admission drops its fresh table before returning the event
            // stream, so neither policy arrays nor scratch survive in sources.
            quote.construction = add(
                quote.construction,
                RuntimeBytes::new(policy.construction_backing_bound().get()),
            )?;
        }
        Ok(quote)
    }
    fn for_shape(
        snapshot: &ProjectSnapshot,
        requests: &[PlacementSourceRequest],
        limits: &NativeLimits,
        timing: TimingSiteStorageQuote,
        (shape, stealing): (ProducerShape, StealingPolicy),
        dispositions: SourceStorageEntries,
    ) -> Result<Self> {
        let data = snapshot.document().data();
        let contexts = SourceStorageEntries::new(requests.len());
        let inputs = SourceStorageEntries::new(limits.source.material.get());
        let changes = SourceStorageEntries::new(data.transport.tempo_changes.len());
        let own = add(
            add(
                bytes::<PlacementSourceContext>(contexts, "contexts")?,
                bytes::<IntervalProjectionInput<NativeIntent>>(inputs, "inputs")?,
            )?,
            add(
                bytes::<Disposition>(dispositions, "dispositions")?,
                bytes::<TempoChange>(changes, "tempo changes")?,
            )?,
        )?;
        let map = TempoMapStorageQuote::for_change_ticks(
            data.transport
                .tempo_changes
                .iter()
                .map(|c| MusicalTick::new(c.at.as_u64())),
        )
        .map_err(SourceStorageError::from)?;
        let downstream =
            ProjectionInputCount::new(inputs.get().min(limits.projection.inputs.get()));
        let projection = IntervalProjectionStorageQuote::for_capacity::<NativeIntent>(downstream)
            .map_err(SourceStorageError::from)?;
        let automation =
            automation::AutomationStorageQuote::for_snapshot(snapshot, requests, limits)?;
        let notes =
            ProjectedNoteStorageQuote::for_capacity_with_producers_and_controls::<NativeIntent>(
                downstream,
                automation.max_events().get(),
                shape.ranges(),
                shape.compiled(),
                stealing,
            )
            .map_err(SourceStorageError::from)?;
        let mut construction = own;
        for backing in [
            map.construction_backing_bound().get(),
            timing.backing_bytes()?.as_u64(),
            projection.construction_backing_bound().get(),
            notes.construction_backing_bound().get(),
            automation.construction_bytes().as_u64(),
        ] {
            construction = add(construction, RuntimeBytes::new(backing))?;
        }
        let mut retained = add(
            bytes::<PlacementSourceContext>(contexts, "contexts")?,
            bytes::<Disposition>(dispositions, "dispositions")?,
        )?;
        for backing in [
            map.retained_backing_bound().get(),
            projection.retained_backing_bound().get(),
            notes.retained_additional_backing_bound().get(),
        ] {
            retained = add(retained, RuntimeBytes::new(backing))?;
        }
        for request in requests {
            let quote = perty_project::placement_source::PlacementSourceStorageQuote::for_request(
                snapshot,
                *request,
                limits.source,
                limits.clock,
            )
            .map_err(SourceStorageError::from)?;
            construction = add(
                construction,
                RuntimeBytes::new(quote.construction_backing_bound().as_u64()),
            )?;
            retained = add(
                retained,
                RuntimeBytes::new(quote.retained_backing_bound().as_u64()),
            )?;
        }
        Ok(Self {
            contexts,
            inputs,
            dispositions,
            changes,
            own,
            construction,
            retained,
            shape,
            stealing,
            automation,
        })
    }
    pub(super) const fn automation(self) -> automation::AutomationStorageQuote {
        self.automation
    }
    pub const fn context_entries(self) -> SourceStorageEntries {
        self.contexts
    }
    pub const fn input_entries(self) -> SourceStorageEntries {
        self.inputs
    }
    pub const fn disposition_entries(self) -> SourceStorageEntries {
        self.dispositions
    }
    pub const fn tempo_change_entries(self) -> SourceStorageEntries {
        self.changes
    }
    pub const fn own_array_backing_bound(self) -> RuntimeBytes {
        self.own
    }
    pub const fn construction_backing_bound(self) -> RuntimeBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> RuntimeBytes {
        self.retained
    }
    pub(super) fn validate_plan(self, plan: &CompiledPlan) -> Result<()> {
        if plan.note_producer_ranges() != self.shape.ranges()
            || plan.compiled_note_producer() != Some(perty_engine::identity::ProducerId::new(0))
            || plan.stealing() != self.stealing
        {
            return Err(SourceStorageError::ProducerMetadata.into());
        }
        Ok(())
    }
}
#[cfg(test)]
pub(super) mod pipeline_reference {
    use std::cell::Cell;
    thread_local! { static PARENT: Cell<bool> = const { Cell::new(false) }; }
    pub(super) fn active() -> bool {
        PARENT.with(Cell::get)
    }
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            PARENT.with(|p| p.set(self.0));
        }
    }
    pub(in super::super) fn with_parent<T>(body: impl FnOnce() -> T) -> T {
        let reset = Reset(PARENT.with(|p| p.replace(true)));
        let out = body();
        drop(reset);
        out
    }
}
pub(super) fn bytes<T>(count: SourceStorageEntries, name: &'static str) -> Result<RuntimeBytes> {
    let layout = Layout::array::<T>(count.get()).map_err(|_| SourceStorageError::Layout(name))?;
    Ok(RuntimeBytes::new(
        u64::try_from(layout.size()).map_err(|_| SourceStorageError::Layout(name))?,
    ))
}
pub(super) fn add(a: RuntimeBytes, b: RuntimeBytes) -> Result<RuntimeBytes> {
    a.as_u64()
        .checked_add(b.as_u64())
        .map(RuntimeBytes::new)
        .ok_or_else(|| SourceStorageError::Layout("combined bytes").into())
}
pub(super) fn reserve<T>(count: SourceStorageEntries, name: &'static str) -> Result<Vec<T>> {
    reserve_with(count, name, |out, n| out.try_reserve_exact(n))
}
fn reserve_with<T>(
    count: SourceStorageEntries,
    name: &'static str,
    allocate: impl FnOnce(&mut Vec<T>, usize) -> std::result::Result<(), TryReserveError>,
) -> Result<Vec<T>> {
    let _layout = bytes::<T>(count, name)?;
    #[cfg(test)]
    if count.get() > 0 && faults::refuse() {
        return Err(SourceStorageError::Allocation {
            name,
            source: faults::allocation_error(),
        }
        .into());
    }
    let mut out = Vec::new();
    allocate(&mut out, count.get())
        .map_err(|source| SourceStorageError::Allocation { name, source })?;
    if !out.is_empty() || out.capacity() != count.get() {
        return Err(SourceStorageError::Granted {
            name,
            requested: count,
            granted: SourceStorageEntries::new(out.capacity()),
        }
        .into());
    }
    Ok(out)
}
pub(super) fn push<T>(out: &mut Vec<T>, value: T, name: &'static str) -> Result<()> {
    if out.len() == out.capacity() {
        return Err(SourceStorageError::Capacity {
            name,
            limit: SourceStorageEntries::new(out.capacity()),
        }
        .into());
    }
    out.push(value);
    Ok(())
}
#[cfg(test)]
pub(super) mod faults {
    use std::cell::Cell;
    thread_local! {static LEFT:Cell<Option<usize>>=const{Cell::new(None)};}
    struct Reset(Option<usize>);
    impl Drop for Reset {
        fn drop(&mut self) {
            LEFT.with(|v| v.set(self.0));
        }
    }
    pub(super) fn refuse() -> bool {
        LEFT.with(|v| match v.get() {
            None => false,
            Some(0) => true,
            Some(n) => {
                v.set(Some(n - 1));
                false
            }
        })
    }
    pub(super) fn allocation_error() -> std::collections::TryReserveError {
        Vec::<u8>::new().try_reserve_exact(usize::MAX).unwrap_err()
    }
    pub(in super::super) fn after<T>(n: usize, body: impl FnOnce() -> T) -> T {
        let reset = Reset(LEFT.with(|v| v.replace(Some(n))));
        let out = body();
        drop(reset);
        out
    }
}
#[cfg(test)]
#[path = "../../../project/tests/support/owned_patch_source_storage_tests.rs"]
pub(super) mod tests;
