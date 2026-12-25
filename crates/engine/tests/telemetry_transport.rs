//! Cross-thread lock-free telemetry transport, live subscribe/unsubscribe, decimation,
//! plan handoff, and audio-thread allocation-freedom tests (`ADR-0027`, `HOST-INV-023`).

use perty_engine::compile::{RenderConfig, compile};
use perty_engine::ir::{
    ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations, PortId,
    SignalDomain,
};
use perty_engine::observe::{
    Decimation, DecimationFactor, ObservationHandoffError, ObservationSubscriptions,
    TelemetryRefused, TelemetryTransport,
};
use perty_engine::oversampling::InstrumentRate;
use perty_engine::plan::CompiledPlan;
use perty_engine::profile::{HostProfile, ObservationLimits, RenderLimits};
use perty_engine::publish::PublicationArbiter;
use perty_engine::quantities::{
    Amplitude, ChannelLayout, EventCount, HeldNoteCount, Hertz, MidiNote, NormalizedValue,
    PreparedBytes, SampleRate, Seconds, TapCount, Velocity,
};
use perty_engine::render::{AudioBlockMut, PreparedRenderer};
use perty_engine::schedule::{
    AdmittedCompiledStream, CompiledEventScheduler, CompiledPayload, PlanEvent,
};
use perty_engine::stream::StreamControl;
use perty_engine::time::{FrameCount, PlanPosition, QUANTUM_FRAMES, SampleTime, StreamAnchor};
use perty_engine::tuning::PreparedTuning;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

const Q: usize = QUANTUM_FRAMES as usize;
const ORIGIN: StreamAnchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO);

const OSC: NodeId = NodeId::new(1);
const ENV: NodeId = NodeId::new(2);
const AMP: NodeId = NodeId::new(3);
const MON: NodeId = NodeId::new(4);
const EXTRA_MON: NodeId = NodeId::new(5);
const OUT: NodeId = NodeId::new(6);

fn profile(layout: ChannelLayout, ring_frames: u64) -> HostProfile {
    let base = HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        layout,
    )
    .unwrap();
    let limits = base.limits();
    let observation = ObservationLimits::new(
        limits.observation().max_observation_taps(),
        FrameCount::new(ring_frames),
        limits.observation().analyzer_fft_size(),
    )
    .unwrap();
    let updated = RenderLimits::new(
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
    .unwrap();
    HostProfile::new(base.capabilities(), updated).unwrap()
}

fn monitored_voice_plan(prof: HostProfile, extra_mon: bool, rate: InstrumentRate) -> CompiledPlan {
    let mut builder = GraphIr::builder()
        .node(
            OSC,
            IrNodeKind::Sine {
                frequency: Hertz::new(440.0).unwrap(),
                amplitude: Amplitude::new(0.75).unwrap(),
            },
            ExecutionScope::Voice,
        )
        .node(
            ENV,
            IrNodeKind::Envelope {
                attack: Seconds::new(0.002).unwrap(),
                decay: Seconds::new(0.05).unwrap(),
                sustain: NormalizedValue::new(0.8).unwrap(),
                release: Seconds::new(0.05).unwrap(),
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMP, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(MON, IrNodeKind::Monitor, ExecutionScope::Voice)
        .node(OUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (OSC, PortId::FIRST),
            (AMP, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENV, PortId::FIRST),
            (AMP, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMP, PortId::FIRST),
            (MON, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (MON, PortId::FIRST),
            (OUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .instrument_scope(
            ExecutionScope::Voice,
            PreparedTuning::equal_temperament().unwrap(),
            Seconds::ZERO,
            rate,
        )
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(4),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(4),
            ..PlanDeclarations::default()
        });
    if extra_mon {
        builder = builder
            .node(EXTRA_MON, IrNodeKind::Monitor, ExecutionScope::Voice)
            .connect(
                (OSC, PortId::FIRST),
                (EXTRA_MON, PortId::FIRST),
                SignalDomain::Audio,
            );
    }
    let ir = builder.build().unwrap();
    compile(&ir, &RenderConfig::new(prof)).into_plan().unwrap()
}

fn note_events(plan: &CompiledPlan) -> Vec<PlanEvent> {
    let slot = plan.resolve_note(ENV).unwrap();
    vec![PlanEvent::new(
        PlanPosition::ZERO,
        CompiledPayload::NoteOn {
            slot,
            key: MidiNote::new(69).unwrap(),
            velocity: Velocity::FULL,
        },
    )]
}

struct Rig {
    renderer: PreparedRenderer,
    scheduler: CompiledEventScheduler,
    arbiter: PublicationArbiter,
    _control: StreamControl,
}

impl Rig {
    fn open(prof: &HostProfile, plan: &CompiledPlan) -> Self {
        let (mut control, renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
        let stream = AdmittedCompiledStream::admit(plan, &note_events(plan)).unwrap();
        let scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
        let arbiter = PublicationArbiter::prepare(prof).unwrap();
        Self {
            renderer,
            scheduler,
            arbiter,
            _control: control,
        }
    }

    fn render_quanta(
        &mut self,
        quanta: usize,
        mut store: Option<&mut ObservationSubscriptions>,
    ) -> Vec<f32> {
        let mut out = Vec::new();
        let mut block = vec![0.0_f32; Q];
        for _ in 0..quanta {
            let view = AudioBlockMut::new(&mut block, Q, ChannelLayout::Mono).unwrap();
            self.scheduler
                .render_observed(
                    &mut self.renderer,
                    &mut self.arbiter,
                    None,
                    store.as_deref_mut(),
                    view,
                )
                .unwrap();
            out.extend_from_slice(&block);
        }
        out
    }
}

#[test]
fn telemetry_is_bit_invariant_and_allocation_free_on_audio_thread() {
    let prof = profile(ChannelLayout::Mono, 8 * Q as u64);
    let plan = monitored_voice_plan(prof, false, InstrumentRate::Base);
    let tap = plan.resolve_tap(MON, PortId::FIRST).unwrap();

    let baseline = Rig::open(&prof, &plan).render_quanta(16, None);

    let (producer, mut consumer) =
        TelemetryTransport::prepare(&prof, &plan, TapCount::limit(4).unwrap()).unwrap();
    let mut store = ObservationSubscriptions::prepare(&prof, &plan).unwrap();
    let bytes_without_tel = store.prepared_bytes().unwrap().get();
    assert!(store.is_pristine());
    store.attach_telemetry(producer);
    let bytes_with_tel = store.prepared_bytes().unwrap().get();
    assert!(
        bytes_with_tel > bytes_without_tel + 4 * 8 * Q as u64 * 4,
        "ObservationSubscriptions::prepared_bytes must account for attached telemetry rings"
    );
    assert!(store.is_pristine());

    let handle = consumer.subscribe(&plan, tap, Decimation::Raw).unwrap();
    let mut rig = Rig::open(&prof, &plan);
    let mut observed_out = Vec::new();
    let mut block = vec![0.0_f32; Q];
    let mut total_audio_allocs = 0u64;
    let mut captured = Vec::new();
    let mut scratch = vec![0.0_f32; 4 * Q];

    for _ in 0..16 {
        let view = AudioBlockMut::new(&mut block, Q, ChannelLayout::Mono).unwrap();
        let info = allocation_counter::measure(|| {
            rig.scheduler
                .render_observed(
                    &mut rig.renderer,
                    &mut rig.arbiter,
                    None,
                    Some(&mut store),
                    view,
                )
                .unwrap();
        });
        total_audio_allocs += info.count_total;
        observed_out.extend_from_slice(&block);

        let read = consumer.read(handle, &mut scratch).unwrap();
        assert_eq!(read.plan, plan.id());
        assert!(!read.ended);
        assert_eq!(read.dropped, FrameCount::ZERO);
        captured.extend_from_slice(&scratch[..read.frames.as_usize().unwrap()]);
    }

    assert_eq!(
        total_audio_allocs, 0,
        "audio-thread telemetry push must never allocate"
    );
    assert_eq!(
        baseline, observed_out,
        "ADR-0027 clause 3: telemetry must not alter any audio sample"
    );
    assert_eq!(captured, baseline[Q..]);
    assert!(
        !store.is_pristine(),
        "store with rendered telemetry producer must no longer report is_pristine()"
    );
}

#[test]
fn decimation_stride_and_peak_magnitude_match_reference() {
    let prof = profile(ChannelLayout::Mono, 16 * Q as u64);
    let plan = monitored_voice_plan(prof, false, InstrumentRate::Base);
    let tap = plan.resolve_tap(MON, PortId::FIRST).unwrap();
    let baseline = Rig::open(&prof, &plan).render_quanta(10, None);
    let expected_raw = &baseline[Q..]; // 9 rendered quanta = 576 frames

    // Stride(4): every 4th frame starting at index 0.
    {
        let (producer, mut consumer) =
            TelemetryTransport::prepare(&prof, &plan, TapCount::limit(2).unwrap()).unwrap();
        let mut store = ObservationSubscriptions::prepare(&prof, &plan).unwrap();
        store.attach_telemetry(producer);
        let factor = DecimationFactor::new(4).unwrap();
        let handle = consumer
            .subscribe(&plan, tap, Decimation::Stride(factor))
            .unwrap();
        let _ = Rig::open(&prof, &plan).render_quanta(10, Some(&mut store));
        let mut buf = vec![0.0_f32; 512];
        let read = consumer.read(handle, &mut buf).unwrap();
        assert_eq!(read.decimation, Decimation::Stride(factor));
        let got = &buf[..read.frames.as_usize().unwrap()];
        let expected: Vec<f32> = expected_raw.iter().step_by(4).copied().collect();
        assert_eq!(got, expected.as_slice());
    }

    // PeakMagnitude(8): max(|x|) over each 8-frame window.
    {
        let (producer, mut consumer) =
            TelemetryTransport::prepare(&prof, &plan, TapCount::limit(2).unwrap()).unwrap();
        let mut store = ObservationSubscriptions::prepare(&prof, &plan).unwrap();
        store.attach_telemetry(producer);
        let factor = DecimationFactor::new(8).unwrap();
        let handle = consumer
            .subscribe(&plan, tap, Decimation::PeakMagnitude(factor))
            .unwrap();
        let _ = Rig::open(&prof, &plan).render_quanta(10, Some(&mut store));
        let mut buf = vec![0.0_f32; 512];
        let read = consumer.read(handle, &mut buf).unwrap();
        assert_eq!(read.decimation, Decimation::PeakMagnitude(factor));
        let got = &buf[..read.frames.as_usize().unwrap()];
        let expected: Vec<f32> = expected_raw
            .as_chunks::<8>()
            .0
            .iter()
            .map(|chunk| chunk.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs())))
            .collect();
        assert_eq!(got, expected.as_slice());
    }
}

#[test]
fn slow_consumer_counts_evicted_oldest_frames_and_retains_newest() {
    let ring_frames = 4 * Q as u64;
    let prof = profile(ChannelLayout::Mono, ring_frames);
    let plan = monitored_voice_plan(prof, false, InstrumentRate::Base);
    let tap = plan.resolve_tap(MON, PortId::FIRST).unwrap();
    let baseline = Rig::open(&prof, &plan).render_quanta(12, None); // 11 rendered quanta pushed

    let (producer, mut consumer) =
        TelemetryTransport::prepare(&prof, &plan, TapCount::limit(2).unwrap()).unwrap();
    let mut store = ObservationSubscriptions::prepare(&prof, &plan).unwrap();
    store.attach_telemetry(producer);
    let handle = consumer.subscribe(&plan, tap, Decimation::Raw).unwrap();
    let _ = Rig::open(&prof, &plan).render_quanta(12, Some(&mut store));

    let mut buf = vec![0.0_f32; 8 * Q];
    let read = consumer.read(handle, &mut buf).unwrap();
    assert_eq!(read.frames, FrameCount::new(ring_frames));
    assert_eq!(
        read.dropped,
        FrameCount::new(11 * Q as u64 - ring_frames),
        "evicted frames must be reported accurately"
    );
    assert_eq!(read.behind, FrameCount::ZERO);
    let tail_start = baseline.len() - ring_frames as usize;
    assert_eq!(&buf[..ring_frames as usize], &baseline[tail_start..]);
}

#[test]
fn handoff_remaps_reordered_taps_updates_rate_and_ends_removed_taps() {
    let prof = profile(ChannelLayout::Mono, 16 * Q as u64);
    let old = monitored_voice_plan(prof, true, InstrumentRate::Base);
    let new = monitored_voice_plan(prof, false, InstrumentRate::Double);

    let old_mon = old.resolve_tap(MON, PortId::FIRST).unwrap();
    let old_extra = old.resolve_tap(EXTRA_MON, PortId::FIRST).unwrap();

    let (producer, mut consumer) =
        TelemetryTransport::prepare(&prof, &old, TapCount::limit(4).unwrap()).unwrap();
    let mut store = ObservationSubscriptions::prepare(&prof, &old).unwrap();
    store.attach_telemetry(producer);

    let h_keep = consumer.subscribe(&old, old_mon, Decimation::Raw).unwrap();
    let h_drop = consumer
        .subscribe(&old, old_extra, Decimation::Raw)
        .unwrap();

    // Render 4 quanta on old plan (3 rendered quanta = 192 frames) without reading yet.
    let _ = Rig::open(&prof, &old).render_quanta(4, Some(&mut store));

    // Prepare handoffs off-thread and apply at boundary with zero audio allocations.
    let store_handoff = store
        .prepare_handoff(&old, &new, PreparedBytes::limit(65_536).unwrap())
        .unwrap();
    let tel_handoff = store
        .telemetry_mut()
        .unwrap()
        .prepare_handoff(&old, &new, PreparedBytes::limit(65_536).unwrap())
        .unwrap();
    store.telemetry_mut().unwrap().stage_handoff(tel_handoff);

    let allocs = allocation_counter::measure(|| {
        store.handoff(&store_handoff).unwrap();
    });
    assert_eq!(
        allocs.count_total, 0,
        "telemetry handoff on audio thread must not allocate or drop"
    );
    assert!(
        store
            .telemetry_mut()
            .unwrap()
            .take_retired_handoff()
            .is_some()
    );

    // Render 3 quanta on new 2x plan (2 rendered quanta * 128 frames = 256 frames).
    let _ = Rig::open(&prof, &new).render_quanta(3, Some(&mut store));

    let mut buf = vec![0.0_f32; 1024];
    let read_keep = consumer.read(h_keep, &mut buf).unwrap();
    assert_eq!(read_keep.plan, new.id());
    assert_eq!(read_keep.generation.as_u64(), 1);
    assert_eq!(read_keep.metadata.rate, InstrumentRate::Double);
    assert!(!read_keep.ended);
    assert_eq!(read_keep.frames, FrameCount::new(2 * 2 * Q as u64));

    let read_drop = consumer.read(h_drop, &mut buf).unwrap();
    assert_eq!(read_drop.plan, new.id());
    assert!(read_drop.ended, "removed tap must report ended");
    assert_eq!(read_drop.frames, FrameCount::ZERO);

    assert!(matches!(
        consumer.subscribe(&old, old_mon, Decimation::Raw),
        Err(TelemetryRefused::ForeignPlan { .. })
    ));
}

#[test]
fn validation_refuses_invalid_inputs_by_name() {
    let prof = profile(ChannelLayout::Mono, 4 * Q as u64);
    let plan = monitored_voice_plan(prof, false, InstrumentRate::Base);
    let tap = plan.resolve_tap(MON, PortId::FIRST).unwrap();

    assert_eq!(
        DecimationFactor::new(0),
        Err(TelemetryRefused::InvalidDecimationFactor)
    );
    assert!(matches!(
        TelemetryTransport::prepare(&prof, &plan, TapCount::NONE),
        Err(TelemetryRefused::ZeroSlotCapacity)
    ));
    let over_limit = TapCount::limit(
        prof.limits()
            .observation()
            .max_observation_taps()
            .get()
            .saturating_add(1),
    )
    .unwrap();
    assert!(matches!(
        TelemetryTransport::prepare(&prof, &plan, over_limit),
        Err(TelemetryRefused::ExceedsHostTapLimit { .. })
    ));

    let (mut producer, mut consumer) =
        TelemetryTransport::prepare(&prof, &plan, TapCount::limit(1).unwrap()).unwrap();
    let h = consumer.subscribe(&plan, tap, Decimation::Raw).unwrap();
    assert!(matches!(
        consumer.subscribe(&plan, tap, Decimation::Raw),
        Err(TelemetryRefused::AlreadySubscribed { .. })
    ));
    assert!(consumer.unsubscribe(h));
    assert!(!consumer.unsubscribe(h));
    assert!(consumer.read(h, &mut [0.0; 16]).is_none());

    let plan2 = monitored_voice_plan(prof, false, InstrumentRate::Base);
    assert_eq!(
        producer
            .prepare_handoff(&plan, &plan2, PreparedBytes::measured(0))
            .unwrap_err(),
        ObservationHandoffError::Bytes
    );

    // Foreign-transport handoff and stale-generation same-plan replay are refused with Origin.
    let (foreign_producer, _foreign_consumer) =
        TelemetryTransport::prepare(&prof, &plan, TapCount::limit(1).unwrap()).unwrap();
    let foreign_handoff = foreign_producer
        .prepare_handoff(&plan, &plan2, PreparedBytes::limit(65_536).unwrap())
        .unwrap();
    assert_eq!(
        producer.handoff(&foreign_handoff),
        Err(ObservationHandoffError::Origin)
    );
    let same_plan_handoff = producer
        .prepare_handoff(&plan, &plan, PreparedBytes::limit(65_536).unwrap())
        .unwrap();
    producer.handoff(&same_plan_handoff).unwrap();
    assert_eq!(
        producer.handoff(&same_plan_handoff),
        Err(ObservationHandoffError::Origin),
        "replaying a same-plan handoff on a newer generation must be refused"
    );
}

#[test]
fn concurrent_live_subscribe_unsubscribe_and_reads_never_tear_or_leak() {
    let prof = profile(ChannelLayout::Mono, 16 * Q as u64);
    let plan = monitored_voice_plan(prof, true, InstrumentRate::Base);
    let tap_a = plan.resolve_tap(MON, PortId::FIRST).unwrap();
    let tap_b = plan.resolve_tap(EXTRA_MON, PortId::FIRST).unwrap();

    let (producer, mut consumer) =
        TelemetryTransport::prepare(&prof, &plan, TapCount::limit(2).unwrap()).unwrap();
    let mut store = ObservationSubscriptions::prepare(&prof, &plan).unwrap();
    store.attach_telemetry(producer);

    let stop = Arc::new(AtomicBool::new(false));
    let ready = Arc::new(AtomicBool::new(false));
    let stop_audio = Arc::clone(&stop);
    let ready_audio = Arc::clone(&ready);
    let plan_audio = plan.clone();

    let audio_thread = thread::spawn(move || {
        let mut rig = Rig::open(&prof, &plan_audio);
        let mut block = vec![0.0_f32; Q];
        ready_audio.store(true, Ordering::Release);
        while !stop_audio.load(Ordering::Acquire) {
            let view = AudioBlockMut::new(&mut block, Q, ChannelLayout::Mono).unwrap();
            rig.scheduler
                .render_observed(
                    &mut rig.renderer,
                    &mut rig.arbiter,
                    None,
                    Some(&mut store),
                    view,
                )
                .unwrap();
        }
    });

    while !ready.load(Ordering::Acquire) {
        thread::yield_now();
    }

    let mut buf = vec![0.0_f32; 512];
    let mut total_read = 0u64;
    for cycle in 0..24 {
        let tap = if cycle % 2 == 0 { tap_a } else { tap_b };
        let handle = consumer.subscribe(&plan, tap, Decimation::Raw).unwrap();
        if cycle % 3 == 1 {
            assert!(consumer.set_decimation(
                handle,
                Decimation::PeakMagnitude(DecimationFactor::new(4).unwrap())
            ));
        }
        for attempt in 0..200 {
            let read = consumer.read(handle, &mut buf).unwrap();
            assert_eq!(read.plan, plan.id());
            let n = read.frames.as_usize().unwrap();
            for &sample in &buf[..n] {
                assert!(sample.is_finite(), "sample must stay finite");
                assert!(sample.abs() <= 1.5, "no torn bit-pattern sample: {sample}");
            }
            total_read += read.frames.as_u64();
            if n > 0 {
                break;
            }
            if attempt > 20 {
                thread::sleep(std::time::Duration::from_millis(1));
            } else {
                thread::yield_now();
            }
        }
        assert!(consumer.unsubscribe(handle));
    }

    stop.store(true, Ordering::Release);
    audio_thread.join().unwrap();
    assert!(total_read > 0, "consumer should have drained live frames");
}

#[test]
fn peak_magnitude_factor_one_applies_abs() {
    let prof = profile(ChannelLayout::Mono, 16 * Q as u64);
    let plan = monitored_voice_plan(prof, false, InstrumentRate::Base);
    let tap = plan.resolve_tap(MON, PortId::FIRST).unwrap();
    let baseline = Rig::open(&prof, &plan).render_quanta(10, None);
    let expected_raw = &baseline[Q..];
    assert!(
        expected_raw.iter().any(|&s| s < -0.05),
        "test signal must include negative samples"
    );

    let (producer, mut consumer) =
        TelemetryTransport::prepare(&prof, &plan, TapCount::limit(2).unwrap()).unwrap();
    let mut store = ObservationSubscriptions::prepare(&prof, &plan).unwrap();
    store.attach_telemetry(producer);

    let handle = consumer
        .subscribe(&plan, tap, Decimation::PeakMagnitude(DecimationFactor::ONE))
        .unwrap();
    let _ = Rig::open(&prof, &plan).render_quanta(10, Some(&mut store));

    let mut buf = vec![0.0_f32; expected_raw.len() + Q];
    let read = consumer.read(handle, &mut buf).unwrap();
    let got = &buf[..read.frames.as_usize().unwrap()];
    let expected: Vec<f32> = expected_raw.iter().map(|s| s.abs()).collect();
    assert_eq!(got, expected.as_slice());
}

#[test]
fn unread_frames_before_first_read_across_multiple_handoffs_are_reported_dropped() {
    let prof = profile(ChannelLayout::Mono, 16 * Q as u64);
    let p1 = monitored_voice_plan(prof, false, InstrumentRate::Base);
    let p2 = monitored_voice_plan(prof, false, InstrumentRate::Base);
    let p3 = monitored_voice_plan(prof, false, InstrumentRate::Base);
    let tap1 = p1.resolve_tap(MON, PortId::FIRST).unwrap();

    let (producer, mut consumer) =
        TelemetryTransport::prepare(&prof, &p1, TapCount::limit(2).unwrap()).unwrap();
    let mut store = ObservationSubscriptions::prepare(&prof, &p1).unwrap();
    store.attach_telemetry(producer);

    let handle = consumer.subscribe(&p1, tap1, Decimation::Raw).unwrap();

    // Write 3 rendered quanta (192 frames) on p1 without reading.
    let _ = Rig::open(&prof, &p1).render_quanta(4, Some(&mut store));

    // Handoff p1 -> p2, then write 2 rendered quanta (128 frames) on p2 without reading.
    let s12 = store
        .prepare_handoff(&p1, &p2, PreparedBytes::limit(65_536).unwrap())
        .unwrap();
    let t12 = store
        .telemetry_mut()
        .unwrap()
        .prepare_handoff(&p1, &p2, PreparedBytes::limit(65_536).unwrap())
        .unwrap();
    store.telemetry_mut().unwrap().stage_handoff(t12);
    store.handoff(&s12).unwrap();
    let _ = store.telemetry_mut().unwrap().take_retired_handoff();
    let _ = Rig::open(&prof, &p2).render_quanta(3, Some(&mut store));

    // Handoff p2 -> p3, then write 2 rendered quanta (128 frames) on p3 before the first read.
    let s23 = store
        .prepare_handoff(&p2, &p3, PreparedBytes::limit(65_536).unwrap())
        .unwrap();
    let t23 = store
        .telemetry_mut()
        .unwrap()
        .prepare_handoff(&p2, &p3, PreparedBytes::limit(65_536).unwrap())
        .unwrap();
    store.telemetry_mut().unwrap().stage_handoff(t23);
    store.handoff(&s23).unwrap();
    let _ = store.telemetry_mut().unwrap().take_retired_handoff();
    let _ = Rig::open(&prof, &p3).render_quanta(3, Some(&mut store));

    let mut buf = vec![0.0_f32; 512];
    let read = consumer.read(handle, &mut buf).unwrap();
    assert_eq!(read.plan, p3.id());
    assert_eq!(read.frames, FrameCount::new(2 * Q as u64));
    assert_eq!(
        read.dropped,
        FrameCount::new((3 + 2) * Q as u64),
        "all unread frames from p1 and p2 must be accounted for in dropped"
    );
}

#[test]
fn concurrent_handoffs_and_rapid_resubscribe_never_tear_or_overwrite_successor() {
    let prof = profile(ChannelLayout::Mono, 8 * Q as u64);
    let plan_base = monitored_voice_plan(prof, true, InstrumentRate::Base);
    let plan_double = monitored_voice_plan(prof, true, InstrumentRate::Double);

    let (producer, mut consumer) =
        TelemetryTransport::prepare(&prof, &plan_base, TapCount::limit(2).unwrap()).unwrap();
    let mut store = ObservationSubscriptions::prepare(&prof, &plan_base).unwrap();
    store.attach_telemetry(producer);

    // Alternate plans repeatedly on the audio thread.
    let rounds = 20usize;
    let mut plan_sequence = Vec::with_capacity(rounds);
    for r in 0..rounds {
        let next_plan = if r % 2 == 0 {
            plan_double.clone()
        } else {
            plan_base.clone()
        };
        plan_sequence.push(next_plan);
    }

    let stop = Arc::new(AtomicBool::new(false));
    let stop_audio = Arc::clone(&stop);
    let p_base_audio = plan_base.clone();

    let audio_thread = thread::spawn(move || {
        let mut active_plan = p_base_audio;
        let mut rig = Rig::open(&prof, &active_plan);
        let mut block = vec![0.0_f32; Q];

        for next_plan in plan_sequence {
            for _ in 0..4 {
                let view = AudioBlockMut::new(&mut block, Q, ChannelLayout::Mono).unwrap();
                rig.scheduler
                    .render_observed(
                        &mut rig.renderer,
                        &mut rig.arbiter,
                        None,
                        Some(&mut store),
                        view,
                    )
                    .unwrap();
            }
            let s_handoff = store
                .prepare_handoff(
                    &active_plan,
                    &next_plan,
                    PreparedBytes::limit(65_536).unwrap(),
                )
                .unwrap();
            let t_handoff = store
                .telemetry_mut()
                .unwrap()
                .prepare_handoff(
                    &active_plan,
                    &next_plan,
                    PreparedBytes::limit(65_536).unwrap(),
                )
                .unwrap();
            store.telemetry_mut().unwrap().stage_handoff(t_handoff);
            store.handoff(&s_handoff).unwrap();
            let _ = store.telemetry_mut().unwrap().take_retired_handoff();
            active_plan = next_plan;
            rig = Rig::open(&prof, &active_plan);
            thread::yield_now();
        }
        while !stop_audio.load(Ordering::Acquire) {
            let view = AudioBlockMut::new(&mut block, Q, ChannelLayout::Mono).unwrap();
            rig.scheduler
                .render_observed(
                    &mut rig.renderer,
                    &mut rig.arbiter,
                    None,
                    Some(&mut store),
                    view,
                )
                .unwrap();
            thread::yield_now();
        }
    });

    let tap_base = plan_base.resolve_tap(MON, PortId::FIRST).unwrap();
    let tap_double = plan_double.resolve_tap(MON, PortId::FIRST).unwrap();
    let mut buf = vec![0.0_f32; 512];
    let mut observed_reads = 0usize;

    for _ in 0..80 {
        let active_id = consumer.active_plan();
        let (target_plan, target_tap) = if active_id == plan_base.id() {
            (&plan_base, tap_base)
        } else {
            (&plan_double, tap_double)
        };
        let handle = match consumer.subscribe(target_plan, target_tap, Decimation::Raw) {
            Ok(h) => h,
            Err(TelemetryRefused::ForeignPlan { .. } | TelemetryRefused::StalePlan { .. }) => {
                thread::yield_now();
                continue;
            }
            Err(other) => panic!("unexpected subscribe refusal: {other:?}"),
        };
        for _ in 0..6 {
            let read = consumer.read(handle, &mut buf).unwrap();
            // Descriptor consistency: plan ID, generation parity, and oversampling rate MUST agree!
            if read.plan == plan_base.id() {
                assert_eq!(read.metadata.rate, InstrumentRate::Base);
                assert_eq!(
                    read.generation.as_u64() % 2,
                    0,
                    "plan_base only occurs on even generations, got {:?}",
                    read.generation
                );
            } else if read.plan == plan_double.id() {
                assert_eq!(read.metadata.rate, InstrumentRate::Double);
                assert_eq!(
                    read.generation.as_u64() % 2,
                    1,
                    "plan_double only occurs on odd generations, got {:?}",
                    read.generation
                );
            } else {
                panic!("unknown plan id {:?}", read.plan);
            }
            assert!(
                !read.ended,
                "MON exists in both plans and must never be falsely ended by a raced handoff"
            );
            let n = read.frames.as_usize().unwrap();
            for &s in &buf[..n] {
                assert!(s.is_finite() && s.abs() <= 1.5);
            }
            observed_reads += 1;
            thread::yield_now();
        }
        assert!(consumer.unsubscribe(handle));
    }

    stop.store(true, Ordering::Release);
    audio_thread.join().unwrap();
    assert!(observed_reads > 0);
}

#[test]
fn changing_decimation_before_read_reports_discarded_unread_frames() {
    let prof = profile(ChannelLayout::Mono, 16 * Q as u64);
    let plan = monitored_voice_plan(prof, false, InstrumentRate::Base);
    let tap = plan.resolve_tap(MON, PortId::FIRST).unwrap();

    let (producer, mut consumer) =
        TelemetryTransport::prepare(&prof, &plan, TapCount::limit(2).unwrap()).unwrap();
    let mut store = ObservationSubscriptions::prepare(&prof, &plan).unwrap();
    store.attach_telemetry(producer);

    let handle = consumer.subscribe(&plan, tap, Decimation::Raw).unwrap();
    // Render 3 quanta = 2 rendered quanta pushed (128 raw frames) without reading.
    let mut rig = Rig::open(&prof, &plan);
    let _ = rig.render_quanta(3, Some(&mut store));

    // Switch decimation policy before draining the raw frames.
    assert!(consumer.set_decimation(
        handle,
        Decimation::Stride(DecimationFactor::new(4).unwrap())
    ));
    // Render 2 more quanta under Stride(4) -> 2 * (64 / 4) = 32 stride frames.
    let _ = rig.render_quanta(2, Some(&mut store));

    let mut buf = vec![0.0_f32; 256];
    let read = consumer.read(handle, &mut buf).unwrap();
    assert_eq!(read.frames, FrameCount::new(32));
    assert_eq!(
        read.dropped,
        FrameCount::new(2 * Q as u64),
        "all unread raw frames skipped by set_decimation must be reported in dropped"
    );
}

#[test]
fn decimation_change_after_handoff_never_labels_raw_successor_frames_as_strided() {
    let prof = profile(ChannelLayout::Mono, 16 * Q as u64);
    let p1 = monitored_voice_plan(prof, false, InstrumentRate::Base);
    let p2 = monitored_voice_plan(prof, false, InstrumentRate::Base);
    let tap1 = p1.resolve_tap(MON, PortId::FIRST).unwrap();

    let (producer, mut consumer) =
        TelemetryTransport::prepare(&prof, &p1, TapCount::limit(2).unwrap()).unwrap();
    let mut store = ObservationSubscriptions::prepare(&prof, &p1).unwrap();
    store.attach_telemetry(producer);

    let handle = consumer.subscribe(&p1, tap1, Decimation::Raw).unwrap();

    // Handoff p1 -> p2, then render 2 quanta (1 rendered quantum = 64 raw frames) on p2.
    let s12 = store
        .prepare_handoff(&p1, &p2, PreparedBytes::limit(65_536).unwrap())
        .unwrap();
    let t12 = store
        .telemetry_mut()
        .unwrap()
        .prepare_handoff(&p1, &p2, PreparedBytes::limit(65_536).unwrap())
        .unwrap();
    store.telemetry_mut().unwrap().stage_handoff(t12);
    store.handoff(&s12).unwrap();
    let _ = store.telemetry_mut().unwrap().take_retired_handoff();

    let mut rig2 = Rig::open(&prof, &p2);
    let _ = rig2.render_quanta(2, Some(&mut store));

    // Switch decimation and read BEFORE any strided quantum is rendered.
    let stride = Decimation::Stride(DecimationFactor::new(4).unwrap());
    assert!(consumer.set_decimation(handle, stride));
    let mut buf = vec![0.0_f32; 256];
    let r_empty = consumer.read(handle, &mut buf).unwrap();
    assert_eq!(r_empty.plan, p2.id());
    assert_eq!(r_empty.frames, FrameCount::ZERO);

    // Render 1 strided quantum (16 frames) and verify ONLY those 16 frames are returned,
    // with the 64 skipped raw frames reported in dropped.
    let _ = rig2.render_quanta(1, Some(&mut store));
    let r_stride = consumer.read(handle, &mut buf).unwrap();
    assert_eq!(r_stride.decimation, stride);
    assert_eq!(r_stride.frames, FrameCount::new(16));
    assert_eq!(r_stride.dropped, FrameCount::new(Q as u64));
}

#[test]
fn dropping_producer_preserves_unread_tail_marks_ended_and_refuses_new_subscriptions() {
    let prof = profile(ChannelLayout::Mono, 8 * Q as u64);
    let plan = monitored_voice_plan(prof, false, InstrumentRate::Base);
    let tap = plan.resolve_tap(MON, PortId::FIRST).unwrap();
    let baseline = Rig::open(&prof, &plan).render_quanta(4, None);

    let (producer, mut consumer) =
        TelemetryTransport::prepare(&prof, &plan, TapCount::limit(2).unwrap()).unwrap();
    let mut store = ObservationSubscriptions::prepare(&prof, &plan).unwrap();
    store.attach_telemetry(producer);
    let handle = consumer.subscribe(&plan, tap, Decimation::Raw).unwrap();

    // Render 4 quanta (3 rendered quanta = 192 frames) without reading, then drop the store/producer.
    let _ = Rig::open(&prof, &plan).render_quanta(4, Some(&mut store));
    drop(store);

    // Calling set_decimation after producer termination MUST be rejected so the preserved
    // unread tail remains intact for draining.
    assert!(!consumer.set_decimation(
        handle,
        Decimation::Stride(DecimationFactor::new(4).unwrap())
    ));

    // First read MUST still deliver the complete unread labelled tail with `ended: true` and `dropped == 0`!
    let mut buf = vec![0.0_f32; 4 * Q];
    let read = consumer.read(handle, &mut buf).unwrap();
    assert!(read.ended, "dropping producer must mark consumer ended");
    assert_eq!(read.plan, plan.id());
    assert_eq!(read.dropped, FrameCount::ZERO);
    assert_eq!(read.frames, FrameCount::new(3 * Q as u64));
    assert_eq!(&buf[..3 * Q], &baseline[Q..]);

    // Subsequent read is empty and ended; new subscriptions are refused.
    let read2 = consumer.read(handle, &mut buf).unwrap();
    assert!(read2.ended);
    assert_eq!(read2.frames, FrameCount::ZERO);
    assert!(consumer.unsubscribe(handle));
    assert_eq!(
        consumer.subscribe(&plan, tap, Decimation::Raw),
        Err(TelemetryRefused::TransportEnded)
    );
}

#[test]
fn decimation_change_followed_by_end_accounts_for_skipped_unread_tail_and_rejects_dup_remap() {
    let prof = profile(ChannelLayout::Mono, 8 * Q as u64);
    let plan = monitored_voice_plan(prof, true, InstrumentRate::Base);
    let tap_a = plan.resolve_tap(MON, PortId::FIRST).unwrap();
    let tap_b = plan.resolve_tap(EXTRA_MON, PortId::FIRST).unwrap();

    // 1. Duplicate destinations in `prepare_handoff_mapped` are refused with Geometry.
    let plan2 = monitored_voice_plan(prof, true, InstrumentRate::Base);
    let dst = plan2.resolve_tap(MON, PortId::FIRST).unwrap();
    let (probe_producer, _probe_consumer) =
        TelemetryTransport::prepare(&prof, &plan, TapCount::limit(2).unwrap()).unwrap();
    assert_eq!(
        probe_producer
            .prepare_handoff_mapped(&plan, &plan2, PreparedBytes::limit(65_536).unwrap(), |_| {
                Some(dst)
            })
            .unwrap_err(),
        ObservationHandoffError::Geometry
    );
    let _ = tap_b;

    // 2. Unread raw frames followed by set_decimation and immediate end() MUST be counted in dropped.
    let (producer, mut consumer) =
        TelemetryTransport::prepare(&prof, &plan, TapCount::limit(2).unwrap()).unwrap();
    let mut store = ObservationSubscriptions::prepare(&prof, &plan).unwrap();
    store.attach_telemetry(producer);
    let handle = consumer.subscribe(&plan, tap_a, Decimation::Raw).unwrap();
    let _ = Rig::open(&prof, &plan).render_quanta(3, Some(&mut store)); // 2 rendered quanta = 128 frames
    assert!(consumer.set_decimation(
        handle,
        Decimation::Stride(DecimationFactor::new(4).unwrap())
    ));
    drop(store);

    let mut buf = vec![0.0_f32; 256];
    let r1 = consumer.read(handle, &mut buf).unwrap();
    assert!(r1.ended);
    assert_eq!(r1.frames, FrameCount::ZERO);
    assert_eq!(r1.dropped, FrameCount::new(2 * Q as u64));

    // Second read reports 0 additional drops.
    let r2 = consumer.read(handle, &mut buf).unwrap();
    assert!(r2.ended);
    assert_eq!(r2.dropped, FrameCount::ZERO);
}
