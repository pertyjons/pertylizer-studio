//! Live preview, voices and stealing.
use super::*;

#[test]
fn slice7_live_preview_expanded_voices_articulations_and_stealing() {
    use perty_render::owned_patch::jobs::audition::{Audition, CutoffControls};
    let (base_cand, assets) = decode_subtractive();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(32));

    // 1. >8 voices (16 voices) with all stealing strategies (preserving ADR-0058 mapping).
    for strategy in [
        StealingStrategy::None,
        StealingStrategy::Oldest,
        StealingStrategy::Quietest,
        StealingStrategy::LowestPriority,
        StealingStrategy::SameNote,
    ] {
        let mut cand = base_cand.clone();
        cand.instruments[0].performance.max_voices = VoiceLimit::try_from(16_u32).unwrap();
        cand.instruments[0].performance.allocation_mode = AllocationMode::Polyphonic;
        cand.instruments[0].performance.stealing_strategy = strategy;
        let inst_id = cand.instruments[0].id;
        let snap = registry.open(cand, assets.clone()).unwrap().snapshot();
        let mut audition = Audition::prepare(
            &snap,
            inst_id,
            MidiNote::new(60).unwrap(),
            DeviceSampleRate::DVD_QUALITY,
            CutoffControls::Available,
        )
        .unwrap_or_else(|e| panic!("16-voice {strategy:?} preview must prepare: {e}"));
        assert_eq!(audition.voices().get(), 16);
        let mut buf = [0.0_f32; 512];
        audition.press().unwrap();
        audition.render(&mut buf).unwrap();
        assert!(buf.iter().any(|v| v.abs() > 1e-4));
        audition.release().unwrap();
        audition.render(&mut buf).unwrap();
        assert!(audition.released());
    }

    // 2. Single-voice, Mono, Legato, and Unison preview modes.
    for (mode, voices) in [
        (AllocationMode::Polyphonic, 1_u32),
        (AllocationMode::Mono, 1_u32),
        (AllocationMode::Legato, 1_u32),
        (AllocationMode::Unison, 4_u32),
    ] {
        let mut cand = base_cand.clone();
        cand.instruments[0].performance.max_voices = VoiceLimit::try_from(voices).unwrap();
        cand.instruments[0].performance.allocation_mode = mode;
        cand.instruments[0].performance.stealing_strategy = StealingStrategy::Oldest;
        let inst_id = cand.instruments[0].id;
        let snap = registry.open(cand, assets.clone()).unwrap().snapshot();
        let mut audition = Audition::prepare(
            &snap,
            inst_id,
            MidiNote::new(64).unwrap(),
            DeviceSampleRate::DVD_QUALITY,
            CutoffControls::Disabled,
        )
        .unwrap_or_else(|e| panic!("{mode:?} ({voices}v) preview must prepare: {e}"));
        assert_eq!(audition.voices().get(), voices);
        let mut buf = [0.0_f32; 512];
        audition.press().unwrap();
        audition.render(&mut buf).unwrap();
        assert!(buf.iter().any(|v| v.abs() > 1e-4));
        audition.release().unwrap();
        audition.render(&mut buf).unwrap();
        assert!(audition.released());
    }

    // 3. Direct LiveInputStream stress: >8 simultaneously held notes (12 notes) + chunked release,
    //    plus Mono and Legato overlapping key-stack recall.
    use perty_engine::{
        compile::{RenderConfig, compile},
        host::{
            EndpointId,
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
        render::AudioBlockMut,
        time::{FrameCount, SampleTime},
        tuning::PreparedTuning,
    };

    let build_live =
        |voices: u32, allocation: VoiceAllocation, stealing: StealingPolicy, quota: u32| {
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
                        release: Seconds::new(0.01).unwrap(),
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
            let source = |name: &str| {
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
            let (src, other) = (source("Phase6 live test"), source("Phase6 other"));
            let stream = LiveInputStream::prepare(
                plan,
                profile,
                slot,
                &[src, other],
                EventCount::measured(quota),
                PreparedBytes::measured(64 << 20),
            )
            .unwrap();
            (stream, src, other)
        };

    // 3a. 12 simultaneously held keys (> RELEASE_GROUP_CAPACITY=8) + Oldest stealing + chunked end_at release.
    let (mut poly12, src, _) = build_live(
        12,
        VoiceAllocation::Polyphonic,
        StealingPolicy::Oldest {
            fade: FrameCount::new(64),
        },
        32,
    );
    for i in 0..12_u8 {
        poly12
            .queue(
                AuditionId::new(src, u64::from(i + 1)).unwrap(),
                SampleTime::ZERO,
                Midi1Input::from_bytes([0x90, 48 + i, 100]).unwrap(),
            )
            .unwrap();
    }
    let mut block = [0.0_f32; 256];
    poly12
        .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
        .unwrap();
    assert!(block.iter().any(|v| v.abs() > 1e-4));
    // Trigger 13th note to verify stealing works cleanly on 12-voice live stream.
    poly12
        .queue(
            AuditionId::new(src, 13).unwrap(),
            SampleTime::new(128),
            Midi1Input::from_bytes([0x90, 72, 100]).unwrap(),
        )
        .unwrap();
    poly12
        .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
        .unwrap();
    // Chunked release of all >8 held notes via end_at!
    poly12
        .end_at(SampleTime::new(256), ReleaseCause::Stop)
        .unwrap();
    poly12
        .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
        .unwrap();

    // 3b. Mono & Legato live overlapping keys + last-key recall.
    for alloc in [VoiceAllocation::Mono, VoiceAllocation::Legato] {
        let (mut stream, src, _) = build_live(1, alloc, StealingPolicy::None, 32);
        // Press C4 (60), then E4 (64) while holding C4, then release E4 -> C4 recalls!
        stream
            .queue(
                AuditionId::new(src, 1).unwrap(),
                SampleTime::ZERO,
                Midi1Input::from_bytes([0x90, 60, 100]).unwrap(),
            )
            .unwrap();
        stream
            .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
            .unwrap();
        assert!(block.iter().any(|v| v.abs() > 1e-4));

        stream
            .queue(
                AuditionId::new(src, 2).unwrap(),
                SampleTime::new(128),
                Midi1Input::from_bytes([0x90, 64, 110]).unwrap(),
            )
            .unwrap();
        stream
            .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
            .unwrap();
        assert!(block.iter().any(|v| v.abs() > 1e-4));

        // Release E4 (64) -> C4 (60) must keep sounding via recall!
        stream
            .queue(
                AuditionId::new(src, 3).unwrap(),
                SampleTime::new(256),
                Midi1Input::from_bytes([0x80, 64, 0]).unwrap(),
            )
            .unwrap();
        stream
            .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
            .unwrap();
        assert!(
            block.iter().any(|v| v.abs() > 1e-4),
            "{alloc:?} must recall held key 60 after releasing key 64"
        );
        // Release C4 (60) -> phrase ends cleanly.
        stream
            .queue(
                AuditionId::new(src, 4).unwrap(),
                SampleTime::new(384),
                Midi1Input::from_bytes([0x80, 60, 0]).unwrap(),
            )
            .unwrap();
        stream
            .render(AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap())
            .unwrap();
    }
    // 3c. More legato onsets in one quantum than the ingress queue holds.
    use perty_engine::host::live::AuditionOutcome;
    for pedal in [false, true] {
        let (mut stream, src, _) = build_live(1, VoiceAllocation::Legato, StealingPolicy::None, 48);
        let mut serial = 0_u64;
        let mut send = |stream: &mut LiveInputStream, bytes: [u8; 3]| {
            serial += 1;
            let id = AuditionId::new(src, serial).unwrap();
            let at = stream.clock();
            let input = Midi1Input::from_bytes(bytes).unwrap();
            stream.queue(id, at, input).map(|()| id)
        };
        let mut block = [0.0_f32; 256];
        let mut render = |stream: &mut LiveInputStream| {
            let frames = AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap();
            stream.render(frames).unwrap();
            block
        };
        let mut before = Vec::new();
        for key in 40..50 {
            before.push(send(&mut stream, [0x90, key, 100]).unwrap());
        }
        if pedal {
            before.push(send(&mut stream, [0xb0, 64, 127]).unwrap());
        }
        render(&mut stream);
        for id in before {
            assert!(matches!(
                stream.take_outcome(id),
                Some(AuditionOutcome::Executed { .. })
            ));
        }
        let ids: Vec<_> = (50..82)
            .map(|key| (key, send(&mut stream, [0x90, key, 100]).unwrap()))
            .collect();
        if pedal {
            // The queue refuses the last onset, so key 80 keeps the voice, and the pedal
            // keeps the key. The admission must count it, or the render runs out of room.
            let _id = send(&mut stream, [0x80, 80, 0]).unwrap();
            let admitted = (82..89)
                .filter(|&key| send(&mut stream, [0x90, key, 100]).is_ok())
                .count();
            assert_eq!(admitted, 6);
        }
        render(&mut stream);
        let refused: Vec<_> = ids
            .into_iter()
            .filter(|&(_, id)| matches!(stream.take_outcome(id), Some(AuditionOutcome::Refused(_))))
            .map(|(key, _)| key)
            .collect();
        assert_eq!(refused, [81]);
        if !pedal {
            // The voice returns to key 79 and never to the key that was refused.
            let _id = send(&mut stream, [0x80, 80, 0]).unwrap();
            render(&mut stream);
            let mut rises = 0;
            let mut last = 0.0;
            for _ in 0..75 {
                for pair in render(&mut stream).as_chunks::<2>().0 {
                    rises += usize::from(last <= 0.0 && pair[0] > 0.0);
                    last = pair[0];
                }
            }
            // 9600 frames are a fifth of a second. Key 79 has 784 Hz and key 81 has 880 Hz.
            assert!((155..=159).contains(&rises), "{rises}");
        }
    }
    // 3d. The last event of a full quantum needs a slot more than there is. It is refused,
    // and the stream plays on.
    let on = |channel: u8, key: u8| [0x90 | channel, key, 100];
    let off = |channel: u8, key: u8| [0x80 | channel, key, 0];
    let pedal = |value: u8| [0xb0, 64, value];
    let bent = [0xe1, 0, 0x60];
    // Each case has the frequency that is left, the events before, and the full quantum.
    let cases = [
        // The voice of a released key ends.
        (
            "legato lift",
            VoiceAllocation::Legato,
            None,
            vec![on(0, 40), pedal(127)],
            (50..81)
                .map(|key| on(0, key))
                .chain([off(0, 80), pedal(0)])
                .collect::<Vec<_>>(),
        ),
        (
            "mono lift",
            VoiceAllocation::Mono,
            None,
            vec![on(0, 40), pedal(127)],
            (50..65)
                .map(|key| on(0, key))
                .chain([off(0, 64), pedal(0)])
                .collect(),
        ),
        (
            "bent return",
            VoiceAllocation::Legato,
            None,
            vec![bent, on(1, 40), on(0, 88)],
            (50..65)
                .flat_map(|key| [on(0, key), off(0, key)])
                .chain([off(0, 88)])
                .collect(),
        ),
        // The old note ends first, and the new one does not start without its bend.
        (
            "bent first onset",
            VoiceAllocation::Mono,
            None,
            vec![bent],
            (50..65).map(|key| on(0, key)).chain([on(1, 90)]).collect(),
        ),
        // Key 79 keeps the voice. It has 784 Hz.
        (
            "bent onset",
            VoiceAllocation::Legato,
            Some(784.0),
            vec![bent, on(0, 41)],
            (50..80).map(|key| on(0, key)).chain([on(1, 90)]).collect(),
        ),
    ];
    for (name, allocation, left, before, burst) in cases {
        let (mut stream, src, _) = build_live(1, allocation, StealingPolicy::None, 48);
        let mut serial = 0_u64;
        // The outcome of each event, and the rises through zero in the first and the last
        // 1024 frames after them. The release of the instrument is 480 frames.
        let mut play = |events: &[[u8; 3]]| {
            let ids: Vec<_> = events
                .iter()
                .map(|bytes| {
                    serial += 1;
                    let id = AuditionId::new(src, serial).unwrap();
                    let input = Midi1Input::from_bytes(*bytes).unwrap();
                    stream.queue(id, stream.clock(), input).unwrap();
                    id
                })
                .collect();
            let mut rises = [0_u32; 2];
            for rises in &mut rises {
                let mut pcm = [0.0_f32; 2048];
                for block in pcm.chunks_mut(256) {
                    let block = AudioBlockMut::new(block, 128, ChannelLayout::Stereo).unwrap();
                    stream
                        .render(block)
                        .unwrap_or_else(|e| panic!("{name}: {e}"));
                }
                let mut last = 0.0;
                for frame in pcm.as_chunks::<2>().0 {
                    *rises += u32::from(last <= 0.0 && frame[0] > 0.0);
                    last = frame[0];
                }
            }
            let refused = ids.into_iter().map(|id| match stream.take_outcome(id) {
                Some(AuditionOutcome::Executed { .. }) => false,
                Some(AuditionOutcome::Refused(_)) => true,
                other => panic!("{name}: {other:?}"),
            });
            (refused.collect::<Vec<_>>(), rises)
        };
        let (refused, rises) = play(&before);
        assert_eq!(rises[1] > 0, before != [bent], "{name}");
        assert!(!refused.contains(&true), "{name}");
        let (refused, rises) = play(&burst);
        let first = refused.iter().position(|refused| *refused);
        assert_eq!(first, Some(burst.len() - 1), "{name}");
        if let Some(frequency) = left {
            let expected = frequency * 1024.0 / 48_000.0;
            assert!((f64::from(rises[1]) - expected).abs() < 1.5, "{name}");
        } else {
            assert_eq!(rises[1], 0, "{name}");
        }
        if name == "bent return" {
            // Key 88 has 13 periods in the release. Key 40, which the voice did not get, has
            // less than one.
            assert!(rises[0] >= 10, "{name}: {rises:?}");
        }
        if name == "mono lift" {
            // The held keys stay silent until a new note, also after another pedal.
            let (_, rises) = play(&[[0xb1, 64, 127], [0xb1, 64, 0]]);
            assert_eq!(rises, [0, 0], "{name}");
        }
        // Without any key the stream is silent, so the pedal is up.
        let mut down: Vec<(u8, u8)> = Vec::new();
        for [status, key, _] in before.into_iter().chain(burst) {
            match status & 0xf0 {
                0x90 => down.push((status & 0x0f, key)),
                0x80 => down.retain(|held| *held != (status & 0x0f, key)),
                _ => {}
            }
        }
        let (refused, rises) = play(&[on(0, 100)]);
        assert!(rises[1] > 0 && !refused.contains(&true), "{name}");
        // The newest key first, so that the voice would move to each of the others.
        let _released = play(&[off(0, 100)]);
        while let Some((channel, key)) = down.pop() {
            let _released = play(&[off(channel, key)]);
        }
        let (_, rises) = play(&[]);
        assert_eq!(rises, [0, 0], "{name}");
    }

    // 3e. Notes that are taken back leave room for the notes of another source, and the
    // outcome of an event that was played stays.
    let unison = VoiceAllocation::Unison(perty_engine::ir::UnisonSettings::new(
        perty_engine::quantities::PitchCents::ZERO,
        NormalizedValue::ZERO,
    ));
    let (mut stream, src, other) = build_live(1, unison, StealingPolicy::None, 5);
    let input = |bytes| Midi1Input::from_bytes(bytes).unwrap();
    let id = |serial| AuditionId::new(src, serial).unwrap();
    let mut block = [0.0_f32; 256];
    let mut render = |stream: &mut LiveInputStream| {
        let block = AudioBlockMut::new(&mut block, 128, ChannelLayout::Stereo).unwrap();
        stream.render(block).unwrap();
    };
    let before = [pedal(127), on(0, 60), on(0, 61), on(0, 59), on(0, 62)];
    for (serial, bytes) in (1..).zip(before) {
        stream
            .queue(id(serial), SampleTime::ZERO, input(bytes))
            .unwrap();
    }
    render(&mut stream);
    for serial in 1..=5 {
        assert!(stream.take_outcome(id(serial)).is_some());
    }
    let at = |ahead: u64| SampleTime::new(stream.clock().as_u64() + ahead);
    let times = [at(0), at(1), at(2), at(3), at(4)];
    stream.queue(id(6), times[0], input(on(1, 63))).unwrap();
    stream.queue(id(7), times[1], input(off(0, 62))).unwrap();
    stream
        .queue_release_for(id(8), times[2], input(off(1, 63)), id(6))
        .unwrap();
    let next = |serial| AuditionId::new(other, serial).unwrap();
    // The pedal keeps key 62 when note 63 is taken back, so there is room for one key more.
    stream.queue(next(1), times[3], input(on(0, 70))).unwrap();
    let full = stream.queue(next(2), times[4], input(on(0, 71)));
    assert!(full.is_err());
    let mut withdrawn = Vec::new();
    stream.cut_queued(src, |id| withdrawn.push(id));
    assert_eq!(withdrawn, [id(6), id(8)]);
    render(&mut stream);
    assert!(stream.take_outcome(next(1)).is_some());
    assert!(stream.take_outcome(id(7)).is_some());

    let (mut stream, src, _) = build_live(1, VoiceAllocation::Mono, StealingPolicy::None, 5);
    let id = |serial| AuditionId::new(src, serial).unwrap();
    stream
        .queue(id(1), SampleTime::new(1_000), input(on(0, 60)))
        .unwrap();
    stream
        .queue_release_for(id(2), SampleTime::ZERO, input(off(0, 60)), id(1))
        .unwrap();
    render(&mut stream);
    stream.cut_queued(src, |withdrawn| assert_eq!(withdrawn, id(1)));
    assert_eq!(
        stream.take_outcome(id(2)),
        Some(AuditionOutcome::UnmatchedRelease)
    );
}
