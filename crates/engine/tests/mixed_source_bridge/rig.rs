//! The joined two-source rig.
use super::*;

pub(super) struct Rig {
    pub(super) mixed_layout: ChannelLayout,
    pub(super) raw: RawOwner,
    pub(super) producers: [Option<SourceProducer>; 2],
    pub(super) inboxes: [SourceInbox; 2],
    pub(super) retries: [Option<SourceRetryToken>; 2],
    pub(super) control: MixedBridgeControl,
    /// Both audio halves; a threaded test moves the callback to its audio thread.
    pub(super) callback: Option<HostCallback>,
    pub(super) control_port: ControlPort,
    /// The raw packet ring's control end and a packet a full ring refused.
    pub(super) raw_packets: ObservedProducer<LoopTransferPacket>,
    pub(super) raw_unsent: Option<LoopTransferPacket>,
    pub(super) raw_publisher: MixedRawPublisher,
    /// Optional control-side custody trace, recorded only after a successful ring push.
    /// Prefix tests use it to distinguish raw admission from delivery to the callback.
    pub(super) raw_queued_inputs: Option<Vec<InputEventId>>,
    pub(super) raw_completions: HeapCons<LoopTransferCompletion>,
    pub(super) raw_packet_peak: QueuePeak,
    pub(super) raw_completion_peak: QueuePeak,
    raw_command_peak: QueuePeak,
    raw_action_peak: QueuePeak,
    source_peaks: [MixedTransferPlaces; 2],
    stage_peaks: [CellPeaks; 2],
    raw_input_peaks: [CellPeaks; 2],
    pub(super) callback_observations: Option<Vec<callback_probe::Observation>>,
    /// While set, step 2b sends raw nothing: a stalled raw path whose packets reach raw
    /// audio only after it rendered their stamps. Sound never reads it.
    pub(super) raw_withheld: bool,
    /// A collected late recorder outcome is the only raw self-halt this first host
    /// shape treats as raw-only. Other causes must stop the whole host.
    pub(super) raw_policy: MixedRawPolicy,
    /// Raw errors without a trustworthy receipt classification, published by either
    /// the callback or the control packet-preparation path.
    raw_aux_terminal: Arc<AtomicBool>,
    raw_aux_reported: bool,
    raw_packet_errors: Vec<InputCaptureError>,
    /// The sources' halt. Only a host-wide terminal fault requests it, always before the
    /// raw owner's halt. A raw halt without it awaits classification from its receipts.
    pub(super) host_halt: SourceHostHalt,
    /// Every source packet the host handed on, messages and frontiers, in ring order.
    pub(super) admitted: Vec<Admitted>,
    /// Every frontier handed to the bridge and its answer.
    pub(super) frontiers: Vec<(MixedSourcePacketId, Result<(), MixedBridgeError>)>,
    /// Raw refusals while raw capture ran: the source, the original and the reason.
    pub(super) raw_refused: Vec<(usize, InputObservation, InputError)>,
    /// Pre-ring producer failures the host reported.
    pub(super) pre_ring: Vec<(usize, InputObservation, InputError)>,
    /// The raw owner's answer to each reported pre-ring failure.
    pub(super) pre_ring_recorded: Vec<Result<(), InputError>>,
    /// Observations a source producer refused because the host had halted.
    pub(super) halted_sends: Vec<(usize, InputObservation)>,
    /// Raw receipts collected while the host ran.
    pub(super) receipts: Vec<RawReceipt>,
    /// Raw control errors: packet preparation and completion collection.
    pub(super) raw_errors: Vec<String>,
    /// Command outcomes are distinct from source receipts and retain their raw IDs.
    raw_command_outcomes: Vec<(LoopTransferId, LoopTransferOutcome)>,
    raw_unexpected_command: bool,
    raw_join_in_progress: bool,
    raw_play_id: LoopTransferId,
    /// A collection refusal returns the exact completion; it remains owned here.
    pub(super) raw_collect_refusals: Vec<Box<(LoopTransferCompletion, LoopTransferError)>>,
    raw_cancel_refusals: Vec<(LoopTransferPacket, LoopTransferError)>,
    raw_receipt_errors: Vec<(ConnectionGeneration, InputError)>,
    pub(super) settled: Vec<(MixedSourcePacketId, Settled)>,
    /// Collected host Panic reports, which name no source packet.
    pub(super) panics: Vec<MixedBridgeReport>,
    pub(super) forwarded: Vec<MixedPumpStep>,
    pub(super) errors: Vec<MixedBridgeError>,
    pub(super) waits: Vec<MixedBridgeWait>,
    pub(super) rendered: Vec<f32>,
    pub(super) callbacks: Vec<(usize, usize, Result<(), MixedHostRenderError>)>,
    pub(super) raw_callbacks: Vec<bool>,
    /// Whether source packets reach the bridge; see [`Setup::bridge`].
    bridge: bool,
    /// Every committed reset's retired control and old port, oldest first, until its
    /// owner retires from the wrapper and joins.
    pub(super) reset_old: Vec<(MixedBridgeRetiredControl, ControlPort)>,
    /// Retired owners joined while the host ran, oldest first.
    pub(super) retired_resets: Vec<MixedBridgeRetiredTeardown>,
}

pub(super) struct Setup {
    pub(super) cells: usize,
    pub(super) peer_wait: u64,
    pub(super) commands: Commands,
    pub(super) results: Results,
    pub(super) raw_cells: u32,
    pub(super) raw_ring: MixedTransferPlaces,
    pub(super) raw_completion_ring: MixedTransferPlaces,
    pub(super) raw_commands: SessionCommandCapacity,
    pub(super) raw_actions: SessionSourceCapacity,
    pub(super) raw_action_bytes: PreparedBytes,
    /// The held onsets per source the bridge is told about; `None` declares the source
    /// ring's own bound.
    pub(super) declared_holds: Option<usize>,
    /// Whether the host hands source packets to the bridge at all. Without it the host
    /// is a raw-only reference: the same rings, raw owner and callbacks, no sound path.
    pub(super) bridge: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            cells: 8,
            peer_wait: 4_096,
            commands: HostQueue::new(places()),
            results: HostQueue::new(places()),
            raw_cells: 136,
            raw_ring: MixedTransferPlaces::new(RAW_RING),
            raw_completion_ring: MixedTransferPlaces::new(RAW_RING),
            raw_commands: SessionCommandCapacity::new(4).expect("commands"),
            raw_actions: SessionSourceCapacity::new(256).expect("actions"),
            raw_action_bytes: PreparedBytes::measured(262_144),
            declared_holds: None,
            bridge: true,
        }
    }
}

/// Every onset a source ring accepts reserves its release place, up to this bound.
pub(super) fn source_holds() -> MixedTransferPlaces {
    MixedTransferPlaces::new(source_custody::MAX_RESERVED_NOTES)
}

pub(super) fn arm_at(
    raw: &RawOwner,
    setup: Setup,
    requested: SampleTime,
) -> MixedBridgeArmed<Commands, Results> {
    let (prepared, candidate) = prepared_at(requested);
    arm_prepared(raw, setup, prepared, candidate, profile())
}

pub(super) fn arm_prepared(
    raw: &RawOwner,
    setup: Setup,
    prepared: MixedJoinedPrepared,
    candidate: MixedStampedCandidate,
    sound_profile: HostProfile,
) -> MixedBridgeArmed<Commands, Results> {
    let held_onsets = setup
        .declared_holds
        .map_or_else(source_holds, MixedTransferPlaces::new);
    raw.queue_owners.borrow_mut().push(OwnerQueuePeaks {
        commands: setup.commands.peak.clone(),
        results: setup.results.peak.clone(),
    });
    prepared
        .arm_bridge_rehearsal(
            candidate,
            &sound_profile,
            MixedTransferSources::new(raw.generations[FIRST], raw.generations[SECOND])
                .expect("distinct sources"),
            MixedTransferFence {
                stage_cells: MixedTransferPlaces::new(setup.cells),
                held_onsets,
                peer_wait: FrameCount::new(setup.peer_wait),
            },
            setup.commands,
            setup.results,
        )
        .expect("bridge arms")
}

/// Places in each raw packet and completion ring.
const RAW_RING: usize = 64;

impl Rig {
    pub(super) fn new(setup: Setup) -> Self {
        let (prepared, candidate) = prepared();
        Self::with_prepared(setup, prepared, candidate, profile())
    }

    pub(super) fn with_prepared(
        setup: Setup,
        prepared: MixedJoinedPrepared,
        candidate: MixedStampedCandidate,
        sound_profile: HostProfile,
    ) -> Self {
        let mut raw = raw_owner_with_budgets(
            setup.raw_cells,
            sound_profile.capabilities().sample_rate(),
            sound_profile.capabilities().maximum_block_size(),
            setup.raw_commands,
            setup.raw_actions,
            setup.raw_action_bytes,
        );
        let raw_ring = setup.raw_ring.get();
        let raw_completion_ring = setup.raw_completion_ring.get();
        let bridge = setup.bridge;
        let MixedBridgeArmed {
            control,
            audio,
            control_port,
            audio_port,
        } = arm_prepared(&raw, setup, prepared, candidate, sound_profile);
        let mixed_layout = sound_profile.capabilities().channel_layout();
        let host_halt = SourceHostHalt::new();
        let (first, first_inbox) =
            SourceInbox::prepare(raw.generations[FIRST], host_halt.clone(), raw.clocks[FIRST]);
        let (second, second_inbox) = SourceInbox::prepare(
            raw.generations[SECOND],
            host_halt.clone(),
            raw.clocks[SECOND],
        );
        let raw_packet_peak = QueuePeak::new();
        let raw_completion_peak = QueuePeak::new();
        let raw_command_peak = QueuePeak::new();
        let raw_action_peak = QueuePeak::new();
        let (raw_packets, packets) = HeapRb::new(raw_ring).split();
        let (completions, raw_completions) = HeapRb::new(raw_completion_ring).split();
        let mut raw_packets = ObservedProducer {
            ring: raw_packets,
            peak: raw_packet_peak.clone(),
        };
        let completions = ObservedProducer {
            ring: completions,
            peak: raw_completion_peak.clone(),
        };
        let raw_aux_terminal = Arc::new(AtomicBool::new(false));
        // The raw recorder plays from the first sample, as the mixed half does.
        let play = raw
            .control
            .prepare_command(SampleTime::ZERO, SessionCommand::Play)
            .expect("raw play");
        let raw_play_id = play.id();
        assert!(raw_packets.try_push(play).is_ok(), "an empty ring");
        let callback = HostCallback {
            maximum_block: sound_profile.capabilities().maximum_block_size(),
            mixed_layout,
            mixed: Some(MixedHostAudio::Direct(Box::new(audio), audio_port)),
            raw: raw.audio.take().expect("raw audio half"),
            raw_halt: raw.halt.clone(),
            host_halt: host_halt.clone(),
            raw_aux_terminal: Arc::clone(&raw_aux_terminal),
            raw_terminal_error: None,
            raw_command_peak: raw_command_peak.clone(),
            raw_action_peak: raw_action_peak.clone(),
            raw_usage_error: None,
            packets,
            completions,
            refused: None,
            failed: None,
            scratch: vec![0.0; BLOCK as usize],
        };
        let raw_publisher =
            MixedRawPublisher::new(&raw.control, control.sources()).expect("bound raw publisher");
        let raw_policy =
            MixedRawPolicy::new(&raw.control, control.sources()).expect("bound raw classification");
        let mut rig = Self {
            mixed_layout,
            raw,
            producers: [Some(first), Some(second)],
            inboxes: [first_inbox, second_inbox],
            retries: [None, None],
            control,
            callback: Some(callback),
            control_port,
            raw_packets,
            raw_unsent: None,
            raw_publisher,
            raw_queued_inputs: None,
            raw_completions,
            raw_packet_peak,
            raw_completion_peak,
            raw_command_peak,
            raw_action_peak,
            source_peaks: [MixedTransferPlaces::NONE; 2],
            stage_peaks: [CellPeaks::empty(); 2],
            raw_input_peaks: [CellPeaks::empty(); 2],
            callback_observations: None,
            raw_withheld: false,
            raw_policy,
            raw_aux_terminal,
            raw_aux_reported: false,
            raw_packet_errors: Vec::new(),
            host_halt,
            admitted: Vec::new(),
            frontiers: Vec::new(),
            raw_refused: Vec::new(),
            pre_ring: Vec::new(),
            pre_ring_recorded: Vec::new(),
            halted_sends: Vec::new(),
            receipts: Vec::new(),
            raw_errors: Vec::new(),
            raw_command_outcomes: Vec::new(),
            raw_unexpected_command: false,
            raw_join_in_progress: false,
            raw_play_id,
            raw_collect_refusals: Vec::new(),
            raw_cancel_refusals: Vec::new(),
            raw_receipt_errors: Vec::new(),
            settled: Vec::new(),
            panics: Vec::new(),
            forwarded: Vec::new(),
            errors: Vec::new(),
            waits: Vec::new(),
            rendered: Vec::new(),
            callbacks: Vec::new(),
            raw_callbacks: Vec::new(),
            bridge,
            reset_old: Vec::new(),
            retired_resets: Vec::new(),
        };
        // Each input's start fence must reach raw audio before the first callback.
        rig.forward_raw();
        rig.observe_raw_inputs();
        rig
    }

    pub(super) fn generation(&self, source: usize) -> ConnectionGeneration {
        self.raw.generations[source]
    }

    pub(super) fn producer(&mut self, source: usize) -> &mut SourceProducer {
        self.producers[source].as_mut().expect("producer present")
    }

    /// Source thread `source` publishes one observation. A full ring keeps the owned
    /// token for a retry; a halted host keeps the observation for teardown; any other
    /// refusal is a test failure.
    pub(super) fn send(&mut self, source: usize, observation: InputObservation) {
        assert!(
            self.retries[source].is_none(),
            "retry the owned token first"
        );
        match self.producer(source).submit_owned(observation) {
            Ok(_) => {}
            Err(SourceOwnedSendError::Retry(token)) => self.retries[source] = Some(token),
            Err(SourceOwnedSendError::Refused(source_custody::SourceSendError::Halted(
                observation,
            ))) => self.halted_sends.push((source, observation)),
            Err(other) => panic!("source {source} refused {observation:?}: {other}"),
        }
        self.source_peaks[source] = MixedTransferPlaces::new(
            self.source_peaks[source]
                .get()
                .max(self.inboxes[source].occupied_len()),
        );
    }

    pub(super) fn send_all(&mut self, source: usize, observations: &[InputObservation]) {
        for &observation in observations {
            self.send(source, observation);
        }
    }

    /// Only a collected late recorder outcome may interrupt raw capture alone.
    pub(super) fn raw_interrupted(&self) -> bool {
        self.raw.halt.is_requested()
            && !self.host_halt.is_requested()
            && self
                .raw_policy
                .decision()
                .is_some_and(|decision| decision == RawHaltClass::Late)
    }

    /// A host-wide terminal fault: stop both sources, then raw capture.
    pub(super) fn halt_host(&self) {
        self.host_halt.request();
        self.raw.halt.request_invalid();
    }

    /// Reconcile a raw halt after collecting all currently available receipts, and
    /// before offering another source packet. Unknown causes are source-neutral.
    pub(super) fn reconcile_raw_halt(&mut self) {
        if self.raw_aux_terminal.load(Ordering::Acquire) {
            self.raw_policy.terminal_failure();
            self.halt_host();
            if !self.raw_aux_reported {
                self.raw_aux_reported = true;
                if self.bridge {
                    self.errors.push(self.control.report_raw_self_halt());
                }
            }
            return;
        }
        if self.raw.halt.is_requested() && !self.host_halt.is_requested() && !self.raw_interrupted()
        {
            self.raw_policy.terminal_failure();
            self.halt_host();
            if self.bridge {
                self.errors.push(self.control.report_raw_self_halt());
            }
        }
    }

    /// Steps 1 and 2 of the control loop for both sources: resolve producer failures,
    /// then offer every ring head to raw while raw capture runs and hand the packet to
    /// the bridge under its source ID. Once raw capture has interrupted itself, the
    /// host offers raw nothing for either source and still hands every packet on. Step
    /// 2b then sends every raw packet the raw owner can prepare.
    pub(super) fn stage_all(&mut self) {
        // The previous callback may have requested raw halt. Settle its exact result
        // before deciding whether the halt is the one allowed raw-only cause.
        self.collect_raw();
        self.reconcile_raw_halt();
        for source in [FIRST, SECOND] {
            let generation = self.generation(source);
            if let Some((observation, reason)) = self.inboxes[source].unresolved_failure() {
                let recorded =
                    self.raw
                        .control
                        .record_pre_ring_failure(generation, observation, reason);
                self.pre_ring_recorded.push(recorded);
                self.inboxes[source].resolve_failure();
                self.halt_host();
                let fault = if reason == InputError::SourceQueueFull {
                    MixedSourceFault::RetryExpired
                } else {
                    MixedSourceFault::PreRing(reason)
                };
                self.pre_ring.push((source, observation, reason));
                if self.bridge {
                    self.errors
                        .push(self.control.report_source_fault(generation, fault));
                }
            }
            while let Some(head) = self.inboxes[source].peek_handoff() {
                if !self.hand_on(source, head) {
                    break;
                }
                let committed = self.inboxes[source].commit_handoff(head);
                assert_eq!(committed, Ok(head), "the sole consumer commits its head");
            }
        }
        self.forward_raw();
    }

    /// One ring head: raw first while it runs, then the bridge. A raw refusal while raw
    /// capture runs is terminal for the host, and the packet goes nowhere else.
    fn hand_on(&mut self, source: usize, head: SourceHandoff) -> bool {
        self.reconcile_raw_halt();
        if self.host_halt.is_requested() {
            return false;
        }
        let generation = self.generation(source);
        let observation = head.observation();
        let queue = head.stamp().queue();
        let packet = MixedSourcePacketId::new(queue.generation(), queue.serial())
            .expect("the source ring issues nonzero serials");
        if self.bridge {
            return self.hand_on_mixed(source, packet, observation);
        }
        let raw = if self.raw_interrupted() {
            RawAdmission::Interrupted
        } else {
            match self.raw.control.offer_observation(generation, observation) {
                Ok(id) => RawAdmission::Admitted {
                    id,
                    link: self
                        .raw
                        .control
                        .matched_onset(id)
                        .expect("admission-time link"),
                },
                // Raw capture interrupted itself between the check and the offer.
                Err((_, InputError::State)) if self.raw.halt.is_requested() => {
                    self.reconcile_raw_halt();
                    if self.host_halt.is_requested() {
                        return false;
                    }
                    RawAdmission::Interrupted
                }
                Err((original, error)) => {
                    self.raw_refused.push((source, original, error));
                    self.halt_host();
                    if self.bridge {
                        self.errors.push(self.control.report_source_fault(
                            generation,
                            MixedSourceFault::RawAdmission(error),
                        ));
                    }
                    return true;
                }
            }
        };
        self.observe_raw_inputs();
        self.admitted.push(Admitted {
            source,
            packet,
            observation,
            raw,
        });
        true
    }

    fn hand_on_mixed(
        &mut self,
        source: usize,
        packet: MixedSourcePacketId,
        observation: InputObservation,
    ) -> bool {
        let routed = self
            .control
            .route_raw_first(&mut self.raw.control, &self.raw_policy, packet, observation)
            .map_err(|refusal| *refusal);
        match routed {
            Ok(receipt) => {
                self.observe_raw_inputs();
                let raw = receipt.raw.map_or(RawAdmission::Interrupted, |admission| {
                    RawAdmission::Admitted {
                        id: admission.id(),
                        link: admission.matched_onset(),
                    }
                });
                self.admitted.push(Admitted {
                    source,
                    packet,
                    observation,
                    raw,
                });
                match receipt.sound {
                    MixedRoutedSound::Message(staged) => {
                        self.observe_stage();
                        if staged != Ok(MixedStaged::Staged) {
                            self.settled.push((packet, Settled::Stage(staged)));
                        }
                    }
                    MixedRoutedSound::Frontier(advanced) => self.frontiers.push((packet, advanced)),
                }
                true
            }
            Err(MixedInputRefusal::Raw {
                observation,
                error,
                fault,
            }) => {
                self.raw_policy.terminal_failure();
                self.raw_refused.push((source, observation, error));
                self.errors.push(fault);
                self.halt_host();
                true
            }
            Err(MixedInputRefusal::Halted { fault, .. }) => {
                self.raw_policy.terminal_failure();
                self.errors.push(fault);
                self.halt_host();
                false
            }
            Err(error @ MixedInputRefusal::Metadata { .. }) => {
                panic!("fresh raw admission metadata failed: {error}")
            }
        }
    }

    /// A preparation error has no reliable late classification from its receipt.
    pub(super) fn record_raw_packet_error(&mut self, error: InputCaptureError) {
        self.raw_errors.push(format!("prepare: {error:?}"));
        self.raw_packet_errors.push(error);
        self.raw_aux_terminal.store(true, Ordering::Release);
        self.reconcile_raw_halt();
    }

    /// Step 2b: send the retained packet first, then every packet the raw owner prepares,
    /// until the ring is full or the raw owner has none eligible. A withheld raw path
    /// sends nothing.
    fn forward_raw(&mut self) {
        if self.raw_withheld {
            return;
        }
        loop {
            let packet = match self.raw_unsent.take() {
                Some(packet) => packet,
                None => match self.raw.control.next_packet() {
                    Ok(Some(packet)) => packet,
                    Ok(None) => return,
                    Err(error) => {
                        self.record_raw_packet_error(error);
                        return;
                    }
                },
            };
            let input = self
                .raw_queued_inputs
                .as_ref()
                .and_then(|_| self.raw.control.packet_input_id(&packet));
            match self
                .raw_publisher
                .send(&self.raw.control, &mut self.raw_packets, packet)
            {
                Ok(()) => {}
                Err(MixedRawSendRefusal::Full(packet)) => {
                    self.raw_unsent = Some(packet);
                    return;
                }
                Err(MixedRawSendRefusal::Invalid { packet, error }) => {
                    self.raw_unsent = Some(packet);
                    self.record_raw_packet_error(InputCaptureError::Input(error));
                    return;
                }
            }
            if let (Some(queued), Some(input)) = (&mut self.raw_queued_inputs, input) {
                queued.push(input);
            }
        }
    }

    pub(super) fn settle_raw(&mut self, completion: LoopTransferCompletion) {
        match self.raw.control.collect(completion) {
            Ok(Some((id, outcome))) => {
                let prior_halt = self.host_halt.is_requested() || self.raw.halt.is_requested();
                let applied_play = id == self.raw_play_id
                    && matches!(
                        &outcome,
                        LoopTransferOutcome::Command(receipt)
                            if receipt.boundary.command == SessionCommand::Play
                                && matches!(receipt.outcome, SessionOutcome::Applied { .. })
                    );
                let cancelled_play = id == self.raw_play_id
                    && matches!(
                        &outcome,
                        LoopTransferOutcome::Command(receipt)
                            if receipt.boundary.command == SessionCommand::Play
                                && receipt.outcome == SessionOutcome::Cancelled
                    )
                    && (prior_halt || self.raw_join_in_progress);
                self.raw_command_outcomes.push((id, outcome));
                if !applied_play && !cancelled_play {
                    self.raw_unexpected_command = true;
                    self.raw_aux_terminal.store(true, Ordering::Release);
                    self.reconcile_raw_halt();
                }
            }
            Ok(None) => {}
            Err(error) => {
                self.raw_errors.push(format!("collect: {:?}", error.1));
                self.raw_collect_refusals.push(error);
                self.raw_aux_terminal.store(true, Ordering::Release);
                self.reconcile_raw_halt();
            }
        }
    }

    /// Step 4b: collect raw completions, then every raw receipt now complete.
    pub(super) fn collect_raw(&mut self) {
        while let Some(completion) = self.raw_completions.try_pop() {
            self.settle_raw(completion);
        }
        for source in [FIRST, SECOND] {
            let generation = self.generation(source);
            loop {
                let receipt = match self.raw.control.collect_input(generation) {
                    Ok(Some(receipt)) => receipt,
                    Ok(None) => break,
                    Err(error) => {
                        self.raw_receipt_errors.push((generation, error));
                        self.raw_aux_terminal.store(true, Ordering::Release);
                        break;
                    }
                };
                if raw_halt_class(&receipt.outcome).is_some() {
                    let known_admission = self
                        .admitted
                        .iter()
                        .any(|admitted| admitted.raw_id() == Some(receipt.id));
                    if known_admission {
                        self.raw_policy
                            .observe(receipt.id.generation(), &receipt.outcome)
                            .expect("correlated raw outcome");
                    } else {
                        self.raw_policy.terminal_failure();
                    }
                }
                self.receipts.push(receipt.into());
            }
        }
        self.reconcile_raw_halt();
    }

    /// Step 3: pump until the bridge is idle or faults.
    pub(super) fn pump(&mut self) {
        self.pump_until(|_| false);
    }

    pub(super) fn pump_until(&mut self, stop: impl Fn(&Self) -> bool) {
        if !self.bridge {
            return;
        }
        while !stop(self) {
            let step = self.control.pump(&mut self.control_port);
            self.observe_stage();
            match step {
                Ok(MixedPumpStep::Idle(wait)) => {
                    self.waits.push(wait);
                    return;
                }
                Ok(MixedPumpStep::Split { packet, split }) => {
                    self.settled.push((packet, Settled::Pump(split)));
                }
                Ok(step) => self.forwarded.push(step),
                Err(error) => {
                    self.errors.push(error);
                    return;
                }
            }
        }
    }

    /// Step 4: collect every raw completion and receipt, then every bridge result.
    pub(super) fn collect(&mut self) {
        self.collect_raw();
        if !self.bridge {
            return;
        }
        for (retired, port) in &mut self.reset_old {
            loop {
                match retired.collect(port) {
                    Ok(Some(report)) => self.settled.push((
                        report.packet().expect("a retired arm carries no Panic"),
                        Settled::Report(report),
                    )),
                    Ok(None) => break,
                    Err(error) => {
                        self.errors.push(error);
                        return;
                    }
                }
            }
        }
        loop {
            match self.control.collect(&mut self.control_port) {
                Ok(Some(report)) => match report.packet() {
                    Some(packet) => self.settled.push((packet, Settled::Report(report))),
                    None => self.panics.push(report),
                },
                Ok(None) => return,
                Err(error) => {
                    self.errors.push(error);
                    return;
                }
            }
        }
    }

    fn observe_stage(&mut self) {
        for source in [FIRST, SECOND] {
            let (entries, protected) = self
                .control
                .lane_charge(self.generation(source))
                .expect("bound lane");
            self.stage_peaks[source].observe(entries.get(), protected.get());
        }
    }

    fn observe_raw_inputs(&mut self) {
        for source in [FIRST, SECOND] {
            let pressure = self
                .raw
                .control
                .input(self.generation(source))
                .expect("bound raw input")
                .pressure();
            self.raw_input_peaks[source].observe(
                pressure.occupied().as_usize(),
                pressure.release_reservations().as_usize(),
            );
        }
    }

    pub(super) fn service(&mut self) {
        self.stage_all();
        self.pump();
        self.collect();
    }

    pub(super) fn render(&mut self, frames: usize) -> Result<(), MixedHostRenderError> {
        let mut samples = vec![0.25_f32; frames * self.mixed_layout.channels()];
        let callback = self.callback.as_mut().expect("callback present");
        let rendered = if let Some(observations) = self.callback_observations.as_mut() {
            assert!(
                observations.len() < observations.capacity(),
                "callback observations must be preallocated"
            );
            let (rendered, observation) = callback_probe::observe(|| callback.render(&mut samples));
            observations.push(observation);
            rendered
        } else {
            callback.render(&mut samples)
        };
        self.callbacks
            .push((self.output_frames(), frames, rendered.mixed));
        self.raw_callbacks.push(rendered.raw_ok);
        self.rendered.extend(samples);
        self.reconcile_raw_halt();
        rendered.mixed
    }

    pub(super) fn output_frames(&self) -> usize {
        self.rendered.len() / self.mixed_layout.channels()
    }

    pub(super) fn frame_samples(&self, range: std::ops::Range<usize>) -> &[f32] {
        let channels = self.mixed_layout.channels();
        &self.rendered[range.start * channels..range.end * channels]
    }

    pub(super) fn render_all(&mut self, partition: &[usize]) {
        for &frames in partition {
            let _rendered = self.render(frames);
        }
    }

    pub(super) fn report_of(&self, packet: MixedSourcePacketId) -> Option<MixedBridgeReport> {
        report_in(&self.settled, packet)
    }

    pub(super) fn packet_of(&self, source: usize, frames: u64) -> MixedSourcePacketId {
        packet_in(&self.admitted, source, frames)
    }

    /// Live release holds the direct mixed owner's ingress store has outstanding.
    pub(super) fn holds(&self) -> EventCount {
        match self
            .callback
            .as_ref()
            .expect("callback present")
            .mixed
            .as_ref()
            .expect("mixed owner present")
        {
            MixedHostAudio::Direct(audio, _) => audio.live_holds_outstanding(),
            MixedHostAudio::Reset(_) => panic!("a reset wrapper keeps its owners' stores"),
        }
    }

    /// Render the mixed half's first callback, which opens its output one quantum behind
    /// the engine clock and serves no command yet.
    pub(super) fn prime(&mut self) {
        self.render(Q).expect("start raw capture and mixed plan");
        self.collect();
    }

    /// Stage, pump and collect, render one quantum so audio serves every forwarded
    /// command, then collect its results.
    pub(super) fn step(&mut self) {
        self.service();
        self.render(Q).expect("callback");
        self.collect();
    }

    pub(super) fn messages(&self) -> impl Iterator<Item = &Admitted> {
        self.admitted
            .iter()
            .filter(|admitted| admitted.is_message())
    }

    pub(super) fn settled_of(&self, packet: MixedSourcePacketId) -> Vec<Settled> {
        self.settled
            .iter()
            .filter(|(id, _)| *id == packet)
            .map(|(_, settled)| *settled)
            .collect()
    }

    /// The documented join order: producers return and retire any owned retry, the
    /// callback stops, the raw owner settles and reunites, control joins, then each
    /// inbox is drained and closed. Returns the teardown, every raw receipt and every
    /// observation still in a ring or producer, which no raw owner saw.
    pub(super) fn join(mut self) -> Joined {
        let mut retired = Vec::new();
        for source in [FIRST, SECOND] {
            if let Some(token) = self.retries[source].take() {
                retired.push(
                    self.producer(source)
                        .retire_owned(token)
                        .expect("matching token")
                        .observation(),
                );
            }
            if let Some(pending) = self.producer(source).retire_pending() {
                retired.push(pending.observation());
            }
        }
        let mut callback = self.callback.take().expect("callback returned");
        let halted = self.settle_raw_for_join(&mut callback);
        let host_halted = self.host_halt.is_requested();
        let HostCallback {
            mixed,
            raw: raw_audio,
            raw_terminal_error,
            raw_usage_error,
            ..
        } = callback;
        let queue_owners = self.raw.queue_owners.into_inner();
        let (raw_receipts, raw_join_error) =
            reunite_raw(raw_audio, self.raw.control, self.raw.generations);
        let (mixed, port) = match mixed.expect("mixed owner returned") {
            MixedHostAudio::Direct(mixed, port) => {
                assert!(self.reset_old.is_empty());
                (*mixed, port)
            }
            MixedHostAudio::Reset(mut wrapper) => {
                // Without a committed reset the active owner is still the old one, and the
                // test took any refused successor back itself. Only the latest committed
                // reset can still hold its old owner in the wrapper.
                if !self.reset_old.is_empty() {
                    let retired = wrapper.take_retired().expect("fade completed");
                    join_retired(&mut self.reset_old, &mut self.retired_resets, retired);
                }
                assert!(self.reset_old.is_empty(), "every retired arm joined");
                let (active, secondary) = (*wrapper).into_owners();
                assert!(secondary.is_none());
                active.into_parts()
            }
        };
        let teardown = self
            .control
            .join(mixed, Some(self.control_port), Some(port))
            .expect("bound wrappers join");
        let mut unexamined = Vec::new();
        for source in [FIRST, SECOND] {
            if let Some((_, reason)) = self.inboxes[source].unresolved_failure() {
                assert_eq!(reason, InputError::SourceQueueFull);
                self.inboxes[source].resolve_failure();
            }
            while let Some(head) = self.inboxes[source].peek_handoff() {
                unexamined.push((source, head.observation()));
                let committed = self.inboxes[source].commit_handoff(head);
                assert_eq!(committed, Ok(head), "drained head");
            }
            let producer = self.producers[source].take().expect("producer present");
            assert!(
                self.inboxes[source].close(producer).is_ok(),
                "an empty inbox with a resolved producer closes"
            );
        }
        for (packet, custody) in teardown.held() {
            self.settled.push((*packet, Settled::Held(*custody)));
        }
        let mut receipts = self.receipts;
        receipts.extend(raw_receipts);
        Joined {
            queue_owners,
            raw_packet_peak: self.raw_packet_peak,
            raw_completion_peak: self.raw_completion_peak,
            raw_command_peak: self.raw_command_peak,
            raw_action_peak: self.raw_action_peak,
            source_peaks: self.source_peaks,
            stage_peaks: self.stage_peaks,
            raw_input_peaks: self.raw_input_peaks,
            mixed_layout: self.mixed_layout,
            teardown,
            admitted: self.admitted,
            settled: self.settled,
            receipts,
            raw_halted: halted,
            host_halted,
            raw_errors: self.raw_errors,
            raw_command_outcomes: self.raw_command_outcomes,
            raw_unexpected_command: self.raw_unexpected_command,
            raw_play_id: self.raw_play_id,
            raw_collect_refusals: self.raw_collect_refusals,
            raw_cancel_refusals: self.raw_cancel_refusals,
            raw_receipt_errors: self.raw_receipt_errors,
            raw_join_error,
            raw_packet_errors: self.raw_packet_errors,
            raw_render_error: raw_terminal_error,
            raw_usage_error,
            errors: self.errors,
            unexamined,
            retired,
            halted_sends: self.halted_sends,
            rendered: self.rendered,
            bridge: self.bridge,
            retired_reset: self.retired_resets,
        }
    }

    /// Take the retired old owner back from the wrapper between callbacks, collect what
    /// its old port still holds and join it with its own retired control off-thread. The
    /// wrapper's secondary slot is then empty for the next reset.
    pub(super) fn retire_reset(&mut self) {
        let retired = callback_probe::without_heap(|| self.reset_wrapper().take_retired())
            .expect("fade completed");
        self.collect();
        join_retired(&mut self.reset_old, &mut self.retired_resets, retired);
    }

    /// The raw owner's settlement after callback access ends: raw capture that has not
    /// halted stops, every completion is collected and every undelivered packet is
    /// cancelled. Returns whether raw capture had halted before join, by a host-wide
    /// fault or by interrupting itself.
    fn settle_raw_for_join(&mut self, callback: &mut HostCallback) -> bool {
        let halted = callback.raw_halt.is_requested();
        self.raw_join_in_progress = true;
        if !halted {
            self.raw.halt.request_stop();
        }
        if let Err(error) = callback.raw.synchronize_halt() {
            self.raw_errors.push(format!("halt: {error:?}"));
        }
        while let Some(completion) = self
            .raw_completions
            .try_pop()
            .or_else(|| callback.failed.take())
            .or_else(|| callback.raw.take_completed())
        {
            self.settle_raw(completion);
        }
        let mut unsent: Vec<_> = callback.refused.take().into_iter().collect();
        while let Some(packet) = callback.packets.try_pop() {
            unsent.push(packet);
        }
        unsent.extend(self.raw_unsent.take());
        for packet in unsent {
            if let Err((packet, error)) = self.raw.control.cancel(packet) {
                self.raw_errors.push(format!("cancel: {error:?}"));
                self.raw_cancel_refusals.push((packet, error));
            }
        }
        halted
    }
}

/// Join one retired owner with the retired control its reset's commit returned.
pub(super) fn join_retired(
    reset_old: &mut Vec<(MixedBridgeRetiredControl, ControlPort)>,
    joined: &mut Vec<MixedBridgeRetiredTeardown>,
    retired: MixedBridgeResetRetired<
        HostConsumer<MixedTransferCommand>,
        HostProducer<MixedTransferResult>,
    >,
) {
    let position = reset_old
        .iter()
        .position(|(control, _)| control.receipt() == retired.receipt())
        .expect("the retired owner's reset was committed");
    let (control, old_port) = reset_old.remove(position);
    let (old_audio, old_audio_port) = retired.into_owner().into_parts();
    let teardown = control
        .join(old_audio, Some(old_port), Some(old_audio_port))
        .expect("retired owner joins");
    joined.push(teardown);
}

impl Rig {
    pub(super) fn direct_audio(&mut self) -> &mut MixedTransferAudio {
        match self
            .callback
            .as_mut()
            .expect("callback present")
            .mixed
            .as_mut()
            .expect("mixed owner present")
        {
            MixedHostAudio::Direct(audio, _) => audio,
            MixedHostAudio::Reset(_) => panic!("this host renders its owner directly"),
        }
    }
}

impl Rig {
    /// Move the direct mixed owner into a reset wrapper and schedule its compiled Stop.
    pub(super) fn wrap_for_reset(&mut self, stop: SampleTime) {
        let callback = self.callback.as_mut().expect("callback");
        let MixedHostAudio::Direct(audio, port) = callback.mixed.take().expect("direct owner")
        else {
            panic!("fresh rig is direct");
        };
        let owner = MixedBridgeResetOwner::new(*audio, port).expect("matching audio port");
        let mut wrapper = MixedBridgeResetAudio::new(owner);
        wrapper.schedule_stop(stop).expect("compiled Stop");
        callback.mixed = Some(MixedHostAudio::Reset(Box::new(wrapper)));
    }

    pub(super) fn reset_wrapper(
        &mut self,
    ) -> &mut MixedBridgeResetAudio<
        HostConsumer<MixedTransferCommand>,
        HostProducer<MixedTransferResult>,
    > {
        match self
            .callback
            .as_mut()
            .expect("callback present")
            .mixed
            .as_mut()
            .expect("mixed owner present")
        {
            MixedHostAudio::Reset(wrapper) => wrapper,
            MixedHostAudio::Direct(..) => panic!("this host renders through a reset wrapper"),
        }
    }

    /// Arm a successor bridge for `B`, seal it and offer its audio half to the wrapper.
    /// Returns the successor's control port.
    pub(super) fn seal_and_offer(&mut self, b: SampleTime) -> ControlPort {
        let MixedBridgeArmed {
            control,
            audio,
            control_port,
            audio_port,
        } = arm_at(&self.raw, Setup::default(), b);
        self.control.seal_reset(control, b).expect("sealed bridge");
        assert_eq!(self.control.reset_ready(), Some(b));
        let owner = MixedBridgeResetOwner::new(audio, audio_port).expect("successor port");
        self.reset_wrapper()
            .offer_reset(owner, b)
            .expect("the stopped owner accepts the sealed successor");
        control_port
    }
}
