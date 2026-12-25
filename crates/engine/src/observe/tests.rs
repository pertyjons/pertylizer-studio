//! `HOST-INV-023` and the Phase 5 exit gate's fifth bullet: a subscription is the host's,
//! bounded, lossy, and invisible to the plan and the render.
//!
//! Inside the crate for one refusal case — a tap index the plan has no tap for needs the
//! crate-private `TapSlot::new` to construct — and because the equivalence renders drive
//! the scheduler and renderer directly.

use crate::compile::{RenderConfig, compile};
use crate::ir::{
    ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations, PortId,
    SignalDomain,
};
use crate::observe::{ObservationSubscriptions, SubscriptionRefused};
use crate::plan::{CompiledPlan, TapSlot};
use crate::profile::HostProfile;
use crate::publish::PublicationArbiter;
use crate::quantities::{
    Amplitude, ChannelLayout, EventCount, HeldNoteCount, Hertz, MidiNote, NormalizedValue,
    SampleRate, Seconds, Velocity,
};
use crate::render::{AudioBlockMut, PreparedRenderer};
use crate::schedule::{AdmittedCompiledStream, CompiledEventScheduler, CompiledPayload, PlanEvent};
use crate::stream::StreamControl;
use crate::time::{FrameCount, PlanPosition, QUANTUM_FRAMES, SampleTime, StreamAnchor};

const OSCILLATOR: NodeId = NodeId::new(1);
const ENVELOPE: NodeId = NodeId::new(2);
const AMPLIFIER: NodeId = NodeId::new(3);
const MONITOR: NodeId = NodeId::new(4);
const OUTPUT: NodeId = NodeId::new(5);
const Q: usize = QUANTUM_FRAMES as usize;
const BLOCK: usize = 256;
const RING_FRAMES: u64 = 4 * QUANTUM_FRAMES as u64;
const ORIGIN: StreamAnchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO);

#[test]
fn exhausted_store_ids_refuse_permanently_without_reissuing_a_foreign_handle_owner() {
    use std::sync::atomic::{AtomicU64, Ordering};
    let counter = AtomicU64::new(u64::MAX - 2);
    let first = super::StoreId::issue(&counter).expect("penultimate identity");
    let last = super::StoreId::issue(&counter).expect("last identity");
    assert_ne!(first, last);
    for _ in 0..4 {
        assert_eq!(
            super::StoreId::issue(&counter),
            Err(SubscriptionRefused::IdentityExhausted)
        );
        assert_eq!(counter.load(Ordering::Relaxed), u64::MAX);
    }
}

/// How a render is observed, for the equivalence renders.
enum Observed {
    /// No store at all.
    Nobody,
    /// One subscriber that reads everything after every block.
    Reader,
    /// One subscriber that never reads, so its ring saturates and evicts.
    Saturated,
}

#[test]
fn observation_changes_no_sample_with_no_reader_one_reader_or_a_saturated_one() {
    // ADR-0027 clause 3 and the exit gate's fifth bullet: adding a subscriber, or letting one
    // saturate, changes no audio sample. The plan is the same object in all three renders —
    // a subscription reads a compiled plan and cannot change it — so what is compared is the
    // output, bit for bit, over enough quanta that the saturated ring has wrapped several
    // times.
    let plan = admit(&monitored_voice());
    let nobody = drive(&plan, Observed::Nobody, 24).output;
    let reader = drive(&plan, Observed::Reader, 24).output;
    let saturated = drive(&plan, Observed::Saturated, 24).output;
    assert!(
        nobody.iter().any(|s| *s != 0.0),
        "the voice sounds, so the comparison is not of silence"
    );
    assert_eq!(nobody, reader, "one reader changed a sample");
    assert_eq!(nobody, saturated, "a saturated reader changed a sample");
}

#[test]
fn a_reader_that_keeps_up_reads_exactly_the_frames_the_output_carried_one_quantum_early() {
    // The tap holds each quantum as it renders, and the renderer primes one quantum of
    // silence it never rendered, so the subscription is the output from frame `Q` on: one
    // quantum fewer than the caller received, and exactly those frames. Nothing is dropped
    // and nothing is left behind when the reader reads after every block.
    let plan = admit(&monitored_voice());
    let driven = drive(&plan, Observed::Reader, 24);
    let observed = driven.observed;
    let output = &driven.output;
    assert_eq!(
        observed.len(),
        output.len() - Q,
        "one frame observed per frame rendered, and the primed quantum was never rendered"
    );
    assert_eq!(
        observed,
        output[Q..],
        "the subscription is not the output from the first rendered quantum on"
    );
    assert_eq!(driven.dropped, 0, "a reader that keeps up loses nothing");
    assert_eq!(driven.behind_after_last_read, 0);
}

#[test]
fn a_saturated_reader_loses_the_oldest_frames_and_is_told_how_many() {
    // `HOST-INV-019`: lossy, and the loss exposed. The ring holds four quanta; a render of
    // twenty-four output quanta pushes twenty-three (the primed quantum is never rendered),
    // all unread. The first read then returns exactly the ring's worth — the newest four
    // quanta — and reports the nineteen evicted, which is every frame it did not keep.
    let plan = admit(&monitored_voice());
    let mut driven = drive(&plan, Observed::Saturated, 24);
    let id = driven.id.expect("the saturated render subscribed");
    let store = driven
        .store
        .as_mut()
        .expect("the saturated render has a store");
    let mut into = vec![0.0_f32; 40 * Q];
    let read = store
        .read(id, &mut into)
        .expect("the handle is this store's");
    assert_eq!(
        read.frames,
        FrameCount::new(RING_FRAMES),
        "the ring's worth, no more"
    );
    assert_eq!(
        read.dropped,
        FrameCount::new(23 * QUANTUM_FRAMES as u64 - RING_FRAMES),
        "every frame not kept was reported evicted"
    );
    assert_eq!(
        read.behind,
        FrameCount::new(0),
        "the read took everything the ring held"
    );
    // And the frames kept are the newest: the output's last ring's worth.
    let kept = &into[..RING_FRAMES as usize];
    let output = &driven.output;
    let tail_start = output.len() - RING_FRAMES as usize;
    assert_eq!(
        kept,
        &output[tail_start..],
        "the ring kept something other than the newest"
    );
    // A second read has nothing new and reports no new loss.
    let again = store
        .read(id, &mut into)
        .expect("the handle is this store's");
    assert_eq!(again.frames, FrameCount::new(0));
    assert_eq!(again.dropped, FrameCount::new(0));
}

#[test]
fn a_subscription_is_admitted_against_the_plans_taps_and_refused_by_name() {
    // A slot of another plan, an index the plan has no tap for, and a second subscriber on
    // one tap are refused rather than ignored; a refusal changes nothing — the store still
    // holds what it held.
    let plan = admit(&monitored_voice());
    let other = admit(&monitored_voice());
    let mut store = ObservationSubscriptions::prepare(&profile(), &plan)
        .expect("observation identities available");
    let slot = plan
        .resolve_tap(MONITOR, PortId::FIRST)
        .expect("the monitor declares a tap");
    let foreign = other
        .resolve_tap(MONITOR, PortId::FIRST)
        .expect("the other plan's monitor declares a tap");
    assert_eq!(
        store.subscribe(&plan, foreign),
        Err(SubscriptionRefused::ForeignPlan {
            slot: other.id(),
            plan: plan.id(),
            store: plan.id(),
        })
    );
    // And the other mismatch: the store's own slot, offered with another plan. Both plans
    // are named, so the diagnostic says which argument did not match.
    assert_eq!(
        store.subscribe(&other, slot),
        Err(SubscriptionRefused::ForeignPlan {
            slot: plan.id(),
            plan: other.id(),
            store: plan.id(),
        })
    );
    assert!(matches!(
        store.subscribe(&plan, TapSlot::new(plan.id(), 7)),
        Err(SubscriptionRefused::UnknownTap { index: 7, .. })
    ));
    assert!(store.is_empty(), "a refusal subscribed nothing");
    let id = store
        .subscribe(&plan, slot)
        .expect("the plan's own tap is admitted");
    assert_eq!(id.index(), 0);
    assert_eq!(
        store.subscribe(&plan, slot),
        Err(SubscriptionRefused::AlreadySubscribed { index: 0 })
    );
    assert_eq!(store.len(), 1);
    assert_eq!(store.channels(id), Some(1));
    // A handle is the issuing store's: a second store for the same plan issues index zero
    // too, and this store's handle names nothing in it.
    let mut second = ObservationSubscriptions::prepare(&profile(), &plan)
        .expect("observation identities available");
    let second_id = second
        .subscribe(&plan, slot)
        .expect("admitted in its own store");
    assert_eq!(second_id.index(), id.index());
    assert_ne!(second_id, id, "two stores' handles are distinct");
    assert_eq!(second.channels(id), None);
    assert_eq!(second.read(id, &mut [0.0; 4]), None);
    // A telemetry window no address space holds is refused before anything is allocated.
    let huge = profile_with_ring(FrameCount::new(u64::MAX));
    let mut unrepresentable =
        ObservationSubscriptions::prepare(&huge, &plan).expect("observation identities available");
    assert_eq!(
        unrepresentable.subscribe(&plan, slot),
        Err(SubscriptionRefused::RingUnrepresentable {
            frames: FrameCount::new(u64::MAX),
        })
    );
    // A store prepared for the other plan receives nothing from this renderer: its handle
    // reads no frames after a render it was handed to.
    let mut foreign_store = ObservationSubscriptions::prepare(&profile(), &other)
        .expect("observation identities available");
    let foreign_id = foreign_store
        .subscribe(&other, foreign)
        .expect("the other plan's tap is admitted against its own store");
    let mut renderer = Renderer::open(&plan);
    renderer.drive(4 * Q, Some(&mut foreign_store));
    let mut into = vec![0.0_f32; Q];
    let read = foreign_store
        .read(foreign_id, &mut into)
        .expect("the handle is this store's");
    assert_eq!(
        read.frames,
        FrameCount::new(0),
        "a foreign store was pushed into"
    );
}

#[test]
fn an_activation_adopted_inside_a_block_loses_the_observer_no_quantum() {
    // The scheduler splits a host block at an activation boundary and renders the two halves
    // as two calls. The observers are handed to both: a reader that keeps up still reads
    // every rendered quantum, block boundaries and activation boundaries alike. The seek
    // lands mid-block — the block is four quanta and the boundary is at six — so the split
    // path is the one exercised.
    let plan = admit(&monitored_voice());
    let mut renderer = Renderer::open(&plan);
    let mut store = ObservationSubscriptions::prepare(&profile(), &plan)
        .expect("observation identities available");
    let slot = plan
        .resolve_tap(MONITOR, PortId::FIRST)
        .expect("the monitor declares a tap");
    let id = store.subscribe(&plan, slot).expect("the tap is admitted");

    let stream = AdmittedCompiledStream::admit(&plan, &events(&plan)).expect("the stream fits");
    let activation = renderer
        .control
        .plan_activation(
            &stream,
            crate::stream::ActivationRequest {
                at: SampleTime::new(6 * QUANTUM_FRAMES as u64),
                position: PlanPosition::new(16 * QUANTUM_FRAMES as u64),
                loop_interval: None,
            },
        )
        .expect("the seek builds");
    renderer
        .scheduler
        .offer(&mut renderer.renderer, activation)
        .expect("the offer is accepted");

    let mut output = Vec::new();
    let mut observed = Vec::new();
    for _ in 0..6 {
        output.extend_from_slice(&renderer.drive(BLOCK, Some(&mut store)));
        let mut into = vec![0.0_f32; 2 * BLOCK];
        let read = store
            .read(id, &mut into)
            .expect("the handle is this store's");
        let frames = usize::try_from(read.frames.as_u64()).expect("fits");
        observed.extend_from_slice(&into[..frames]);
        assert_eq!(read.dropped, FrameCount::new(0));
    }
    assert_eq!(
        observed.len(),
        output.len() - Q,
        "a quantum was rendered unobserved"
    );
    assert_eq!(
        observed,
        output[Q..],
        "the observer read something other than the render"
    );
}

// --- fixtures -----------------------------------------------------------------------------

fn profile() -> HostProfile {
    profile_with_ring(FrameCount::new(RING_FRAMES))
}

/// The harness profile with the telemetry window overridden.
fn profile_with_ring(ring: FrameCount) -> HostProfile {
    let base = HostProfile::harness(
        SampleRate::new(48_000.0).expect("valid rate"),
        FrameCount::new(BLOCK as u64),
        ChannelLayout::Mono,
    )
    .expect("valid harness profile");
    // A four-quantum telemetry window, so a saturated reader is observable in a short render;
    // every other group keeps the profile's defaults.
    let limits = base.limits();
    let observation = crate::profile::ObservationLimits::new(
        limits.observation().max_observation_taps(),
        ring,
        limits.observation().analyzer_fft_size(),
    )
    .expect("the overridden capacities are above zero");
    let limits = crate::profile::RenderLimits::new(
        limits.stream(),
        limits.graph(),
        limits.voices(),
        limits.events(),
        observation,
        limits.mixing(),
        limits.memory(),
        limits.script(),
        limits.recording(),
        limits.cost(),
    )
    .expect("the overridden limits are internally consistent");
    HostProfile::new(base.capabilities(), limits).expect("the profile is consistent")
}

fn admit(ir: &GraphIr) -> CompiledPlan {
    compile(ir, &RenderConfig::new(profile()))
        .into_plan()
        .expect("the plan fits this profile")
}

/// The smallest real voice with a monitor before its output.
fn monitored_voice() -> GraphIr {
    GraphIr::builder()
        .node(
            OSCILLATOR,
            IrNodeKind::Sine {
                frequency: Hertz::new(220.0).expect("finite"),
                amplitude: Amplitude::UNITY,
            },
            ExecutionScope::Voice,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: crate::quantities::NormalizedValue::FULL,
                shaping: crate::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(MONITOR, IrNodeKind::Monitor, ExecutionScope::Voice)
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
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (MONITOR, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (MONITOR, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(
            ExecutionScope::Voice,
            crate::tuning::PreparedTuning::equal_temperament().expect("12-TET prepares"),
        )
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(4),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(4),
            ..PlanDeclarations::default()
        })
        .build()
        .expect("a readable plan")
}

/// A note held from the start, so every quantum after the first sounds.
fn events(plan: &CompiledPlan) -> Vec<PlanEvent> {
    let note = plan
        .resolve_note(ENVELOPE)
        .expect("the envelope is playable");
    vec![PlanEvent::new(
        PlanPosition::ZERO,
        CompiledPayload::NoteOn {
            slot: note,
            key: MidiNote::new(69).expect("A4"),
            velocity: Velocity::FULL,
        },
    )]
}

/// A stream's audio half with the scheduler and arbiter that drive it.
struct Renderer {
    renderer: PreparedRenderer,
    scheduler: CompiledEventScheduler,
    arbiter: PublicationArbiter,
    control: StreamControl,
}

impl Renderer {
    fn open(plan: &CompiledPlan) -> Self {
        let (mut control, renderer) =
            StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
        let stream = AdmittedCompiledStream::admit(plan, &events(plan)).expect("the stream fits");
        let scheduler =
            CompiledEventScheduler::prepare(&mut control, &stream).expect("the stream prepares");
        let arbiter = PublicationArbiter::prepare(&profile()).expect("the store is preparable");
        Self {
            renderer,
            scheduler,
            arbiter,
            control,
        }
    }

    /// Render `frames` in host blocks, handing the store to every call.
    fn drive(
        &mut self,
        frames: usize,
        mut store: Option<&mut ObservationSubscriptions>,
    ) -> Vec<f32> {
        let mut out = Vec::new();
        let mut done = 0;
        while done < frames {
            let this = BLOCK.min(frames - done);
            let mut samples = vec![0.0_f32; this];
            let output = AudioBlockMut::new(&mut samples, this, ChannelLayout::Mono)
                .expect("a shaped block");
            self.scheduler
                .render_observed(
                    &mut self.renderer,
                    &mut self.arbiter,
                    None,
                    store.as_deref_mut(),
                    output,
                )
                .expect("the stream renders");
            out.extend_from_slice(&samples);
            done += this;
        }
        out
    }
}

/// What one observed render produced.
struct Driven {
    output: Vec<f32>,
    /// Every frame the reader read, in order; empty for the other two modes.
    observed: Vec<f32>,
    dropped: u64,
    behind_after_last_read: u64,
    store: Option<ObservationSubscriptions>,
    id: Option<crate::observe::SubscriptionId>,
}

/// Render `quanta` quanta of the plan under one observation mode, block by block.
fn drive(plan: &CompiledPlan, mode: Observed, quanta: usize) -> Driven {
    let mut renderer = Renderer::open(plan);
    let (mut store, id) = match mode {
        Observed::Nobody => (None, None),
        Observed::Reader | Observed::Saturated => {
            let mut store = ObservationSubscriptions::prepare(&profile(), plan)
                .expect("observation identities available");
            let slot = plan
                .resolve_tap(MONITOR, PortId::FIRST)
                .expect("the monitor declares a tap");
            let id = store.subscribe(plan, slot).expect("the tap is admitted");
            (Some(store), Some(id))
        }
    };
    let mut output = Vec::new();
    let mut observed = Vec::new();
    let mut dropped = 0_u64;
    let mut behind = 0_u64;
    let mut done = 0;
    let frames = quanta * Q;
    while done < frames {
        let this = BLOCK.min(frames - done);
        output.extend_from_slice(&renderer.drive(this, store.as_mut()));
        done += this;
        if let (Observed::Reader, Some(store), Some(id)) = (&mode, store.as_mut(), id) {
            let mut into = vec![0.0_f32; 2 * BLOCK];
            let read = store
                .read(id, &mut into)
                .expect("the handle is this store's");
            let frames_read = usize::try_from(read.frames.as_u64()).expect("fits");
            observed.extend_from_slice(&into[..frames_read]);
            dropped += read.dropped.as_u64();
            behind = read.behind.as_u64();
        }
    }
    Driven {
        output,
        observed,
        dropped,
        behind_after_last_read: behind,
        store,
        id,
    }
}

#[test]
fn channel_return_and_master_taps_are_stereo_lossy_and_audio_invariant() {
    use crate::controller::BipolarValue;
    use crate::ir::{BusTag, ChannelTag};
    let mut builder = GraphIr::builder();
    for (id, kind, scope) in [
        (
            1,
            IrNodeKind::Constant {
                level: Amplitude::new(0.7).expect("level"),
            },
            ExecutionScope::Global,
        ),
        (
            2,
            IrNodeKind::VoiceAmplifier {
                level: Amplitude::UNITY,
                pan: BipolarValue::ZERO,
                cv_bipolar: false,
            },
            ExecutionScope::Global,
        ),
        (
            3,
            IrNodeKind::VoiceOutput {
                master: NormalizedValue::FULL,
                pan: BipolarValue::ZERO,
                muted: false,
                limiting: crate::output::OutputLimiting::SoftKnee,
                dither: false,
            },
            ExecutionScope::Global,
        ),
        (
            4,
            IrNodeKind::StereoVelocityScaler {
                sensitivity: NormalizedValue::FULL,
            },
            ExecutionScope::Global,
        ),
        (
            5,
            IrNodeKind::Channel {
                fader: Amplitude::new(0.3).expect("level"),
                pan: BipolarValue::new(-0.4).expect("pan"),
                muted: false,
            },
            ExecutionScope::Channel(ChannelTag::new(1)),
        ),
        (
            6,
            IrNodeKind::Channel {
                fader: Amplitude::new(0.6).expect("level"),
                pan: BipolarValue::new(0.3).expect("pan"),
                muted: false,
            },
            ExecutionScope::Channel(ChannelTag::new(2)),
        ),
        (
            7,
            IrNodeKind::Send {
                level: Amplitude::new(0.5).expect("level"),
                muted: false,
            },
            ExecutionScope::Channel(ChannelTag::new(1)),
        ),
        (8, IrNodeKind::Mix, ExecutionScope::Bus(BusTag::new(1))),
        (
            9,
            IrNodeKind::Channel {
                fader: Amplitude::new(0.7).expect("level"),
                pan: BipolarValue::ZERO,
                muted: false,
            },
            ExecutionScope::Bus(BusTag::new(1)),
        ),
        (10, IrNodeKind::Mix, ExecutionScope::Global),
        (11, IrNodeKind::StereoMonitor, ExecutionScope::Global),
        (12, IrNodeKind::Output, ExecutionScope::Global),
    ] {
        builder = builder.node(NodeId::new(id), kind, scope);
    }
    for (from, to) in [
        (1, 2),
        (2, 3),
        (3, 4),
        (4, 5),
        (4, 6),
        (4, 7),
        (7, 8),
        (8, 9),
        (5, 10),
        (6, 10),
        (9, 10),
        (10, 11),
        (11, 12),
    ] {
        builder = builder.connect(
            (NodeId::new(from), PortId::FIRST),
            (NodeId::new(to), PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    let profile = HostProfile::harness(
        profile().capabilities().sample_rate(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .expect("profile");
    let graph = builder.build().expect("graph");
    let plan = compile(&graph, &RenderConfig::new(profile))
        .into_plan()
        .expect("plan");
    assert_eq!(plan.channels().len(), 2);
    assert_eq!(plan.buses().len(), 1);
    assert!(plan.channel_tap(plan.channels()[0].id).is_some());
    assert!(plan.bus_tap(plan.buses()[0].id).is_some());
    let foreign = compile(&graph, &RenderConfig::new(profile))
        .into_plan()
        .expect("foreign");
    assert!(plan.channel_tap(foreign.channels()[0].id).is_none());
    assert!(plan.bus_tap(foreign.buses()[0].id).is_none());
    let limits = profile.limits();
    let observation = crate::profile::ObservationLimits::new(
        crate::quantities::TapCount::limit(3).expect("cap"),
        limits.observation().telemetry_ring_frames(),
        limits.observation().analyzer_fft_size(),
    )
    .expect("limits");
    let limited = crate::profile::RenderLimits::new(
        limits.stream(),
        limits.graph(),
        limits.voices(),
        limits.events(),
        observation,
        limits.mixing(),
        limits.memory(),
        limits.script(),
        limits.recording(),
        limits.cost(),
    )
    .expect("limits");
    let limited = HostProfile::new(profile.capabilities(), limited).expect("profile");
    let refused = compile(&graph, &RenderConfig::new(limited));
    assert!(
        refused.plan().is_err(),
        "five taps exceed three while both channels fit"
    );
    assert!(format!("{:?}", refused.plan()).contains("ObservationTaps"));

    let run = |observe| {
        let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).expect("open");
        let quiet = AdmittedCompiledStream::admit(&plan, &[]).expect("stream");
        let mut scheduler =
            CompiledEventScheduler::prepare(&mut control, &quiet).expect("scheduler");
        let mut arbiter = PublicationArbiter::prepare(&profile).expect("arbiter");
        let mut store = ObservationSubscriptions::prepare(&profile, &plan)
            .expect("observation identities available");
        let ids: Vec<_> = [5, 6, 9, 11]
            .map(|id| {
                store
                    .subscribe(
                        &plan,
                        plan.resolve_tap(NodeId::new(id), PortId::FIRST)
                            .expect("declared"),
                    )
                    .expect("subscribe")
            })
            .into();
        let mut output = [0.0; 512];
        let allocations = crate::tests::render_allocation::count_allocs(|| {
            for _ in 0..20 {
                let block =
                    AudioBlockMut::new(&mut output, 256, ChannelLayout::Stereo).expect("block");
                if observe {
                    scheduler
                        .render_observed(&mut renderer, &mut arbiter, None, Some(&mut store), block)
                        .expect("render");
                } else {
                    scheduler
                        .render(&mut renderer, &mut arbiter, block)
                        .expect("render");
                }
            }
        });
        assert_eq!(allocations, 0);
        let mut values = Vec::new();
        if observe {
            for id in ids {
                assert_eq!(store.channels(id), Some(2));
                let mut buffer = [0.0; 512];
                let read = store.read(id, &mut buffer).expect("read");
                assert!(read.dropped.as_u64() > 0, "saturation is visible");
                assert!(read.frames.as_u64() > 0);
                values.push([buffer[0], buffer[1]]);
            }
            assert_ne!(values[0], values[1], "independent strips remain distinct");
            assert_ne!(
                values[0][0], values[0][1],
                "stereo pan survives observation"
            );
            assert_eq!(values[3], [output[0], output[1]]);
        }
        output
    };
    assert_eq!(run(false), run(true));
}

#[test]
fn oversampled_voice_output_tap_reports_true_channels_bytes_and_supports_rate_handoff() {
    // Regression for A1.5: an oversampled `VoiceOutput` tap must report its true channel
    // layout (2 channels for stereo, never 4 or 8), charge `channels * rate.quantum() * 4`
    // bytes per quantum, write `rate.quantum()` frames per quantum, and hand off across rates.
    use crate::oversampling::InstrumentRate;
    let build_plan = |rate: InstrumentRate| {
        let ir = GraphIr::builder()
            .instrument_scope(
                ExecutionScope::Voice,
                crate::tuning::PreparedTuning::equal_temperament().unwrap(),
                crate::quantities::Seconds::ZERO,
                rate,
            )
            .node(
                NodeId::new(1),
                IrNodeKind::Sine {
                    frequency: Hertz::new(440.0).unwrap(),
                    amplitude: Amplitude::new(0.5).unwrap(),
                },
                ExecutionScope::Voice,
            )
            .node(
                NodeId::new(2),
                IrNodeKind::VoiceOutput {
                    master: crate::quantities::NormalizedValue::FULL,
                    pan: crate::controller::BipolarValue::ZERO,
                    muted: false,
                    limiting: crate::output::OutputLimiting::SoftKnee,
                    dither: false,
                },
                ExecutionScope::Voice,
            )
            .node(NodeId::new(3), IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (NodeId::new(1), PortId::FIRST),
                (NodeId::new(2), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (NodeId::new(2), PortId::FIRST),
                (NodeId::new(3), PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .expect("oversampled voice output graph");
        let profile = HostProfile::harness(
            SampleRate::new(48_000.0).unwrap(),
            FrameCount::new(512),
            ChannelLayout::Stereo,
        )
        .expect("profile");
        (
            profile,
            compile(&ir, &RenderConfig::new(profile))
                .into_plan()
                .expect("plan admits"),
        )
    };

    let (profile, plan_1x) = build_plan(InstrumentRate::Base);
    let (_, plan_2x) = build_plan(InstrumentRate::Double);
    let (_, plan_4x) = build_plan(InstrumentRate::Quadruple);

    for (plan, rate) in [
        (&plan_1x, InstrumentRate::Base),
        (&plan_2x, InstrumentRate::Double),
        (&plan_4x, InstrumentRate::Quadruple),
    ] {
        let slot = plan
            .resolve_tap(NodeId::new(2), PortId::FIRST)
            .expect("VoiceOutput declares tap");
        let tap = plan.taps()[slot.index()];
        assert_eq!(tap.rate, rate);
        assert_eq!(
            tap.bytes_per_quantum.get(),
            (2 * rate.quantum() * size_of::<f32>()) as u64
        );
        let mut store = ObservationSubscriptions::prepare(&profile, plan).expect("store");
        let id = store.subscribe(plan, slot).expect("subscribe");
        assert_eq!(
            store.channels(id),
            Some(2),
            "stereo VoiceOutput at {rate:?} must report 2 channels"
        );
        let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).expect("open");
        let quiet = AdmittedCompiledStream::admit(plan, &[]).expect("stream");
        let mut scheduler =
            CompiledEventScheduler::prepare(&mut control, &quiet).expect("scheduler");
        let mut arbiter = PublicationArbiter::prepare(&profile).expect("arbiter");
        // The first 64 frames drain the renderer's initial output carry; rendering 128 frames
        // executes exactly one quantum.
        let mut output = [0.0_f32; 256];
        let block = AudioBlockMut::new(&mut output, 128, ChannelLayout::Stereo).expect("block");
        scheduler
            .render_observed(&mut renderer, &mut arbiter, None, Some(&mut store), block)
            .expect("render");
        let mut captured = vec![0.0_f32; rate.quantum() * 2];
        let read = store.read(id, &mut captured).expect("read");
        assert_eq!(
            read.frames.as_u64(),
            rate.quantum() as u64,
            "one quantum at {rate:?} delivers {} frames",
            rate.quantum()
        );
        assert!(captured.iter().any(|s| s.abs() > 0.01));
    }

    // Handoff across 1x -> 2x -> 4x succeeds cleanly without Geometry error.
    let mut store = ObservationSubscriptions::prepare(&profile, &plan_1x).expect("store");
    let slot_1x = plan_1x
        .resolve_tap(NodeId::new(2), PortId::FIRST)
        .expect("tap");
    let id = store.subscribe(&plan_1x, slot_1x).expect("subscribe");
    let budget = crate::quantities::PreparedBytes::limit(64 * 1024).expect("budget");
    let h12 = store
        .prepare_handoff(&plan_1x, &plan_2x, budget)
        .expect("1x -> 2x handoff prepares");
    store.handoff(&h12).expect("1x -> 2x handoff applies");
    assert_eq!(store.channels(id), Some(2));
    let h24 = store
        .prepare_handoff(&plan_2x, &plan_4x, budget)
        .expect("2x -> 4x handoff prepares");
    store.handoff(&h24).expect("2x -> 4x handoff applies");
    assert_eq!(store.channels(id), Some(2));
}
