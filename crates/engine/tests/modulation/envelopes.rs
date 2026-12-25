//! Auxiliary envelopes and previous-quantum edges.
use super::*;

#[test]
fn stage8_aux_envelope_tracks_notes_and_previous_quantum_modulation() {
    use perty_engine::compile::{RenderConfig, compile};
    use perty_engine::ir::ModulationTiming;
    use perty_engine::profile::HostProfile;
    use perty_engine::quantities::{CutoffFrequency, MidiNote, Resonance, SampleRate, Velocity};

    const AUX_ENV: NodeId = NodeId::new(31);
    let build_ir = |modulate_cutoff: bool| {
        let mut builder = GraphIr::builder()
            .node(
                ENVELOPE,
                IrNodeKind::Envelope {
                    attack: Seconds::ZERO,
                    decay: Seconds::ZERO,
                    sustain: NormalizedValue::FULL,
                    release: Seconds::new(0.05).expect("sec"),
                    velocity_sensitivity: NormalizedValue::ZERO,
                    shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
                },
                ExecutionScope::Voice,
            )
            .node(
                AUX_ENV,
                IrNodeKind::AuxEnvelope {
                    attack: Seconds::new(0.01).expect("sec"),
                    decay: Seconds::new(0.02).expect("sec"),
                    sustain: NormalizedValue::new(0.2).expect("sustain"),
                    release: Seconds::new(0.01).expect("sec"),
                    velocity_sensitivity: NormalizedValue::FULL,
                    shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
                },
                ExecutionScope::Voice,
            )
            .node(
                SOURCE,
                IrNodeKind::Saw {
                    frequency: hz(110.0),
                    amplitude: Amplitude::new(0.5).expect("amp"),
                },
                ExecutionScope::Voice,
            )
            .node(
                FILTER,
                IrNodeKind::Filter {
                    cutoff: CutoffFrequency::new(400.0).expect("cutoff"),
                    resonance: Resonance::BUTTERWORTH,
                },
                ExecutionScope::Voice,
            )
            .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (SOURCE, PortId::FIRST),
                (FILTER, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (FILTER, PortId::FIRST),
                (AMPLIFIER, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (ENVELOPE, PortId::FIRST),
                (AMPLIFIER, AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (AMPLIFIER, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            );
        if modulate_cutoff {
            builder = builder.modulate_with_timing(
                (AUX_ENV, PortId::FIRST),
                (FILTER, parameters::FILTER_CUTOFF),
                semitones(36.0),
                ModulationTiming::PreviousQuantum,
            );
        }
        builder
            .tuning(
                ExecutionScope::Voice,
                perty_engine::tuning::PreparedTuning::equal_temperament().expect("12tet"),
            )
            .declaring(common::compiled_notes(1))
            .build()
            .expect("valid graph")
    };

    let render = |modulate_cutoff: bool, block_size: u64, vel: f32| -> Vec<f32> {
        let ir = build_ir(modulate_cutoff);
        let prof = HostProfile::harness(
            SampleRate::new(48_000.0).expect("rate"),
            FrameCount::new(block_size),
            ChannelLayout::Mono,
        )
        .expect("profile");
        let plan = compile(&ir, &RenderConfig::new(prof))
            .into_plan()
            .expect("plan");
        assert_eq!(
            plan.note_targets().len(),
            1,
            "AuxEnvelope must not register a second NoteTarget"
        );
        let slot = plan.resolve_note(ENVELOPE).expect("primary gate");
        assert!(
            plan.resolve_note(AUX_ENV).is_none(),
            "AuxEnvelope is not a standalone playable note target"
        );
        let key = MidiNote::new(60).expect("key");
        let events = [
            OfflineEvent::new(
                SampleTime::ZERO,
                CompiledPayload::NoteOn {
                    slot,
                    key,
                    velocity: Velocity::new(vel).expect("vel"),
                },
            ),
            OfflineEvent::new(
                SampleTime::new(1024),
                CompiledPayload::NoteOff { slot, key },
            ),
        ];
        render_offline(plan, FrameCount::new(2048), PlanPosition::ZERO, &events).expect("render")
    };

    let unmod = render(false, 64, 1.0);
    let mod_loud = render(true, 64, 1.0);
    let mod_soft = render(true, 64, 0.25);
    assert_ne!(
        bits(&unmod),
        bits(&mod_loud),
        "AuxEnvelope PreviousQuantum modulation must open the filter"
    );
    assert_ne!(
        bits(&mod_loud),
        bits(&mod_soft),
        "AuxEnvelope must receive note velocity"
    );
    for block_size in [37_u64, 256, 512] {
        assert_eq!(
            bits(&render(true, block_size, 1.0)),
            bits(&mod_loud),
            "PreviousQuantum AuxEnvelope modulation drifted at block_size {block_size}"
        );
    }
}

#[test]
fn stage8_previous_quantum_breaks_envelope_follower_cycle_and_resets_on_steal() {
    use perty_engine::compile::{RenderConfig, compile};
    use perty_engine::ir::{ModulationTiming, PlanDeclarations, StealingPolicy};
    use perty_engine::profile::HostProfile;
    use perty_engine::quantities::{
        CutoffFrequency, MidiNote, Milliseconds, Resonance, SampleRate, Velocity, VoiceCount,
    };
    use perty_engine::voice::EnvelopeFollowerSettings;

    const EFL: NodeId = NodeId::new(120);
    let build_cyclic = |timing: ModulationTiming, max_voices: u32, steal: StealingPolicy| {
        GraphIr::builder()
            .node(
                ENVELOPE,
                IrNodeKind::Envelope {
                    attack: Seconds::ZERO,
                    decay: Seconds::ZERO,
                    sustain: NormalizedValue::FULL,
                    release: Seconds::new(0.2).expect("sec"),
                    velocity_sensitivity: NormalizedValue::FULL,
                    shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
                },
                ExecutionScope::Voice,
            )
            .node(
                SOURCE,
                IrNodeKind::Saw {
                    frequency: hz(110.0),
                    amplitude: Amplitude::new(0.5).expect("amp"),
                },
                ExecutionScope::Voice,
            )
            .node(
                FILTER,
                IrNodeKind::Filter {
                    cutoff: CutoffFrequency::new(300.0).expect("cutoff"),
                    resonance: Resonance::BUTTERWORTH,
                },
                ExecutionScope::Voice,
            )
            .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
            .node(
                EFL,
                IrNodeKind::EnvelopeFollower {
                    settings: EnvelopeFollowerSettings {
                        attack: Milliseconds::new(2.0).expect("ms"),
                        release: Milliseconds::new(40.0).expect("ms"),
                        sensitivity: NormalizedValue::new(0.8).expect("sens"),
                    },
                },
                ExecutionScope::Voice,
            )
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (SOURCE, PortId::FIRST),
                (FILTER, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (FILTER, PortId::FIRST),
                (AMPLIFIER, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (ENVELOPE, PortId::FIRST),
                (AMPLIFIER, AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (AMPLIFIER, PortId::FIRST),
                (EFL, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (AMPLIFIER, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .modulate_with_timing(
                (EFL, PortId::FIRST),
                (FILTER, parameters::FILTER_CUTOFF),
                semitones(48.0),
                timing,
            )
            .tuning(
                ExecutionScope::Voice,
                perty_engine::tuning::PreparedTuning::equal_temperament().expect("12tet"),
            )
            .declaring(PlanDeclarations {
                voices_per_instrument: VoiceCount::measured(max_voices),
                stealing: steal,
                ..common::compiled_notes(max_voices)
            })
            .build()
            .expect("valid IR")
    };

    let prof = |block: u64| {
        HostProfile::harness(
            SampleRate::new(48_000.0).expect("rate"),
            FrameCount::new(block),
            ChannelLayout::Mono,
        )
        .expect("profile")
    };

    // CurrentQuantum must refuse the cyclic main-walk EnvelopeFollower source.
    assert!(
        compile(
            &build_cyclic(ModulationTiming::CurrentQuantum, 1, StealingPolicy::None),
            &RenderConfig::new(prof(64)),
        )
        .into_plan()
        .is_err()
    );

    // PreviousQuantum compiles cleanly and is partition-invariant.
    let render_cyclic = |block: u64| {
        let ir = build_cyclic(ModulationTiming::PreviousQuantum, 1, StealingPolicy::None);
        let plan = compile(&ir, &RenderConfig::new(prof(block)))
            .into_plan()
            .expect("PreviousQuantum cyclic graph compiles");
        let slot = plan.resolve_note(ENVELOPE).expect("gate");
        let events = [OfflineEvent::new(
            SampleTime::ZERO,
            CompiledPayload::NoteOn {
                slot,
                key: MidiNote::new(48).expect("key"),
                velocity: Velocity::FULL,
            },
        )];
        render_offline(plan, FrameCount::new(2048), PlanPosition::ZERO, &events).expect("render")
    };
    let ref_out = render_cyclic(64);
    assert!(ref_out.iter().all(|s| s.is_finite()));
    for block in [37_u64, 256, 512] {
        assert_eq!(
            bits(&render_cyclic(block)),
            bits(&ref_out),
            "PreviousQuantum cyclic EnvelopeFollower drifted at block {block}"
        );
    }

    // Voice steal reset zeroes the stolen voice's delayed modulation slot cleanly.
    // With zero fade and identical note-on parameters, the first quantum after steal
    // `[512..576)` must match a fresh voice's first quantum `[0..64)` bit-for-bit;
    // deleting the delayed-slot zeroing loop in `render/hot.rs` would leak the prior
    // note's high EnvelopeFollower value into quantum `[512..576)` and fail this check.
    let steal_ir = build_cyclic(
        ModulationTiming::PreviousQuantum,
        1,
        StealingPolicy::Oldest {
            fade: FrameCount::ZERO,
        },
    );
    let steal_plan = compile(&steal_ir, &RenderConfig::new(prof(64)))
        .into_plan()
        .expect("steal plan");
    let steal_slot = steal_plan.resolve_note(ENVELOPE).expect("gate");
    let steal_events = [
        OfflineEvent::new(
            SampleTime::ZERO,
            CompiledPayload::NoteOn {
                slot: steal_slot,
                key: MidiNote::new(48).expect("key"),
                velocity: Velocity::FULL,
            },
        ),
        OfflineEvent::new(
            SampleTime::new(512),
            CompiledPayload::NoteOn {
                slot: steal_slot,
                key: MidiNote::new(48).expect("key"),
                velocity: Velocity::FULL,
            },
        ),
    ];
    let steal_out = render_offline(
        steal_plan,
        FrameCount::new(1024),
        PlanPosition::ZERO,
        &steal_events,
    )
    .expect("steal render");
    let fresh_plan = compile(&steal_ir, &RenderConfig::new(prof(64)))
        .into_plan()
        .expect("fresh plan");
    let fresh_slot = fresh_plan.resolve_note(ENVELOPE).expect("gate");
    let fresh_out = render_offline(
        fresh_plan,
        FrameCount::new(64),
        PlanPosition::ZERO,
        &[OfflineEvent::new(
            SampleTime::ZERO,
            CompiledPayload::NoteOn {
                slot: fresh_slot,
                key: MidiNote::new(48).expect("key"),
                velocity: Velocity::FULL,
            },
        )],
    )
    .expect("fresh render");
    assert!(steal_out.iter().all(|s| s.is_finite()));
    assert_eq!(
        bits(&steal_out[512..576]),
        bits(&fresh_out[0..64]),
        "stolen voice quantum 0 must match a fresh voice bit-for-bit after delayed slot reset"
    );
    // Confirm the delayed slot actually became non-zero before steal (falsifier sanity).
    assert_ne!(
        bits(&steal_out[448..512]),
        bits(&fresh_out[0..64]),
        "prior voice must have built up delayed EnvelopeFollower modulation before steal"
    );
}

#[test]
fn stage8_previous_quantum_per_voice_isolation_and_single_voice_reset() {
    use perty_engine::compile::{RenderConfig, compile};
    use perty_engine::ir::{ModulationTiming, PlanDeclarations, StealingPolicy};
    use perty_engine::node::AMPLIFIER_CONTROL;
    use perty_engine::profile::HostProfile;
    use perty_engine::quantities::{
        CutoffFrequency, MidiNote, Resonance, SampleRate, Seconds, Velocity, VoiceCount,
    };
    use perty_engine::voice::EnvelopeShaping;

    const AUX_ENV: NodeId = NodeId::new(1);
    const ENV: NodeId = NodeId::new(2);
    const OSC: NodeId = NodeId::new(3);
    const FLT: NodeId = NodeId::new(4);
    const AMP: NodeId = NodeId::new(5);
    const OUT: NodeId = NodeId::new(6);

    let prof = HostProfile::harness(
        SampleRate::new(48_000.0).expect("rate"),
        FrameCount::new(64),
        ChannelLayout::Mono,
    )
    .expect("profile");

    let build = |voices: u32| {
        GraphIr::builder()
            .node(
                ENV,
                IrNodeKind::Envelope {
                    attack: Seconds::ZERO,
                    decay: Seconds::ZERO,
                    sustain: NormalizedValue::FULL,
                    release: Seconds::new(0.2).expect("sec"),
                    velocity_sensitivity: NormalizedValue::FULL,
                    shaping: EnvelopeShaping::LINEAR,
                },
                ExecutionScope::Voice,
            )
            .node(
                AUX_ENV,
                IrNodeKind::AuxEnvelope {
                    attack: Seconds::ZERO,
                    decay: Seconds::ZERO,
                    sustain: NormalizedValue::FULL,
                    release: Seconds::new(0.2).expect("sec"),
                    velocity_sensitivity: NormalizedValue::ZERO,
                    shaping: EnvelopeShaping::LINEAR,
                },
                ExecutionScope::Voice,
            )
            .node(
                OSC,
                IrNodeKind::Saw {
                    frequency: hz(220.0),
                    amplitude: Amplitude::new(0.5).expect("amp"),
                },
                ExecutionScope::Voice,
            )
            .node(
                FLT,
                IrNodeKind::Filter {
                    cutoff: CutoffFrequency::new(150.0).expect("hz"),
                    resonance: Resonance::BUTTERWORTH,
                },
                ExecutionScope::Voice,
            )
            .node(AMP, IrNodeKind::Amplifier, ExecutionScope::Voice)
            .node(OUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (OSC, PortId::FIRST),
                (FLT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (FLT, PortId::FIRST),
                (AMP, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (AUX_ENV, PortId::FIRST),
                (AMP, AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (AMP, PortId::FIRST),
                (OUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            // Primary Envelope (velocity-sensitive) modulates Filter.cutoff via 1Q delay.
            .modulate_with_timing(
                (ENV, PortId::FIRST),
                (FLT, parameters::FILTER_CUTOFF),
                semitones(48.0),
                ModulationTiming::PreviousQuantum,
            )
            .tuning(
                ExecutionScope::Voice,
                perty_engine::tuning::PreparedTuning::equal_temperament().expect("12tet"),
            )
            .declaring(PlanDeclarations {
                voices_per_instrument: VoiceCount::measured(voices),
                stealing: StealingPolicy::Oldest {
                    fade: FrameCount::ZERO,
                },
                ..common::compiled_notes(voices)
            })
            .build()
            .expect("valid 2-voice IR")
    };

    let render_notes = |voices: u32, frames: u64, notes: &[(u64, u8, f32)]| {
        let plan = compile(&build(voices), &RenderConfig::new(prof))
            .into_plan()
            .expect("plan");
        let slot = plan.resolve_note(ENV).expect("gate");
        let events: Vec<_> = notes
            .iter()
            .map(|&(t, key, vel)| {
                OfflineEvent::new(
                    SampleTime::new(t),
                    CompiledPayload::NoteOn {
                        slot,
                        key: MidiNote::new(key).expect("key"),
                        velocity: Velocity::new(vel).expect("vel"),
                    },
                )
            })
            .collect();
        render_offline(plan, FrameCount::new(frames), PlanPosition::ZERO, &events).expect("render")
    };

    // Swapping voice 0 and voice 1 velocities produces bit-identical summed output,
    // proving symmetric per-voice delayed slot indexing.
    let v0_loud_v1_soft = render_notes(2, 256, &[(0, 48, 1.0), (0, 48, 0.1)]);
    let v0_soft_v1_loud = render_notes(2, 256, &[(0, 48, 0.1), (0, 48, 1.0)]);
    let both_soft = render_notes(2, 256, &[(0, 48, 0.1), (0, 48, 0.1)]);
    assert_eq!(bits(&v0_loud_v1_soft), bits(&v0_soft_v1_loud));
    assert_ne!(
        bits(&v0_loud_v1_soft[64..256]),
        bits(&both_soft[64..256]),
        "loud voice's delayed modulation must visibly open its filter after quantum 0"
    );

    // Stealing voice 0 at t=128 resets ONLY voice 0's delayed slot while voice 1 (loud)
    // keeps its high delayed filter cutoff: compare against the sum of an independent
    // continuing loud single voice + a fresh soft single voice starting at t=128.
    let stolen = render_notes(2, 256, &[(0, 48, 1.0), (0, 60, 1.0), (128, 48, 0.1)]);
    let solo_v1_continuing = render_notes(1, 256, &[(0, 60, 1.0)]);
    let solo_v0_fresh = render_notes(1, 128, &[(0, 48, 0.1)]);
    for i in 0..64 {
        let expected = solo_v1_continuing[128 + i] + solo_v0_fresh[i];
        let actual = stolen[128 + i];
        assert!(
            (actual - expected).abs() < 1e-6,
            "frame {}: stolen={actual} expected={expected} (voice 0 steal leaked or cleared voice 1)",
            128 + i
        );
    }
}
