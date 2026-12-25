//! In-place native plan replacement without changing source ownership.
//!
//! Two proof laws share one owning packet and one audio installation. The fixed law
//! keeps every index ([`MixedTransferControl::prepare_continuation`]). The structural
//! law keeps the stable authored native voice program while nodes, parameter rows and
//! note slots relocate ([`MixedTransferControl::prepare_structural_continuation`]).
//! Neither law reconstructs an identity table, minter, registry, hold, frontier, source
//! handle or occurrence: every prospective plan-relative slot those owners hold is
//! checked against one immutable binding and then relabelled in place.
use super::super::{MixedOfferSlot, MixedOneShotAudio, MixedStreamControl};
use super::{MixedTransferAudio, MixedTransferBinding, MixedTransferControl};
use crate::{
    diagnostics::CompileError,
    host::{
        mixed_targets::{MixedCompiledInput, MixedInstancePartition, MixedTargetAdmission},
        session::transfer::replacement::same_continuation_program,
    },
    plan::{
        CompiledPlan, ContinuationError, NoteSlot, PlanId,
        binding::{FixedPlanBindings, ProspectiveBindings},
        continuation::PlanContinuation,
        prospective_binding::{ParameterBindings, PlanBindings},
    },
    quantities::{PreparedBytes, RecordCount},
    render::PreparedRenderer,
    time::{QUANTUM_FRAMES, SampleTime},
    transport::ActivationSequence,
};
use std::sync::Arc;
use thiserror::Error;

mod hot;
#[cfg(test)]
pub(in crate::stream::mixed::transfer) mod tests;

#[derive(Debug, Error)]
pub enum MixedContinuationPrepareError {
    #[error("another plan-specific operation still owns the continuation credit")]
    Busy,
    #[error("the mixed owner is terminally faulted")]
    Faulted,
    #[error("native continuation proof refused: {0}")]
    Proof(ContinuationError),
    #[error("successor renderer preparation refused: {0}")]
    Renderer(CompileError),
    #[error("successor producer or parameter partition differs")]
    Partition,
    #[error("continuation metadata exceeds its byte allowance")]
    Bytes,
    #[error("continuation metadata exceeds its record allowance")]
    Records,
    #[error("continuation boundary must be quantum aligned")]
    Boundary,
}

impl MixedContinuationPrepareError {
    /// Whether this refusal proves the edit outside the attempted law's supported
    /// scope: a changed or unsupported plan or voice program, a changed compiled
    /// program, or an incompatible producer partition. Only these may select an
    /// explicit whole-owner reset. Busy, terminal faults, inconsistent bindings,
    /// storage, allocation, byte and record budgets, renderer preparation and a
    /// refused boundary must surface as a declined edit instead.
    #[must_use]
    pub const fn selects_reset(&self) -> bool {
        matches!(
            self,
            Self::Proof(ContinuationError::Plan | ContinuationError::Timeline) | Self::Partition
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum MixedContinuationRefusal {
    #[error("another owning plan operation is pending or uncollected")]
    Busy,
    #[error("continuation belongs to another active plan or source owner")]
    Binding,
    #[error("continuation boundary has passed")]
    BoundaryPassed,
    #[error("initial mixed compiled adoption has not completed")]
    NotAdopted,
    #[error("the mixed owner is terminally faulted")]
    Faulted,
    #[error("actual continuation geometry or prospective bindings are inconsistent")]
    Storage,
    #[error("actual prospective-owner traversal exceeds the admitted record allowance")]
    Records,
    #[error("the unpublished continuation was cancelled")]
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MixedContinuationOutcome {
    Refused(MixedContinuationRefusal),
    InstalledRendered { plan: PlanId, boundary: SampleTime },
    InstalledFaulted { plan: PlanId, boundary: SampleTime },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Ready,
    Installed,
    Finished(MixedContinuationOutcome),
}

/// The immutable relabelling a packet installs. The structural law's note map is the
/// proof's own `notes`; this owns only the parameter group map beside it.
#[derive(Debug)]
pub(in crate::stream::mixed) enum MixedContinuationBindings {
    Fixed(FixedPlanBindings),
    Structural(ParameterBindings),
}

/// Complete control-side metadata of one plan: the successor while a continuation is
/// pending, prepared and charged before publication so collection and abandoned-packet
/// recovery only exchange owners. Afterwards it holds the displaced or unused copy
/// until a cold release.
#[derive(Debug)]
pub(in crate::stream::mixed) struct MixedContinuationMetadata {
    plan: Arc<CompiledPlan>,
    stream: MixedCompiledInput,
    compiled_slots: Vec<NoteSlot>,
    live_slot: NoteSlot,
    partition: Arc<MixedInstancePartition>,
}

impl MixedContinuationMetadata {
    /// Exchange every plan-relative control field; identity, table and spans stay.
    fn exchange(&mut self, control: &mut MixedStreamControl) {
        core::mem::swap(&mut control.plan, &mut self.plan);
        core::mem::swap(&mut control.stream, &mut self.stream);
        core::mem::swap(&mut control.compiled_slots, &mut self.compiled_slots);
        core::mem::swap(&mut control.live_slot, &mut self.live_slot);
        core::mem::swap(&mut control.partition, &mut self.partition);
    }
}

/// The sole owning credit. Resolve by cancellation or the audio half's owning return.
/// Its metadata allowance excludes the separately admitted immutable plan and renderer
/// geometry; the active owner and at most one successor geometry coexist.
#[must_use]
pub struct MixedContinuationPacket {
    binding: MixedTransferBinding,
    expected: ActivationSequence,
    boundary: SampleTime,
    proof: PlanContinuation,
    bindings: MixedContinuationBindings,
    prepared: PreparedRenderer,
    live_slot: NoteSlot,
    audio_partition: Arc<MixedInstancePartition>,
    /// The admitted record allowance; audio refuses an actual traversal above it.
    records: RecordCount,
    bytes: PreparedBytes,
    observation: Option<crate::host::session::transfer::replacement::ObservationAdmission>,
    observation_outcome: crate::host::session::transfer::replacement::ObservationReplacementOutcome,
    stage: Stage,
    /// Displaced or unused control metadata, returned for the host's cold release.
    released: Option<MixedContinuationMetadata>,
    // Last: weak custody expires after all packet fields have been destroyed cold.
    _custody: Arc<()>,
}
impl std::fmt::Debug for MixedContinuationPacket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MixedContinuationPacket")
            .field("old", &self.proof.old)
            .field("new", &self.proof.new)
            .field("structural", &self.proof.structural.is_some())
            .field("boundary", &self.boundary)
            .field("stage", &self.stage)
            .field("metadata_bytes", &self.bytes)
            .field("records", &self.records)
            .finish_non_exhaustive()
    }
}
/// Outgoing plan/partition and displaced controls, plus unused preparation
/// storage, after installation; untouched successor on refusal. Drop cold.
/// Sounding state and identity authorities stay in the active renderer.
#[derive(Debug)]
#[must_use]
pub struct MixedContinuationRetired(Box<MixedContinuationPacket>);
impl MixedContinuationRetired {
    pub fn outcome(&self) -> Option<MixedContinuationOutcome> {
        self.0.outcome()
    }
    pub const fn metadata_bytes(&self) -> PreparedBytes {
        self.0.bytes
    }
    pub const fn observation_outcome(
        &self,
    ) -> crate::host::session::transfer::replacement::ObservationReplacementOutcome {
        self.0.observation_outcome
    }
}

struct PreparedContinuationGeometry {
    proof: PlanContinuation,
    bindings: MixedContinuationBindings,
    renderer: PreparedRenderer,
    bytes: PreparedBytes,
}

/// Which proof laws a preparation may use.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ContinuationLaw {
    Fixed,
    /// Fixed first, then the structural law; requires the host's lineage authority.
    Structural,
}

fn checked_sum(parts: &[Option<usize>]) -> Option<usize> {
    parts
        .iter()
        .try_fold(0_usize, |total, part| total.checked_add((*part)?))
}

/// The relabelling law's cold checks against the successor admission.
fn check_targets<B: ProspectiveBindings>(
    old: &MixedStreamControl,
    targets: &MixedTargetAdmission,
    proof: &PlanContinuation,
    bindings: B,
) -> Result<(), MixedContinuationPrepareError> {
    let geometry = match &proof.structural {
        None => old
            .partition
            .same_fixed_geometry(targets.instance_partition()),
        Some(structural) => old.partition.same_structural_geometry(
            targets.instance_partition(),
            structural,
            bindings,
        ),
    };
    // Sorted, duplicate-free lists of equal length under an injective map: every
    // member reaching the successor list makes the compiled slot sets bijective.
    if !geometry
        || old.compiled_slots.len() != targets.compiled_slots().len()
        || old.compiled_slots.iter().any(|slot| {
            !bindings.accepts_note(*slot)
                || targets
                    .compiled_slots()
                    .binary_search(&bindings.note(*slot))
                    .is_err()
        })
        || !bindings.accepts_note(old.live_slot)
        || bindings.note(old.live_slot) != targets.live_slot()
    {
        return Err(MixedContinuationPrepareError::Partition);
    }
    // No live controller cell crosses a continuation. Both proof laws refuse Controller
    // nodes, so a plan holding a cell already selects reset; checked here by name, so
    // that a later proof admitting a Controller node cannot hand one cell's controller
    // layer to another without a migration law that maps every cell to its source.
    if !old.controllers.is_empty() || !targets.controllers().is_empty() {
        return Err(MixedContinuationPrepareError::Proof(
            ContinuationError::Plan,
        ));
    }
    Ok(())
}

impl MixedTransferControl {
    fn prepare_continuation_geometry(
        &self,
        targets: &MixedTargetAdmission,
        law: ContinuationLaw,
        metadata_allowance: PreparedBytes,
        maximum_records: RecordCount,
    ) -> Result<PreparedContinuationGeometry, MixedContinuationPrepareError> {
        if self
            .activation_custody
            .load(std::sync::atomic::Ordering::Acquire)
            != 0
            || self.continuation_pending.is_some()
            || self
                .reset_seal
                .as_ref()
                .is_some_and(|seal| !seal.continuation_is_open())
        {
            return Err(MixedContinuationPrepareError::Busy);
        }
        if self.fault.is_some()
            || self
                .inner
                .ingress_halt
                .load(std::sync::atomic::Ordering::Acquire)
        {
            return Err(MixedContinuationPrepareError::Faulted);
        }
        let old = &self.inner.control;
        let exact = old
            .plan
            .prepare_exact_continuation(targets.plan(), metadata_allowance);
        let proof = match (law, exact) {
            (ContinuationLaw::Structural, Err(ContinuationError::Plan)) => {
                old.plan.prepare_structural_continuation(
                    targets.plan(),
                    metadata_allowance,
                    maximum_records,
                )
            }
            (_, exact) => exact,
        }
        .map_err(MixedContinuationPrepareError::Proof)?;
        let bindings = match &proof.structural {
            None => MixedContinuationBindings::Fixed(
                FixedPlanBindings::prepare(&old.plan, targets.plan())
                    .map_err(MixedContinuationPrepareError::Proof)?,
            ),
            Some(_) => MixedContinuationBindings::Structural(
                ParameterBindings::prepare(
                    &old.plan,
                    targets.plan(),
                    metadata_allowance,
                    maximum_records,
                )
                .map_err(MixedContinuationPrepareError::Proof)?,
            ),
        };
        match &bindings {
            MixedContinuationBindings::Fixed(fixed) => {
                check_targets(old, targets, &proof, *fixed)?;
            }
            MixedContinuationBindings::Structural(parameters) => {
                let structural = PlanBindings::new(&proof.notes, parameters)
                    .map_err(MixedContinuationPrepareError::Proof)?;
                check_targets(old, targets, &proof, structural)?;
            }
        }
        let (MixedCompiledInput::Keyed(old_source), MixedCompiledInput::Keyed(new_source)) =
            (&old.stream, targets.stream())
        else {
            return Err(MixedContinuationPrepareError::Proof(
                ContinuationError::Timeline,
            ));
        };
        same_continuation_program(&old.plan, targets.plan(), old_source, new_source, &proof)
            .map_err(MixedContinuationPrepareError::Proof)?;
        // Cold traversal: proof pairs, both partitions, both compiled slot lists, the
        // binding maps and the registry plus both minters at their plan-fixed extents.
        // Audio rechecks the actual traversal, including ingress and event lists.
        let registry = old
            .plan
            .note_producer_ranges()
            .iter()
            .try_fold(0_usize, |total, range| {
                total.checked_add(usize::try_from(range.get()).ok()?)
            })
            .and_then(|extent| extent.checked_mul(2));
        let parameter_records = match &bindings {
            MixedContinuationBindings::Fixed(_) => Some(0),
            MixedContinuationBindings::Structural(_) => {
                ParameterBindings::required_records(&old.plan, targets.plan()).ok()
            }
        };
        let records = checked_sum(&[
            hot::proof_records(&proof),
            old.partition.binding_records(),
            targets.instance_partition().binding_records(),
            Some(old.compiled_slots.len()),
            Some(targets.compiled_slots().len()),
            old.plan
                .note_targets()
                .len()
                .checked_add(targets.plan().note_targets().len()),
            parameter_records,
            registry,
            Some(1),
        ])
        .and_then(|records| u32::try_from(records).ok())
        .ok_or(MixedContinuationPrepareError::Records)?;
        if records > maximum_records.get() {
            return Err(MixedContinuationPrepareError::Records);
        }
        let inline_proof = u64::try_from(size_of::<PlanContinuation>())
            .map_err(|_| MixedContinuationPrepareError::Bytes)?;
        let parameter_bytes = match &bindings {
            MixedContinuationBindings::Fixed(_) => 0,
            MixedContinuationBindings::Structural(parameters) => parameters
                .heap_bytes()
                .map_err(|_| MixedContinuationPrepareError::Bytes)?
                .get(),
        };
        // The successor metadata is charged here, at its actual capacities, even though
        // control rather than the packet owns it.
        let bytes = proof
            .bytes
            .get()
            .checked_sub(inline_proof)
            .and_then(|bytes| {
                bytes.checked_add(u64::try_from(size_of::<MixedContinuationPacket>()).ok()?)
            })
            .and_then(|bytes| {
                bytes.checked_add(u64::try_from(size_of::<MixedContinuationMetadata>()).ok()?)
            })
            .and_then(|bytes| bytes.checked_add(parameter_bytes))
            .and_then(|bytes| bytes.checked_add(targets.owned_heap_bytes()?.get()))
            .ok_or(MixedContinuationPrepareError::Bytes)?;
        if bytes > metadata_allowance.get() {
            return Err(MixedContinuationPrepareError::Bytes);
        }
        let mut renderer = PreparedRenderer::prepare_mixed(
            Arc::clone(targets.plan_arc()),
            old.anchor,
            old.epoch,
            old.table,
        )
        .map_err(MixedContinuationPrepareError::Renderer)?;
        if !renderer.bind_mixed_partition(Arc::clone(targets.partition_arc())) {
            return Err(MixedContinuationPrepareError::Proof(
                ContinuationError::Storage,
            ));
        }
        Ok(PreparedContinuationGeometry {
            proof,
            bindings,
            renderer,
            bytes: PreparedBytes::measured(bytes),
        })
    }

    /// Prepare a fixed-layout continuation. Every fallible step precedes publication;
    /// refusal returns the complete bound successor admission, and no source, handle,
    /// frontier or minter changes. The host chooses a fresh aligned sample boundary
    /// after proof and renderer preparation. A structural edit refuses here with a
    /// reset-selecting [`ContinuationError::Plan`]: this law needs no lineage authority.
    pub fn prepare_continuation(
        &mut self,
        targets: MixedTargetAdmission,
        choose_boundary: impl FnOnce() -> Option<SampleTime>,
        metadata_allowance: PreparedBytes,
        maximum_records: RecordCount,
    ) -> Result<
        Box<MixedContinuationPacket>,
        Box<(MixedContinuationPrepareError, MixedTargetAdmission)>,
    > {
        self.prepare_continuation_with(
            targets,
            ContinuationLaw::Fixed,
            choose_boundary,
            metadata_allowance,
            maximum_records,
        )
    }

    /// Prepare a continuation under the fixed law, or else under the structural law:
    /// the successor keeps the same stable authored native voice program while nodes,
    /// rows and note slots may relocate. Call only with an authoritative, current
    /// lineage of the authored identities both plans were lowered from; without one the
    /// structural law's authored-address matching cannot authorize state inheritance.
    ///
    /// The structural proof refuses Controller and NoteSource nodes, producer programs,
    /// authored sources, scripts, samples, every send, latency compensation, modulation
    /// and feedback routing and relocated global inputs into voices; those select reset.
    /// The same packet, offer, cancellation, collection and recovery apply.
    pub fn prepare_structural_continuation(
        &mut self,
        targets: MixedTargetAdmission,
        choose_boundary: impl FnOnce() -> Option<SampleTime>,
        metadata_allowance: PreparedBytes,
        maximum_records: RecordCount,
    ) -> Result<
        Box<MixedContinuationPacket>,
        Box<(MixedContinuationPrepareError, MixedTargetAdmission)>,
    > {
        self.prepare_continuation_with(
            targets,
            ContinuationLaw::Structural,
            choose_boundary,
            metadata_allowance,
            maximum_records,
        )
    }

    fn prepare_continuation_with(
        &mut self,
        targets: MixedTargetAdmission,
        law: ContinuationLaw,
        choose_boundary: impl FnOnce() -> Option<SampleTime>,
        metadata_allowance: PreparedBytes,
        maximum_records: RecordCount,
    ) -> Result<
        Box<MixedContinuationPacket>,
        Box<(MixedContinuationPrepareError, MixedTargetAdmission)>,
    > {
        let geometry =
            self.prepare_continuation_geometry(&targets, law, metadata_allowance, maximum_records);
        let PreparedContinuationGeometry {
            proof,
            bindings,
            renderer: prepared,
            bytes,
        } = match geometry {
            Ok(geometry) => geometry,
            Err(error) => return Err(Box::new((error, targets))),
        };
        // Sample the host clock after expensive proof and renderer preparation.
        // The small owning envelope is boxed below; a delayed offer still refuses
        // explicitly rather than moving the chosen boundary.
        let Some(boundary) = choose_boundary()
            .filter(|boundary| boundary.as_u64().is_multiple_of(u64::from(QUANTUM_FRAMES)))
        else {
            return Err(Box::new((MixedContinuationPrepareError::Boundary, targets)));
        };
        let next = targets.into_parts();
        let audio_partition = Arc::clone(&next.partition);
        let live_slot = next.live_slot;
        let custody = Arc::new(());
        // Any displaced copy from an earlier recovery is released cold here.
        self.continuation_metadata = Some(MixedContinuationMetadata {
            plan: next.plan,
            stream: next.stream,
            compiled_slots: next.compiled_slots,
            live_slot,
            partition: next.partition,
        });
        self.continuation_pending = Some(proof.new);
        self.continuation_custody = Some(Arc::downgrade(&custody));
        Ok(Box::new(MixedContinuationPacket {
            binding: self.binding,
            expected: self.inner.in_force,
            boundary,
            proof,
            bindings,
            prepared,
            live_slot,
            audio_partition,
            records: maximum_records,
            bytes,
            observation: None,
            observation_outcome: crate::host::session::transfer::replacement::ObservationReplacementOutcome::NotAttached,
            stage: Stage::Ready,
            released: None,
            _custody: custody,
        }))
    }

    fn pending_metadata(&self, plan: PlanId) -> bool {
        self.continuation_pending == Some(plan)
            && self
                .continuation_metadata
                .as_ref()
                .is_some_and(|metadata| metadata.plan.id() == plan)
    }

    pub fn cancel_continuation(
        &mut self,
        mut packet: Box<MixedContinuationPacket>,
    ) -> Result<MixedContinuationRetired, (Box<MixedContinuationPacket>, MixedContinuationRefusal)>
    {
        if packet.binding != self.binding
            || !self.pending_metadata(packet.proof.new)
            || packet.stage != Stage::Ready
        {
            return Err((packet, MixedContinuationRefusal::Binding));
        }
        packet.stage = Stage::Finished(MixedContinuationOutcome::Refused(
            MixedContinuationRefusal::Cancelled,
        ));
        packet.released = self.continuation_metadata.take();
        self.continuation_pending = None;
        self.continuation_custody = None;
        Ok(MixedContinuationRetired(packet))
    }

    /// Promote only the actual installed metadata, including faulted installations.
    /// Only InstalledRendered is evidence of successful successor output.
    pub fn collect_continuation(
        &mut self,
        mut packet: Box<MixedContinuationPacket>,
    ) -> Result<MixedContinuationRetired, (Box<MixedContinuationPacket>, MixedContinuationRefusal)>
    {
        if packet.binding != self.binding
            || !self.pending_metadata(packet.proof.new)
            || self.inner.control.plan.id() != packet.proof.old
        {
            return Err((packet, MixedContinuationRefusal::Binding));
        }
        let Stage::Finished(outcome) = packet.stage else {
            return Err((packet, MixedContinuationRefusal::Busy));
        };
        let installed = matches!(
            outcome,
            MixedContinuationOutcome::InstalledRendered { .. }
                | MixedContinuationOutcome::InstalledFaulted { .. }
        );
        // Installation exchanged the packet's partition with audio's: it now holds the
        // outgoing one. Refusal leaves the successor's partition in the packet.
        let expected = if installed {
            Some(&self.inner.control.partition)
        } else {
            self.continuation_metadata
                .as_ref()
                .map(|metadata| &metadata.partition)
        };
        if !expected.is_some_and(|partition| Arc::ptr_eq(partition, &packet.audio_partition)) {
            return Err((packet, MixedContinuationRefusal::Storage));
        }
        if installed && let Some(metadata) = self.continuation_metadata.as_mut() {
            metadata.exchange(&mut self.inner.control);
        }
        packet.released = self.continuation_metadata.take();
        self.continuation_pending = None;
        self.continuation_custody = None;
        Ok(MixedContinuationRetired(packet))
    }
}

/// Recovery reports custody, never successful rendered-output evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum MixedContinuationRecovery {
    Unpublished,
    InstalledUnconfirmed { plan: PlanId },
}

impl MixedTransferControl {
    /// Recover after a host has destroyed an owning packet without collecting it.
    /// Both halves must be quiescent. Recovery promotes the successor metadata that
    /// preparation already owned and charged; it allocates nothing, destroys nothing,
    /// and never snapshots, resets or replaces either actual identity authority. The
    /// displaced or unused metadata is released cold by the next preparation.
    pub fn recover_abandoned_continuation(
        &mut self,
        audio: &mut MixedTransferAudio,
    ) -> Result<Option<MixedContinuationRecovery>, MixedContinuationRefusal> {
        self.recover_abandoned_owner(&mut audio.inner)
    }

    pub(in crate::stream::mixed) fn recover_abandoned_owner(
        &mut self,
        audio: &mut MixedOneShotAudio,
    ) -> Result<Option<MixedContinuationRecovery>, MixedContinuationRefusal> {
        let Some(pending) = self.continuation_pending else {
            return Ok(None);
        };
        if audio.transfer_binding != Some(self.binding)
            || self.binding.owner.table != audio.audio.renderer.table_id()
            || self.binding.owner.epoch != audio.audio.renderer.epoch()
        {
            return Err(MixedContinuationRefusal::Binding);
        }
        if audio.continuation.is_some()
            || self
                .continuation_custody
                .as_ref()
                .is_none_or(|custody| custody.strong_count() != 0)
        {
            return Err(MixedContinuationRefusal::Busy);
        }
        let Some(metadata) = self.continuation_metadata.as_mut() else {
            return Err(MixedContinuationRefusal::Storage);
        };
        let control = &mut self.inner.control;
        let actual = &audio.audio;
        let outcome = if Arc::ptr_eq(actual.renderer.plan_arc(), &control.plan) {
            if !Arc::ptr_eq(&actual.partition, &control.partition)
                || actual.note != control.live_slot
            {
                return Err(MixedContinuationRefusal::Storage);
            }
            MixedContinuationRecovery::Unpublished
        } else {
            // The actual audio pair must be exactly the prepared successor: the same
            // plan and partition allocations and the relabelled live destination.
            if metadata.plan.id() != pending
                || !Arc::ptr_eq(actual.renderer.plan_arc(), &metadata.plan)
                || !Arc::ptr_eq(&actual.partition, &metadata.partition)
                || actual.note != metadata.live_slot
            {
                return Err(MixedContinuationRefusal::Binding);
            }
            metadata.exchange(control);
            MixedContinuationRecovery::InstalledUnconfirmed { plan: pending }
        };
        // The expired custody token is kept: dropping the last weak reference would
        // free its allocation here. The next preparation replaces it cold.
        self.continuation_pending = None;
        Ok(Some(outcome))
    }
}

impl MixedContinuationPacket {
    /// Attach the host's independently byte-admitted tap handoff before publication.
    pub fn attach_observation(
        &mut self,
        admission: crate::host::session::transfer::replacement::ObservationAdmission,
    ) -> Result<
        (),
        (
            crate::host::session::transfer::replacement::ObservationAdmission,
            MixedContinuationRefusal,
        ),
    > {
        if self.observation.is_some() || self.stage != Stage::Ready {
            return Err((admission, MixedContinuationRefusal::Busy));
        }
        if let crate::host::session::transfer::replacement::ObservationAdmission::Prepared(map) =
            &admission
            && (map.old_plan() != self.proof.old || map.new_plan() != self.proof.new)
        {
            return Err((admission, MixedContinuationRefusal::Binding));
        }
        self.observation = Some(admission);
        self.observation_outcome = crate::host::session::transfer::replacement::ObservationReplacementOutcome::NotAttempted;
        Ok(())
    }
}
