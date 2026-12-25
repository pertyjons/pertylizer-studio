//! The direct sampler address through the real mixed Stop/seek/start owner.
use super::*;
use crate::{
    quantities::SampleRate,
    sample::{
        PitchTracking, PlayDirection, PlayMode, PlaybackRegion, PreparedSample, SampleFrame,
        SampleMap, SampleMapRef, SampleRef, SampleZone,
    },
};

fn prepared(compiled_first: bool, mode: PlayMode) -> MixedJoinedPrepared {
    prepared_with_companion(compiled_first, mode, false)
}
fn prepared_with_companion(
    compiled_first: bool,
    mode: PlayMode,
    companion: bool,
) -> MixedJoinedPrepared {
    let compiled = NoteProducerDeclaration {
        compiled: true,
        simultaneous_notes: HeldNoteCount::measured(2),
        simultaneous_holds: EventCount::NONE,
    };
    let live = NoteProducerDeclaration {
        compiled: false,
        simultaneous_holds: EventCount::measured(2),
        ..compiled
    };
    let sample = PreparedSample::prepare(
        vec![0.25; 4096],
        ChannelLayout::Mono,
        SampleRate::new(48_000.0).unwrap(),
    )
    .unwrap();
    let zone = SampleZone::new(
        SampleRef::new(0),
        key(60),
        PlaybackRegion::new(SampleFrame::new(0), SampleFrame::new(4096)).unwrap(),
    );
    let mut builder = GraphIr::builder()
        .sample(sample)
        .sample_map(SampleMap::new(vec![zone]))
        .node(
            SOURCE,
            IrNodeKind::NoteSampler {
                pitch_tracking: PitchTracking::Fixed,
                fine_tune: crate::quantities::Cents::ZERO,
                map: SampleMapRef::new(0),
                level: Amplitude::UNITY,
                velocity_sensitivity: NormalizedValue::ZERO,
                start_offset: NormalizedValue::ZERO,
                play_mode: mode,
                direction: PlayDirection::Reverse,
            },
            ExecutionScope::Voice,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .tuning(
            ExecutionScope::Voice,
            crate::tuning::PreparedTuning::equal_temperament().unwrap(),
        )
        .declaring(PlanDeclarations {
            note_producers: if compiled_first {
                vec![compiled, live]
            } else {
                vec![live, compiled]
            },
            held_notes: HeldNoteCount::measured(4),
            ..PlanDeclarations::default()
        });
    if companion {
        use crate::script::{
            ProjectSeed, ScriptBinding, ScriptChannel, ScriptIdentity, ScriptSource, ScriptStateId,
        };
        let bindings = [(SOURCE, 1), (ENVELOPE, 2)].map(|(node, instance)| ScriptBinding {
            input: perty_script::compile::SourceInput::Module {
                module: "sampler".to_owned(),
                instance,
                member: "out".to_owned(),
            },
            source: ScriptSource::AudioSignal {
                node,
                port: PortId::FIRST,
                layout: ChannelLayout::Mono,
                channel: ScriptChannel::Left,
            },
        });
        let sum = ScriptIdentity::new(AMPLIFIER, ScriptStateId::new(1), ProjectSeed::new(2))
            .compile_audio(
                "src a = sampler-1.out\nsrc b = sampler-2.out\nout = a + b",
                SampleRate::new(48_000.0).unwrap(),
                ChannelLayout::Mono,
                &bindings,
            )
            .unwrap();
        builder = builder
            .node(
                ENVELOPE,
                IrNodeKind::Sampler {
                    pitch_tracking: PitchTracking::Fixed,
                    fine_tune: crate::quantities::Cents::ZERO,
                    map: SampleMapRef::new(0),
                    level: Amplitude::UNITY,
                    velocity_sensitivity: NormalizedValue::ZERO,
                    start_offset: NormalizedValue::ZERO,
                    play_mode: PlayMode::OneShot,
                    direction: PlayDirection::Forward,
                },
                ExecutionScope::Voice,
            )
            .script(sum, ExecutionScope::Voice)
            .connect(
                (AMPLIFIER, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            );
    } else {
        builder = builder.connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    let ir = builder.build().unwrap();
    let plan = compile(&ir, &RenderConfig::new(mixed_profile()))
        .into_plan()
        .unwrap();
    let note = plan.resolve_note(SOURCE).unwrap();
    let events = [
        (10, 60, true),
        (160, 61, true),
        (240, 61, false),
        (300, 60, false),
    ]
    .into_iter()
    .map(|(at, key_raw, on)| {
        PlanEvent::new(
            PlanPosition::new(at),
            if on {
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(key_raw),
                    velocity: Velocity::FULL,
                }
            } else {
                CompiledPayload::NoteOff {
                    slot: note,
                    key: key(key_raw),
                }
            },
        )
    })
    .collect::<Vec<_>>();
    let stream = AdmittedCompiledStream::admit(&plan, &events).unwrap();
    let binding = MixedTargetAdmission::admit(plan, stream, note).unwrap();
    MixedJoinedStream::open(
        binding,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap()
    .prepare_initial()
    .unwrap()
}

#[test]
fn direct_sampler_stop_cuts_crossing_notes_and_start_resumes_only_future_edges() {
    for compiled_first in [false, true] {
        for mode in [PlayMode::OneShot, PlayMode::Sustain] {
            let mut reference = None;
            for pattern in PARTITIONS {
                let mut driver = Driver::new(prepared(compiled_first, mode), pattern);
                let live = driver
                    .audio
                    .offer_test_note_on(SampleTime::ZERO, key(48), Velocity::FULL)
                    .unwrap();
                driver
                    .audio
                    .offer_live_note_off(SampleTime::new(560), live)
                    .unwrap();
                let (driver, held) = driver.run(Script::StopStart);
                assert_eq!(held, vec![Some(PlanPosition::new(HELD))]);
                assert!(driver.samples[..64].iter().all(|v| *v == 0.0));
                // The initial schedule already starts the compiled note at
                // plan frame 10, before the later armed adoption at engine 64.
                assert_eq!(&driver.samples[64..74], &[0.25; 10]);
                assert_eq!(&driver.samples[74..256], &[0.5; 182]);
                // No fading compiled tail and no accidental live cut at Stop.
                assert_eq!(&driver.samples[256..406], &[0.25; 150]);
                assert_eq!(&driver.samples[406..486], &[0.5; 80]);
                if let Some(previous) = &reference {
                    assert_eq!(&driver.samples, previous);
                } else {
                    reference = Some(driver.samples);
                }
            }
        }
    }
}

#[test]
fn direct_sampler_seek_while_stopped_keeps_live_playback_and_no_old_compiled_zone_restarts() {
    for compiled_first in [false, true] {
        for pattern in PARTITIONS {
            let mut driver = Driver::new(prepared(compiled_first, PlayMode::OneShot), pattern);
            let live = driver
                .audio
                .offer_test_note_on(SampleTime::ZERO, key(48), Velocity::FULL)
                .unwrap();
            driver
                .audio
                .offer_live_note_off(SampleTime::new(560), live)
                .unwrap();
            let (driver, held) = driver.run(Script::StoppedSeekStart);
            assert_eq!(
                held,
                vec![
                    Some(PlanPosition::new(HELD)),
                    Some(PlanPosition::new(SEEK_TO))
                ]
            );
            assert_eq!(&driver.samples[256..], &[0.25; FRAMES - 256]);
        }
    }
}

#[test]
fn compiled_stop_cuts_an_ordinary_singleton_oneshot_companion_in_the_direct_island() {
    for compiled_first in [false, true] {
        for pattern in PARTITIONS {
            let mut driver = Driver::new(
                prepared_with_companion(compiled_first, PlayMode::OneShot, true),
                pattern,
            );
            let live = driver
                .audio
                .offer_test_note_on(SampleTime::ZERO, key(48), Velocity::FULL)
                .unwrap();
            driver
                .audio
                .offer_live_note_off(SampleTime::new(560), live)
                .unwrap();
            let (driver, held) = driver.run(Script::StopStart);
            assert_eq!(held, vec![Some(PlanPosition::new(HELD))]);
            assert_eq!(&driver.samples[74..256], &[1.0; 182]);
            assert_eq!(&driver.samples[256..406], &[0.5; 150]);
            assert_eq!(&driver.samples[406..486], &[1.0; 80]);
        }
    }
}
