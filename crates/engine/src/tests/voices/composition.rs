//! Compose voices, profiles and struck notes.
use super::*;

// --- fixtures -----------------------------------------------------------------------------

pub(super) fn profile() -> HostProfile {
    HostProfile::harness(
        SampleRate::new(48_000.0).expect("valid rate"),
        FrameCount::new(BLOCK as u64),
        ChannelLayout::Mono,
    )
    .expect("valid harness profile")
}

/// The harness profile with `max_active_voices` overridden.
pub(super) fn profile_with_voices(voices: u32) -> HostProfile {
    let base = profile();
    let limits = base.limits();
    let v = limits.voices();
    let voices_limits = crate::profile::VoiceLimits::new(
        v.minimum_voices_per_instrument(),
        v.maximum_voices_per_instrument(),
        crate::quantities::VoiceCount::limit(voices).expect("positive"),
        v.max_held_notes(),
        v.retirement_crossfade(),
    )
    .expect("the overridden capacities are above zero");
    let limits = crate::profile::RenderLimits::new(
        limits.stream(),
        limits.graph(),
        voices_limits,
        limits.events(),
        limits.observation(),
        limits.mixing(),
        limits.memory(),
        limits.script(),
        limits.recording(),
        limits.cost(),
    )
    .expect("the overridden limits are internally consistent");
    HostProfile::new(base.capabilities(), limits).expect("the profile is consistent")
}

pub(super) fn admit(ir: &GraphIr) -> CompiledPlan {
    compile(ir, &RenderConfig::new(profile()))
        .into_plan()
        .expect("the plan fits this profile")
}

/// The smallest real voice, with a compiled producer of `notes` simultaneous notes.
pub(super) fn voice(notes: u32) -> GraphIr {
    voice_with(notes, StealingPolicy::None)
}

/// V1's fade, in frames.
pub(super) const FADE: u64 = 128;

/// The same voice under a stealing policy (ADR-0058).
pub(super) fn voice_with(notes: u32, stealing: StealingPolicy) -> GraphIr {
    voice_shaped(notes, stealing, Seconds::ZERO)
}

/// The same, with an envelope attack, so a fresh voice is audibly fresh.
pub(super) fn voice_shaped(notes: u32, stealing: StealingPolicy, attack: Seconds) -> GraphIr {
    voice_composed(notes, stealing, attack, NormalizedValue::FULL, None)
}

/// V1's voice-output velocity stage, when a plan carries one.
const SCALER: NodeId = NodeId::new(5);

/// The voice with its velocity composition chosen (ADR-0059): the envelope's sensitivity, and
/// a velocity scaler between the amplifier and the output where `scaler` names its
/// sensitivity.
pub(super) fn voice_composed(
    notes: u32,
    stealing: StealingPolicy,
    attack: Seconds,
    envelope_sensitivity: NormalizedValue,
    scaler: Option<NormalizedValue>,
) -> GraphIr {
    voice_composed_for(
        notes,
        stealing,
        attack,
        envelope_sensitivity,
        scaler,
        NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(notes),
            simultaneous_holds: EventCount::NONE,
        },
        crate::ir::VoiceAllocation::Polyphonic,
    )
}

pub(super) fn voice_composed_for(
    notes: u32,
    stealing: StealingPolicy,
    attack: Seconds,
    envelope_sensitivity: NormalizedValue,
    scaler: Option<NormalizedValue>,
    producer: NoteProducerDeclaration,
    allocation: crate::ir::VoiceAllocation,
) -> GraphIr {
    let mut builder = GraphIr::builder()
        .node(
            OSCILLATOR,
            IrNodeKind::Sine {
                frequency: Hertz::new(220.0).expect("finite"),
                amplitude: Amplitude::new(0.25).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: envelope_sensitivity,
                shaping: crate::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (OSCILLATOR, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (AMPLIFIER, crate::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        );
    builder = match scaler {
        Some(sensitivity) => builder
            .node(
                SCALER,
                IrNodeKind::VelocityScaler { sensitivity },
                ExecutionScope::Voice,
            )
            .connect(
                (AMPLIFIER, PortId::FIRST),
                (SCALER, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (SCALER, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            ),
        None => builder.connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        ),
    };
    builder
        .instrument_performance(
            ExecutionScope::Voice,
            crate::tuning::PreparedTuning::equal_temperament().expect("12-TET prepares"),
            Seconds::ZERO,
            crate::oversampling::InstrumentRate::Base,
            allocation,
        )
        .declaring(PlanDeclarations {
            note_producers: vec![producer],
            held_notes: HeldNoteCount::measured(notes),
            stealing,
            ..PlanDeclarations::default()
        })
        .build()
        .expect("a readable plan")
}

/// A full-velocity note-on at `key` from `at`, released `length` frames later.
pub(super) fn note(plan: &CompiledPlan, key: u8, at: u64, length: u64) -> Vec<PlanEvent> {
    struck(plan, key, Velocity::FULL, at, length)
}

/// A note-on at `key` struck at `velocity` from `at`, released `length` frames later.
pub(super) fn struck(
    plan: &CompiledPlan,
    key: u8,
    velocity: Velocity,
    at: u64,
    length: u64,
) -> Vec<PlanEvent> {
    let slot = plan
        .resolve_note(ENVELOPE)
        .expect("the envelope is playable");
    vec![
        PlanEvent::new(
            PlanPosition::new(at),
            CompiledPayload::NoteOn {
                slot,
                key: MidiNote::new(key).expect("a keyboard position"),
                velocity,
            },
        ),
        PlanEvent::new(
            PlanPosition::new(at + length),
            CompiledPayload::NoteOff {
                slot,
                key: MidiNote::new(key).expect("a keyboard position"),
            },
        ),
    ]
}

/// Render `quanta` quanta of the plan with the given notes, in host blocks.
pub(super) fn render(plan: &CompiledPlan, notes: &[Vec<PlanEvent>], quanta: u64) -> Vec<f32> {
    render_counted(plan, notes, quanta).0
}

/// [`render`], and how many releases preparation dropped after a steal (ADR-0058).
pub(super) fn render_counted(
    plan: &CompiledPlan,
    notes: &[Vec<PlanEvent>],
    quanta: u64,
) -> (Vec<f32>, usize, usize) {
    let mut events: Vec<PlanEvent> = notes.iter().flatten().copied().collect();
    events.sort_by_key(|event| event.position());
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let stream = AdmittedCompiledStream::admit(plan, &events).expect("the stream fits");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &stream).expect("the stream prepares");
    let mut arbiter = PublicationArbiter::prepare(&profile()).expect("the store is preparable");
    let out = drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        (quanta * Q) as usize,
    );
    (
        out,
        scheduler.released_after_steal(),
        scheduler.expressions_after_steal(),
    )
}

/// The gain the fade applies `i` frames in, as the sum kernel computes it.
pub(super) fn fade_gain(i: u64) -> f32 {
    (FADE - i) as f32 / FADE as f32
}

pub(super) fn drive(
    scheduler: &mut CompiledEventScheduler,
    renderer: &mut PreparedRenderer,
    arbiter: &mut PublicationArbiter,
    frames: usize,
) -> Vec<f32> {
    let mut out = Vec::new();
    let mut done = 0;
    while done < frames {
        let this = BLOCK.min(frames - done);
        let mut samples = vec![0.0_f32; this];
        let output =
            AudioBlockMut::new(&mut samples, this, ChannelLayout::Mono).expect("a shaped block");
        scheduler
            .render(renderer, arbiter, output)
            .expect("the stream renders");
        out.extend_from_slice(&samples);
        done += this;
    }
    out
}
