//! Glide, vibrato and legato.
use super::*;

#[test]
fn pattern_loop_executes_glide_vibrato_and_surfaces_invalid_transposed_glide_pitch() {
    let rate = DeviceSampleRate::new(48_000).unwrap();

    let render_single = |glide: Option<NoteGlide>, vibrato: Option<Vibrato>, chunk: usize| {
        let (mut service, pattern_id, instrument_id) = open_subtractive_service(120.0, 480);
        let rev = service.read().snapshot().revision().expected();
        assert_eq!(
            service
                .execute(
                    rev,
                    AtomicEdit::single(ProjectOperation::AddNote {
                        pattern: PatternTarget::Existing(pattern_id),
                        draft: NoteDraft {
                            start: ClipTick::new(0),
                            duration: Some(TickSpan::new(360)),
                            pitch: MidiNote::new(69).unwrap(),
                            velocity: vel(0.85),
                            legato: false,
                            glide,
                            expression: vibrato.map(|v| NoteExpression {
                                vibrato: Some(v),
                                accent: None,
                                gate: None,
                                ghost: false,
                                probability: None,
                            }),
                            ornament: None,
                            note_graph: None,
                        },
                    }),
                )
                .unwrap()
                .operation()
                .effect(),
            OperationEffect::Complete
        );
        let snap = service.read().snapshot().clone();
        let mut player =
            PatternLoopPlayback::prepare_pattern(&snap, pattern_id, instrument_id, rate).unwrap();
        assert!(
            player.diagnostics().is_empty(),
            "{:?}",
            player.diagnostics()
        );
        let mut pcm = vec![0.0f32; 8_192 * 2];
        for block in pcm.chunks_mut(chunk * 2) {
            let p = player.render(block).unwrap();
            assert!(p.event_diagnostics.is_empty(), "{:?}", p.event_diagnostics);
        }
        player.interrupt().unwrap();
        pcm
    };

    let dry = render_single(None, None, 256);
    let glide_rel = Some(NoteGlide {
        from: GlideFrom::Semitones(PitchOffset::try_from(Semitones::new(-12.0).unwrap()).unwrap()),
        time: NoteTime::try_from(perty_core::Milliseconds::new(80.0).unwrap()).unwrap(),
        interpolation: GlideInterpolation::Continuous,
    });
    let glide_pitch = Some(NoteGlide {
        from: GlideFrom::Pitch(MidiNote::new(57).unwrap()),
        time: NoteTime::try_from(perty_core::Milliseconds::new(80.0).unwrap()).unwrap(),
        interpolation: GlideInterpolation::Continuous,
    });
    let vibrato = Some(Vibrato {
        depth: PitchOffset::try_from(Semitones::new(1.5).unwrap()).unwrap(),
        rate: ModulationRate::try_from(perty_core::Hertz::new(7.5).unwrap()).unwrap(),
        delay: NoteTime::try_from(perty_core::Milliseconds::new(0.0).unwrap()).unwrap(),
        shape: VibratoShape::Sine,
    });

    let pcm_glide_rel_256 = render_single(glide_rel.clone(), None, 256);
    let pcm_glide_rel_73 = render_single(glide_rel, None, 73);
    let pcm_glide_pitch = render_single(glide_pitch, None, 256);
    let pcm_vibrato_256 = render_single(None, vibrato.clone(), 256);
    let pcm_vibrato_73 = render_single(None, vibrato, 73);

    assert!(peak_abs(&dry) > 0.01);
    assert_eq!(pcm_glide_rel_256, pcm_glide_rel_73);
    assert_eq!(pcm_vibrato_256, pcm_vibrato_73);
    assert_ne!(dry, pcm_glide_rel_256, "glide must audibly change pitch");
    assert_ne!(dry, pcm_vibrato_256, "vibrato must audibly modulate pitch");
    let max_diff = pcm_glide_rel_256
        .iter()
        .zip(&pcm_glide_pitch)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_diff < 1e-5,
        "GlideFrom::Pitch(57) and GlideFrom::Semitones(-12) to pitch 69 must match, diff={max_diff}"
    );

    // An authored GlideFrom::Pitch that transposes out of MIDI 0..=127 under instrument
    // transpose must surface InvalidArticulation rather than silently dropping glide!
    let source = include_bytes!("../../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut std::io::Cursor::new(source), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("native project");
    };
    let mut candidate = document.into_candidate();
    candidate.transport.default_tempo = TempoBpm::try_from(120.0).unwrap();
    candidate.instruments[0].performance.transpose =
        Transpose::try_from(Semitones::new(-24.0).unwrap()).unwrap();
    let pattern_id = candidate.patterns[0].id;
    let instrument_id = candidate.instruments[0].id;
    candidate.patterns[0].length = ClipLength::try_from(480).unwrap();
    candidate.patterns[0].notes.clear();
    candidate.patterns[0].note_order.clear();
    candidate.editor.note_lanes.clear();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    let mut service: ApplicationService<()> = ApplicationService::new(
        ApplicationCore::new(
            owner,
            ApplicationLimits {
                operations: OperationCount::new(64),
                document_bytes: DocumentByteCount::new(10_000_000),
                history_units: HistoryUnitCount::new(64),
                history_bytes: HistoryByteCount::new(1 << 28),
                restoration_bytes: HistoryByteCount::new(1 << 28),
                retained_asset_bytes: RetainedAssetByteCount::new(10_000_000),
                preparation_bytes: PreparationByteCount::new(10_000_000),
                copy_entities: CopyEntityCount::new(4096),
                copy_choices: CopyChoiceCount::new(4096),
            },
        )
        .unwrap(),
    );
    let rev = service.read().snapshot().revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::single(ProjectOperation::AddNote {
                    pattern: PatternTarget::Existing(pattern_id),
                    draft: NoteDraft {
                        start: ClipTick::new(0),
                        duration: Some(TickSpan::new(240)),
                        pitch: MidiNote::new(60).unwrap(),
                        velocity: vel(0.85),
                        legato: false,
                        glide: Some(NoteGlide {
                            from: GlideFrom::Pitch(MidiNote::new(12).unwrap()),
                            time: NoteTime::try_from(perty_core::Milliseconds::new(50.0).unwrap(),)
                                .unwrap(),
                            interpolation: GlideInterpolation::Continuous,
                        }),
                        expression: None,
                        ornament: Some(Ornament {
                            count: OrnamentHitCount::new(3),
                            spacing: TickSpan::new(20),
                            spacing_curve: OrnamentSpacing::Even,
                            dynamics: OrnamentDynamics::Flat,
                            placement: OrnamentPlacement::OnBeat,
                            pitch_offset: PitchOffset::try_from(Semitones::new(0.0).unwrap())
                                .unwrap(),
                            grace_gate: UnitValue::try_from(0.5).unwrap(),
                        }),
                        note_graph: None,
                    },
                }),
            )
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );
    let snap = service.read().snapshot().clone();
    let note_id = snap.document().data().patterns[0].notes[0].id;
    let player =
        PatternLoopPlayback::prepare_pattern(&snap, pattern_id, instrument_id, rate).unwrap();
    // Deduplicated to one typed InvalidArticulation diagnostic even though the ornament
    // expanded the note into 3 hits, and the unplayable intervals are omitted.
    let invalid: Vec<_> = player
        .diagnostics()
        .iter()
        .filter(|d| {
            matches!(
                d,
                PatternPlaybackDiagnostic::InvalidArticulation {
                    note: Some(n),
                    reason: ArticulationRejectionReason::GlideSourcePitchOutOfRange,
                } if *n == note_id
            )
        })
        .collect();
    assert_eq!(
        invalid.len(),
        1,
        "expected exactly one deduplicated InvalidArticulation diagnostic, got {:?}",
        player.diagnostics()
    );
    player.interrupt().unwrap();
}

#[test]
fn pattern_loop_executes_abutting_and_overlapping_legato_without_stealing_live_monitor() {
    let rate = DeviceSampleRate::new(48_000).unwrap();

    let render_two_notes = |second_start: u64, legato: bool, hold_monitor: bool| -> Vec<f32> {
        let (mut service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
        let rev = service.read().snapshot().revision().expected();
        assert_eq!(
            service
                .execute(
                    rev,
                    AtomicEdit::new(vec![
                        ProjectOperation::AddNote {
                            pattern: PatternTarget::Existing(pattern_id),
                            draft: note_draft(0, 240, 60, 0.85),
                        },
                        ProjectOperation::AddNote {
                            pattern: PatternTarget::Existing(pattern_id),
                            draft: NoteDraft {
                                start: ClipTick::new(second_start),
                                duration: Some(TickSpan::new(240)),
                                pitch: MidiNote::new(67).unwrap(),
                                velocity: vel(0.85),
                                legato,
                                glide: None,
                                expression: None,
                                ornament: None,
                                note_graph: None,
                            },
                        },
                    ]),
                )
                .unwrap()
                .operation()
                .effect(),
            OperationEffect::Complete
        );
        let snap = service.read().snapshot().clone();
        let mut player =
            PatternLoopPlayback::prepare_pattern(&snap, pattern_id, instrument_id, rate).unwrap();
        assert!(
            player.diagnostics().is_empty(),
            "{:?}",
            player.diagnostics()
        );
        if hold_monitor {
            assert_eq!(
                player.monitor_note_on(MidiNote::new(48).unwrap(), vel(0.85)),
                MonitorDispatchOutcome::Queued
            );
        }
        // Render 16,000 frames (covers both notes [0, 6000) and [second_start, +6000) at 25 frames/tick).
        let mut pcm = vec![0.0f32; 16_000 * 2];
        for block in pcm.chunks_mut(256 * 2) {
            let p = player.render(block).unwrap();
            assert!(
                p.event_diagnostics.is_empty(),
                "legato must never emit VoiceLimitNotSounded or UnmatchedRelease: {:?}",
                p.event_diagnostics
            );
        }
        if hold_monitor {
            assert_eq!(player.active_monitored_notes(), 1);
            assert_eq!(
                player.monitor_note_off(MidiNote::new(48).unwrap()),
                MonitorDispatchOutcome::Queued
            );
        }
        player.interrupt().unwrap();
        pcm
    };

    // Abutting phrase: note 1 [0, 240), note 2 [240, 480).
    let abutting_legato = render_two_notes(240, true, false);
    let abutting_retrig = render_two_notes(240, false, false);
    assert!(peak_abs(&abutting_legato) > 0.01);
    // Legato continues the voice without retriggering attack/filter envelope, producing a
    // measurably distinct waveform at the boundary compared to non-legato retrigger!
    assert_ne!(
        &abutting_legato[6000 * 2..8000 * 2],
        &abutting_retrig[6000 * 2..8000 * 2],
        "abutting legato must continue live voice rather than retriggering"
    );

    // Overlapping phrase: note 1 [0, 240), note 2 [180, 420).
    let overlap_legato = render_two_notes(180, true, false);
    let overlap_retrig = render_two_notes(180, false, false);
    assert_ne!(
        &overlap_legato[4500 * 2..7000 * 2],
        &overlap_retrig[4500 * 2..7000 * 2],
        "overlapping legato must transfer predecessor voice instead of allocating a second voice"
    );

    // Monitor isolation: live monitor key remains active and audible past sequenced phrase end
    // (frame 12,000..16,000, well past note 2's end at frame 12,000).
    let with_monitor = render_two_notes(240, true, true);
    assert!(
        peak_abs(&with_monitor[14_000 * 2..16_000 * 2]) > 0.01,
        "live monitor voice must remain sounding after sequenced legato phrase ends"
    );

    // Overlapping same-key legato: A=[0, 720) key 60, B=[120, 240) key 60 legato.
    // Releasing B at tick 240 (frame 6,000) must release the transferred voice cleanly instead
    // of letting it hang until tick 720 (frame 18,000).
    let (mut service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    let rev = service.read().snapshot().revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::new(vec![
                    ProjectOperation::AddNote {
                        pattern: PatternTarget::Existing(pattern_id),
                        draft: note_draft(0, 720, 60, 0.85),
                    },
                    ProjectOperation::AddNote {
                        pattern: PatternTarget::Existing(pattern_id),
                        draft: NoteDraft {
                            start: ClipTick::new(120),
                            duration: Some(TickSpan::new(120)),
                            pitch: MidiNote::new(60).unwrap(),
                            velocity: vel(0.85),
                            legato: true,
                            glide: None,
                            expression: None,
                            ornament: None,
                            note_graph: None,
                        },
                    },
                ]),
            )
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );
    let snap = service.read().snapshot().clone();
    let mut player =
        PatternLoopPlayback::prepare_pattern(&snap, pattern_id, instrument_id, rate).unwrap();
    let mut pcm = vec![0.0f32; 20_000 * 2];
    for block in pcm.chunks_mut(256 * 2) {
        let p = player.render(block).unwrap();
        assert!(p.event_diagnostics.is_empty(), "{:?}", p.event_diagnostics);
    }
    // Voice sounds strongly during [0, 6000) and decays far below a held sustain note well
    // before tick 720 (frame 18,000), proving B's release at frame 6,000 ended the voice.
    let early_peak = peak_abs(&pcm[1_000 * 2..5_500 * 2]);
    let late_peak = peak_abs(&pcm[15_000 * 2..17_500 * 2]);
    assert!(early_peak > 0.01);
    assert!(
        late_peak < early_peak * 0.25,
        "overlapping same-key legato voice must enter release at B's end (early={early_peak}, late={late_peak})"
    );
    player.interrupt().unwrap();
}
