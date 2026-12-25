//! The sealed successor rig.
use super::*;

pub(super) fn fence() -> MixedTransferFence {
    MixedTransferFence {
        stage_cells: MixedTransferPlaces::new(8),
        held_onsets: MixedTransferPlaces::new(64),
        peer_wait: FrameCount::new(1 << 20),
    }
}

/// A bridge over a fresh arm whose armed transition takes effect at `requested`.
pub(super) fn arm_at(
    requested: SampleTime,
    sources: MixedTransferSources,
    fence: MixedTransferFence,
) -> Armed {
    let profile = history_tests::mixed_profile();
    let depth = MixedJoinedPrepared::transfer_capacity(&profile).get();
    let prepared = history_tests::bound_with_events(true, |note| {
        vec![PlanEvent::new(
            PlanPosition::new(10),
            CompiledPayload::NoteOn {
                slot: note,
                key: history_tests::key(60),
                velocity: Velocity::FULL,
            },
        )]
    });
    let history = prepared
        .prepare_history(requested, PlanPosition::new(10))
        .expect("history");
    let suffix = prepared.prepare_suffix(history).expect("suffix");
    let candidate = prepared.stamp_suffix(suffix).expect("stamp");
    prepared
        .arm_bridge_rehearsal(
            candidate,
            &profile,
            sources,
            fence,
            Ring(HeapRb::new(depth + 1)),
            Ring(HeapRb::new(depth + 1)),
        )
        .expect("bridge arms")
}

/// A fresh successor bridge for `B`: its control half, control port and boxed audio half.
pub(super) fn successor(sources: MixedTransferSources) -> (MixedBridgeControl, ControlPort, Owner) {
    let MixedBridgeArmed {
        control,
        audio,
        control_port,
        audio_port,
    } = arm_at(B, sources, fence());
    let owner = Owner::new(audio, audio_port).expect("the arm's own port");
    (control, control_port, owner)
}

/// The old bridge with its audio half in the reset wrapper, and an armed successor whose
/// parts wait to be sealed and offered.
pub(super) struct ResetRig {
    pub(super) running_reset: bool,
    pub(super) control: MixedBridgeControl,
    /// The live control port: the old arm's until commit, then the successor's.
    pub(super) port: ControlPort,
    pub(super) wrapper: Wrapper,
    pub(super) first: Source,
    pub(super) second: Source,
    pub(super) sources: MixedTransferSources,
    pub(super) next_control: Option<MixedBridgeControl>,
    pub(super) next_port: Option<ControlPort>,
    pub(super) next_owner: Option<Owner>,
}

impl ResetRig {
    pub(super) fn new() -> Self {
        Self::with_running(false)
    }

    pub(super) fn with_running(running_reset: bool) -> Self {
        let first = Source::new("first");
        let second = Source::new("second");
        let sources =
            MixedTransferSources::new(first.generation, second.generation).expect("sources");
        let MixedBridgeArmed {
            control,
            audio,
            control_port,
            audio_port,
        } = arm_at(SampleTime::new(64), sources, fence());
        let mut wrapper = Wrapper::new(Owner::new(audio, audio_port).expect("the arm's own port"));
        if !running_reset {
            assert_eq!(
                wrapper.schedule_stop(STOP),
                Ok(MixedBridgeStopAccepted::Scheduled)
            );
        }
        let (next_control, next_port, next_owner) = successor(sources);
        Self {
            running_reset,
            control,
            port: control_port,
            wrapper,
            first,
            second,
            sources,
            next_control: Some(next_control),
            next_port: Some(next_port),
            next_owner: Some(next_owner),
        }
    }

    pub(super) fn stage(
        &mut self,
        handoff: MixedSourceHandoff,
    ) -> Result<MixedStaged, MixedBridgeError> {
        self.control.stage(handoff)
    }

    /// The second source promises nothing earlier than `frames`.
    pub(super) fn release_peer(&mut self, frames: u64) {
        let (packet, at) = self.second.frontier(frames);
        self.control.advance_frontier(packet, at).expect("frontier");
    }

    pub(super) fn pump(&mut self) -> Result<MixedPumpStep, MixedBridgeError> {
        self.control.pump(&mut self.port)
    }

    pub(super) fn collect(&mut self) -> Vec<MixedBridgeReport> {
        let mut reports = Vec::new();
        while let Some(report) = self.control.collect(&mut self.port).expect("collect") {
            reports.push(report);
        }
        reports
    }

    pub(super) fn render(&mut self, frames: u64) -> Result<(), MixedBridgeResetRenderError> {
        let frames = usize::try_from(frames).expect("block fits");
        let mut samples = vec![0.0_f32; frames];
        let output = AudioBlockMut::new(&mut samples, frames, ChannelLayout::Mono).expect("block");
        self.wrapper.render(output)
    }

    /// Render whole quanta until the live bridge's audio boundary reaches `at`.
    pub(super) fn render_to(&mut self, at: u64) {
        while self.control.audio_boundary() < SampleTime::new(at) {
            self.render(Q).expect("callback");
        }
        assert_eq!(self.control.audio_boundary(), SampleTime::new(at));
    }

    pub(super) fn seal(&mut self) -> Result<(), Box<MixedBridgeSealRefused>> {
        let next = self.next_control.take().expect("an unsealed successor");
        self.control.seal_reset(next, B)
    }

    pub(super) fn offer(&mut self) -> Result<(), MixedBridgeResetRefusal> {
        let owner = self.next_owner.take().expect("an unoffered successor");
        let offered = if self.running_reset {
            self.wrapper.offer_running_reset(owner, B)
        } else {
            self.wrapper.offer_reset(owner, B)
        };
        offered.map_err(|(reason, owner)| {
            self.next_owner = Some(owner);
            reason
        })
    }

    /// Render whole quanta up to `B`, then open it with an eight-frame callback, so an
    /// applied reset is still fading.
    pub(super) fn open_b(&mut self) {
        while self.control.audio_boundary() < B {
            self.render(Q).expect("callback");
        }
        self.render(8).expect("the callback opening B");
        assert!(!matches!(
            self.wrapper.state(),
            MixedBridgeResetState::Pending { .. }
        ));
    }

    pub(super) fn receipt(&self) -> MixedBridgeResetReceipt {
        match self.wrapper.state() {
            MixedBridgeResetState::Fading { receipt, .. }
            | MixedBridgeResetState::Retired(receipt) => receipt,
            other => panic!("no applied reset: {other:?}"),
        }
    }

    /// Commit the applied reset; the live port becomes the successor's.
    pub(super) fn commit(&mut self) -> (MixedBridgeRetiredControl, ControlPort) {
        let retired = self
            .control
            .commit_reset(self.receipt())
            .expect("the applied reset commits");
        let next_port = self.next_port.take().expect("the successor's port");
        (retired, core::mem::replace(&mut self.port, next_port))
    }

    /// Finish the fade, take the old owner back and join both arms.
    pub(super) fn join_committed(
        mut self,
        retired: MixedBridgeRetiredControl,
        old_port: ControlPort,
    ) -> (MixedBridgeTeardown, MixedBridgeRetiredTeardown) {
        while !matches!(self.wrapper.state(), MixedBridgeResetState::Retired(_)) {
            self.render(Q).expect("fade");
        }
        let old = self.wrapper.take_retired().expect("the retired old owner");
        let (old_audio, old_audio_port) = old.into_owner().into_parts();
        let old = retired
            .join(old_audio, Some(old_port), Some(old_audio_port))
            .expect("the old arm joins with its own ports");
        let (active, secondary) = self.wrapper.into_owners();
        assert!(secondary.is_none());
        let (audio, audio_port) = active.into_parts();
        let live = self
            .control
            .join(audio, Some(self.port), Some(audio_port))
            .expect("the successor joins with its own ports");
        (live, old)
    }
}

/// A forwarded, served and collected old onset of key 60 on the first source at 100,
/// with the second source's frontier released past every stamp the test uses.
pub(super) fn sounding_old_note(rig: &mut ResetRig) -> MixedSourceHandoff {
    let on = rig.first.handoff(100, ON);
    assert_eq!(rig.stage(on), Ok(MixedStaged::Staged));
    rig.release_peer(1 << 16);
    assert!(
        matches!(rig.pump(), Ok(MixedPumpStep::Forwarded { packet, .. }) if packet == on.packet)
    );
    rig.render_to(B_FRAMES - Q);
    let reports = rig.collect();
    assert_eq!(reports.len(), 1);
    assert!(matches!(
        reports[0].outcome(),
        MixedBridgeOutcome::NoteOn(Ok(_))
    ));
    on
}

/// Seal, offer and open `B`, then commit.
pub(super) fn reset_at_b(rig: &mut ResetRig) -> (MixedBridgeRetiredControl, ControlPort) {
    if rig.next_control.is_some() {
        rig.seal().expect("seal");
    }
    rig.offer().expect("the sealed successor is accepted");
    rig.open_b();
    let state = rig.wrapper.state();
    assert!(
        matches!(state, MixedBridgeResetState::Fading { .. }),
        "{state:?}"
    );
    rig.commit()
}

/// Pump until the live bridge forwards nothing more, returning every step.
pub(super) fn pump_all(rig: &mut ResetRig) -> Vec<MixedPumpStep> {
    let mut steps = Vec::new();
    loop {
        match rig.pump().expect("pump") {
            MixedPumpStep::Idle(_) => return steps,
            step => steps.push(step),
        }
    }
}
