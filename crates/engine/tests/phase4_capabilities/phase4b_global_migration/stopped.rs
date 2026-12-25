//! State across stopped plan swaps.
use super::*;

fn run_stopped_swap(
    kind: IrNodeKind,
    mode: StoppedSwapMode,
    warmup_frames: usize,
    tail_frames: usize,
    prof: HostProfile,
) -> Vec<u32> {
    const FRESH_INSERT: NodeId = NodeId::new(21);
    let old = build_insert_plan(kind, false, INSERT, prof);
    let stream = AdmittedCompiledStream::admit(&old, &[]).unwrap();
    let (mut control, mut audio) =
        SessionControl::prepare(old.into(), stream, prof, limits()).unwrap();
    audio
        .enqueue(control.prepare_play(SampleTime::ZERO).unwrap())
        .unwrap();
    render_stereo_zero_alloc(&mut audio, warmup_frames);
    collect(&mut control, &mut audio);
    audio
        .enqueue(control.prepare_stop(audio.clock()).unwrap())
        .unwrap();
    render_stereo_zero_alloc(&mut audio, 64);
    collect(&mut control, &mut audio);

    match mode {
        StoppedSwapMode::Uninterrupted => {
            render_stereo_zero_alloc(&mut audio, 128);
        }
        StoppedSwapMode::CompatibleMigrated | StoppedSwapMode::IsolateFreshInsert => {
            let fresh_insert = matches!(mode, StoppedSwapMode::IsolateFreshInsert);
            let new = build_insert_plan(
                kind,
                true,
                if fresh_insert { FRESH_INSERT } else { INSERT },
                prof,
            );
            let stream = AdmittedCompiledStream::admit(&new, &[]).unwrap();
            let candidate = control
                .prepare_compatible_replacement(new.into(), stream, prof, limits())
                .unwrap();
            if fresh_insert {
                assert_eq!(
                    candidate.compatible_records(),
                    RecordCount::measured(1),
                    "isolated negative control must migrate only the source"
                );
            } else {
                assert!(
                    candidate.compatible_records().get() >= 2,
                    "both source and Stage 9–11 insert must migrate (got {:?})",
                    candidate.compatible_records()
                );
            }
            render_stereo_zero_alloc(&mut audio, 128);
            let mut returned = None;
            let stats = allocation_counter::measure(|| {
                returned = Some(audio.install_replacement(candidate).unwrap());
            });
            assert_eq!(
                stats.count_total, 0,
                "install_replacement must not allocate"
            );
            let returned = returned.unwrap();
            assert!(matches!(
                returned.outcome(),
                Some(PlanReplacementOutcome::Installed(_))
            ));
            let receipt = control.collect_replacement(returned).unwrap();
            assert!(matches!(
                receipt.outcome,
                PlanReplacementOutcome::Installed(_)
            ));
        }
    }

    audio
        .enqueue(control.prepare_play(audio.clock()).unwrap())
        .unwrap();
    let out = render_stereo_zero_alloc(&mut audio, tail_frames);
    collect(&mut control, &mut audio);
    out
}

#[test]
fn b2_all_stage_9_11_global_inserts_preserve_state_bit_exact_across_slot_relocation() {
    let prof = profile(48_000.0);
    let inserts = stage_9_11_inserts();
    assert_eq!(inserts.len(), 28, "must cover all 28 Stage 9–11 inserts");

    for (name, kind, stateful) in inserts {
        let warmup = 6144;
        let tail = 2048;
        let reference = run_stopped_swap(kind, StoppedSwapMode::Uninterrupted, warmup, tail, prof);
        assert!(
            reference.iter().any(|bits| bits & 0x7fff_ffff != 0),
            "{name}: reference output must be non-silent"
        );
        let migrated = run_stopped_swap(
            kind,
            StoppedSwapMode::CompatibleMigrated,
            warmup,
            tail,
            prof,
        );
        assert_eq!(
            migrated, reference,
            "{name}: compatible replacement must preserve full DSP state bit-exact across slot relocation"
        );
        if stateful {
            let fresh_insert_only = run_stopped_swap(
                kind,
                StoppedSwapMode::IsolateFreshInsert,
                warmup,
                tail,
                prof,
            );
            assert_ne!(
                fresh_insert_only, reference,
                "{name}: isolating a fresh insert while keeping source state must diverge from reference"
            );
        }
    }
}

#[test]
fn b2_geometry_and_sample_rate_changes_fail_closed_cleanly() {
    let prof48 = profile(48_000.0);
    let prof96 = profile(96_000.0);

    // 1. Sample rate change (48 kHz -> 96 kHz) refuses BOTH stopped compatible replacement
    //    and live running replacement with a Geometry error.
    let conv_a = IrNodeKind::Convolver {
        settings: ConvolverSettings {
            ir_type: ImpulseResponse::Room,
            mix: NormalizedValue::FULL,
            pre_delay: Milliseconds::new(2.0).unwrap(),
            decay: ConvolverDecay::new(0.2).unwrap(),
            brightness: NormalizedValue::new(0.7).unwrap(),
            dynamic: NormalizedValue::ZERO,
        },
    };
    let old48 = build_insert_plan(conv_a, false, INSERT, prof48);
    let (mut ctrl, mut audio) = SessionControl::prepare(
        old48.clone().into(),
        AdmittedCompiledStream::admit(&old48, &[]).unwrap(),
        prof48,
        limits(),
    )
    .unwrap();
    let new96 = build_insert_plan(conv_a, false, INSERT, prof96);
    let stream96 = AdmittedCompiledStream::admit(&new96, &[]).unwrap();
    let err = ctrl
        .prepare_compatible_replacement(new96.into(), stream96, prof96, limits())
        .expect_err("sample rate change must refuse stopped compatible replacement");
    assert!(
        matches!(
            err,
            PlanReplacementError::Geometry
                | PlanReplacementError::Migration(
                    perty_engine::render::GlobalMigrationError::Geometry
                )
        ),
        "expected Geometry refusal on stopped sample rate change, got {err:?}"
    );
    // Clean session stays usable after refusal.
    render_stereo_zero_alloc(&mut audio, 64);

    // Live running replacement also rejects mismatched sample-rate geometry explicitly.
    let old48_live = build_voice_plus_insert_plan(conv_a, 0.8, false, prof48);
    let (mut live_ctrl, mut live_audio) = SessionControl::prepare(
        old48_live.clone().into(),
        AdmittedCompiledStream::admit(&old48_live, &note_events(&old48_live)).unwrap(),
        prof48,
        limits(),
    )
    .unwrap();
    let mut live_play = live_ctrl.prepare_play(SampleTime::ZERO).unwrap();
    live_play
        .prepare_continuation_witness(witness_limits())
        .unwrap();
    live_audio.enqueue(live_play).unwrap();
    render_stereo_zero_alloc(&mut live_audio, 256);
    collect(&mut live_ctrl, &mut live_audio);
    let new96_live = build_voice_plus_insert_plan(conv_a, 0.8, false, prof96);
    let new96_stream =
        AdmittedCompiledStream::admit(&new96_live, &note_events(&new96_live)).unwrap();
    let live_err = live_ctrl
        .prepare_running_replacement(
            new96_live.into(),
            new96_stream,
            RunningReplacementRequest {
                profile: prof96,
                transfer: limits(),
                song_end: None,
                maximum_timeline_events: EventCount::limit(4_096).unwrap(),
                mode: RunningEditMode::ContinueOrReset(witness_limits()),
            },
            |_| Some(live_audio.clock()),
        )
        .expect_err("sample rate change must refuse live running replacement with Geometry");
    assert!(
        matches!(live_err, PlanReplacementError::Geometry),
        "expected Geometry refusal on live sample rate change, got {live_err:?}"
    );

    // 2. Buffer-geometry / layout / tuning changes on inserts leave the changed insert
    //    fresh (never migrating stale IR/FFT/delay/coefficient history) while still
    //    migrating unchanged sibling nodes, and force RunningReset during live swaps.
    let geometry_changes: Vec<(&str, IrNodeKind, IrNodeKind)> = vec![
        (
            "Convolver decay/layout change",
            conv_a,
            IrNodeKind::Convolver {
                settings: ConvolverSettings {
                    ir_type: ImpulseResponse::Hall,
                    mix: NormalizedValue::FULL,
                    pre_delay: Milliseconds::new(10.0).unwrap(),
                    decay: ConvolverDecay::new(0.6).unwrap(),
                    brightness: NormalizedValue::new(0.7).unwrap(),
                    dynamic: NormalizedValue::FULL,
                },
            },
        ),
        (
            "PhaseVocoder fft_size change",
            IrNodeKind::PhaseVocoder {
                settings: PhaseVocoderSettings {
                    fft_size: FftSizeOption::Fft512,
                    mix: NormalizedValue::FULL,
                    freeze: false,
                    pitch_shift: Semitones::new(5.0).unwrap(),
                },
            },
            IrNodeKind::PhaseVocoder {
                settings: PhaseVocoderSettings {
                    fft_size: FftSizeOption::Fft1024,
                    mix: NormalizedValue::FULL,
                    freeze: false,
                    pitch_shift: Semitones::new(5.0).unwrap(),
                },
            },
        ),
        (
            "Limiter lookahead change",
            IrNodeKind::Limiter {
                settings: LimiterSettings {
                    ceiling: Decibels::new(-6.0).unwrap(),
                    look_ahead: Milliseconds::new(2.0).unwrap(),
                    release: Milliseconds::new(40.0).unwrap(),
                    mix: NormalizedValue::FULL,
                },
            },
            IrNodeKind::Limiter {
                settings: LimiterSettings {
                    ceiling: Decibels::new(-6.0).unwrap(),
                    look_ahead: Milliseconds::new(8.0).unwrap(),
                    release: Milliseconds::new(40.0).unwrap(),
                    mix: NormalizedValue::FULL,
                },
            },
        ),
    ];

    for (label, before, after) in geometry_changes {
        // Stopped compatible replacement migrates ONLY the unchanged source (1 record),
        // leaving the changed-geometry insert fresh.
        let old = build_insert_plan(before, false, INSERT, prof48);
        let (mut ctrl, mut audio) = SessionControl::prepare(
            old.clone().into(),
            AdmittedCompiledStream::admit(&old, &[]).unwrap(),
            prof48,
            limits(),
        )
        .unwrap();
        render_stereo_zero_alloc(&mut audio, 64);
        let new = build_insert_plan(after, true, INSERT, prof48);
        let stream = AdmittedCompiledStream::admit(&new, &[]).unwrap();
        let packet = ctrl
            .prepare_compatible_replacement(new.into(), stream, prof48, limits())
            .unwrap();
        assert_eq!(
            packet.compatible_records(),
            RecordCount::measured(1),
            "{label}: changed-geometry insert must stay fresh while unchanged source migrates"
        );
        let returned = audio.install_replacement(packet).unwrap();
        let receipt = ctrl.collect_replacement(returned).unwrap();
        assert!(matches!(
            receipt.outcome,
            PlanReplacementOutcome::Installed(_)
        ));

        // Running replacement must fail closed to RunningReset (never RunningContinuation).
        let old_live = build_voice_plus_insert_plan(before, 0.8, false, prof48);
        let (mut lctrl, mut laudio) = SessionControl::prepare(
            old_live.clone().into(),
            AdmittedCompiledStream::admit(&old_live, &note_events(&old_live)).unwrap(),
            prof48,
            limits(),
        )
        .unwrap();
        let mut play = lctrl.prepare_play(SampleTime::ZERO).unwrap();
        play.prepare_continuation_witness(witness_limits()).unwrap();
        laudio.enqueue(play).unwrap();
        render_stereo_zero_alloc(&mut laudio, 256);
        collect(&mut lctrl, &mut laudio);
        let new_live = build_voice_plus_insert_plan(after, 0.8, false, prof48);
        let new_stream = AdmittedCompiledStream::admit(&new_live, &note_events(&new_live)).unwrap();
        let candidate = lctrl
            .prepare_running_replacement(
                new_live.into(),
                new_stream,
                RunningReplacementRequest {
                    profile: prof48,
                    transfer: limits(),
                    song_end: None,
                    maximum_timeline_events: EventCount::limit(4_096).unwrap(),
                    mode: RunningEditMode::ContinueOrReset(witness_limits()),
                },
                |_| Some(laudio.clock()),
            )
            .unwrap();
        assert_eq!(
            candidate.kind(),
            PlanReplacementKind::RunningReset,
            "{label}: changed insert geometry during live swap must fail closed to RunningReset"
        );
        let receipt = lctrl.cancel_replacement(candidate).unwrap();
        assert!(matches!(receipt.outcome, PlanReplacementOutcome::Cancelled));
    }

    // 3. ModalResonator scope PreparedTuning change changes its PreparedNode (`root` /
    //    `custom_tuned`), so stopped compatible replacement leaves it fresh (zero stale
    //    biquad/SVF coefficients) while migrating the unchanged source.
    let modal = IrNodeKind::ModalResonator {
        settings: ModalResonatorSettings {
            base_note: MidiNote::new(60).unwrap(),
            spread: NormalizedValue::ZERO,
            modes: NodeVoiceCount::new(4),
            decay: NormalizedValue::new(0.95).unwrap(),
            brightness: NormalizedValue::new(0.5).unwrap(),
            mix: NormalizedValue::FULL,
        },
    };
    let old_modal = build_insert_plan(modal, false, INSERT, prof48);
    let mut custom_freqs = [Hertz::A4; 128];
    custom_freqs[60] = Hertz::new(500.0).unwrap();
    let custom_tuning = PreparedTuning::from_frequencies(custom_freqs).unwrap();
    let new_modal_ir = GraphIr::builder()
        .node(
            SRC,
            IrNodeKind::Saw {
                frequency: Hertz::new(223.0).unwrap(),
                amplitude: Amplitude::new(0.65).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(INSERT, modal, ExecutionScope::Global)
        .node(OUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SRC, PortId::FIRST),
            (INSERT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (INSERT, PortId::FIRST),
            (OUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(ExecutionScope::Global, custom_tuning)
        .build()
        .unwrap();
    let new_modal = compile(&new_modal_ir, &RenderConfig::new(prof48))
        .into_plan()
        .unwrap();
    let (mut mctrl, mut maudio) = SessionControl::prepare(
        old_modal.clone().into(),
        AdmittedCompiledStream::admit(&old_modal, &[]).unwrap(),
        prof48,
        limits(),
    )
    .unwrap();
    render_stereo_zero_alloc(&mut maudio, 64);
    let mpacket = mctrl
        .prepare_compatible_replacement(
            new_modal.clone().into(),
            AdmittedCompiledStream::admit(&new_modal, &[]).unwrap(),
            prof48,
            limits(),
        )
        .unwrap();
    assert_eq!(
        mpacket.compatible_records(),
        RecordCount::measured(1),
        "ModalResonator tuning change must not migrate stale coefficients"
    );
    let returned = maudio.install_replacement(mpacket).unwrap();
    let receipt = mctrl.collect_replacement(returned).unwrap();
    assert!(matches!(
        receipt.outcome,
        PlanReplacementOutcome::Installed(_)
    ));
}
