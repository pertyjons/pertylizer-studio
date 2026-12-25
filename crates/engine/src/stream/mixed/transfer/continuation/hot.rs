//! Single-quantum validation and actual-owner rebinding; no reconstruction or drop.
use super::{
    MixedContinuationBindings, MixedContinuationOutcome, MixedContinuationPacket,
    MixedContinuationRefusal, MixedOfferSlot, MixedOneShotAudio, MixedTransferAudio, Stage,
};
use crate::{
    host::mixed_targets::MixedInstancePartition,
    plan::{
        PlanId, binding::ProspectiveBindings, continuation::PlanContinuation,
        prospective_binding::PlanBindings,
    },
    quantities::PreparedBytes,
    render::PreparedRenderer,
    stream::mixed::{
        MixedAudioCandidate, MixedCompiledEvent, MixedCompiledPayload, MixedLoopProgram,
        MixedStreamAudio,
        transfer::{MixedResetSeal, OPEN_RESET_SEAL_PHASE},
    },
    time::SampleTime,
};
use std::sync::{Arc, atomic::Ordering};

/// A scoped restore must name one of the outgoing partition's restoration groups with
/// its exact span, and reach the successor's group with that same span.
fn accepts_compiled<B: ProspectiveBindings>(
    bindings: B,
    old: &MixedInstancePartition,
    new: &MixedInstancePartition,
    event: MixedCompiledEvent,
) -> bool {
    match event.payload {
        MixedCompiledPayload::On { slot, .. }
        | MixedCompiledPayload::ReservedOn { slot, .. }
        | MixedCompiledPayload::ResetLane { slot, .. } => bindings.accepts_note(slot),
        MixedCompiledPayload::Restore(restore) => {
            bindings.accepts_parameter(restore.slot())
                && old.has_restoration(restore.slot(), restore.instances())
                && new.has_restoration(bindings.parameter(restore.slot()), restore.instances())
        }
        MixedCompiledPayload::Fade(_, _)
        | MixedCompiledPayload::Off(_)
        | MixedCompiledPayload::Expression(_, _)
        | MixedCompiledPayload::Bend(_, _) => true,
    }
}
fn apply_compiled<B: ProspectiveBindings>(bindings: B, event: &mut MixedCompiledEvent) {
    match &mut event.payload {
        MixedCompiledPayload::On { slot, .. }
        | MixedCompiledPayload::ReservedOn { slot, .. }
        | MixedCompiledPayload::ResetLane { slot, .. } => *slot = bindings.note(*slot),
        MixedCompiledPayload::Restore(restore) => restore.apply_plan_bindings(bindings),
        MixedCompiledPayload::Fade(_, _)
        | MixedCompiledPayload::Off(_)
        | MixedCompiledPayload::Expression(_, _)
        | MixedCompiledPayload::Bend(_, _) => {}
    }
}

/// The proof-owned records the renderer preflight and installation each walk.
pub(super) fn proof_records(proof: &PlanContinuation) -> Option<usize> {
    let mut records = proof.trims.len();
    if let Some(structural) = &proof.structural {
        records = records
            .checked_add(structural.voice_nodes.len())?
            .checked_add(structural.voice_parameters.len())?
            .checked_add(structural.global.traversal_records()?)?;
    }
    Some(records)
}

impl MixedOneShotAudio {
    /// This runs before adoption, Stop, later activation and command service at B.
    pub(in crate::stream::mixed) fn service_continuation(
        &mut self,
        clock: SampleTime,
        observers: Option<&mut crate::observe::ObservationSubscriptions>,
    ) {
        let Some(mut packet) = self.continuation.take() else {
            return;
        };
        if packet.stage != Stage::Ready || clock < packet.boundary {
            self.continuation = Some(packet);
            return;
        }
        if clock > packet.boundary {
            packet.stage = Stage::Finished(MixedContinuationOutcome::Refused(
                MixedContinuationRefusal::BoundaryPassed,
            ));
            self.continuation = Some(packet);
            return;
        }
        let checked = match &packet.bindings {
            MixedContinuationBindings::Fixed(fixed) => self.continuation_preflight(&packet, *fixed),
            MixedContinuationBindings::Structural(parameters) => {
                match PlanBindings::new(&packet.proof.notes, parameters) {
                    Ok(structural) => self.continuation_preflight(&packet, structural),
                    Err(_) => Err(MixedContinuationRefusal::Storage),
                }
            }
        };
        if let Err(error) = checked {
            packet.stage = Stage::Finished(MixedContinuationOutcome::Refused(error));
            self.continuation = Some(packet);
            return;
        }
        let owner = &mut *packet;
        let installed = match &owner.bindings {
            MixedContinuationBindings::Fixed(fixed) => {
                self.install_continuation(
                    *fixed,
                    &owner.proof,
                    &mut owner.prepared,
                    &mut owner.audio_partition,
                );
                true
            }
            MixedContinuationBindings::Structural(parameters) => {
                match PlanBindings::new(&owner.proof.notes, parameters) {
                    Ok(structural) => {
                        self.install_continuation(
                            structural,
                            &owner.proof,
                            &mut owner.prepared,
                            &mut owner.audio_partition,
                        );
                        true
                    }
                    Err(_) => false,
                }
            }
        };
        if !installed {
            packet.stage = Stage::Finished(MixedContinuationOutcome::Refused(
                MixedContinuationRefusal::Storage,
            ));
            self.continuation = Some(packet);
            return;
        }
        if let Some(admission) = &packet.observation {
            packet.observation_outcome = match (observers, admission) {
                (Some(store), crate::host::session::transfer::replacement::ObservationAdmission::Prepared(map)) => {
                    match store.handoff(map) {
                        Ok(()) => crate::host::session::transfer::replacement::ObservationReplacementOutcome::HandedOff {
                            generation: map.successor_generation(),
                            kind: match self.transport {
                                crate::stream::mixed::MixedCompiledTransport::Running => crate::host::session::transfer::replacement::PlanReplacementKind::RunningCompatible,
                                crate::stream::mixed::MixedCompiledTransport::Stopped { .. } => crate::host::session::transfer::replacement::PlanReplacementKind::StoppedCompatible,
                            },
                        },
                        Err(error) => {
                            store.end();
                            crate::host::session::transfer::replacement::ObservationReplacementOutcome::Ended(error)
                        }
                    }
                }
                (Some(store), crate::host::session::transfer::replacement::ObservationAdmission::Refused(error)) => {
                    store.end();
                    crate::host::session::transfer::replacement::ObservationReplacementOutcome::Ended(*error)
                }
                (None, _) => crate::host::session::transfer::replacement::ObservationReplacementOutcome::Detached(
                    crate::observe::ObservationHandoffError::NotPrepared
                ),
            };
        }
        packet.stage = Stage::Installed;
        self.continuation = Some(packet);
    }

    /// Every owner passed [`Self::continuation_preflight`] against these same immutable
    /// bindings in this quantum. Nothing below can fail, allocate or destroy: slots are
    /// relabelled in place and owners are exchanged.
    pub(super) fn install_continuation<B: ProspectiveBindings>(
        &mut self,
        bindings: B,
        proof: &PlanContinuation,
        prepared: &mut PreparedRenderer,
        partition: &mut Arc<MixedInstancePartition>,
    ) {
        self.audio.compiled_minter.0.apply_plan_bindings(bindings);
        self.audio.live_minter.0.apply_plan_bindings(bindings);
        self.test_ingress.apply_plan_bindings(bindings);
        self.audio.note = bindings.note(self.audio.note);
        for event in &mut self.events {
            apply_compiled(bindings, event);
        }
        for event in &mut self.capsule.events {
            apply_compiled(bindings, event);
        }
        self.capsule.plan = bindings.new_plan();
        if let Some(program) = self.loop_program.as_mut() {
            for event in &mut program.events {
                apply_compiled(bindings, event);
            }
        }
        #[cfg(test)]
        if let Some(event) = self.test_live.as_mut() {
            *event = bindings.event(*event);
        }
        #[cfg(all(test, feature = "simulated-ingress"))]
        for (event, _) in self.test_ingress_inflight.iter_mut().flatten() {
            *event = bindings.event(*event);
        }
        // The rendered window was applied under the outgoing plan; it never authorizes.
        self.arbiter.retire_consumed_window();
        self.audio
            .renderer
            .install_mixed_continuation(prepared, proof);
        core::mem::swap(&mut self.audio.partition, partition);
        // compiled_ended and stop_ended were redeemed at their original boundaries
        // (release_due and stop_due were checked false). They keep explicit historical
        // plan labels; each later adoption or Stop overwrites its record before use.
    }

    /// Declared traversal of every prospective owner, compared with the admitted
    /// allowance before any of them is read. A bound on work, not a CPU deadline.
    fn continuation_records(&self, packet: &MixedContinuationPacket) -> Option<usize> {
        let loop_events = self
            .loop_program
            .as_ref()
            .map_or(0, |program| program.events.len());
        let records = proof_records(&packet.proof)?
            .checked_add(self.audio.renderer.continuation_registry_extent())?
            .checked_add(self.audio.compiled_minter.0.binding_extent())?
            .checked_add(self.audio.live_minter.0.binding_extent())?
            .checked_add(self.test_ingress.binding_extent()?)?
            .checked_add(self.events.len())?
            .checked_add(self.capsule.events.len())?
            .checked_add(loop_events)?
            .checked_add(self.audio.partition.binding_records()?)?
            .checked_add(packet.audio_partition.binding_records()?)?
            .checked_add(1)?;
        #[cfg(all(test, feature = "simulated-ingress"))]
        let records = records.checked_add(self.test_ingress_inflight.len())?;
        Some(records)
    }

    pub(super) fn continuation_preflight<B: ProspectiveBindings>(
        &self,
        packet: &MixedContinuationPacket,
        bindings: B,
    ) -> Result<(), MixedContinuationRefusal> {
        // Exhaustive, without `..`: a new owner field forces its classification here.
        // P: prospective plan-relative slots, relabelled after this complete acceptance
        // pass. H: historical labels on records already redeemed, which no later
        // settlement consults. F: plan-free identity, time, count, queue or custody.
        let Self {
            // F: this packet's own slot, taken for the duration of the service.
            continuation: _,
            // F: checked idle below.
            activation_custody: _,
            // Classified field by field below.
            audio: _,
            // H: the consumed window is retired at installation.
            arbiter: _,
            // P: the compiled list in force.
            events: _,
            next: _,
            // P: the adopted capsule's events and plan label.
            capsule: _,
            timing: _,
            effective_anchor: _,
            late_at_arm: _,
            in_force: _,
            adopted: _,
            fault: _,
            releases_charged: _,
            released_compiled: _,
            restoration_charged: _,
            suffix_charged: _,
            completed_quanta: _,
            adoption_after_quanta: _,
            render_started: _,
            transport: _,
            stop_pending: _,
            retiring_stop: _,
            // H: a redeemed Stop's ended notes; `stop_due` is checked false below.
            stop_ended: _,
            stop_released: _,
            stop_due: _,
            stops_charged: _,
            in_force_restoration: _,
            release_due: _,
            // F: checked empty below; a later candidate is a separate plan operation.
            offer_slot: _,
            // P: the repeating template's events.
            loop_program: _,
            loop_cursor: _,
            loop_wraps: _,
            loop_wrap_releases: _,
            compiled_panic_ended: _,
            compiled_panic_groups: _,
            compiled_released_after_panic: _,
            compiled_controls_after_panic: _,
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
                panic_cut: _,
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
                panic_current_service_at: _,
            // F: a parked Panic names an origin and a sample, never a scope's slot. It
            // later ends identities through the occurrence table and the minters.
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
                parked_panic: _,
            // P: future entries, release holds and delayed expressions.
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
                test_ingress: _,
            #[cfg(feature = "mixed-transfer-rehearsal")]
                ingress_queue_peak: _,
            #[cfg(feature = "mixed-transfer-rehearsal")]
                ingress_holds_peak: _,
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
                ingress_owner: _,
            // F: handles name identities and scopes, never plan slots.
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
                occurrences: _,
            #[cfg(all(test, feature = "simulated-ingress"))]
                ingress_commands: _,
            #[cfg(all(test, feature = "simulated-ingress"))]
                ingress_results: _,
            // F: results name command IDs, handles and identities.
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
                ingress_result_pending: _,
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
                ingress_halt: _,
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
                last_served_ingress_id: _,
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
                last_served_ingress_at: _,
            // F: retained custody of a faulted owner; it refuses below and never
            // authorizes a transition.
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
                invalid_ingress_command: _,
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
                ingress_command_fault: _,
            #[cfg(feature = "mixed-transfer-rehearsal")]
                transfer_binding: _,
            #[cfg(feature = "mixed-transfer-rehearsal")]
                reset_seal: _,
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
                bend_credit_return: _,
            // P (test-only harness ingress).
            #[cfg(all(test, feature = "simulated-ingress"))]
                test_ingress_inflight: _,
            #[cfg(all(test, feature = "simulated-ingress"))]
                test_ingress_inflight_len: _,
            #[cfg(all(test, feature = "simulated-ingress"))]
                test_fail_after_ingress_at: _,
            // P (test-only live event).
            #[cfg(test)]
                test_live: _,
            #[cfg(test)]
                test_live_spent: _,
            #[cfg(test)]
                test_live_share: _,
        } = self;
        let MixedStreamAudio {
            // P: registry targets; sounding state moves by the proof's own pairs.
            renderer: _,
            // P: live minter slots.
            live_minter: _,
            // P: compiled minter slots.
            compiled_minter: _,
            // F: tokens name identities.
            compiled_tokens: _,
            // P: the live destination.
            note: _,
            // P: exchanged with the packet's successor partition.
            partition: _,
            // F: proved empty below. No live controller cell crosses a continuation;
            // control refused a successor holding one before preparation.
            controllers: _,
            // H: the adoption's redeemed boundary record; `release_due` is false.
            compiled_ended: _,
        } = &self.audio;
        let MixedAudioCandidate {
            // P: the label renderer pairing reads; relabelled with the events.
            plan: _,
            epoch: _,
            table: _,
            anchor: _,
            retired_anchor: _,
            retired_next: _,
            supersedes: _,
            sequence: _,
            omitted_releases: _,
            omitted_expressions: _,
            // P
            events: _,
            event_count: _,
            restoration_count: _,
            outstanding_count: _,
        } = &*self.capsule;
        if let Some(program) = self.loop_program.as_deref() {
            let MixedLoopProgram {
                interval: _,
                // P
                events: _,
                restoration_count: _,
                end_open: _,
                omitted_releases: _,
                omitted_expressions: _,
            } = program;
        }
        if self.fault.is_some()
            || self.ingress_halt.load(Ordering::Acquire)
            || self.invalid_ingress_command.is_some()
            || self.ingress_command_fault.is_some()
        {
            return Err(MixedContinuationRefusal::Faulted);
        }
        if !self.adopted {
            return Err(MixedContinuationRefusal::NotAdopted);
        }
        if self
            .activation_custody
            .as_ref()
            .is_some_and(|custody| custody.load(Ordering::Acquire) != 0)
            || !matches!(self.offer_slot, MixedOfferSlot::Empty)
            || self
                .reset_seal
                .as_ref()
                .is_some_and(|seal| !seal.continuation_is_open())
        {
            return Err(MixedContinuationRefusal::Busy);
        }
        if self.transfer_binding != Some(packet.binding)
            || packet.expected != self.in_force
            || packet.proof.old != self.audio.renderer.plan().id()
            || packet.proof.new != packet.prepared.plan().id()
            || bindings.old_plan() != packet.proof.old
            || bindings.new_plan() != packet.proof.new
            || packet.binding.owner.epoch != self.audio.renderer.epoch()
            || packet.binding.owner.table != self.audio.renderer.table_id()
            || self.audio.compiled_minter.id() != packet.binding.owner.table
            || self.audio.live_minter.id() != packet.binding.owner.table
            || self.audio.partition.plan_id() != packet.proof.old
            || packet.audio_partition.plan_id() != packet.proof.new
            || !self
                .audio
                .renderer
                .continuation_partition_matches(&self.audio.partition)
            || !packet
                .prepared
                .continuation_partition_matches(&packet.audio_partition)
        {
            return Err(MixedContinuationRefusal::Binding);
        }
        // Both boundary records were redeemed in the quantum that wrote them; neither
        // historical label can be consulted as prospective work.
        if self.release_due || self.stop_due {
            return Err(MixedContinuationRefusal::Storage);
        }
        let admitted = usize::try_from(packet.records.get()).ok();
        if self
            .continuation_records(packet)
            .is_none_or(|records| admitted.is_none_or(|admitted| records > admitted))
        {
            return Err(MixedContinuationRefusal::Records);
        }
        let (old, new) = (&*self.audio.partition, &*packet.audio_partition);
        if !self.audio.controllers.is_empty()
            || !bindings.accepts_note(self.audio.note)
            || bindings.note(self.audio.note) != packet.live_slot
            || !self.audio.compiled_minter.0.accepts_plan_bindings(bindings)
            || !self.audio.live_minter.0.accepts_plan_bindings(bindings)
            || !self.test_ingress.accepts_plan_bindings(bindings)
            || self
                .events
                .iter()
                .any(|event| !accepts_compiled(bindings, old, new, *event))
            || self.capsule.plan != bindings.old_plan()
            || self
                .capsule
                .events
                .iter()
                .any(|event| !accepts_compiled(bindings, old, new, *event))
            || self.loop_program.as_ref().is_some_and(|program| {
                program
                    .events
                    .iter()
                    .any(|event| !accepts_compiled(bindings, old, new, *event))
            })
        {
            return Err(MixedContinuationRefusal::Storage);
        }
        #[cfg(test)]
        if self
            .test_live
            .is_some_and(|event| !bindings.accepts_event(event))
        {
            return Err(MixedContinuationRefusal::Storage);
        }
        #[cfg(all(test, feature = "simulated-ingress"))]
        for entry in &self.test_ingress_inflight {
            if let Some((event, _)) = entry
                && !bindings.accepts_event(*event)
            {
                return Err(MixedContinuationRefusal::Storage);
            }
        }
        self.audio
            .renderer
            .mixed_continuation_preflight(&packet.prepared, &packet.proof, bindings)
            .map_err(|_| MixedContinuationRefusal::Storage)
    }

    /// Called after the complete outer callback has either rendered or faulted.
    pub(in crate::stream::mixed) fn finish_continuation_render(&mut self, succeeded: bool) {
        if let Some(packet) = self.continuation.as_mut() {
            if packet.stage == Stage::Installed {
                packet.stage = Stage::Finished(if succeeded {
                    MixedContinuationOutcome::InstalledRendered {
                        plan: packet.proof.new,
                        boundary: packet.boundary,
                    }
                } else {
                    // This callback is terminal; let the existing control-side
                    // Remote fault stop new source admission without another render.
                    self.ingress_halt.store(true, Ordering::Release);
                    MixedContinuationOutcome::InstalledFaulted {
                        plan: packet.proof.new,
                        boundary: packet.boundary,
                    }
                });
            } else if !succeeded && self.fault.is_some() && packet.stage == Stage::Ready {
                packet.stage = Stage::Finished(MixedContinuationOutcome::Refused(
                    MixedContinuationRefusal::Faulted,
                ));
            }
        }
    }
}

impl MixedResetSeal {
    pub(in crate::stream::mixed) fn continuation_is_open(&self) -> bool {
        self.phase.load(Ordering::Acquire) == OPEN_RESET_SEAL_PHASE
    }
}
impl MixedOneShotAudio {
    /// Admit one owning packet. Sound and raw input continue if this offer refuses.
    pub(in crate::stream::mixed) fn offer_bound_continuation(
        &mut self,
        packet: Box<MixedContinuationPacket>,
    ) -> Result<(), (Box<MixedContinuationPacket>, MixedContinuationRefusal)> {
        if self
            .reset_seal
            .as_ref()
            .is_some_and(|seal| !seal.continuation_is_open())
            || self
                .activation_custody
                .as_ref()
                .is_some_and(|custody| custody.load(Ordering::Acquire) != 0)
            || self.continuation.is_some()
            || !matches!(self.offer_slot, MixedOfferSlot::Empty)
        {
            return Err((packet, MixedContinuationRefusal::Busy));
        }
        if self.transfer_binding != Some(packet.binding)
            || packet.proof.old != self.audio.renderer.plan().id()
            || packet.stage != Stage::Ready
            || packet.expected != self.in_force
        {
            return Err((packet, MixedContinuationRefusal::Binding));
        }
        if self.audio.renderer.clock() > packet.boundary {
            return Err((packet, MixedContinuationRefusal::BoundaryPassed));
        }
        if !self.adopted {
            return Err((packet, MixedContinuationRefusal::NotAdopted));
        }
        if self.fault.is_some() {
            return Err((packet, MixedContinuationRefusal::Faulted));
        }
        self.continuation = Some(packet);
        Ok(())
    }

    /// Withdraw an uninstalled offer without another callback. A completed
    /// installation returns its actual outcome; the host must collect it cold.
    pub(in crate::stream::mixed) fn withdraw_bound_continuation(
        &mut self,
    ) -> Option<Box<MixedContinuationPacket>> {
        if let Some(packet) = self.continuation.as_mut()
            && packet.stage == Stage::Ready
        {
            packet.stage = Stage::Finished(MixedContinuationOutcome::Refused(
                MixedContinuationRefusal::Cancelled,
            ));
        }
        self.take_bound_continuation()
    }

    pub(in crate::stream::mixed) fn take_bound_continuation(
        &mut self,
    ) -> Option<Box<MixedContinuationPacket>> {
        if self
            .continuation
            .as_ref()
            .is_some_and(|packet| packet.outcome().is_some())
        {
            self.continuation.take()
        } else {
            None
        }
    }
}

impl MixedTransferAudio {
    /// Publish one owning in-place geometry change, or return it unchanged.
    pub fn offer_continuation(
        &mut self,
        packet: Box<MixedContinuationPacket>,
    ) -> Result<(), (Box<MixedContinuationPacket>, MixedContinuationRefusal)> {
        self.inner.offer_bound_continuation(packet)
    }
    /// Withdraw an uninstalled offer, or return a completed installation's actual outcome.
    pub fn withdraw_continuation(&mut self) -> Option<Box<MixedContinuationPacket>> {
        self.inner.withdraw_bound_continuation()
    }
    /// Move a completed owner back to control; unresolved packets remain retained.
    pub fn take_retired_continuation(&mut self) -> Option<Box<MixedContinuationPacket>> {
        self.inner.take_bound_continuation()
    }
}

impl MixedContinuationPacket {
    pub const fn plan_id(&self) -> PlanId {
        self.proof.new
    }
    pub const fn boundary(&self) -> SampleTime {
        self.boundary
    }
    pub const fn metadata_bytes(&self) -> PreparedBytes {
        self.bytes
    }
    pub const fn outcome(&self) -> Option<MixedContinuationOutcome> {
        match self.stage {
            Stage::Finished(outcome) => Some(outcome),
            Stage::Ready | Stage::Installed => None,
        }
    }
}
