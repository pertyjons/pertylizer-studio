//! The render loop allocates nothing.
//!
//! The existing development allocation-counter owns this test binary's allocator.
//! Safe wrappers measure private production components and preserve the render
//! guard's zero-allocation/zero-free law without a second global allocator.
//!
//! **The guard arms before the first render call after preparation**, and stays armed
//! across the calls that follow. Warming up first would hide the failure that matters:
//! a kernel or buffer that allocates lazily on first use passes a steady-state test
//! while the first audio callback glitches.

use std::cell::Cell;

use crate::compile::{RenderConfig, compile};
use crate::ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain, parameters};
use crate::plan::CompiledPlan;
use crate::profile::HostProfile;
use crate::quantities::{Amplitude, ChannelLayout, Hertz, ParameterValue, SampleRate};
use crate::render::{
    AudioBlockMut, EventEnvelope, EventPayload, Renderer, TimedEvent, TimedEvents,
};
use crate::schedule::CompiledEventScheduler;
use crate::stream::StreamControl;
use crate::time::{FrameCount, PlanPosition, SampleTime, StreamAnchor, TimeSource};

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
}
struct AllocationGuard;
impl AllocationGuard {
    fn arm() -> Self {
        ARMED.with(|armed| assert!(!armed.replace(true), "allocation counting must not nest"));
        Self
    }
}
impl Drop for AllocationGuard {
    fn drop(&mut self) {
        ARMED.with(|armed| armed.set(false));
    }
}

/// Requested Rust backing in this thread; no allocator overhead or RSS claim.
/// A panic is resumed only after the dependency's measurement stack is restored.
pub(crate) fn measure_allocations(f: impl FnOnce()) -> allocation_counter::AllocationInfo {
    let _guard = AllocationGuard::arm();
    let mut outcome = None;
    let info = allocation_counter::measure(|| {
        outcome = Some(std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)));
    });
    match outcome {
        Some(Ok(())) => info,
        Some(Err(payload)) => std::panic::resume_unwind(payload),
        None => panic!("measurement did not run its closure"),
    }
}

/// Allocation plus free events, including frees of inherited owners.
/// Reallocation is the dependency's allocation/free pair; the zero-event law is unchanged.
pub(crate) fn count_allocs(f: impl FnOnce()) -> u64 {
    let info = measure_allocations(f);
    let events = i128::from(info.count_total) * 2 - i128::from(info.count_current);
    u64::try_from(events).expect("allocator event count fits the observation type")
}

#[test]
fn safe_counter_detects_allocation_inherited_free_and_resize_backing() {
    let mut held = None;
    assert_eq!(
        count_allocs(|| {
            held = Some(std::hint::black_box(Box::new(7_u32)));
        }),
        1
    );
    assert_eq!(count_allocs(|| drop(held.take())), 1);
    assert_eq!(
        count_allocs(|| {
            let _held = std::hint::black_box(Box::new(7_u32));
        }),
        2
    );
    let mut buffer = vec![3_u8; 8];
    let info = measure_allocations(|| buffer.try_reserve_exact(8).unwrap());
    assert_eq!(buffer.capacity(), 16);
    assert_eq!(info.count_total, 1);
    assert_eq!(info.count_current, 0);
    assert_eq!(info.bytes_current, 8);
    assert_eq!(info.bytes_max, 16);
    assert_eq!(count_allocs(|| drop(buffer)), 1);
    assert_eq!(count_allocs(|| {}), 0);
}
#[test]
fn safe_counter_resumes_panics_and_restores_measurement_and_nesting_state() {
    assert!(
        std::panic::catch_unwind(|| measure_allocations(|| panic!("counter control"))).is_err()
    );
    assert_eq!(count_allocs(|| {}), 0);
    assert!(
        std::panic::catch_unwind(|| measure_allocations(|| {
            let _nested = measure_allocations(|| {});
        }))
        .is_err()
    );
    assert_eq!(count_allocs(|| {}), 0);
}

const BLOCK: usize = 512;
const SOURCE: NodeId = NodeId::new(1);
const OUTPUT: NodeId = NodeId::new(2);

fn sine_plan() -> CompiledPlan {
    let profile = HostProfile::harness(
        SampleRate::new(48_000.0).expect("valid rate"),
        FrameCount::new(BLOCK as u64),
        ChannelLayout::Stereo,
    )
    .expect("valid harness profile");

    let ir = GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Sine {
                frequency: Hertz::new(440.0).expect("finite"),
                amplitude: Amplitude::new(0.5).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("readable plan");

    compile(&ir, &RenderConfig::new(profile))
        .into_plan()
        .expect("the plan fits the default profile")
}

#[test]
fn the_first_render_after_preparation_allocates_nothing() {
    let anchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO);
    let (_control, mut renderer) =
        StreamControl::open(sine_plan(), anchor).expect("preparation succeeds");
    let mut samples = vec![0.0_f32; BLOCK * 2];

    // Armed before the first call, not after a warm-up: lazy first-use allocation is
    // exactly what a warmed test cannot see.
    let allocs = count_allocs(|| {
        let output = AudioBlockMut::new(&mut samples, BLOCK, ChannelLayout::Stereo)
            .expect("a correctly shaped block");
        renderer
            .render(output, TimedEvents::EMPTY)
            .expect("the first call renders");
    });

    assert_eq!(
        allocs, 0,
        "the first render call after preparation allocated {allocs} time(s); every buffer the \
         loop touches is allocated at preparation"
    );
}

#[test]
fn repeated_renders_at_varying_block_sizes_allocate_nothing() {
    let (_control, mut renderer) = StreamControl::open(
        sine_plan(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .expect("preparation succeeds");
    let mut samples = vec![0.0_f32; BLOCK * 2];

    let allocs = count_allocs(|| {
        // Irregular sizes on purpose: a size the carry has never seen is where a
        // resize would happen if any survived.
        for frames in [1_usize, 64, 63, 65, 512, 7, 128] {
            let region = samples
                .get_mut(..frames * 2)
                .expect("the scratch covers every size used here");
            let output = AudioBlockMut::new(region, frames, ChannelLayout::Stereo)
                .expect("a correctly shaped block");
            renderer
                .render(output, TimedEvents::EMPTY)
                .expect("every size up to the maximum renders");
        }
    });

    assert_eq!(allocs, 0, "rendering allocated {allocs} time(s)");
}

#[test]
fn resolving_and_applying_events_allocates_nothing() {
    let (_control, mut renderer) = StreamControl::open(
        sine_plan(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .expect("preparation succeeds");
    let epoch = renderer.epoch();
    let slot = renderer
        .plan()
        .resolve_parameter(SOURCE, parameters::SINE_FREQUENCY)
        .expect("the sine declares a frequency parameter");
    let mut samples = vec![0.0_f32; BLOCK * 2];

    // Presented in descending position order, so the in-place sort has work to do —
    // the one sort the loop performs, and the one that must not allocate.
    let events: Vec<TimedEvent> = (0..8)
        .rev()
        .map(|index| {
            TimedEvent::new(
                EventEnvelope::new(epoch, SampleTime::new(index * 8), TimeSource::Compiled),
                EventPayload::SetParameter {
                    slot,
                    value: ParameterValue::new(220.0 + index as f32).expect("finite"),
                },
            )
        })
        .collect();

    let allocs = count_allocs(|| {
        let region = samples
            .get_mut(..128 * 2)
            .expect("the scratch covers 128 frames");
        let output = AudioBlockMut::new(region, 128, ChannelLayout::Stereo)
            .expect("a correctly shaped block");
        renderer
            .render(output, TimedEvents::new(&events))
            .expect("the span fits the quanta this call renders");
    });

    assert_eq!(
        allocs, 0,
        "event resolution allocated {allocs} time(s); the scratch is preallocated and the sort \
         is in place"
    );
}

#[test]
fn selecting_a_compiled_schedule_for_the_first_call_allocates_nothing() {
    let anchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO);
    let (mut control, mut renderer) =
        StreamControl::open(sine_plan(), anchor).expect("preparation succeeds");
    let slot = renderer
        .plan()
        .resolve_parameter(SOURCE, parameters::SINE_FREQUENCY)
        .expect("the sine declares a frequency parameter");
    let events = [crate::schedule::PlanEvent::new(
        PlanPosition::ZERO,
        crate::schedule::CompiledPayload::SetParameter {
            slot,
            value: ParameterValue::new(880.0).expect("finite"),
        },
    )];
    let stream = crate::schedule::AdmittedCompiledStream::admit(renderer.plan(), &events)
        .expect("one event fits the compiled share");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &stream).expect("the schedule is valid");
    // Prepared outside the counted region, like every other store the loop uses.
    let mut arbiter = crate::publish::PublicationArbiter::prepare(
        &crate::profile::HostProfile::harness(
            crate::quantities::SampleRate::new(48_000.0).expect("a valid rate"),
            crate::time::FrameCount::new(BLOCK as u64),
            ChannelLayout::Stereo,
        )
        .expect("the harness profile is valid"),
    )
    .expect("the publication store is preparable");
    let mut samples = vec![0.0_f32; 128 * 2];

    let allocs = count_allocs(|| {
        let output = AudioBlockMut::new(&mut samples, 128, ChannelLayout::Stereo)
            .expect("a correctly shaped block");
        scheduler
            .render(&mut renderer, &mut arbiter, output)
            .expect("the first scheduled call renders");
    });

    assert_eq!(
        allocs, 0,
        "compiled schedule selection and rendering allocated {allocs} time(s)"
    );
}

#[test]
fn a_complete_publication_pass_allocates_nothing() {
    // The behavioural half of the arbiter's real-time guarantee. The source scan can be
    // escaped by moving work out of the scanned file or by naming an allocating method
    // like an accessor; this one cannot, because it counts what the allocator actually
    // did. It drives a full pass — open, fill every publishable class to its share across
    // two quanta, and seal — so a store that grew rather than being written by index shows
    // up here whatever the call is named.
    use crate::profile::HostProfile;
    use crate::publish::{ProducerClass, PublicationArbiter};
    use crate::quantities::SampleRate;
    use crate::render::{EventEnvelope, TimedEvent};
    use crate::time::{FrameCount, QUANTUM_FRAMES, StreamEpoch, TimeSource};

    let host = HostProfile::harness(
        SampleRate::new(48_000.0).expect("a valid rate"),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .expect("the default harness profile is valid");
    let mut arbiter = PublicationArbiter::prepare(&host).expect("preparable");
    let slot = crate::plan::ParameterSlot::new(crate::plan::PlanId::FILL, 0);
    let event = |quantum: u64| {
        TimedEvent::new(
            EventEnvelope::new(
                StreamEpoch::from_raw(1),
                SampleTime::new(quantum * u64::from(QUANTUM_FRAMES) + 1),
                TimeSource::Compiled,
            ),
            EventPayload::SetParameter {
                slot,
                value: ParameterValue::ZERO,
            },
        )
    };

    let allocs = count_allocs(|| {
        let mut publication = arbiter
            .open(SampleTime::ZERO, 2)
            .expect("a two-quantum window");
        for class in ProducerClass::ALL {
            let share = class.share_of(&host).get();
            for quantum in 0..2 {
                for _ in 0..share {
                    publication
                        .charge(class, event(quantum))
                        .expect("inside the share");
                }
            }
        }
        let batch = publication.seal();
        assert!(!batch.is_empty(), "the pass published something to measure");
    });

    assert_eq!(
        allocs, 0,
        "a publication pass allocated {allocs} time(s); the store is preallocated and written \
         by index"
    );
}

#[test]
fn yams_control_allocates_nothing_at_the_profiles_voice_and_block_maximum() {
    use crate::script::{ProjectSeed, ScriptIdentity, ScriptStateId};
    let profile = HostProfile::harness(
        SampleRate::new(48_000.0).expect("rate"),
        FrameCount::new(BLOCK as u64),
        ChannelLayout::Mono,
    )
    .expect("profile");
    let voices = profile
        .limits()
        .voices()
        .maximum_voices_per_instrument()
        .get();
    let mut identity = ScriptIdentity::new(SOURCE, ScriptStateId::new(7), ProjectSeed::new(9));
    let program = identity
        .compile_control(
            "param step = 0.125 [0, 1]\nout = rand(0, 1) + accum(step)",
            profile.capabilities().sample_rate(),
            &[],
        )
        .expect("program");
    let ir = GraphIr::builder()
        .script(program, ExecutionScope::Voice)
        .node(
            NodeId::new(10),
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::Voice,
        )
        .node(
            NodeId::new(11),
            IrNodeKind::Amplifier,
            ExecutionScope::Voice,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(10), PortId::FIRST),
            (NodeId::new(11), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (SOURCE, PortId::FIRST),
            (NodeId::new(11), crate::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (NodeId::new(11), PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(crate::ir::PlanDeclarations {
            note_producers: vec![crate::ir::NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: crate::quantities::HeldNoteCount::measured(voices),
                simultaneous_holds: crate::quantities::EventCount::NONE,
            }],
            ..crate::ir::PlanDeclarations::default()
        })
        .build()
        .expect("IR");
    let plan = compile(&ir, &RenderConfig::new(profile))
        .into_plan()
        .expect("admission");
    assert_eq!(plan.voice_instances().get(), voices);
    let (_control, mut renderer) = StreamControl::open(
        plan,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .expect("stream");
    let mut samples = vec![0.0; BLOCK];
    let allocations = count_allocs(|| {
        for _ in 0..3 {
            renderer
                .render(
                    AudioBlockMut::new(&mut samples, BLOCK, ChannelLayout::Mono).expect("block"),
                    TimedEvents::EMPTY,
                )
                .expect("render");
        }
    });
    assert_eq!(allocations, 0);
    assert!(samples.iter().any(|value| *value > 0.0));
}

#[test]
fn yams_audio_allocates_nothing_at_the_profiles_voice_and_block_maximum() {
    use crate::script::{ProjectSeed, ScriptIdentity, ScriptStateId};
    let profile = HostProfile::harness(
        SampleRate::new(48_000.0).expect("rate"),
        FrameCount::new(BLOCK as u64),
        ChannelLayout::Stereo,
    )
    .expect("profile");
    let voices = profile
        .limits()
        .voices()
        .maximum_voices_per_instrument()
        .get();
    let program = ScriptIdentity::new(SOURCE, ScriptStateId::new(7), ProjectSeed::new(9)).compile_audio(
        "param step = 0.125 [0, 1]\narr scale = [0, 2, 4, 5, 7, 9, 11]\nout.left = scale_snap(rand(0, 12), scale)\nout.right = tanh(accum(step))",
        profile.capabilities().sample_rate(), ChannelLayout::Stereo, &[]).expect("program");
    let ir = GraphIr::builder()
        .script(program, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(crate::ir::PlanDeclarations {
            note_producers: vec![crate::ir::NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: crate::quantities::HeldNoteCount::measured(voices),
                simultaneous_holds: crate::quantities::EventCount::NONE,
            }],
            ..crate::ir::PlanDeclarations::default()
        })
        .build()
        .expect("IR");
    let plan = compile(&ir, &RenderConfig::new(profile))
        .into_plan()
        .expect("admission");
    assert_eq!(plan.voice_instances().get(), voices);
    let (_control, mut renderer) = StreamControl::open(
        plan,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .expect("stream");
    let mut samples = vec![0.0; BLOCK * 2];
    let allocations = count_allocs(|| {
        for _ in 0..3 {
            renderer
                .render(
                    AudioBlockMut::new(&mut samples, BLOCK, ChannelLayout::Stereo).expect("block"),
                    TimedEvents::EMPTY,
                )
                .expect("render");
        }
    });
    assert_eq!(allocations, 0);
    assert!(samples.iter().any(|value| *value > 0.0));
}

#[test]
fn a_compressor_allocates_nothing_from_the_first_callback() {
    let [source, compressor, output] = [1, 2, 3].map(NodeId::new);
    let mut graph = GraphIr::builder();
    for (id, kind) in [
        (
            source,
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
        ),
        (
            compressor,
            IrNodeKind::Compressor {
                settings: crate::dynamics::CompressorSettings::default(),
            },
        ),
        (output, IrNodeKind::Output),
    ] {
        graph = graph.node(id, kind, ExecutionScope::Global);
    }
    for (from, to) in [(source, compressor), (compressor, output)] {
        graph = graph.connect(
            (from, PortId::FIRST),
            (to, PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    let profile = HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap();
    let outcome = compile(&graph.build().unwrap(), &RenderConfig::new(profile));
    let (_, mut renderer) = StreamControl::open(
        outcome.plan().unwrap().clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let mut buffer = [0.0; 512];
    let allocations = count_allocs(|| {
        for _ in 0..20 {
            renderer
                .render(
                    AudioBlockMut::new(&mut buffer, 256, ChannelLayout::Stereo).unwrap(),
                    TimedEvents::EMPTY,
                )
                .unwrap();
        }
    });
    assert_eq!(allocations, 0);
    assert!(buffer.iter().any(|sample| *sample != 0.0));
}
