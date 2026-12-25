//! Raw owners and their capture budgets.
use super::*;

pub(super) struct RawOwner {
    /// Off-thread preparation order; handles survive each owner's joined teardown.
    pub(super) queue_owners: RefCell<Vec<OwnerQueuePeaks>>,
    pub(super) control: InputCaptureControl,
    /// Moved into the host callback, which renders it beside the mixed audio half.
    pub(super) audio: Option<InputCaptureAudio>,
    pub(super) halt: InputCaptureHalt,
    pub(super) generations: [ConnectionGeneration; 2],
    pub(super) clocks: [SimulatedInputClock; 2],
}

pub(super) fn raw_owner(cells: u32) -> RawOwner {
    let rate = profile().capabilities().sample_rate();
    raw_owner_at(cells, rate, FrameCount::new(BLOCK))
}

fn raw_owner_at(
    cells: u32,
    rate: perty_engine::quantities::SampleRate,
    max_block: FrameCount,
) -> RawOwner {
    raw_owner_with_limits(
        cells,
        rate,
        max_block,
        SessionCommandCapacity::new(4).expect("commands"),
        SessionSourceCapacity::new(256).expect("actions"),
    )
}

pub(super) fn raw_owner_with_limits(
    cells: u32,
    rate: perty_engine::quantities::SampleRate,
    max_block: FrameCount,
    commands: SessionCommandCapacity,
    actions: SessionSourceCapacity,
) -> RawOwner {
    raw_owner_with_budgets(
        cells,
        rate,
        max_block,
        commands,
        actions,
        PreparedBytes::measured(262_144),
    )
}

pub(super) fn raw_owner_with_budgets(
    cells: u32,
    rate: perty_engine::quantities::SampleRate,
    max_block: FrameCount,
    commands: SessionCommandCapacity,
    actions: SessionSourceCapacity,
    action_bytes: PreparedBytes,
) -> RawOwner {
    let capture_profile =
        HostProfile::harness(rate, max_block, ChannelLayout::Mono).expect("capture profile");
    let graph = GraphIr::builder()
        .node(NodeId::new(1), IrNodeKind::Silence, ExecutionScope::Global)
        .node(NodeId::new(2), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(2), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("silent capture graph");
    let plan = compile(&graph, &RenderConfig::new(capture_profile))
        .into_plan()
        .expect("capture plan");
    let events = AdmittedCompiledStream::admit(&plan, &[]).expect("no compiled events");
    let tempo = TempoMap::new(Bpm::new(120.0).expect("bpm"), &[], rate).expect("tempo");
    let interval = MusicalInterval::new(
        MusicalTick::ZERO,
        MusicalTick::new(4 * u64::from(perty_engine::tempo::TICKS_PER_QUARTER)),
    )
    .expect("one bar");
    let end = tempo.position_of(interval.end()).expect("bar end");
    let stream = CompiledLoopStream::prepare(
        plan,
        events,
        capture_profile,
        LoopSettings::new(
            LoopInterval::new(PlanPosition::ZERO, end).expect("loop"),
            PlanPosition::ZERO,
            PreparedBytes::measured(1_000_000),
        )
        .expect("loop settings"),
    )
    .expect("capture loop");
    let limits = RecordingLimits::new(
        HeldNoteCount::limit(128).expect("held"),
        EventCount::limit(256).expect("events"),
    )
    .expect("recording limits")
    .with_capture(
        CaptureLimits::new(CaptureLimitsInput {
            max_tracked_input_notes: TrackedInputNoteCount::limit(128).expect("tracked"),
            max_capture_sources: CaptureSourceCount::limit(2).expect("sources"),
            max_capture_passes: CapturePassCount::limit(32).expect("passes"),
            max_pending_capture_results: CaptureResultCount::limit(1).expect("results"),
            max_capture_bytes: PreparedBytes::measured(2_097_152),
            max_audio_capture_frames: FrameCount::new(1),
            max_projection_ticks: ProjectionTickCount::limit(4_096).expect("ticks"),
            capture_lateness_allowance: FrameCount::ZERO,
        })
        .expect("capture limits"),
    )
    .expect("recording limits with capture");
    let mut capture = LoopCaptureSession::prepare(stream, limits, PreparedBytes::measured(8192))
        .expect("capture session");
    let epoch = capture.initial().epoch;
    let mut inputs = Vec::new();
    let mut sources = Vec::new();
    let mut generations = Vec::new();
    for port in 0..2 {
        let mut input = SimulatedNoteInput::new(
            EndpointId::new(format!("bridge-{port}")).expect("endpoint"),
            InputLimits {
                cells: InputCapacity::new(cells).expect("cells"),
                bytes: PreparedBytes::measured(1 << 20),
            },
        )
        .expect("input");
        let generation = input.begin().expect("generation");
        input.prepare(generation, clock(epoch)).expect("clock");
        sources.push(
            input
                .bind_capture(generation, &mut capture, ControllerSnapshot::neutral())
                .expect("bound source"),
        );
        generations.push(generation);
        inputs.push(input);
    }
    let _ticket = capture
        .arm_at(
            LoopNoteArmInput {
                target: FixtureTargetId::new(1).expect("target"),
                expected_revision: FixtureRevision::new(1),
                interval,
                mode: CaptureMode::Overdub,
                quantization: CaptureQuantization::Off,
                tempo,
            },
            &sources,
            SampleTime::ZERO,
        )
        .expect("armed capture");
    let session = LoopRecordingSession::prepare(
        capture,
        SessionLimits {
            commands,
            command_bytes: PreparedBytes::measured(16_384),
        },
        SessionSourceLimits {
            actions,
            bytes: action_bytes,
        },
    )
    .expect("recording session");
    let owner = InputCaptureSession::prepare(
        session,
        inputs.into_boxed_slice(),
        PreparedBytes::measured(8192),
    )
    .expect("capture owner");
    let (mut control, audio, halt) = owner
        .split(PreparedBytes::measured(1 << 20))
        .expect("split raw owner");
    for &generation in &generations {
        control.start_input(generation).expect("started input");
    }
    RawOwner {
        queue_owners: RefCell::new(Vec::new()),
        control,
        audio: Some(audio),
        halt,
        generations: [generations[0], generations[1]],
        clocks: [clock(epoch), clock(epoch)],
    }
}
