//! One cold ownership root for both generations of an actual native reset.
use super::*;
use perty_engine::{
    host::session::transfer::replacement::{
        PlanPublicationId, PlanReplacementError, PlanReplacementOutcome, PlanReplacementReceipt,
        PlanReplacementRefusal, PreparedPlanReplacement, RunningReplacementRequest,
    },
    time::StreamEpoch,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct NativeBinding {
    pub(super) plan: PlanId,
    pub(super) epoch: StreamEpoch,
}
impl NativeBinding {
    fn of(audio: &SessionAudio) -> Self {
        Self {
            plan: audio.plan_id(),
            epoch: audio.epoch(),
        }
    }
    fn matches(self, core: &NativeCore) -> bool {
        self.plan == core.control.plan().id()
            && self.plan == core.audio.plan_id()
            && self.epoch == core.control.epoch()
            && self.epoch == core.audio.epoch()
    }
}
enum NativeAcknowledgement {
    Initial(SessionReceipt, NativeBinding),
    Replacement(PlanReplacementReceipt, PlanPublicationId, NativeBinding),
}
pub(crate) struct NativeConfirmedActivation {
    active: ActiveConfirmation,
    pub(super) binding: NativeBinding,
}
impl NativeConfirmedActivation {
    pub(super) fn view(&self) -> &perty_project::authoring::compilation::ConfirmationView {
        self.active.view()
    }
    pub(super) fn into_notice(self) -> ConfirmedActivation {
        self.active.into_notice()
    }
}
pub(super) enum NativeCollected {
    Initial(SessionOutcome),
    Replacement(PlanReplacementReceipt),
    RoleFailure(RuntimeStorageError, PlanReplacementReceipt),
}
pub(super) struct NativeCore {
    pub(super) control: SessionControl,
    pub(super) audio: SessionAudio,
    uncollected: Option<CompletedSessionCommand>,
    prepared_binding: NativeBinding,
}

pub(super) struct NativeFamilyOwners {
    // Every Core owner dies before ANY compiler or supplemental native credit.
    pub(super) core: Option<NativeCore>,
    packet: Option<Box<PreparedPlanReplacement>>,
    pub(super) program: Option<ManagedNativeProgram>,
    incoming: Option<ManagedNativeProgram>,
    reservation: Option<RuntimeMemoryReservation>,
    incoming_reservation: Option<RuntimeMemoryReservation>,
    acknowledgement: Option<NativeAcknowledgement>,
    expected_publication: Option<PlanPublicationId>,
    incoming_binding: Option<NativeBinding>,
    collected: Option<NativeCollected>,
    initial_pending: bool,
    unreconciled: bool,
    begin_error: Option<PlanReplacementError>,
    failure_control: NativeFailureControl,
}

pub(super) struct NativeRunningGrant {
    plan: PlanId,
    boundary: SampleTime,
    request: RunningReplacementRequest,
    pub(super) reservation: RuntimeMemoryReservation,
}
impl NativeRunningGrant {
    pub(super) fn reserve(
        family: &NativeFamilyOwners,
        program: &ManagedNativeProgram,
        request: RunningReplacementRequest,
    ) -> std::result::Result<Self, NativePreparationError> {
        family.preflight_incoming()?;
        program.check_activation_slot()?;
        let native = program
            .outcome()
            .as_ref()
            .map_err(|_| NativePreparationError::Compilation)?;
        let core = family.core.as_ref().ok_or(NativePreparationError::State(
            "native family has no Core owners",
        ))?;
        let boundary = core.audio.clock();
        let quote = core.control.preflight_running_exact_replacement(
            native.plan(),
            native.notes().stream(),
            request,
            boundary,
        )?;
        let mut total = add(
            RuntimeBytes::new(quote.construction_backing_bound().get()),
            add(bytes::<Self>()?, bytes::<NativeFamilyOwners>()?)?,
        )?;
        // Actual input/control/renderer plus transient stamping views are paid
        // independently, even though the immutable plan body is shared.
        for _ in 0..3 {
            total = add(total, program.plan_view_backing_bound())?;
        }
        let reservation = program.reserve_native(total)?;
        Ok(Self {
            plan: native.plan().id(),
            boundary,
            request,
            reservation,
        })
    }
}

impl NativeFamilyOwners {
    pub(super) fn initial(session: NativeSession, failure_control: NativeFailureControl) -> Self {
        let NativeSession {
            control,
            audio,
            uncollected,
            start_receipt,
            program,
            reservation,
        } = session;
        let binding = NativeBinding::of(&audio);
        Self {
            core: Some(NativeCore {
                control,
                audio,
                uncollected,
                prepared_binding: binding,
            }),
            packet: None,
            program: Some(program),
            incoming: None,
            reservation: Some(reservation),
            incoming_reservation: None,
            acknowledgement: start_receipt
                .map(|receipt| NativeAcknowledgement::Initial(receipt, binding)),
            expected_publication: None,
            incoming_binding: None,
            collected: None,
            initial_pending: true,
            unreconciled: false,
            begin_error: None,
            failure_control,
        }
    }
    fn preflight_incoming(&self) -> std::result::Result<(), NativePreparationError> {
        if self.initial_pending
            || self.packet.is_some()
            || self.collected.is_some()
            || self.incoming.is_some()
            || self.incoming_reservation.is_some()
            || self.unreconciled
            || self.program.is_none()
            || self.reservation.is_none()
            || self.begin_error.is_some()
        {
            return Err(NativePreparationError::State(
                "native family still owns unresolved preparation or retirement",
            ));
        }
        Ok(())
    }
    pub(super) fn prepare_running(
        &mut self,
        program: &ManagedNativeProgram,
        grant: &NativeRunningGrant,
    ) -> std::result::Result<Box<PreparedPlanReplacement>, NativePreparationError> {
        self.preflight_incoming()?;
        let native = program
            .outcome()
            .as_ref()
            .map_err(|_| NativePreparationError::Compilation)?;
        if native.plan().id() != grant.plan {
            return Err(NativePreparationError::ForeignGrant);
        }
        let core = self.core.as_mut().ok_or(NativePreparationError::State(
            "native family has no Core owners",
        ))?;
        if core.audio.clock() != grant.boundary {
            return Err(NativePreparationError::State(
                "native boundary changed after reservation",
            ));
        }
        Ok(core.control.prepare_running_exact_replacement(
            std::sync::Arc::clone(native.shared_plan()),
            native.notes().stream().try_copy()?,
            grant.request,
            |_| Some(grant.boundary),
        )?)
    }
    pub(super) fn retain_running(
        &mut self,
        packet: Box<PreparedPlanReplacement>,
        program: ManagedNativeProgram,
        reservation: RuntimeMemoryReservation,
    ) {
        self.expected_publication = Some(packet.id());
        self.incoming_binding = Some(NativeBinding {
            plan: packet.plan_id(),
            epoch: packet.prepared_epoch(),
        });
        self.packet = Some(packet);
        self.incoming = Some(program);
        self.incoming_reservation = Some(reservation);
    }
    pub(super) fn physical_transition(&self) -> bool {
        self.packet.as_ref().is_some_and(|packet| {
            packet.is_rendering_transition()
                || matches!(
                    packet.outcome(),
                    Some(
                        PlanReplacementOutcome::Installed(_)
                            | PlanReplacementOutcome::Interrupted(_)
                    )
                )
        })
    }
    pub(super) fn begin_error(&self) -> Option<&PlanReplacementError> {
        self.begin_error.as_ref()
    }
    pub(super) fn waiting_prefix(&self) -> Option<perty_engine::time::FrameCount> {
        let packet = self.packet.as_ref()?;
        if packet.is_rendering_transition() || packet.outcome().is_some() {
            return None;
        }
        self.core
            .as_ref()?
            .audio
            .frames_until_running_boundary(packet)
            .ok()
    }
    pub(super) fn render(
        &mut self,
        mut output: AudioBlockMut<'_>,
    ) -> std::result::Result<(), NativeRenderError> {
        let Some(core) = self.core.as_mut() else {
            output.silence();
            return Err(NativeRenderError::Inactive);
        };
        if output.layout() != core.control.plan().channel_layout()
            || u64::try_from(output.frames()).unwrap_or(u64::MAX)
                > core.control.plan().maximum_block_size().as_u64()
        {
            return if let Some(packet) = self
                .packet
                .as_mut()
                .filter(|packet| packet.is_rendering_transition())
            {
                core.audio
                    .render_running_replacement(packet, output)
                    .map_err(NativeRenderError::Render)
            } else {
                core.audio.render(output).map_err(NativeRenderError::Render)
            };
        }
        if self.begin_error.is_some() {
            output.silence();
            return Err(NativeRenderError::Transition);
        }
        // A valid empty callback cannot drain carry or start a Ready packet.
        // It changes no native owner, clock, receipt or admission state.
        if output.frames() == 0 {
            return Ok(());
        }
        let Some(packet) = self.packet.take() else {
            return core.audio.render(output).map_err(NativeRenderError::Render);
        };
        // This helper ALWAYS returns the owning box, even on refusal. No packet
        // or program can be destroyed by a callback error or an early return.
        let (packet, result, begin_error) = render_packet(&mut core.audio, packet, &mut output);
        self.packet = Some(packet);
        self.begin_error = begin_error;
        if result.is_err() {
            output.silence();
        }
        result
    }
    pub(super) fn collect_started(&mut self) -> std::result::Result<bool, NativePreparationError> {
        let Some(core) = self.core.as_mut() else {
            return Ok(false);
        };
        loop {
            let packet = core
                .uncollected
                .take()
                .or_else(|| core.audio.take_completed());
            let Some(packet) = packet else {
                break;
            };
            match core.control.collect(packet) {
                Ok(receipt) => {
                    if receipt.boundary.command == SessionCommand::Play && self.initial_pending {
                        self.collected = Some(NativeCollected::Initial(receipt.outcome));
                        self.acknowledgement = Some(NativeAcknowledgement::Initial(
                            receipt,
                            core.prepared_binding,
                        ));
                        self.initial_pending = false;
                    }
                }
                Err((packet, error)) => {
                    core.uncollected = Some(packet);
                    return Err(error.into());
                }
            }
        }
        if self
            .packet
            .as_ref()
            .is_some_and(|packet| packet.outcome().is_some())
        {
            self.collect_replacement()?;
        }
        Ok(self.collected.is_some())
    }
    fn collect_replacement(&mut self) -> std::result::Result<(), NativePreparationError> {
        let core = self.core.as_mut().ok_or(NativePreparationError::State(
            "native family has no Core owners",
        ))?;
        let Some(packet) = self.packet.take() else {
            return Ok(());
        };
        let receipt = match core.control.collect_replacement(packet) {
            Ok(receipt) => receipt,
            Err((packet, error)) => {
                self.packet = Some(packet);
                return Err(error.into());
            }
        };
        self.finish_replacement(receipt)
    }
    fn finish_replacement(
        &mut self,
        receipt: PlanReplacementReceipt,
    ) -> std::result::Result<(), NativePreparationError> {
        if matches!(
            receipt.outcome,
            PlanReplacementOutcome::Installed(_) | PlanReplacementOutcome::Interrupted(_)
        ) {
            let expected = self
                .expected_publication
                .ok_or(NativePreparationError::State(
                    "native replacement lost its publication identity",
                ))?;
            let core = self.core.as_mut().ok_or(NativePreparationError::State(
                "native replacement lost its Core owners",
            ))?;
            let binding = self.incoming_binding.ok_or(NativePreparationError::State(
                "native replacement lost its prepared binding",
            ))?;
            core.prepared_binding = binding;
            self.acknowledgement = Some(NativeAcknowledgement::Replacement(
                receipt, expected, binding,
            ));
            let Some(incoming) = self.incoming.as_mut() else {
                self.unreconciled = true;
                return Err(NativePreparationError::State(
                    "adopted replacement lost its incoming program",
                ));
            };
            let promotion = if self.failure_control == NativeFailureControl::PrematurePromotion {
                // Negative control: both calls are cold and follow actual Core
                // adoption. The second must fail in the real role ledger.
                incoming
                    .promote_live()
                    .and_then(|()| incoming.promote_live())
            } else {
                incoming.promote_live()
            };
            if let Err(error) = promotion {
                self.unreconciled = true;
                self.collected = Some(NativeCollected::RoleFailure(error, receipt));
                return Ok(());
            }
            match (self.incoming.take(), self.incoming_reservation.take()) {
                (Some(program), Some(reservation)) => {
                    // Core collection has already destroyed the outgoing pair.
                    let old = self.program.replace(program);
                    let old_reservation = self.reservation.replace(reservation);
                    drop(old);
                    drop(old_reservation);
                }
                (program, reservation) => {
                    self.incoming = program;
                    self.incoming_reservation = reservation;
                    self.unreconciled = true;
                    return Err(NativePreparationError::State(
                        "adopted replacement lost a storage owner",
                    ));
                }
            }
        } else {
            // The actual collector/canceller destroyed only the new Core pair.
            self.incoming = None;
            self.incoming_reservation = None;
        }
        self.expected_publication = None;
        self.incoming_binding = None;
        self.collected = Some(NativeCollected::Replacement(receipt));
        Ok(())
    }
    pub(super) fn take_collected(&mut self) -> Option<NativeCollected> {
        self.collected.take()
    }
    pub(super) fn restore_collected(&mut self, collected: NativeCollected) {
        self.collected = Some(collected);
    }
    pub(super) fn promote_initial(&mut self) -> std::result::Result<(), RuntimeStorageError> {
        self.program
            .as_mut()
            .ok_or(RuntimeStorageError::Inconsistent)?
            .promote_live()
    }
    pub(super) fn qualifies(&self, notice: &ConfirmedActivation) -> bool {
        if self.unreconciled
            || !self
                .program
                .as_ref()
                .is_some_and(|program| program.matches_confirmation(notice))
        {
            return false;
        }
        self.bindings_match()
    }
    pub(super) fn retain_confirmation(
        &self,
        active: ActiveConfirmation,
    ) -> std::result::Result<NativeConfirmedActivation, ActiveConfirmation> {
        if !self.qualifies(active.notice()) {
            return Err(active);
        }
        // Keep the original binding fixed before publication, never a new
        // binding inferred from whichever Core happens to be current at arm.
        let binding = match &self.acknowledgement {
            Some(
                NativeAcknowledgement::Initial(_, binding)
                | NativeAcknowledgement::Replacement(_, _, binding),
            ) => *binding,
            None => return Err(active),
        };
        Ok(NativeConfirmedActivation { active, binding })
    }
    pub(super) fn source_matches(&self, confirmation: &NativeConfirmedActivation) -> bool {
        !self.initial_pending
            && self.packet.is_none()
            && self.collected.is_none()
            && self.incoming.is_none()
            && self.incoming_reservation.is_none()
            && self.incoming_binding.is_none()
            && self.expected_publication.is_none()
            && self.begin_error.is_none()
            && self.core.as_ref().is_some_and(|core| {
                core.uncollected.is_none() && confirmation.binding.matches(core)
            })
            && self.qualifies(confirmation.active.notice())
    }
    fn bindings_match(&self) -> bool {
        let Some(core) = self.core.as_ref() else {
            return false;
        };
        let Some(plan) = self
            .program
            .as_ref()
            .and_then(|program| program.outcome().as_ref().ok())
            .map(|program| program.plan().id())
        else {
            return false;
        };
        match &self.acknowledgement {
            Some(NativeAcknowledgement::Initial(receipt, binding)) => {
                binding.plan == plan
                    && binding.matches(core)
                    && matches!(receipt.outcome, SessionOutcome::Applied { .. })
            }
            Some(NativeAcknowledgement::Replacement(receipt, expected, binding)) => {
                binding.plan == plan
                    && binding.matches(core)
                    && receipt.id == *expected
                    && receipt.plan == binding.plan
                    && matches!(receipt.outcome, PlanReplacementOutcome::Installed(_))
            }
            None => false,
        }
    }
    pub(super) fn close(&mut self) -> std::result::Result<(), NativePreparationError> {
        let Some(core) = self.core.as_mut() else {
            return Ok(());
        };
        core.control.close_admission();
        if let Some(mut packet) = self.packet.take() {
            // Outcome precedes stage: Refused can still have a Ready payload.
            if packet.outcome().is_some() {
                self.packet = Some(packet);
            } else if packet.is_rendering_transition() {
                let result = core
                    .audio
                    .interrupt_running_reset_after_quiescence(&mut packet);
                self.packet = Some(packet);
                result?;
            } else {
                match core.control.cancel_replacement(packet) {
                    Ok(receipt) => {
                        self.finish_replacement(receipt)?;
                    }
                    Err((packet, error)) => {
                        self.packet = Some(packet);
                        return Err(error.into());
                    }
                }
            }
        }
        self.core
            .as_mut()
            .ok_or(NativePreparationError::State(
                "native close lost its Core owners",
            ))?
            .audio
            .close_after_quiescence()?;
        Ok(())
    }
    pub(super) fn release_runtime(&mut self) -> std::result::Result<(), NativePreparationError> {
        if self.packet.is_some()
            || self.incoming.is_some()
            || self.incoming_reservation.is_some()
            || self.collected.is_some()
            || self.unreconciled
            || self.core.as_ref().is_some_and(|core| {
                core.uncollected.is_some()
                    || core.control.has_outstanding()
                    || core.control.has_replacements()
                    || core.audio.has_retained_commands()
                    || core.audio.pcm_capture().is_some()
            })
        {
            return Err(NativePreparationError::State(
                "native runtime still retains unresolved Core or source owners",
            ));
        }
        self.core = None;
        self.program = None;
        self.reservation = None;
        self.acknowledgement = None;
        self.begin_error = None;
        Ok(())
    }
    pub(super) fn runtime_released(&self) -> bool {
        self.core.is_none()
            && self.packet.is_none()
            && self.program.is_none()
            && self.incoming.is_none()
            && self.reservation.is_none()
            && self.incoming_reservation.is_none()
            && self.collected.is_none()
            && self.expected_publication.is_none()
            && self.incoming_binding.is_none()
            && self.begin_error.is_none()
            && !self.unreconciled
    }
    pub(super) fn has_retained_pcm(&self) -> bool {
        self.core
            .as_ref()
            .is_some_and(|core| core.audio.pcm_capture().is_some())
    }
}

type RenderedPacket = (
    Box<PreparedPlanReplacement>,
    std::result::Result<(), NativeRenderError>,
    Option<PlanReplacementError>,
);
fn render_packet(
    audio: &mut SessionAudio,
    mut packet: Box<PreparedPlanReplacement>,
    output: &mut AudioBlockMut<'_>,
) -> RenderedPacket {
    if packet.is_rendering_transition() {
        let result = audio
            .render_running_replacement(&mut packet, output.reborrow())
            .map_err(NativeRenderError::Render);
        return (packet, result, None);
    }
    if let Some(outcome) = packet.outcome() {
        let result = if matches!(
            outcome,
            PlanReplacementOutcome::Interrupted(_)
                | PlanReplacementOutcome::Refused(PlanReplacementRefusal::Unavailable)
        ) {
            Err(NativeRenderError::Faulted)
        } else {
            audio
                .render(output.reborrow())
                .map_err(NativeRenderError::Render)
        };
        return (packet, result, None);
    }
    let prefix = match audio.frames_until_running_boundary(&packet) {
        Ok(frames) => usize::try_from(frames.as_u64())
            .unwrap_or(usize::MAX)
            .min(output.frames()),
        // A late/invalid packet still reaches the actual Core refusal receipt.
        Err(_) => 0,
    };
    if prefix != 0 && prefix == output.frames() {
        let result = audio
            .render(output.reborrow())
            .map_err(NativeRenderError::Render);
        return (packet, result, None);
    }
    let tail = if prefix == 0 {
        output.reborrow()
    } else {
        let (head, tail) = match output.reborrow().split_at_frame(prefix) {
            Ok(parts) => parts,
            Err(_) => return (packet, Err(NativeRenderError::Transition), None),
        };
        if let Err(error) = audio.render(head) {
            return (packet, Err(NativeRenderError::Render(error)), None);
        }
        tail
    };
    packet = match audio.begin_running_replacement(packet) {
        Ok(packet) => packet,
        Err((packet, error)) => return (packet, Err(NativeRenderError::Transition), Some(error)),
    };
    let result = if packet.is_rendering_transition() {
        audio
            .render_running_replacement(&mut packet, tail)
            .map_err(NativeRenderError::Render)
    } else if matches!(
        packet.outcome(),
        Some(PlanReplacementOutcome::Refused(
            PlanReplacementRefusal::Unavailable
        ))
    ) {
        Err(NativeRenderError::Faulted)
    } else {
        audio.render(tail).map_err(NativeRenderError::Render)
    };
    (packet, result, None)
}

#[cfg(test)]
mod binding_tests {
    use super::*;
    use crate::tests::owned_patch_cases::{capture, fixture, limits, profile, requests};

    #[test]
    fn prepared_binding_rejects_a_different_paid_program_and_an_actual_foreign_epoch() {
        let storage = RuntimeStorage::new(RuntimeStorageLimits {
            bytes: RuntimeBytes::new(u64::MAX),
            programs: RuntimeProgramLimit::try_new(3).unwrap(),
        });
        let (data, assets) = fixture();
        let snapshot = capture(data, assets);
        let selected = requests(&snapshot);
        let program = ManagedNativeProgram::compile(
            &storage,
            &snapshot,
            &selected,
            profile(),
            limits(),
            MixPolicy::FloatHeadroom,
        )
        .unwrap();
        let mut grant =
            NativeActivationGrant::reserve(&program, profile(), super::super::tests::transfers())
                .unwrap();
        grant
            .reservation
            .reserve_more(bytes::<NativeFamilyOwners>().unwrap())
            .unwrap();
        let (control, audio) = NativeSession::prepare_pair(&program, &grant).unwrap();
        let mut family = NativeFamilyOwners::initial(
            NativeSession {
                control,
                audio,
                uncollected: None,
                start_receipt: None,
                program,
                reservation: grant.reservation,
            },
            NativeFailureControl::Disabled,
        );
        family
            .render(
                AudioBlockMut::new(
                    &mut [0.0; 512],
                    256,
                    perty_engine::quantities::ChannelLayout::Stereo,
                )
                .unwrap(),
            )
            .unwrap();
        assert!(family.collect_started().unwrap());
        assert!(matches!(
            family.take_collected(),
            Some(NativeCollected::Initial(SessionOutcome::Applied { .. }))
        ));
        family.promote_initial().unwrap();
        assert!(family.bindings_match());
        let mut other = Some(
            ManagedNativeProgram::compile(
                &storage,
                &snapshot,
                &selected,
                profile(),
                limits(),
                MixPolicy::FloatHeadroom,
            )
            .unwrap(),
        );
        // Hold both real grants throughout each negative control. A structural
        // match alone is never asserted to be a coordinator/native confirmation.
        std::mem::swap(&mut family.program, &mut other);
        assert!(!family.bindings_match());
        std::mem::swap(&mut family.program, &mut other);
        assert!(family.bindings_match());
        let other_grant = NativeActivationGrant::reserve(
            other.as_ref().unwrap(),
            profile(),
            super::super::tests::transfers(),
        )
        .unwrap();
        let (other_control, other_audio) =
            NativeSession::prepare_pair(other.as_ref().unwrap(), &other_grant).unwrap();
        let original = match family.acknowledgement.as_mut().unwrap() {
            NativeAcknowledgement::Initial(_, binding) => {
                let original = *binding;
                binding.epoch = other_audio.epoch();
                original
            }
            NativeAcknowledgement::Replacement(..) => panic!("initial fixture"),
        };
        assert!(!family.bindings_match());
        if let Some(NativeAcknowledgement::Initial(_, binding)) = family.acknowledgement.as_mut() {
            *binding = original;
        }
        assert!(family.bindings_match());
        drop((other_control, other_audio));
        drop(other_grant);
        drop(other);
        // Same plan, different actual control epoch: this isolates the control
        // epoch check without letting either plan-ID or audio-epoch check fire.
        let current = family.program.as_ref().unwrap();
        let transfers = super::super::tests::transfers();
        let quote = NativeSessionQuote::for_program(current, profile(), transfers).unwrap();
        let extra_grant = NativeActivationGrant {
            plan: current.outcome().as_ref().unwrap().plan().id(),
            profile: profile(),
            limits: transfers,
            reservation: current.reserve_native(quote.construction).unwrap(),
        };
        let (mut different_epoch_control, extra_audio) =
            NativeSession::prepare_pair(current, &extra_grant).unwrap();
        std::mem::swap(
            &mut family.core.as_mut().unwrap().control,
            &mut different_epoch_control,
        );
        assert!(!family.bindings_match());
        std::mem::swap(
            &mut family.core.as_mut().unwrap().control,
            &mut different_epoch_control,
        );
        assert!(family.bindings_match());
        drop((different_epoch_control, extra_audio));
        drop(extra_grant);
        family.close().unwrap();
        family.release_runtime().unwrap();
        assert!(family.runtime_released());
        assert!(storage.snapshot().is_empty());
    }
}
