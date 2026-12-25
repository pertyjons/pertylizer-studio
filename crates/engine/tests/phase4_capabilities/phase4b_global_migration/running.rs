//! State across running plan swaps.
use super::*;

pub(super) fn build_voice_plus_insert_plan(
    kind: IrNodeKind,
    trim_level: f32,
    extra_downstream: bool,
    prof: HostProfile,
) -> CompiledPlan {
    let mut builder = GraphIr::builder()
        .declaring(PlanDeclarations {
            voices_per_instrument: perty_engine::quantities::VoiceCount::measured(2),
            held_notes: HeldNoteCount::measured(2),
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(2),
                simultaneous_holds: EventCount::NONE,
            }],
            ..PlanDeclarations::default()
        })
        .node(
            SRC,
            IrNodeKind::Saw {
                frequency: Hertz::new(220.0).unwrap(),
                amplitude: Amplitude::new(0.7).unwrap(),
            },
            ExecutionScope::Voice,
        )
        .node(
            ENV,
            IrNodeKind::Envelope {
                attack: Seconds::new(0.001).unwrap(),
                decay: Seconds::new(0.01).unwrap(),
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.02).unwrap(),
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: Default::default(),
            },
            ExecutionScope::Voice,
        )
        .node(AMP, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(INSERT, kind, ExecutionScope::Global)
        .node(
            TRIM,
            IrNodeKind::Trim {
                level: Amplitude::new(trim_level).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(OUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SRC, PortId::FIRST),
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
            (INSERT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (INSERT, PortId::FIRST),
            (TRIM, PortId::FIRST),
            SignalDomain::Audio,
        );
    let final_node = if extra_downstream {
        builder = builder
            .node(
                EXTRA_DOWN,
                IrNodeKind::Trim {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Global,
            )
            .connect(
                (TRIM, PortId::FIRST),
                (EXTRA_DOWN, PortId::FIRST),
                SignalDomain::Audio,
            );
        EXTRA_DOWN
    } else {
        TRIM
    };
    let ir = builder
        .connect(
            (final_node, PortId::FIRST),
            (OUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(
            ExecutionScope::Voice,
            PreparedTuning::equal_temperament().unwrap(),
        )
        .build()
        .expect("voice + insert ir");
    compile(&ir, &RenderConfig::new(prof))
        .into_plan()
        .expect("compile voice + insert plan")
}

pub(super) fn note_events(plan: &CompiledPlan) -> Vec<PlanEvent> {
    let slot = plan.resolve_note(ENV).unwrap();
    let key = MidiNote::new(60).unwrap();
    vec![
        PlanEvent::new(
            PlanPosition::new(0),
            CompiledPayload::NoteOn {
                slot,
                key,
                velocity: Velocity::FULL,
            },
        ),
        PlanEvent::new(
            PlanPosition::new(3584),
            CompiledPayload::NoteOff { slot, key },
        ),
    ]
}

#[test]
fn b2_running_live_plan_swap_preserves_insert_tails_on_trim_edit_and_downstream_addition() {
    let prof = profile(48_000.0);
    let tail_inserts = [
        (
            "Reverb",
            IrNodeKind::Reverb {
                settings: ReverbSettings {
                    room_size: NormalizedValue::new(0.85).unwrap(),
                    pre_delay: Seconds::new(0.004).unwrap(),
                    damping: NormalizedValue::new(0.3).unwrap(),
                    width: NormalizedValue::FULL,
                    mix: NormalizedValue::FULL,
                    decay: NormalizedValue::new(0.85).unwrap(),
                    diffusion: NormalizedValue::new(0.8).unwrap(),
                    low_cut: Hertz::new(80.0).unwrap(),
                },
            },
        ),
        (
            "BbdDelay",
            IrNodeKind::BbdDelay {
                settings: BbdDelaySettings {
                    time: Seconds::new(0.015).unwrap(),
                    feedback: NormalizedValue::new(0.75).unwrap(),
                    tone: NormalizedValue::new(0.7).unwrap(),
                    wow_flutter: NormalizedValue::new(0.1).unwrap(),
                    clock_noise: NormalizedValue::ZERO,
                    mix: NormalizedValue::FULL,
                },
            },
        ),
        (
            "ShimmerReverb",
            IrNodeKind::ShimmerReverb {
                settings: ShimmerReverbSettings {
                    room_size: NormalizedValue::new(0.8).unwrap(),
                    decay: NormalizedValue::new(0.8).unwrap(),
                    damping: NormalizedValue::new(0.3).unwrap(),
                    pre_delay: Seconds::new(0.004).unwrap(),
                    pitch: Semitones::new(12.0).unwrap(),
                    shimmer: NormalizedValue::new(0.5).unwrap(),
                    mix: NormalizedValue::FULL,
                },
            },
        ),
        (
            "Convolver",
            IrNodeKind::Convolver {
                settings: ConvolverSettings {
                    ir_type: ImpulseResponse::Hall,
                    mix: NormalizedValue::FULL,
                    pre_delay: Milliseconds::new(2.0).unwrap(),
                    decay: ConvolverDecay::new(0.25).unwrap(),
                    brightness: NormalizedValue::new(0.7).unwrap(),
                    dynamic: NormalizedValue::ZERO,
                },
            },
        ),
        (
            "PhaseVocoder",
            IrNodeKind::PhaseVocoder {
                settings: PhaseVocoderSettings {
                    fft_size: FftSizeOption::Fft512,
                    mix: NormalizedValue::FULL,
                    freeze: false,
                    pitch_shift: Semitones::new(7.0).unwrap(),
                },
            },
        ),
        (
            "ModalResonator",
            IrNodeKind::ModalResonator {
                settings: ModalResonatorSettings {
                    base_note: MidiNote::new(60).unwrap(),
                    spread: NormalizedValue::new(0.15).unwrap(),
                    modes: NodeVoiceCount::new(6),
                    decay: NormalizedValue::new(0.95).unwrap(),
                    brightness: NormalizedValue::new(0.7).unwrap(),
                    mix: NormalizedValue::FULL,
                },
            },
        ),
    ];

    for (name, kind) in tail_inserts {
        // Case A: Exact continuation (Trim level edit while note & insert tail are active).
        {
            let old = build_voice_plus_insert_plan(kind, 0.8, false, prof);
            let base_events = note_events(&old);
            let mut ref_events = base_events.clone();
            // After rendering 4096 host frames (64 frames initial carry), the next quantum
            // begins at plan position `4096 - 64 = 4032`, while all 6 insert tails are active.
            ref_events.push(PlanEvent::new(
                PlanPosition::new(4032),
                CompiledPayload::SetParameter {
                    slot: old.resolve_parameter(TRIM, parameters::TRIM_LEVEL).unwrap(),
                    value: ParameterValue::new(0.5).unwrap(),
                },
            ));
            ref_events.sort_by_key(|e| e.position());
            let (mut ref_ctrl, mut ref_audio) = SessionControl::prepare(
                old.clone().into(),
                AdmittedCompiledStream::admit(&old, &ref_events).unwrap(),
                prof,
                limits(),
            )
            .unwrap();
            ref_audio
                .enqueue(ref_ctrl.prepare_play(SampleTime::ZERO).unwrap())
                .unwrap();
            let reference = render_stereo_zero_alloc(&mut ref_audio, 6144);
            collect(&mut ref_ctrl, &mut ref_audio);

            let (mut ctrl, mut audio) = SessionControl::prepare(
                old.clone().into(),
                AdmittedCompiledStream::admit(&old, &base_events).unwrap(),
                prof,
                limits(),
            )
            .unwrap();
            let mut play = ctrl.prepare_play(SampleTime::ZERO).unwrap();
            play.prepare_continuation_witness(witness_limits()).unwrap();
            audio.enqueue(play).unwrap();
            let mut live = render_stereo_zero_alloc(&mut audio, 4096);
            collect(&mut ctrl, &mut audio);

            let next = build_voice_plus_insert_plan(kind, 0.5, false, prof);
            let next_stream = AdmittedCompiledStream::admit(&next, &note_events(&next)).unwrap();
            let candidate = ctrl
                .prepare_running_replacement(
                    next.into(),
                    next_stream,
                    RunningReplacementRequest {
                        profile: prof,
                        transfer: limits(),
                        song_end: None,
                        maximum_timeline_events: EventCount::limit(4_096).unwrap(),
                        mode: RunningEditMode::ContinueOrReset(witness_limits()),
                    },
                    |_| Some(audio.clock()),
                )
                .unwrap();
            assert_eq!(
                candidate.kind(),
                PlanReplacementKind::RunningCompatible,
                "{name}: live Trim edit must use RunningCompatible"
            );
            let mut active = audio.begin_running_replacement(candidate).unwrap();
            let mut swap_block = [0.0_f32; 128];
            let stats = allocation_counter::measure(|| {
                audio
                    .render_running_replacement(
                        &mut active,
                        AudioBlockMut::new(&mut swap_block, 64, ChannelLayout::Stereo).unwrap(),
                    )
                    .unwrap();
            });
            assert_eq!(stats.count_total, 0);
            assert!(matches!(
                active.outcome(),
                Some(PlanReplacementOutcome::Installed(_))
            ));
            let receipt = ctrl.collect_replacement(active).unwrap();
            assert!(matches!(
                receipt.outcome,
                PlanReplacementOutcome::Installed(_)
            ));
            live.extend(swap_block.into_iter().map(f32::to_bits));
            live.extend(render_stereo_zero_alloc(&mut audio, 2048 - 64));
            assert!(
                live[4096 * 2..4224 * 2]
                    .iter()
                    .any(|bits| bits & 0x7fff_ffff != 0),
                "{name}: immediate post-swap tail must be non-silent"
            );
            assert_eq!(
                live, reference,
                "{name}: live Trim continuation must match single-plan reference bit-exact"
            );
        }

        // Case B: Structural continuation (adding a downstream unity Trim node mid-ringout).
        {
            let old = build_voice_plus_insert_plan(kind, 0.8, false, prof);
            let base_events = note_events(&old);
            let (mut ref_ctrl, mut ref_audio) = SessionControl::prepare(
                old.clone().into(),
                AdmittedCompiledStream::admit(&old, &base_events).unwrap(),
                prof,
                limits(),
            )
            .unwrap();
            ref_audio
                .enqueue(ref_ctrl.prepare_play(SampleTime::ZERO).unwrap())
                .unwrap();
            let reference = render_stereo_zero_alloc(&mut ref_audio, 6144);
            collect(&mut ref_ctrl, &mut ref_audio);

            let (mut ctrl, mut audio) = SessionControl::prepare(
                old.clone().into(),
                AdmittedCompiledStream::admit(&old, &base_events).unwrap(),
                prof,
                limits(),
            )
            .unwrap();
            let mut play = ctrl.prepare_play(SampleTime::ZERO).unwrap();
            play.prepare_continuation_witness(witness_limits()).unwrap();
            audio.enqueue(play).unwrap();
            let mut live = render_stereo_zero_alloc(&mut audio, 4096);
            collect(&mut ctrl, &mut audio);

            let next = build_voice_plus_insert_plan(kind, 0.8, true, prof);
            let next_stream = AdmittedCompiledStream::admit(&next, &note_events(&next)).unwrap();
            let candidate = ctrl
                .prepare_running_replacement(
                    next.into(),
                    next_stream,
                    RunningReplacementRequest {
                        profile: prof,
                        transfer: limits(),
                        song_end: None,
                        maximum_timeline_events: EventCount::limit(4_096).unwrap(),
                        mode: RunningEditMode::ContinueOrReset(witness_limits()),
                    },
                    |_| Some(audio.clock()),
                )
                .unwrap();
            assert_eq!(
                candidate.kind(),
                PlanReplacementKind::RunningCompatible,
                "{name}: adding a downstream node must use structural RunningCompatible"
            );
            let mut active = audio.begin_running_replacement(candidate).unwrap();
            let mut swap_block = [0.0_f32; 128];
            let stats = allocation_counter::measure(|| {
                audio
                    .render_running_replacement(
                        &mut active,
                        AudioBlockMut::new(&mut swap_block, 64, ChannelLayout::Stereo).unwrap(),
                    )
                    .unwrap();
            });
            assert_eq!(stats.count_total, 0);
            assert!(matches!(
                active.outcome(),
                Some(PlanReplacementOutcome::Installed(_))
            ));
            let receipt = ctrl.collect_replacement(active).unwrap();
            assert!(matches!(
                receipt.outcome,
                PlanReplacementOutcome::Installed(_)
            ));
            live.extend(swap_block.into_iter().map(f32::to_bits));
            live.extend(render_stereo_zero_alloc(&mut audio, 2048 - 64));
            assert!(
                live[4096 * 2..4224 * 2]
                    .iter()
                    .any(|bits| bits & 0x7fff_ffff != 0),
                "{name}: immediate post-swap structural tail must be non-silent"
            );
            assert_eq!(
                live, reference,
                "{name}: live downstream-addition structural continuation must match reference bit-exact"
            );
        }
    }
}

#[test]
fn b2_runtime_parameter_overrides_survive_slot_relocation_for_stage_9_11_inserts() {
    let prof = profile(48_000.0);
    let cases = [
        (
            "SpectralBlur freeze",
            IrNodeKind::SpectralBlur {
                settings: SpectralBlurSettings {
                    fft_size: FftSizeOption::Fft512,
                    mix: NormalizedValue::FULL,
                    freeze: false,
                    blur_time: NormalizedValue::new(0.8).unwrap(),
                    blur_freq: NormalizedValue::new(0.2).unwrap(),
                },
            },
            parameters::SPECTRAL_BLUR_FREEZE,
            1.0_f32,
        ),
        (
            "GranularFx freeze",
            IrNodeKind::GranularFx {
                settings: GranularFxSettings {
                    buffer: Seconds::new(0.5).unwrap(),
                    grain_size: Milliseconds::new(15.0).unwrap(),
                    density: NormalizedValue::new(0.7).unwrap(),
                    position: NormalizedValue::new(0.25).unwrap(),
                    pos_spread: NormalizedValue::ZERO,
                    pitch_spread: NormalizedValue::ZERO,
                    pan_spread: NormalizedValue::ZERO,
                    freeze: false,
                    mix: NormalizedValue::FULL,
                },
            },
            parameters::GRANULAR_FX_FREEZE,
            1.0_f32,
        ),
        (
            "HardClipDistortion drive",
            IrNodeKind::HardClipDistortion {
                drive: NormalizedValue::new(0.2).unwrap(),
                tone: NormalizedValue::new(0.5).unwrap(),
                mix: NormalizedValue::FULL,
            },
            parameters::DISTORTION_DRIVE,
            0.9_f32,
        ),
    ];

    for (label, kind, param, override_val) in cases {
        let old = build_voice_plus_insert_plan(kind, 0.8, false, prof);
        let old_param = old.resolve_parameter(INSERT, param).unwrap();
        let mut old_events = note_events(&old);
        old_events.push(PlanEvent::new(
            PlanPosition::new(512),
            CompiledPayload::SetParameter {
                slot: old_param,
                value: ParameterValue::new(override_val).unwrap(),
            },
        ));
        old_events.sort_by_key(|e| e.position());

        // Reference: uninterrupted run where freeze/drive activates at frame 512 and stays active.
        let (mut ref_ctrl, mut ref_audio) = SessionControl::prepare(
            old.clone().into(),
            AdmittedCompiledStream::admit(&old, &old_events).unwrap(),
            prof,
            limits(),
        )
        .unwrap();
        ref_audio
            .enqueue(ref_ctrl.prepare_play(SampleTime::ZERO).unwrap())
            .unwrap();
        let reference = render_stereo_zero_alloc(&mut ref_audio, 2560);
        collect(&mut ref_ctrl, &mut ref_audio);

        // Live structural continuation: freeze/drive activates at frame 512, then at frame 1280
        // an extra downstream Trim relocates BOTH schedule slots and parameter slots; the
        // active parameter slot value and frozen DSP buffer must survive bit-exact!
        let (mut ctrl, mut audio) = SessionControl::prepare(
            old.clone().into(),
            AdmittedCompiledStream::admit(&old, &old_events).unwrap(),
            prof,
            limits(),
        )
        .unwrap();
        let mut play = ctrl.prepare_play(SampleTime::ZERO).unwrap();
        play.prepare_continuation_witness(witness_limits()).unwrap();
        audio.enqueue(play).unwrap();
        let mut live = render_stereo_zero_alloc(&mut audio, 1280);
        collect(&mut ctrl, &mut audio);

        // Insert a neutral global Trim BEFORE `INSERT` (between the voice sum and `INSERT`)
        // so BOTH schedule slots and `INSERT`'s parameter row relocate to higher indices!
        let new_ir = GraphIr::builder()
            .declaring(PlanDeclarations {
                voices_per_instrument: perty_engine::quantities::VoiceCount::measured(2),
                held_notes: HeldNoteCount::measured(2),
                note_producers: vec![NoteProducerDeclaration {
                    compiled: true,
                    simultaneous_notes: HeldNoteCount::measured(2),
                    simultaneous_holds: EventCount::NONE,
                }],
                ..PlanDeclarations::default()
            })
            .node(
                SRC,
                IrNodeKind::Saw {
                    frequency: Hertz::new(220.0).unwrap(),
                    amplitude: Amplitude::new(0.7).unwrap(),
                },
                ExecutionScope::Voice,
            )
            .node(
                ENV,
                IrNodeKind::Envelope {
                    attack: Seconds::new(0.001).unwrap(),
                    decay: Seconds::new(0.01).unwrap(),
                    sustain: NormalizedValue::FULL,
                    release: Seconds::new(0.02).unwrap(),
                    velocity_sensitivity: NormalizedValue::ZERO,
                    shaping: Default::default(),
                },
                ExecutionScope::Voice,
            )
            .node(AMP, IrNodeKind::Amplifier, ExecutionScope::Voice)
            .node(
                EXTRA_UP,
                IrNodeKind::Trim {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Global,
            )
            .node(INSERT, kind, ExecutionScope::Global)
            .node(
                TRIM,
                IrNodeKind::Trim {
                    level: Amplitude::new(0.8).unwrap(),
                },
                ExecutionScope::Global,
            )
            .node(OUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (SRC, PortId::FIRST),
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
                (EXTRA_UP, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (EXTRA_UP, PortId::FIRST),
                (INSERT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (INSERT, PortId::FIRST),
                (TRIM, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (TRIM, PortId::FIRST),
                (OUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .tuning(
                ExecutionScope::Voice,
                PreparedTuning::equal_temperament().unwrap(),
            )
            .build()
            .unwrap();
        let new = compile(&new_ir, &RenderConfig::new(prof))
            .into_plan()
            .unwrap();
        let new_param = new.resolve_parameter(INSERT, param).unwrap();
        assert_ne!(
            old_param.index(),
            new_param.index(),
            "{label}: test must relocate the insert's parameter slot to a different index"
        );
        let mut new_events = note_events(&new);
        new_events.push(PlanEvent::new(
            PlanPosition::new(512),
            CompiledPayload::SetParameter {
                slot: new_param,
                value: ParameterValue::new(override_val).unwrap(),
            },
        ));
        new_events.sort_by_key(|e| e.position());
        let new_stream = AdmittedCompiledStream::admit(&new, &new_events).unwrap();
        let candidate = ctrl
            .prepare_running_replacement(
                new.into(),
                new_stream,
                RunningReplacementRequest {
                    profile: prof,
                    transfer: limits(),
                    song_end: None,
                    maximum_timeline_events: EventCount::limit(4_096).unwrap(),
                    mode: RunningEditMode::ContinueOrReset(witness_limits()),
                },
                |_| Some(audio.clock()),
            )
            .unwrap();
        assert_eq!(
            candidate.kind(),
            PlanReplacementKind::RunningCompatible,
            "{label}: live structural swap must use RunningCompatible"
        );
        let mut active = audio.begin_running_replacement(candidate).unwrap();
        let mut swap_block = [0.0_f32; 128];
        let stats = allocation_counter::measure(|| {
            audio
                .render_running_replacement(
                    &mut active,
                    AudioBlockMut::new(&mut swap_block, 64, ChannelLayout::Stereo).unwrap(),
                )
                .unwrap();
        });
        assert_eq!(stats.count_total, 0);
        assert!(matches!(
            active.outcome(),
            Some(PlanReplacementOutcome::Installed(_))
        ));
        let receipt = ctrl.collect_replacement(active).unwrap();
        assert!(matches!(
            receipt.outcome,
            PlanReplacementOutcome::Installed(_)
        ));
        live.extend(swap_block.into_iter().map(f32::to_bits));
        live.extend(render_stereo_zero_alloc(&mut audio, 1280 - 64));
        assert!(
            live[1280 * 2..].iter().any(|bits| bits & 0x7fff_ffff != 0),
            "{label}: post-swap output must be non-silent"
        );
        assert_eq!(
            live, reference,
            "{label}: runtime parameter state and DSP buffer must survive live swap bit-exact"
        );
        // Anti-vacuity control: without the SetParameter override, post-swap audio must differ.
        let (mut base_ctrl, mut base_audio) = SessionControl::prepare(
            old.clone().into(),
            AdmittedCompiledStream::admit(&old, &note_events(&old)).unwrap(),
            prof,
            limits(),
        )
        .unwrap();
        base_audio
            .enqueue(base_ctrl.prepare_play(SampleTime::ZERO).unwrap())
            .unwrap();
        let unoverridden = render_stereo_zero_alloc(&mut base_audio, 2560);
        collect(&mut base_ctrl, &mut base_audio);
        assert_ne!(
            &live[1280 * 2..],
            &unoverridden[1280 * 2..],
            "{label}: post-swap output must prove the runtime parameter override stayed active"
        );
    }
}
