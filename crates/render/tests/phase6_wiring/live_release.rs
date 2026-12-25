//! Sustain, stealing, cleanup and onset order.

#[test]
fn review_regression_live_sustain_recall_stealing_cleanup_onset_order_and_rhythm_phase() {
    use perty_engine::{
        compile::{RenderConfig, compile},
        host::{
            ConnectionGeneration, EndpointId,
            input::{InputCapacity, InputLimits, SimulatedNoteInput},
            live::{AuditionId, LiveInputStream},
        },
        ingress::ReleaseCause,
        ir::{
            ExecutionScope, GraphIr, IrNodeKind, NodeId as CoreNode, NoteProducerDeclaration,
            PlanDeclarations, PortId, SignalDomain, StealingPolicy, VoiceAllocation,
        },
        profile::HostProfile,
        quantities::{
            Amplitude, ChannelLayout, EventCount, HeldNoteCount, Hertz, NormalizedValue,
            PreparedBytes, SampleRate, Seconds, VoiceCount,
        },
        recording::notes::Midi1Input,
        render::{AudioBlockMut, Renderer},
        tempo::{Bpm, MusicalTick, TempoChange as EngineTempoChange, TempoMap},
        time::{FrameCount, PlanPosition, SampleTime, StreamAnchor},
        tuning::PreparedTuning,
    };

    let make_src = |name: &str| {
        SimulatedNoteInput::new(
            EndpointId::new(name.into()).unwrap(),
            InputLimits {
                cells: InputCapacity::new(32).unwrap(),
                bytes: PreparedBytes::measured(65536),
            },
        )
        .unwrap()
        .begin()
        .unwrap()
    };

    let build_live = |voices: u32,
                      allocation: VoiceAllocation,
                      stealing: StealingPolicy,
                      sources: &[ConnectionGeneration],
                      quota: u32| {
        let base_profile = HostProfile::harness(
            SampleRate::DVD_QUALITY,
            FrameCount::new(256),
            ChannelLayout::Stereo,
        )
        .unwrap();
        let profile = if stealing != StealingPolicy::None {
            base_profile
                .with_stealing_release_headroom(VoiceCount::measured(voices))
                .unwrap()
        } else {
            base_profile
        };
        let ir = GraphIr::builder()
            .node(
                CoreNode::new(1),
                IrNodeKind::Sine {
                    frequency: Hertz::A4,
                    amplitude: Amplitude::UNITY,
                },
                ExecutionScope::Voice,
            )
            .node(
                CoreNode::new(2),
                IrNodeKind::Envelope {
                    attack: Seconds::ZERO,
                    decay: Seconds::ZERO,
                    sustain: NormalizedValue::FULL,
                    release: Seconds::new(0.002).unwrap(),
                    velocity_sensitivity: NormalizedValue::ZERO,
                    shaping: Default::default(),
                },
                ExecutionScope::Voice,
            )
            .node(
                CoreNode::new(3),
                IrNodeKind::Amplifier,
                ExecutionScope::Voice,
            )
            .node(CoreNode::new(4), IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (CoreNode::new(1), PortId::FIRST),
                (CoreNode::new(3), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (CoreNode::new(2), PortId::FIRST),
                (CoreNode::new(3), PortId::new(1)),
                SignalDomain::Control,
            )
            .connect(
                (CoreNode::new(3), PortId::FIRST),
                (CoreNode::new(4), PortId::FIRST),
                SignalDomain::Audio,
            )
            .instrument_performance(
                ExecutionScope::Voice,
                PreparedTuning::equal_temperament().unwrap(),
                Seconds::ZERO,
                perty_engine::oversampling::InstrumentRate::Base,
                allocation,
            )
            .declaring(PlanDeclarations {
                note_producers: vec![NoteProducerDeclaration {
                    compiled: false,
                    simultaneous_notes: HeldNoteCount::measured(voices),
                    simultaneous_holds: EventCount::measured(voices),
                }],
                held_notes: HeldNoteCount::measured(voices),
                voices_per_instrument: VoiceCount::measured(voices),
                stealing,
                ..PlanDeclarations::default()
            })
            .build()
            .unwrap();
        let plan = compile(&ir, &RenderConfig::new(profile))
            .into_plan()
            .unwrap();
        let slot = plan.resolve_note(CoreNode::new(2)).unwrap();
        LiveInputStream::prepare(
            plan,
            profile,
            slot,
            sources,
            EventCount::measured(quota),
            PreparedBytes::measured(64 << 20),
        )
        .unwrap()
    };

    let src_a = make_src("Source A");
    let src_b = make_src("Source B");
    let mut block = [0.0_f32; 256];

    // 1. Mono & Legato last-key recall after sustain lift:
    //    A down -> B down -> sustain down -> B up -> sustain up -> A must still sound!
    for alloc in [VoiceAllocation::Mono, VoiceAllocation::Legato] {
        let mut stream = build_live(1, alloc, StealingPolicy::None, &[src_a], 16);
        stream
            .queue(
                AuditionId::new(src_a, 1).unwrap(),
                SampleTime::ZERO,
                Midi1Input::from_bytes([0x90, 60, 100]).unwrap(),
            )
            .unwrap();
        stream
            .queue(
                AuditionId::new(src_a, 2).unwrap(),
                SampleTime::ZERO,
                Midi1Input::from_bytes([0x90, 64, 100]).unwrap(),
            )
            .unwrap();
        stream
            .queue(
                AuditionId::new(src_a, 3).unwrap(),
                SampleTime::ZERO,
                Midi1Input::from_bytes([0xB0, 64, 127]).unwrap(),
            )
            .unwrap();
        stream
            .queue(
                AuditionId::new(src_a, 4).unwrap(),
                SampleTime::ZERO,
                Midi1Input::from_bytes([0x80, 64, 0]).unwrap(),
            )
            .unwrap();
        stream
            .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
            .unwrap();
        // Lift sustain while A is still physically down -> A must recall!
        stream
            .queue(
                AuditionId::new(src_a, 5).unwrap(),
                SampleTime::new(128),
                Midi1Input::from_bytes([0xB0, 64, 0]).unwrap(),
            )
            .unwrap();
        stream
            .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
            .unwrap();
        stream
            .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
            .unwrap();
        assert!(
            block.iter().any(|v| v.abs() > 1e-3),
            "{alloc:?} must recall held key A after sustain lift"
        );
        stream
            .end_at(SampleTime::new(384), ReleaseCause::Stop)
            .unwrap();
        stream
            .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
            .unwrap();
    }

    // 2. Stealing + sustain lift releases identity-free held cells without exhausting held slots.
    let mut steal_mono = build_live(
        2,
        VoiceAllocation::Mono,
        StealingPolicy::Oldest {
            fade: FrameCount::new(32),
        },
        &[src_a],
        4,
    );
    let mut t = 0_u64;
    let mut ser = 1_u64;
    for _ in 0..8 {
        steal_mono
            .queue(
                AuditionId::new(src_a, ser).unwrap(),
                SampleTime::new(t),
                Midi1Input::from_bytes([0xB0, 64, 127]).unwrap(),
            )
            .unwrap();
        ser += 1;
        steal_mono
            .queue(
                AuditionId::new(src_a, ser).unwrap(),
                SampleTime::new(t),
                Midi1Input::from_bytes([0x90, 60, 100]).unwrap(),
            )
            .unwrap();
        ser += 1;
        steal_mono
            .queue(
                AuditionId::new(src_a, ser).unwrap(),
                SampleTime::new(t),
                Midi1Input::from_bytes([0x90, 64, 100]).unwrap(),
            )
            .unwrap();
        ser += 1;
        steal_mono
            .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
            .unwrap();
        for s in (ser - 3)..ser {
            let _ = steal_mono.take_outcome(AuditionId::new(src_a, s).unwrap());
        }
        t += 128;
        steal_mono
            .queue(
                AuditionId::new(src_a, ser).unwrap(),
                SampleTime::new(t),
                Midi1Input::from_bytes([0x80, 60, 0]).unwrap(),
            )
            .unwrap();
        ser += 1;
        steal_mono
            .queue(
                AuditionId::new(src_a, ser).unwrap(),
                SampleTime::new(t),
                Midi1Input::from_bytes([0x80, 64, 0]).unwrap(),
            )
            .unwrap();
        ser += 1;
        steal_mono
            .queue(
                AuditionId::new(src_a, ser).unwrap(),
                SampleTime::new(t),
                Midi1Input::from_bytes([0xB0, 64, 0]).unwrap(),
            )
            .unwrap();
        ser += 1;
        steal_mono
            .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
            .unwrap();
        t += 128;
        for s in (ser - 3)..ser {
            let _ = steal_mono.take_outcome(AuditionId::new(src_a, s).unwrap());
        }
    }

    // 3. Multi-source onset order: earlier key on source A (serial 100, MIDI 48) vs later key on
    //    source B (serial 1, MIDI 84); releasing C (MIDI 96) must recall B (84), not A (48).
    let mut multi = build_live(
        1,
        VoiceAllocation::Mono,
        StealingPolicy::None,
        &[src_a, src_b],
        16,
    );
    multi
        .queue(
            AuditionId::new(src_a, 100).unwrap(),
            SampleTime::ZERO,
            Midi1Input::from_bytes([0x90, 48, 100]).unwrap(),
        )
        .unwrap();
    multi
        .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
        .unwrap();
    multi
        .queue(
            AuditionId::new(src_b, 1).unwrap(),
            SampleTime::new(128),
            Midi1Input::from_bytes([0x90, 84, 100]).unwrap(),
        )
        .unwrap();
    multi
        .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
        .unwrap();
    multi
        .queue(
            AuditionId::new(src_b, 2).unwrap(),
            SampleTime::new(256),
            Midi1Input::from_bytes([0x90, 96, 100]).unwrap(),
        )
        .unwrap();
    multi
        .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
        .unwrap();
    multi
        .queue(
            AuditionId::new(src_b, 3).unwrap(),
            SampleTime::new(384),
            Midi1Input::from_bytes([0x80, 96, 0]).unwrap(),
        )
        .unwrap();
    let mut recalled = [0.0_f32; 256];
    multi
        .render(AudioBlockMut::new(&mut recalled, 128, ChannelLayout::Stereo).unwrap())
        .unwrap();
    let crossings = recalled
        .as_chunks::<2>()
        .0
        .iter()
        .map(|s| s[0])
        .collect::<Vec<_>>()
        .windows(2)
        .filter(|w| (w[0] <= 0.0 && w[1] > 0.0) || (w[0] >= 0.0 && w[1] < 0.0))
        .count();
    assert!(
        crossings >= 4,
        "multi-source recall must select later onset (MIDI 84) over higher-serial earlier onset (MIDI 48), crossings={crossings}"
    );

    // 4. Rhythm clock musical phase across mid-step tempo doubling:
    //    At 48kHz, PPQ=960, and 60 BPM, 1 sixteenth = 240 ticks = 0.25 s = 12000 samples.
    //    Double to 120 BPM at tick 120 (halfway through the first sixteenth, frame 6000).
    //    With fractional phase integration, the remaining half-step takes 3000 samples
    //    (fires at ~frame 9000 + quantum latency), NOT prematurely at frame 6000!
    let profile = HostProfile::harness(
        SampleRate::DVD_QUALITY,
        FrameCount::new(1024),
        ChannelLayout::Mono,
    )
    .unwrap();
    let tempo_map = TempoMap::new(
        Bpm::try_from(60.0).unwrap(),
        &[EngineTempoChange::step(
            MusicalTick::new(120),
            Bpm::try_from(120.0).unwrap(),
        )],
        SampleRate::DVD_QUALITY,
    )
    .unwrap();
    let euclid_ir = GraphIr::builder()
        .node(
            CoreNode::new(1),
            IrNodeKind::Euclidean {
                settings: perty_engine::voice::EuclideanSettings {
                    steps: perty_engine::voice::StepCount::new(4),
                    pulses: perty_engine::voice::StepCount::new(4),
                    rotation: perty_engine::voice::StepCount::new(0),
                    swing: NormalizedValue::ZERO,
                    tempo: Bpm::try_from(60.0).unwrap(),
                },
            },
            ExecutionScope::Global,
        )
        .node(
            CoreNode::new(2),
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .node(
            CoreNode::new(3),
            IrNodeKind::Amplifier,
            ExecutionScope::Global,
        )
        .node(CoreNode::new(4), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (CoreNode::new(2), PortId::FIRST),
            (CoreNode::new(3), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (CoreNode::new(1), PortId::FIRST),
            (CoreNode::new(3), PortId::new(1)),
            SignalDomain::Control,
        )
        .connect(
            (CoreNode::new(3), PortId::FIRST),
            (CoreNode::new(4), PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(PlanDeclarations {
            delay_clock: Some(std::sync::Arc::new(tempo_map)),
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    let euclid_plan = compile(&euclid_ir, &RenderConfig::new(profile))
        .into_plan()
        .unwrap();
    let (_ctrl, mut renderer) = perty_engine::stream::StreamControl::open(
        euclid_plan,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let mut buf = vec![0.0_f32; 12_288];
    for chunk in buf.as_chunks_mut::<256>().0 {
        renderer
            .render(
                AudioBlockMut::new(chunk, 256, ChannelLayout::Mono).unwrap(),
                perty_engine::render::TimedEvents::EMPTY,
            )
            .unwrap();
    }
    let first_high = buf.iter().position(|&s| s > 0.5).unwrap();
    assert!(
        (8_900..=9_100).contains(&first_high),
        "mid-step tempo doubling at frame 6000 must fire first step around frame 9000 (not prematurely at 6000), got {first_high}"
    );

    // 5. Pitch bend after voice stealing must NOT fail with OrphanExpression or halt the stream,
    //    and releasing the stolen victim key afterwards must still succeed cleanly.
    let mut steal_bend = build_live(
        2,
        VoiceAllocation::Polyphonic,
        StealingPolicy::Oldest {
            fade: FrameCount::new(32),
        },
        &[src_a],
        16,
    );
    // Press 3 notes on a 2-voice polyphonic stream -> note 1 (60) is stolen.
    for (ser, key) in [(1_u64, 60_u8), (2, 64), (3, 67)] {
        steal_bend
            .queue(
                AuditionId::new(src_a, ser).unwrap(),
                SampleTime::ZERO,
                Midi1Input::from_bytes([0x90, key, 100]).unwrap(),
            )
            .unwrap();
    }
    steal_bend
        .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
        .unwrap();
    // Send a channel pitch bend while the stolen victim (key 60) is still physically held.
    steal_bend
        .queue(
            AuditionId::new(src_a, 4).unwrap(),
            SampleTime::new(128),
            Midi1Input::from_bytes([0xE0, 0x00, 0x60]).unwrap(),
        )
        .unwrap();
    steal_bend
        .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
        .unwrap();
    assert!(
        block.iter().any(|v| v.abs() > 1e-4),
        "pitch bend after voice stealing must keep audio live without OrphanExpression"
    );
    // Releasing the physically held stolen victim (60) and remaining live keys must succeed.
    for (ser, key) in [(5_u64, 60_u8), (6, 64), (7, 67)] {
        steal_bend
            .queue(
                AuditionId::new(src_a, ser).unwrap(),
                SampleTime::new(256),
                Midi1Input::from_bytes([0x80, key, 0]).unwrap(),
            )
            .unwrap();
    }
    steal_bend
        .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
        .unwrap();

    // 6. Evicted stolen-note records (6 sequential steals on a 1-voice polyphonic live stream)
    //    must not terminate playback when the earliest key is released.
    let mut evict_live = build_live(
        1,
        VoiceAllocation::Polyphonic,
        StealingPolicy::Oldest {
            fade: FrameCount::new(32),
        },
        &[src_a],
        16,
    );
    let mut sample_pos = 0_u64;
    for (idx, key) in (60_u8..66).enumerate() {
        evict_live
            .queue(
                AuditionId::new(src_a, idx as u64 + 1).unwrap(),
                SampleTime::new(sample_pos),
                Midi1Input::from_bytes([0x90, key, 100]).unwrap(),
            )
            .unwrap();
        for _ in 0..4 {
            evict_live
                .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
                .unwrap();
            sample_pos += 128;
        }
    }
    evict_live
        .queue(
            AuditionId::new(src_a, 10).unwrap(),
            SampleTime::new(sample_pos),
            Midi1Input::from_bytes([0x80, 60, 0]).unwrap(),
        )
        .unwrap();
    evict_live
        .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
        .expect("releasing an evicted stolen key must not terminate live playback");
    sample_pos += 128;
    evict_live
        .queue(
            AuditionId::new(src_a, 11).unwrap(),
            SampleTime::new(sample_pos),
            Midi1Input::from_bytes([0x90, 67, 100]).unwrap(),
        )
        .unwrap();
    evict_live
        .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
        .expect("live stream must continue rendering after evicted steal release");
}
