//! Phase 5 (B5, B6) — Per-instance voice tap observation, bounded tap rate metadata,
//! live-ingress capacity endurance, and `NoteIdentity` generation-exhaustion harnesses.

use perty_engine::compile::{RenderConfig, compile};
use perty_engine::controller::BipolarValue;
use perty_engine::identity::{
    IdentityError, IdentityTable, NoteIdentity, OrphanCause, ProducerId, Resolution,
};
use perty_engine::ir::{
    ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations, PortId,
    SignalDomain, StealingPolicy,
};
use perty_engine::node::{AMPLIFIER_CONTROL, TapData};
use perty_engine::observe::{
    ObservationHandoffError, ObservationSubscriptions, SubscriptionRefused, TapMetadata,
};
use perty_engine::output::OutputLimiting;
use perty_engine::oversampling::InstrumentRate;
use perty_engine::plan::{CompiledPlan, VoiceInstanceIndex};
use perty_engine::profile::HostProfile;
use perty_engine::publish::PublicationArbiter;
use perty_engine::quantities::{
    Amplitude, ChannelLayout, EventCount, HeldNoteCount, Hertz, MidiNote, NormalizedValue,
    PreparedBytes, QuantumBytes, SampleRate, Seconds, Velocity, VoiceCount,
};
use perty_engine::render::AudioBlockMut;
use perty_engine::schedule::{
    AdmittedCompiledStream, CompiledEventScheduler, CompiledPayload, PlanEvent,
};
use perty_engine::stream::StreamControl;
use perty_engine::time::{FrameCount, PlanPosition, QUANTUM_FRAMES, SampleTime, StreamAnchor};
use perty_engine::tuning::PreparedTuning;
use perty_engine::voice::EnvelopeShaping;

fn rate_multiplier(rate: InstrumentRate) -> usize {
    match rate {
        InstrumentRate::Base => 1,
        InstrumentRate::Double => 2,
        InstrumentRate::Quadruple => 4,
    }
}

fn rate_quantum(rate: InstrumentRate) -> usize {
    Q * rate_multiplier(rate)
}

const OSC: NodeId = NodeId::new(1);
const ENV: NodeId = NodeId::new(2);
const AMP: NodeId = NodeId::new(3);
const VOICE_MON: NodeId = NodeId::new(4);
const VOICE_OUT: NodeId = NodeId::new(5);
const GLOBAL_MON: NodeId = NodeId::new(6);
const EXTRA_MON: NodeId = NodeId::new(7);
const OUTPUT: NodeId = NodeId::new(8);

const Q: usize = QUANTUM_FRAMES as usize;
const ORIGIN: StreamAnchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO);

fn stereo_profile(rate_hz: f32) -> HostProfile {
    HostProfile::harness(
        SampleRate::new(rate_hz).unwrap(),
        FrameCount::new(512),
        ChannelLayout::Stereo,
    )
    .unwrap()
}

fn poly_declarations(voices: u32, stealing: StealingPolicy) -> PlanDeclarations {
    PlanDeclarations {
        note_producers: vec![NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::limit(voices).unwrap(),
            simultaneous_holds: EventCount::NONE,
        }],
        stealing,
        ..PlanDeclarations::default()
    }
}

fn build_monitored_poly_plan(
    profile: HostProfile,
    voices: u32,
    rate: InstrumentRate,
    extra_global_tap: bool,
) -> CompiledPlan {
    let mut builder = GraphIr::builder()
        .declaring(poly_declarations(voices, StealingPolicy::None))
        .instrument_scope(
            ExecutionScope::Voice,
            PreparedTuning::equal_temperament().unwrap(),
            Seconds::ZERO,
            rate,
        )
        .node(
            OSC,
            IrNodeKind::Sine {
                frequency: Hertz::new(220.0).unwrap(),
                amplitude: Amplitude::UNITY,
            },
            ExecutionScope::Voice,
        )
        .node(
            ENV,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.05).unwrap(),
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMP, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(VOICE_MON, IrNodeKind::Monitor, ExecutionScope::Voice)
        .node(
            VOICE_OUT,
            IrNodeKind::VoiceOutput {
                master: NormalizedValue::FULL,
                pan: BipolarValue::ZERO,
                muted: false,
                limiting: OutputLimiting::SoftKnee,
                dither: false,
            },
            ExecutionScope::Voice,
        )
        .node(
            GLOBAL_MON,
            IrNodeKind::VoiceOutput {
                master: NormalizedValue::FULL,
                pan: BipolarValue::ZERO,
                muted: false,
                limiting: OutputLimiting::SoftKnee,
                dither: false,
            },
            ExecutionScope::Global,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (OSC, PortId::FIRST),
            (AMP, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENV, PortId::FIRST),
            (AMP, AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMP, PortId::FIRST),
            (VOICE_MON, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (VOICE_MON, PortId::FIRST),
            (VOICE_OUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (VOICE_OUT, PortId::FIRST),
            (GLOBAL_MON, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (GLOBAL_MON, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        );
    if extra_global_tap {
        builder = builder.node(EXTRA_MON, IrNodeKind::Monitor, ExecutionScope::Global);
    }
    let ir = builder.build().unwrap();
    compile(&ir, &RenderConfig::new(profile))
        .into_plan()
        .unwrap()
}

fn four_distinct_notes(plan: &CompiledPlan) -> Vec<PlanEvent> {
    let slot = plan.resolve_note(ENV).unwrap();
    let specs: [(u64, u8, f32); 4] = [(0, 48, 0.35), (5, 55, 0.55), (11, 64, 0.75), (17, 71, 0.95)];
    specs
        .into_iter()
        .map(|(pos, key, vel)| {
            PlanEvent::new(
                PlanPosition::new(pos),
                CompiledPayload::NoteOn {
                    slot,
                    key: MidiNote::new(key).unwrap(),
                    velocity: Velocity::new(vel).unwrap(),
                },
            )
        })
        .collect()
}

fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0_f32, f32::max)
}

#[test]
fn b5_per_instance_voice_taps_stream_distinct_voices_across_1x_2x_4x_zero_alloc() {
    let profile = stereo_profile(48_000.0);
    let base_rate = profile.capabilities().sample_rate();
    let voices = 4_usize;

    for rate in [
        InstrumentRate::Base,
        InstrumentRate::Double,
        InstrumentRate::Quadruple,
    ] {
        let plan = build_monitored_poly_plan(profile, voices as u32, rate, false);

        // 1. Instance count and addressing invariants.
        assert_eq!(
            plan.tap_instances(VOICE_MON, PortId::FIRST),
            Some(VoiceCount::measured(voices as u32))
        );
        assert_eq!(
            plan.tap_instances(VOICE_OUT, PortId::FIRST),
            Some(VoiceCount::measured(voices as u32))
        );
        assert_eq!(
            plan.tap_instances(GLOBAL_MON, PortId::FIRST),
            Some(VoiceCount::measured(1))
        );
        assert_eq!(plan.tap_instances(AMP, PortId::FIRST), None);
        assert_eq!(
            plan.resolve_tap_instance(VOICE_MON, PortId::FIRST, VoiceInstanceIndex::FIRST),
            plan.resolve_tap(VOICE_MON, PortId::FIRST)
        );
        assert_eq!(
            plan.resolve_tap_instance(VOICE_MON, PortId::FIRST, VoiceInstanceIndex::new(voices)),
            None,
            "out-of-bounds voice instance must resolve to None"
        );
        assert_eq!(
            plan.resolve_tap_instance(GLOBAL_MON, PortId::FIRST, VoiceInstanceIndex::new(1)),
            None,
            "global tap has only instance 0"
        );

        let expected_voice_mon_meta = TapMetadata {
            data: TapData::Audio,
            rate,
            layout: ChannelLayout::Mono,
            frames_per_quantum: FrameCount::new(rate_quantum(rate) as u64),
            bytes_per_quantum: QuantumBytes::measured(
                (rate_quantum(rate) * size_of::<f32>()) as u64,
            ),
        };
        let expected_voice_out_meta = TapMetadata {
            data: TapData::Audio,
            rate,
            layout: ChannelLayout::Stereo,
            frames_per_quantum: FrameCount::new(rate_quantum(rate) as u64),
            bytes_per_quantum: QuantumBytes::measured(
                (2 * rate_quantum(rate) * size_of::<f32>()) as u64,
            ),
        };
        let expected_global_meta = TapMetadata {
            data: TapData::Audio,
            rate: InstrumentRate::Base,
            layout: ChannelLayout::Stereo,
            frames_per_quantum: FrameCount::QUANTUM,
            bytes_per_quantum: QuantumBytes::measured((2 * Q * size_of::<f32>()) as u64),
        };
        let expected_eff_rate = SampleRate::new(base_rate.as_f32() * rate_multiplier(rate) as f32)
            .expect("effective rate supported");
        assert_eq!(
            expected_voice_mon_meta.effective_sample_rate(base_rate),
            Some(expected_eff_rate)
        );

        // 2. Subscribe to all 4 instances of VOICE_MON, instance 2 of VOICE_OUT, and GLOBAL_MON.
        let mut store = ObservationSubscriptions::prepare(&profile, &plan).unwrap();
        let mut mon_subs = Vec::with_capacity(voices);
        for i in 0..voices {
            let idx = VoiceInstanceIndex::new(i);
            let slot = plan
                .resolve_tap_instance(VOICE_MON, PortId::FIRST, idx)
                .expect("voice monitor instance tap");
            assert_eq!(
                plan.tap_address_of(slot),
                Some((VOICE_MON, PortId::FIRST, idx))
            );
            assert_eq!(plan.tap_metadata(slot), Some(expected_voice_mon_meta));
            let sub = store.subscribe(&plan, slot).unwrap();
            assert_eq!(store.channels(sub), Some(1));
            assert_eq!(store.metadata(sub), Some(expected_voice_mon_meta));
            // Duplicate subscription on the same instance refuses by name.
            assert_eq!(
                store.subscribe(&plan, slot),
                Err(SubscriptionRefused::AlreadySubscribed {
                    index: slot.index()
                })
            );
            mon_subs.push(sub);
        }
        let voice_out_2_slot = plan
            .resolve_tap_instance(VOICE_OUT, PortId::FIRST, VoiceInstanceIndex::new(2))
            .unwrap();
        assert_eq!(
            plan.tap_address_of(voice_out_2_slot),
            Some((VOICE_OUT, PortId::FIRST, VoiceInstanceIndex::new(2)))
        );
        assert_eq!(
            plan.tap_metadata(voice_out_2_slot),
            Some(expected_voice_out_meta)
        );
        let voice_out_2_sub = store.subscribe(&plan, voice_out_2_slot).unwrap();
        assert_eq!(
            store.metadata(voice_out_2_sub),
            Some(expected_voice_out_meta)
        );

        let global_slot = plan.resolve_tap(GLOBAL_MON, PortId::FIRST).unwrap();
        assert_eq!(
            plan.tap_address_of(global_slot),
            Some((GLOBAL_MON, PortId::FIRST, VoiceInstanceIndex::FIRST))
        );
        assert_eq!(plan.tap_metadata(global_slot), Some(expected_global_meta));
        let global_sub = store.subscribe(&plan, global_slot).unwrap();
        assert_eq!(store.metadata(global_sub), Some(expected_global_meta));

        // 3. Render 8 quanta (512 frames = 1 primed + 7 rendered quanta) three ways:
        //    unobserved, instance-0-only, and all-instances observed.
        let events = four_distinct_notes(&plan);
        let stream = AdmittedCompiledStream::admit(&plan, &events).unwrap();

        let render_run = |mut maybe_store: Option<&mut ObservationSubscriptions>| -> Vec<f32> {
            let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
            let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
            let mut arbiter = PublicationArbiter::prepare(&profile).unwrap();
            let mut out = vec![0.0_f32; 8 * Q * 2];
            for chunk in out.chunks_mut(Q * 2) {
                let block = AudioBlockMut::new(chunk, Q, ChannelLayout::Stereo).unwrap();
                let allocs = allocation_counter::measure(|| {
                    scheduler
                        .render_observed(
                            &mut renderer,
                            &mut arbiter,
                            None,
                            maybe_store.as_deref_mut(),
                            block,
                        )
                        .unwrap();
                });
                assert_eq!(
                    allocs.count_total, 0,
                    "render_observed at {rate:?} must perform zero heap allocations"
                );
            }
            out
        };

        let unobserved = render_run(None);
        let mut solo_store = ObservationSubscriptions::prepare(&profile, &plan).unwrap();
        let solo_sub0 = solo_store
            .subscribe(&plan, plan.resolve_tap(VOICE_MON, PortId::FIRST).unwrap())
            .unwrap();
        let solo_out = render_run(Some(&mut solo_store));
        let all_out = render_run(Some(&mut store));

        // Observation passivity: bit-exact identical output audio across all three renders.
        assert_eq!(
            unobserved, solo_out,
            "{rate:?}: solo observer changed audio"
        );
        assert_eq!(
            unobserved, all_out,
            "{rate:?}: multi-instance observer changed audio"
        );
        assert!(
            unobserved.iter().any(|s| s.abs() > 0.05),
            "{rate:?}: rendered audio must be non-silent"
        );

        // 4. Read every instance tap with zero allocations and prove all 4 voices are distinct
        //    and instance 0 matches solo_sub0 bit-for-bit.
        let rendered_quanta = 7_usize;
        let expected_voice_frames = rendered_quanta * rate_quantum(rate);
        let mut captured = vec![vec![0.0_f32; expected_voice_frames]; voices];
        for (i, &sub) in mon_subs.iter().enumerate() {
            let buf = &mut captured[i];
            let mut read = None;
            let allocs = allocation_counter::measure(|| {
                read = store.read_bounded(sub, buf, FrameCount::new(expected_voice_frames as u64));
            });
            assert_eq!(
                allocs.count_total, 0,
                "read_bounded must perform zero heap allocations"
            );
            let read = read.unwrap();
            assert_eq!(
                read.frames.as_u64(),
                expected_voice_frames as u64,
                "{rate:?} voice {i}: expected {expected_voice_frames} frames"
            );
            assert_eq!(read.dropped, FrameCount::ZERO);
            assert_eq!(read.behind, FrameCount::ZERO);
            assert!(!read.ended);
            assert!(
                buf.iter().any(|s| s.abs() > 0.05),
                "{rate:?} voice {i}: voice tap must carry active audio"
            );
        }

        let mut solo_buf = vec![0.0_f32; expected_voice_frames];
        let solo_read = solo_store
            .read_bounded(
                solo_sub0,
                &mut solo_buf,
                FrameCount::new(expected_voice_frames as u64),
            )
            .unwrap();
        assert_eq!(solo_read.frames.as_u64(), expected_voice_frames as u64);
        assert_eq!(
            captured[0], solo_buf,
            "{rate:?}: subscribing to voices 1..3 corrupted voice 0's tap stream"
        );

        // Pairwise distinctness across all 4 voice instances.
        for i in 0..voices {
            for j in (i + 1)..voices {
                let diff = max_abs_diff(&captured[i], &captured[j]);
                assert!(
                    diff > 0.1,
                    "{rate:?}: voice {i} and voice {j} taps must stream distinct signals (max diff={diff:.4})"
                );
            }
        }

        // Stereo voice-output tap on instance 2 carries 2 interleaved channels at `rate`.
        let mut vo_buf = vec![0.0_f32; expected_voice_frames * 2];
        let vo_read = store
            .read_bounded(
                voice_out_2_sub,
                &mut vo_buf,
                FrameCount::new(expected_voice_frames as u64),
            )
            .unwrap();
        assert_eq!(vo_read.frames.as_u64(), expected_voice_frames as u64);
        assert!(vo_buf.iter().any(|s| s.abs() > 0.05));

        // Global stereo VoiceOutput stays at 1x Base rate even when voices run at 2x/4x.
        let mut glob_buf = vec![0.0_f32; rendered_quanta * Q * 2];
        let glob_read = store
            .read_bounded(
                global_sub,
                &mut glob_buf,
                FrameCount::new((rendered_quanta * Q) as u64),
            )
            .unwrap();
        assert_eq!(glob_read.frames.as_u64(), (rendered_quanta * Q) as u64);
        assert_eq!(
            glob_buf,
            all_out[Q * 2..],
            "{rate:?}: global stereo tap must match post-primed output bit-for-bit"
        );
    }
}

#[test]
fn b5_per_instance_voice_tap_handoff_preserves_surviving_instances_and_ends_shrunk_instances() {
    let profile = stereo_profile(48_000.0);
    let budget = PreparedBytes::limit(64 * 1024).unwrap();

    // Plan A: 4 voices @ 1x; Plan B: 4 voices @ 2x with extra tap shifting indices;
    // Plan C: 2 voices @ 4x (instances 2 and 3 disappear).
    let plan_a = build_monitored_poly_plan(profile, 4, InstrumentRate::Base, false);
    let plan_b = build_monitored_poly_plan(profile, 4, InstrumentRate::Double, true);
    let plan_c = build_monitored_poly_plan(profile, 2, InstrumentRate::Quadruple, false);

    let mut store = ObservationSubscriptions::prepare(&profile, &plan_a).unwrap();
    let subs: Vec<_> = (0..4)
        .map(|i| {
            let slot = plan_a
                .resolve_tap_instance(VOICE_MON, PortId::FIRST, VoiceInstanceIndex::new(i))
                .unwrap();
            store.subscribe(&plan_a, slot).unwrap()
        })
        .collect();
    let global_sub = store
        .subscribe(
            &plan_a,
            plan_a.resolve_tap(GLOBAL_MON, PortId::FIRST).unwrap(),
        )
        .unwrap();

    // Confirm index shift between plan_a and plan_b so handoff genuinely remaps slots.
    assert_ne!(
        plan_a
            .resolve_tap(GLOBAL_MON, PortId::FIRST)
            .unwrap()
            .index(),
        plan_b
            .resolve_tap(GLOBAL_MON, PortId::FIRST)
            .unwrap()
            .index(),
        "extra tap must shift tap indices across handoff"
    );

    // Prepare chained cold handoffs: A (4v 1x) -> B (4v 2x) -> C (2v 4x).
    let cfg_a = store.configuration(budget).unwrap();
    let handoff_ab = cfg_a.prepare_handoff(&plan_a, &plan_b, budget).unwrap();
    let cfg_b = handoff_ab.successor_configuration(budget).unwrap();
    let handoff_bc = cfg_b.prepare_handoff(&plan_b, &plan_c, budget).unwrap();

    // Apply A -> B with zero heap allocations.
    let allocs_ab = allocation_counter::measure(|| {
        store.handoff(&handoff_ab).unwrap();
    });
    assert_eq!(allocs_ab.count_total, 0, "handoff A->B must not allocate");

    // Every voice subscription updated its bounded metadata to 2x Double rate.
    for (i, &sub) in subs.iter().enumerate() {
        let meta = store.metadata(sub).unwrap();
        assert_eq!(meta.rate, InstrumentRate::Double, "voice {i} rate -> 2x");
        assert_eq!(meta.frames_per_quantum, FrameCount::new(128));
        assert_eq!(
            meta.bytes_per_quantum,
            QuantumBytes::measured((128 * size_of::<f32>()) as u64)
        );
    }
    assert_eq!(
        store.metadata(global_sub).unwrap().rate,
        InstrumentRate::Base
    );

    // Render 2 quanta under plan_b (1 primed + 1 rendered = 128 frames per voice instance).
    let events_b = four_distinct_notes(&plan_b);
    let stream_b = AdmittedCompiledStream::admit(&plan_b, &events_b).unwrap();
    let (mut ctrl_b, mut rend_b) = StreamControl::open(plan_b.clone(), ORIGIN).unwrap();
    let mut sched_b = CompiledEventScheduler::prepare(&mut ctrl_b, &stream_b).unwrap();
    let mut arbiter = PublicationArbiter::prepare(&profile).unwrap();
    let mut out_b = [0.0_f32; 2 * Q * 2];
    for chunk in out_b.chunks_mut(Q * 2) {
        let block = AudioBlockMut::new(chunk, Q, ChannelLayout::Stereo).unwrap();
        sched_b
            .render_observed(&mut rend_b, &mut arbiter, None, Some(&mut store), block)
            .unwrap();
    }
    let mut voice_b_bufs = vec![vec![0.0_f32; 128]; 4];
    for (i, &sub) in subs.iter().enumerate() {
        let read = store
            .read_bounded(sub, &mut voice_b_bufs[i], FrameCount::new(128))
            .unwrap();
        assert_eq!(read.plan, plan_b.id());
        assert_eq!(read.generation.as_u64(), 1);
        assert!(!read.ended);
        assert_eq!(read.frames, FrameCount::new(128));
        assert!(voice_b_bufs[i].iter().any(|s| s.abs() > 0.05));
    }
    // Voices 0..4 remained pairwise distinct after handoff.
    for i in 0..4 {
        for j in (i + 1)..4 {
            assert!(
                max_abs_diff(&voice_b_bufs[i], &voice_b_bufs[j]) > 0.1,
                "post-handoff voices {i} and {j} must remain distinct"
            );
        }
    }

    // Apply B -> C (4 voices 2x -> 2 voices 4x) with zero allocations.
    let allocs_bc = allocation_counter::measure(|| {
        store.handoff(&handoff_bc).unwrap();
    });
    assert_eq!(allocs_bc.count_total, 0, "handoff B->C must not allocate");

    // Surviving instances 0 & 1 updated to 4x; disappeared instances 2 & 3 ended cleanly.
    for i in 0..2 {
        let meta = store.metadata(subs[i]).unwrap();
        assert_eq!(meta.rate, InstrumentRate::Quadruple);
        assert_eq!(meta.frames_per_quantum, FrameCount::new(256));
    }

    let events_c = vec![
        PlanEvent::new(
            PlanPosition::ZERO,
            CompiledPayload::NoteOn {
                slot: plan_c.resolve_note(ENV).unwrap(),
                key: MidiNote::new(48).unwrap(),
                velocity: Velocity::new(0.5).unwrap(),
            },
        ),
        PlanEvent::new(
            PlanPosition::new(8),
            CompiledPayload::NoteOn {
                slot: plan_c.resolve_note(ENV).unwrap(),
                key: MidiNote::new(67).unwrap(),
                velocity: Velocity::new(0.9).unwrap(),
            },
        ),
    ];
    let stream_c = AdmittedCompiledStream::admit(&plan_c, &events_c).unwrap();
    let (mut ctrl_c, mut rend_c) = StreamControl::open(plan_c.clone(), ORIGIN).unwrap();
    let mut sched_c = CompiledEventScheduler::prepare(&mut ctrl_c, &stream_c).unwrap();
    let mut out_c = [0.0_f32; 2 * Q * 2];
    for chunk in out_c.chunks_mut(Q * 2) {
        let block = AudioBlockMut::new(chunk, Q, ChannelLayout::Stereo).unwrap();
        sched_c
            .render_observed(&mut rend_c, &mut arbiter, None, Some(&mut store), block)
            .unwrap();
    }

    let mut c0 = vec![0.0_f32; 256];
    let mut c1 = vec![0.0_f32; 256];
    let r0 = store
        .read_bounded(subs[0], &mut c0, FrameCount::new(256))
        .unwrap();
    let r1 = store
        .read_bounded(subs[1], &mut c1, FrameCount::new(256))
        .unwrap();
    assert_eq!(r0.plan, plan_c.id());
    assert_eq!(r0.generation.as_u64(), 2);
    assert!(!r0.ended && !r1.ended);
    assert_eq!(r0.frames, FrameCount::new(256));
    assert_eq!(r1.frames, FrameCount::new(256));
    assert!(max_abs_diff(&c0, &c1) > 0.1);

    for shrunk in [subs[2], subs[3]] {
        let mut empty = [0.0_f32; 256];
        let r = store
            .read_bounded(shrunk, &mut empty, FrameCount::new(256))
            .unwrap();
        assert!(r.ended, "shrunk voice instance must end cleanly");
        assert_eq!(r.frames, FrameCount::ZERO);
    }

    // Channel layout mismatch (Mono -> Stereo on same NodeId/PortId) refuses with Geometry.
    let mono_plan = compile(
        &GraphIr::builder()
            .node(NodeId::new(1), IrNodeKind::Silence, ExecutionScope::Global)
            .node(NodeId::new(2), IrNodeKind::Monitor, ExecutionScope::Global)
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
            .unwrap(),
        &RenderConfig::new(profile),
    )
    .into_plan()
    .unwrap();
    let stereo_plan = compile(
        &GraphIr::builder()
            .node(NodeId::new(1), IrNodeKind::Silence, ExecutionScope::Global)
            .node(
                NodeId::new(2),
                IrNodeKind::VoiceOutput {
                    master: NormalizedValue::FULL,
                    pan: BipolarValue::ZERO,
                    muted: false,
                    limiting: OutputLimiting::SoftKnee,
                    dither: false,
                },
                ExecutionScope::Global,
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
            .unwrap(),
        &RenderConfig::new(profile),
    )
    .into_plan()
    .unwrap();
    let mut geom_store = ObservationSubscriptions::prepare(&profile, &mono_plan).unwrap();
    let geom_sub = geom_store
        .subscribe(
            &mono_plan,
            mono_plan
                .resolve_tap(NodeId::new(2), PortId::FIRST)
                .unwrap(),
        )
        .unwrap();
    assert!(matches!(
        geom_store.prepare_handoff(&mono_plan, &stereo_plan, budget),
        Err(ObservationHandoffError::Geometry)
    ));
    assert_eq!(
        geom_store.metadata(geom_sub).unwrap().layout,
        ChannelLayout::Mono
    );
}

#[test]
fn b6_note_identity_generation_exhaustion_and_fail_closed_retirement() {
    let profile = stereo_profile(48_000.0);
    let plan = build_monitored_poly_plan(profile, 4, InstrumentRate::Base, false);
    let note_slot = plan.resolve_note(ENV).unwrap();

    // Regime 1: Multi-producer sustained generation churn to complete index retirement
    //           (P03-R004 / SOUND-INV-017). 2 producers x 4 indices, ceiling = 63
    //           => 64 generations per index = 256 total notes per producer before full erosion.
    let producer_a = ProducerId::new(0);
    let producer_b = ProducerId::new(1);
    let ceiling = 63_u32;
    let range = 4_u32;
    let mut table = IdentityTable::with_generation_ceiling(
        HeldNoteCount::limit(16).unwrap(),
        &[
            HeldNoteCount::limit(range).unwrap(),
            HeldNoteCount::limit(range).unwrap(),
        ],
        ceiling,
    )
    .unwrap();

    let mut stale_handles: Vec<NoteIdentity> = Vec::with_capacity(256);
    let mut total_mints_a = 0_u32;
    for cycle in 0..=ceiling {
        let mut active_wave = Vec::with_capacity(range as usize);
        for _ in 0..range {
            let id = table.mint(producer_a, note_slot).unwrap();
            assert_eq!(table.resolve(id), Resolution::Live);
            // Every previously retired/released handle must NEVER alias the live note.
            for &stale in &stale_handles {
                assert_ne!(
                    table.resolve(stale),
                    Resolution::Live,
                    "stale handle {stale} aliased a live note at cycle {cycle}"
                );
            }
            active_wave.push(id);
            total_mints_a += 1;
        }
        // Holding all 4 indices with 0 retired reports ProducerOverEmitted, not erosion.
        assert!(matches!(
            table.mint(producer_a, note_slot),
            Err(IdentityError::ProducerOverEmitted {
                producer,
                admitted,
            }) if producer == producer_a && admitted == HeldNoteCount::measured(range)
        ));
        // Release all 4 notes in the wave; on the final cycle each release retires its index.
        for (idx_in_wave, id) in active_wave.into_iter().enumerate() {
            assert_eq!(table.release(id), Resolution::Live);
            let expected_retired = if cycle == ceiling {
                (idx_in_wave + 1) as u64
            } else {
                0
            };
            assert_eq!(table.retired(), expected_retired);
            let expected_orphan = if cycle == ceiling {
                OrphanCause::RetiredIndex
            } else {
                OrphanCause::FreeIndex
            };
            assert_eq!(table.resolve(id), Resolution::Orphan(expected_orphan));
            stale_handles.push(id);
        }
    }
    assert_eq!(total_mints_a, range * (ceiling + 1));
    assert_eq!(table.retired(), u64::from(range));

    // The 257th mint on Producer A MUST fail closed with ProducerRangeEroded (never wrap).
    assert_eq!(
        table.mint(producer_a, note_slot),
        Err(IdentityError::ProducerRangeEroded {
            producer: producer_a,
            admitted: HeldNoteCount::measured(range),
            retired: range,
        })
    );
    // Every historical handle from all 256 notes resolves as RetiredIndex, never Live.
    for &stale in &stale_handles {
        assert_eq!(
            table.resolve(stale),
            Resolution::Orphan(OrphanCause::RetiredIndex)
        );
    }

    // Producer B remains 100% isolated and can still mint its entire 4-voice range.
    let mut b_notes = Vec::with_capacity(range as usize);
    for _ in 0..range {
        let id = table.mint(producer_b, note_slot).unwrap();
        assert_eq!(table.resolve(id), Resolution::Live);
        b_notes.push(id);
    }
    for id in b_notes {
        assert_eq!(table.release(id), Resolution::Live);
    }

    // Regime 2: Sustained compiled polyphonic + voice-stealing endurance (1,024 rapid notes
    //           across a 4-voice pool with Oldest stealing fade = 128 frames), verifying zero RT
    //           allocations, zero panics, zero non-finite output, and clean final quiescence.
    let steal_ir = GraphIr::builder()
        .declaring(poly_declarations(
            4,
            StealingPolicy::Oldest {
                fade: FrameCount::new(128),
            },
        ))
        .node(
            OSC,
            IrNodeKind::Sine {
                frequency: Hertz::new(220.0).unwrap(),
                amplitude: Amplitude::UNITY,
            },
            ExecutionScope::Voice,
        )
        .node(
            ENV,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.01).unwrap(),
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMP, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (OSC, PortId::FIRST),
            (AMP, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENV, PortId::FIRST),
            (AMP, AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMP, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(
            ExecutionScope::Voice,
            PreparedTuning::equal_temperament().unwrap(),
        )
        .build()
        .unwrap();
    let steal_plan = compile(&steal_ir, &RenderConfig::new(profile))
        .into_plan()
        .unwrap();
    let steal_slot = steal_plan.resolve_note(ENV).unwrap();

    // Generate 256 staggered note-on/note-off pairs across 4 voices with Oldest stealing
    // (fade = 128). Spacing onsets by 48 frames (`4 * 48 = 192 > 128`) ensures previous
    // steal fades complete before all 4 voices are pending, while `off_pos = on_pos + 320`
    // forces continuous Oldest stealing throughout the 256-note run.
    let mut events = Vec::new();
    for n in 0_u64..256 {
        let on_pos = n * 48;
        let off_pos = on_pos + 320;
        let key = MidiNote::new((48 + (n % 36)) as u8).unwrap();
        events.push(PlanEvent::new(
            PlanPosition::new(on_pos),
            CompiledPayload::NoteOn {
                slot: steal_slot,
                key,
                velocity: Velocity::new(0.8).unwrap(),
            },
        ));
        events.push(PlanEvent::new(
            PlanPosition::new(off_pos),
            CompiledPayload::NoteOff {
                slot: steal_slot,
                key,
            },
        ));
    }
    events.sort_by_key(|e| e.position());
    let stream = AdmittedCompiledStream::admit(&steal_plan, &events).unwrap();
    let (mut control, mut renderer) = StreamControl::open(steal_plan, ORIGIN).unwrap();
    let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
    let mut arbiter = PublicationArbiter::prepare(&profile).unwrap();
    let mut block_buf = vec![0.0_f32; Q * 2];
    let mut peak = 0.0_f32;
    // Last note-off is at 255 * 48 + 320 = 12,560, plus 480-frame (0.01s) release tail
    // and 1 primed quantum -> 220 quanta (14,080 frames) guarantees full decay to silence.
    for _ in 0..220 {
        let block = AudioBlockMut::new(&mut block_buf, Q, ChannelLayout::Stereo).unwrap();
        let allocs = allocation_counter::measure(|| {
            scheduler
                .render(&mut renderer, &mut arbiter, block)
                .unwrap();
        });
        assert_eq!(
            allocs.count_total, 0,
            "compiled stealing endurance render must allocate zero heap bytes"
        );
        for &s in &block_buf {
            assert!(s.is_finite(), "non-finite sample during stealing endurance");
            peak = peak.max(s.abs());
        }
    }
    assert!(peak > 0.1, "stealing endurance must produce active audio");
    assert!(
        scheduler.released_after_steal() >= 200,
        "compiled stealing endurance must actually trigger continuous Oldest steals (released_after_steal={})",
        scheduler.released_after_steal()
    );
    assert!(
        block_buf.iter().all(|&s| s == 0.0),
        "all voices must decay cleanly to silence after the final compiled release"
    );

    // Regime 3: Production u32 generation-space and u16 index-space boundary enforcement.
    assert!(matches!(
        IdentityTable::new(
            HeldNoteCount::measured(65_537),
            &[HeldNoteCount::limit(1).unwrap()]
        ),
        Err(IdentityError::IndexSpaceBelowHeldNotes {
            available: 65_536,
            ..
        })
    ));
    let generations_per_index: u64 = u64::from(u32::MAX) + 1;
    // At 1,000 notes/sec on a single voice index, u32 generations last > 49.7 continuous days.
    let single_index_days_at_1khz = generations_per_index / (1_000 * 86_400);
    assert!(
        single_index_days_at_1khz >= 49,
        "u32 generation space per voice index must exceed 49 days at 1 kHz churn"
    );
}

#[cfg(feature = "simulated-ingress")]
mod live_ingress_endurance {
    use super::*;
    use perty_engine::controller::NoteExpression;
    use perty_engine::ingress::{ExhaustedResource, IngressRefused, PerformanceIngress};
    use perty_engine::ir::parameters;
    use perty_engine::profile::{EventLimits, ProducerShares, QueueCapacities, RenderLimits};
    use perty_engine::quantities::{Cents, ParameterValue};

    const ONLY_PRODUCER: ProducerId = ProducerId::new(0);
    const ENV_NODE: NodeId = NodeId::new(11);
    const AMP_NODE: NodeId = NodeId::new(12);
    const OSC_NODE: NodeId = NodeId::new(10);
    const OUT_NODE: NodeId = NodeId::new(13);

    fn profile_with_ingress_capacity(
        base: HostProfile,
        queue_cap: u32,
        live_share: u32,
        release_share: u32,
    ) -> HostProfile {
        let limits = base.limits();
        let events = limits.events();
        let shares = events.shares();
        let new_shares = ProducerShares::new(
            shares.compiled_event_share(),
            shares.authored_runtime_event_share(),
            EventCount::limit(live_share).unwrap(),
            shares.session_event_share(),
            shares.internal_event_share(),
            EventCount::limit(release_share).unwrap(),
            EventCount::limit(release_share).unwrap(),
        )
        .unwrap();
        let total_cap = new_shares.share_sum().unwrap();
        let queues = QueueCapacities::new(
            EventCount::limit(queue_cap).unwrap(),
            events.queues().command_queue_capacity(),
            events.queues().event_egress_capacity(),
        )
        .unwrap();
        let new_events = EventLimits::new(
            total_cap,
            events.max_note_expansion_per_tick(),
            events.max_scheduled_events_in_flight(),
            events.forward_event_horizon(),
            queues,
            new_shares,
        )
        .unwrap();
        let new_limits = RenderLimits::new(
            limits.stream(),
            limits.graph(),
            limits.voices(),
            new_events,
            limits.observation(),
            limits.mixing(),
            limits.memory(),
            limits.script(),
            limits.recording(),
            limits.cost(),
        )
        .unwrap();
        HostProfile::new(base.capabilities(), new_limits).unwrap()
    }

    fn live_stealing_plan(profile: HostProfile, voices: u32) -> CompiledPlan {
        let decl = PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: false,
                simultaneous_notes: HeldNoteCount::limit(voices).unwrap(),
                simultaneous_holds: EventCount::limit(voices).unwrap(),
            }],
            stealing: StealingPolicy::Oldest {
                fade: FrameCount::new(128),
            },
            ..PlanDeclarations::default()
        };
        let ir = GraphIr::builder()
            .declaring(decl)
            .node(
                OSC_NODE,
                IrNodeKind::Sine {
                    frequency: Hertz::new(220.0).unwrap(),
                    amplitude: Amplitude::UNITY,
                },
                ExecutionScope::Voice,
            )
            .node(
                ENV_NODE,
                IrNodeKind::Envelope {
                    attack: Seconds::ZERO,
                    decay: Seconds::ZERO,
                    sustain: NormalizedValue::FULL,
                    release: Seconds::new(0.02).unwrap(),
                    velocity_sensitivity: NormalizedValue::FULL,
                    shaping: EnvelopeShaping::LINEAR,
                },
                ExecutionScope::Voice,
            )
            .node(AMP_NODE, IrNodeKind::Amplifier, ExecutionScope::Voice)
            .node(OUT_NODE, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (OSC_NODE, PortId::FIRST),
                (AMP_NODE, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (ENV_NODE, PortId::FIRST),
                (AMP_NODE, AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (AMP_NODE, PortId::FIRST),
                (OUT_NODE, PortId::FIRST),
                SignalDomain::Audio,
            )
            .tuning(
                ExecutionScope::Voice,
                PreparedTuning::equal_temperament().unwrap(),
            )
            .build()
            .unwrap();
        compile(&ir, &RenderConfig::new(profile))
            .into_plan()
            .unwrap()
    }

    #[test]
    fn b6_live_ingress_burst_endurance_and_capacity_thresholds() {
        let base_profile = HostProfile::harness(
            SampleRate::new(48_000.0).unwrap(),
            FrameCount::new(256),
            ChannelLayout::Stereo,
        )
        .unwrap();
        // Verify the provisional default queue depth & quantum cap documented in ADR-0054/P03-R002.
        assert_eq!(
            base_profile
                .limits()
                .events()
                .queues()
                .performance_ingress_capacity(),
            EventCount::measured(32)
        );
        assert_eq!(
            base_profile.limits().events().max_events_per_quantum(),
            EventCount::measured(360)
        );

        // --- Part A: Exact single-quantum queue saturation boundary at provisional capacity = 32 ---
        {
            let plan = live_stealing_plan(base_profile, 8);
            let note_slot = plan.resolve_note(ENV_NODE).unwrap();
            let sustain_slot = plan
                .resolve_parameter(ENV_NODE, parameters::ENVELOPE_SUSTAIN)
                .unwrap();
            let empty = AdmittedCompiledStream::admit(&plan, &[]).unwrap();
            let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
            let mut scheduler = CompiledEventScheduler::prepare(&mut control, &empty).unwrap();
            let mut ingress =
                PerformanceIngress::prepare(&base_profile, &plan, ONLY_PRODUCER, &renderer)
                    .unwrap();
            let mut arbiter = PublicationArbiter::prepare(&base_profile).unwrap();

            // With capacity = 32 and 8 open held notes, HOST-INV-009 reserves 8 slots for
            // guaranteed releases, leaving exactly `32 - 8 = 24` slots for ordinary events:
            // 8 note-ons + 8 per-note bends + 8 per-note expressions = 24 ordinary events.
            let mut notes = Vec::with_capacity(8);
            for i in 0..8_u8 {
                let id = control
                    .offer_note_on(
                        &mut ingress,
                        SampleTime::new(u64::from(i)),
                        note_slot,
                        MidiNote::new(48 + i * 3).unwrap(),
                        Velocity::new(0.8).unwrap(),
                    )
                    .unwrap();
                notes.push(id);
            }
            for (i, &id) in notes.iter().enumerate() {
                control
                    .offer_bend(
                        &mut ingress,
                        SampleTime::new(8 + i as u64),
                        id,
                        Cents::new((i as f32 - 3.5) * 25.0).unwrap(),
                    )
                    .unwrap();
            }
            for (i, &id) in notes.iter().enumerate() {
                control
                    .offer_expression(
                        &mut ingress,
                        SampleTime::new(16 + i as u64),
                        id,
                        NoteExpression::Pressure(
                            NormalizedValue::new(0.2 + 0.1 * i as f32).unwrap(),
                        ),
                    )
                    .unwrap();
            }
            assert_eq!(ingress.counters().dropped_slot(), 0);

            // The 25th ordinary event in the same undrained burst MUST fail closed with Slot
            // exhaustion because the remaining 8 slots are reserved for guaranteed note-offs.
            assert_eq!(
                control.offer_parameter(
                    &mut ingress,
                    SampleTime::new(24),
                    sustain_slot,
                    ParameterValue::ONE,
                ),
                Err(IngressRefused::Dropped {
                    resource: ExhaustedResource::Slot,
                })
            );
            assert_eq!(ingress.counters().dropped_slot(), 1);
            assert_eq!(ingress.counters().dropped(), 1);

            // Prove guaranteed-release reservation: even with ordinary room 100% saturated,
            // all 8 note-offs for the 8 held notes succeed using the reserved hold slots.
            for (i, &id) in notes.iter().enumerate() {
                control
                    .offer_note_off(&mut ingress, SampleTime::new(25 + i as u64), id)
                    .expect("reserved release hold must guarantee note-off acceptance");
            }
            assert_eq!(ingress.counters().dropped_slot(), 1);

            // Draining via render_with_ingress must perform 0 heap allocations and render finite audio.
            let mut buf = vec![0.0_f32; Q * 2 * 2];
            for chunk in buf.chunks_mut(Q * 2) {
                let block = AudioBlockMut::new(chunk, Q, ChannelLayout::Stereo).unwrap();
                let allocs = allocation_counter::measure(|| {
                    scheduler
                        .render_with_ingress(&mut renderer, &mut arbiter, Some(&mut ingress), block)
                        .unwrap();
                });
                assert_eq!(allocs.count_total, 0);
            }
            assert!(buf.iter().all(|s| s.is_finite()));
            assert!(buf.iter().any(|s| s.abs() > 0.05));
        }

        // --- Part B: Sustained 256-quantum burst + continuous stealing + MPE/CC endurance ---
        // Compare provisional default capacity = 32 (24 ordinary slots after 8 release holds)
        // against capacity = 64 (56 ordinary slots) under the exact same 256-quantum workload.
        let run_sustained_endurance = |prof: HostProfile| -> (u64, u64, u64, u64, u64, u64) {
            let plan = live_stealing_plan(prof, 8);
            let note_slot = plan.resolve_note(ENV_NODE).unwrap();
            let sustain_slot = plan
                .resolve_parameter(ENV_NODE, parameters::ENVELOPE_SUSTAIN)
                .unwrap();
            let empty = AdmittedCompiledStream::admit(&plan, &[]).unwrap();
            let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
            let mut scheduler = CompiledEventScheduler::prepare(&mut control, &empty).unwrap();
            let mut ingress =
                PerformanceIngress::prepare(&prof, &plan, ONLY_PRODUCER, &renderer).unwrap();
            let mut arbiter = PublicationArbiter::prepare(&prof).unwrap();

            let mut held: Vec<NoteIdentity> = Vec::new();
            let mut accepted_onsets = 0_u64;
            let mut accepted_bends = 0_u64;
            let mut accepted_expr = 0_u64;
            let mut accepted_params = 0_u64;
            let mut peak = 0.0_f32;
            let mut block_buf = vec![0.0_f32; Q * 2];
            let mut stamp = 0_u64;
            let mut next_stamp = |floor: u64, delta: u64| -> SampleTime {
                stamp = stamp.max(floor).saturating_add(delta);
                SampleTime::new(stamp)
            };

            for q in 0_u64..256 {
                let base_time = renderer.clock().as_u64();
                for (j, &id) in held.iter().rev().take(4).enumerate() {
                    let t_bend = next_stamp(base_time, 1);
                    match control.offer_bend(
                        &mut ingress,
                        t_bend,
                        id,
                        Cents::new(((q as f32 * 13.0 + j as f32 * 19.0) % 200.0) - 100.0).unwrap(),
                    ) {
                        Ok(()) => accepted_bends += 1,
                        Err(
                            IngressRefused::Dropped { .. }
                            | IngressRefused::OrphanExpression { .. },
                        ) => {}
                        Err(other) => panic!("unexpected bend refusal at q={q}: {other:?}"),
                    }
                    let t_expr = next_stamp(base_time, 1);
                    match control.offer_expression(
                        &mut ingress,
                        t_expr,
                        id,
                        NoteExpression::Pressure(
                            NormalizedValue::new(((q + j as u64) % 10) as f32 * 0.1).unwrap(),
                        ),
                    ) {
                        Ok(()) => accepted_expr += 1,
                        Err(
                            IngressRefused::Dropped { .. }
                            | IngressRefused::OrphanExpression { .. },
                        ) => {}
                        Err(other) => {
                            panic!("unexpected expression refusal at q={q}: {other:?}")
                        }
                    }
                }
                for s in 0_u64..4 {
                    let t = next_stamp(base_time, 1);
                    let val = 0.4 + 0.15 * s as f32;
                    match control.offer_parameter(
                        &mut ingress,
                        t,
                        sustain_slot,
                        ParameterValue::new(val).unwrap(),
                    ) {
                        Ok(()) => accepted_params += 1,
                        Err(IngressRefused::Dropped { .. }) => {}
                        Err(other) => panic!("unexpected parameter refusal at q={q}: {other:?}"),
                    }
                }
                if q % 4 == 0 {
                    for k in 0_u64..4 {
                        let t = next_stamp(base_time, 1);
                        let key = MidiNote::new((36 + ((q * 5 + k * 7) % 48)) as u8).unwrap();
                        match control.offer_note_on(
                            &mut ingress,
                            t,
                            note_slot,
                            key,
                            Velocity::new(0.75).unwrap(),
                        ) {
                            Ok(id) => {
                                held.push(id);
                                accepted_onsets += 1;
                            }
                            Err(IngressRefused::Dropped { .. }) => {}
                            Err(other) => {
                                panic!("unexpected live onset refusal at q={q}: {other:?}")
                            }
                        }
                    }
                }
                if q % 6 == 3 && !held.is_empty() {
                    for _ in 0..2 {
                        if let Some(old_id) = (!held.is_empty()).then(|| held.remove(0)) {
                            let t = next_stamp(base_time, 1);
                            match control.offer_note_off(&mut ingress, t, old_id) {
                                Ok(()) | Err(IngressRefused::OrphanRelease { .. }) => {}
                                Err(other) => {
                                    panic!("unexpected note-off refusal at q={q}: {other:?}")
                                }
                            }
                        }
                    }
                }

                let block = AudioBlockMut::new(&mut block_buf, Q, ChannelLayout::Stereo).unwrap();
                let allocs = allocation_counter::measure(|| {
                    scheduler
                        .render_with_ingress(&mut renderer, &mut arbiter, Some(&mut ingress), block)
                        .unwrap();
                });
                assert_eq!(
                    allocs.count_total, 0,
                    "live endurance render at quantum {q} must allocate zero heap bytes"
                );
                for &s in &block_buf {
                    assert!(s.is_finite(), "non-finite sample at quantum {q}");
                    peak = peak.max(s.abs());
                }
            }

            // Release remaining tracked notes, checking every live release succeeds (allowing
            // only expected `OrphanRelease` for already-stolen handles), then drain past any
            // pending steal fade (128 frames) + 0.02s (960 frames) envelope release tail and
            // verify holds are discharged and the final quantum is strictly silent.
            let final_base = renderer.clock().as_u64();
            for id in held {
                let t = next_stamp(final_base, 1);
                match control.offer_note_off(&mut ingress, t, id) {
                    Ok(()) | Err(IngressRefused::OrphanRelease { .. }) => {}
                    Err(other) => {
                        panic!("unexpected refusal during final live release drain: {other:?}")
                    }
                }
            }
            for _ in 0..24 {
                let block = AudioBlockMut::new(&mut block_buf, Q, ChannelLayout::Stereo).unwrap();
                let allocs = allocation_counter::measure(|| {
                    scheduler
                        .render_with_ingress(&mut renderer, &mut arbiter, Some(&mut ingress), block)
                        .unwrap();
                });
                assert_eq!(allocs.count_total, 0);
                assert!(block_buf.iter().all(|s| s.is_finite()));
            }
            assert!(
                ingress.is_empty(),
                "ingress queue must be completely drained after final release"
            );
            assert_eq!(
                ingress.holds_outstanding(),
                EventCount::NONE,
                "every live release hold must be discharged after final release"
            );
            assert!(
                block_buf.iter().all(|&s| s == 0.0),
                "all live voices must decay cleanly to silence after the 0.02s release tail"
            );

            let counters = ingress.counters();
            assert_eq!(
                counters.non_monotone(),
                0,
                "producer stamps remained strictly monotone"
            );
            assert_eq!(
                counters.beyond_horizon(),
                0,
                "producer stamps remained inside forward horizon"
            );
            assert_eq!(counters.dropped_hold(), 0);
            assert_eq!(counters.dropped_identity(), 0);
            assert!(peak > 0.1, "live endurance must render audible output");
            (
                accepted_onsets,
                accepted_bends,
                accepted_expr,
                accepted_params,
                counters.dropped_slot(),
                counters.released_after_steal(),
            )
        };

        let (on32, bend32, expr32, param32, drop32, steal32) =
            run_sustained_endurance(base_profile);
        assert!(on32 >= 80, "cap=32 onsets={on32}");
        assert!(
            drop32 > 0,
            "cap=32 must exhibit deterministic Slot saturation under stealing+MPE+CC burst"
        );
        assert!(bend32 >= 500 && expr32 >= 500 && param32 >= 900);
        assert!(
            steal32 > 0,
            "cap=32 endurance must exercise real Oldest stealing"
        );

        let prof64 = profile_with_ingress_capacity(base_profile, 64, 64, 72);
        let (on64, bend64, expr64, param64, drop64, steal64) = run_sustained_endurance(prof64);
        assert_eq!(
            drop64, 0,
            "cap=64 (56 ordinary slots) eliminates Slot drops across the entire 256-quantum stealing+MPE+CC workload"
        );
        assert_eq!(
            on64, 256,
            "all 64 x 4 = 256 chord onsets must land at cap=64"
        );
        assert!(bend64 >= 900 && expr64 >= 900 && param64 == 1024);
        assert!(
            steal64 > 0,
            "cap=64 endurance must exercise real Oldest stealing"
        );

        // --- Part C: Queue capacity sensitivity calibration (32 vs 64 under 48-event burst) ---
        // Demonstrates exact drop/refusal threshold behavior for ADR-0054 / P03-R002.
        let run_48_event_burst = |queue_cap: u32,
                                  live_share: u32,
                                  release_share: u32|
         -> (u64, u64) {
            let prof =
                profile_with_ingress_capacity(base_profile, queue_cap, live_share, release_share);
            let plan = live_stealing_plan(prof, 8);
            let note_slot = plan.resolve_note(ENV_NODE).unwrap();
            let sustain_slot = plan
                .resolve_parameter(ENV_NODE, parameters::ENVELOPE_SUSTAIN)
                .unwrap();
            let empty = AdmittedCompiledStream::admit(&plan, &[]).unwrap();
            let (mut control, renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
            let _scheduler = CompiledEventScheduler::prepare(&mut control, &empty).unwrap();
            let mut ingress =
                PerformanceIngress::prepare(&prof, &plan, ONLY_PRODUCER, &renderer).unwrap();

            let mut accepted = 0_u64;
            let mut slot_drops = 0_u64;
            let mut notes = Vec::new();
            // 8 notes + 16 bends + 16 expressions + 8 parameter sweeps = 48 events in 1 burst.
            for i in 0..8_u8 {
                match control.offer_note_on(
                    &mut ingress,
                    SampleTime::new(u64::from(i)),
                    note_slot,
                    MidiNote::new(48 + i * 2).unwrap(),
                    Velocity::new(0.8).unwrap(),
                ) {
                    Ok(id) => {
                        notes.push(id);
                        accepted += 1;
                    }
                    Err(IngressRefused::Dropped {
                        resource: ExhaustedResource::Slot,
                    }) => slot_drops += 1,
                    Err(other) => panic!("unexpected refusal: {other:?}"),
                }
            }
            for step in 0..16_u64 {
                let id = notes[(step as usize) % notes.len()];
                match control.offer_bend(
                    &mut ingress,
                    SampleTime::new(8 + step),
                    id,
                    Cents::new(step as f32 * 5.0).unwrap(),
                ) {
                    Ok(()) => accepted += 1,
                    Err(IngressRefused::Dropped {
                        resource: ExhaustedResource::Slot,
                    }) => slot_drops += 1,
                    Err(other) => panic!("unexpected refusal: {other:?}"),
                }
            }
            for step in 0..16_u64 {
                let id = notes[(step as usize) % notes.len()];
                match control.offer_expression(
                    &mut ingress,
                    SampleTime::new(24 + step),
                    id,
                    NoteExpression::Pressure(NormalizedValue::new((step as f32) / 16.0).unwrap()),
                ) {
                    Ok(()) => accepted += 1,
                    Err(IngressRefused::Dropped {
                        resource: ExhaustedResource::Slot,
                    }) => slot_drops += 1,
                    Err(other) => panic!("unexpected refusal: {other:?}"),
                }
            }
            for step in 0..8_u64 {
                match control.offer_parameter(
                    &mut ingress,
                    SampleTime::new(40 + step),
                    sustain_slot,
                    ParameterValue::new(0.5 + 0.05 * step as f32).unwrap(),
                ) {
                    Ok(()) => accepted += 1,
                    Err(IngressRefused::Dropped {
                        resource: ExhaustedResource::Slot,
                    }) => slot_drops += 1,
                    Err(other) => panic!("unexpected refusal: {other:?}"),
                }
            }
            assert_eq!(ingress.counters().dropped_slot(), slot_drops);
            (accepted, slot_drops)
        };

        let (acc_32, drop_32) = run_48_event_burst(32, 32, 40);
        assert_eq!(
            (acc_32, drop_32),
            (24, 24),
            "provisional 32-entry queue with 8 reserved release holds accepts 24 ordinary events and fails closed on the remaining 24"
        );
        let (acc_64, drop_64) = run_48_event_burst(64, 64, 72);
        assert_eq!(
            (acc_64, drop_64),
            (48, 0),
            "64-entry queue with 8 reserved release holds (56 ordinary slots) accepts the entire 48-event MPE+CC chord burst with zero drops"
        );
    }
}
