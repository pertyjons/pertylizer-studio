//! Which notes sound, and when.
use super::*;

#[test]
fn full_pattern_reader_preserves_rich_notes_zero_duration_implicit_duration_and_overhangs() {
    let rate = DeviceSampleRate::new(48_000).unwrap();
    let (mut service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    let rev = service.snapshot().revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::new(vec![
                    ProjectOperation::AddNote {
                        pattern: PatternTarget::Existing(pattern_id),
                        draft: NoteDraft {
                            start: ClipTick::new(0),
                            duration: None, // implicit duration
                            pitch: MidiNote::new(60).unwrap(),
                            velocity: vel(0.85),
                            legato: true,
                            glide: None,
                            expression: Some(NoteExpression {
                                vibrato: None,
                                accent: None,
                                gate: None,
                                ghost: true,
                                probability: None,
                            }),
                            ornament: Some(Ornament {
                                count: OrnamentHitCount::new(2),
                                spacing: TickSpan::new(30),
                                spacing_curve: OrnamentSpacing::Even,
                                dynamics: OrnamentDynamics::Flat,
                                placement: OrnamentPlacement::OnBeat,
                                pitch_offset: PitchOffset::try_from(Semitones::new(2.0).unwrap())
                                    .unwrap(),
                                grace_gate: UnitValue::try_from(0.5).unwrap(),
                            }),
                            note_graph: None,
                        },
                    },
                    ProjectOperation::AddNote {
                        pattern: PatternTarget::Existing(pattern_id),
                        draft: note_draft(720, 600, 64, 0.85), // overhangs 960!
                    },
                    ProjectOperation::AddNote {
                        pattern: PatternTarget::Existing(pattern_id),
                        draft: note_draft(480, 0, 67, 0.85), // explicit zero duration!
                    },
                ]),
            )
            .unwrap()
            .effect(),
        OperationEffect::Complete
    );
    let rich_snapshot = service.snapshot();
    let pat = &rich_snapshot.document().data().patterns[0];
    let n1_id = pat
        .notes
        .iter()
        .find(|n| n.start == ClipTick::new(0))
        .unwrap()
        .id;
    let n2_id = pat
        .notes
        .iter()
        .find(|n| n.start == ClipTick::new(720))
        .unwrap()
        .id;
    let n3_id = pat
        .notes
        .iter()
        .find(|n| n.start == ClipTick::new(480))
        .unwrap()
        .id;

    let mut player =
        PatternLoopPlayback::prepare_pattern(&rich_snapshot, pattern_id, instrument_id, rate)
            .unwrap();
    let diags = player.diagnostics();
    assert!(diags.iter().any(|d| matches!(
        d,
        PatternPlaybackDiagnostic::ImplicitDurationUntilLoopEnd { note: Some(n), end }
            if *n == n1_id && *end == ClipTick::new(960)
    )));
    // Ornaments, expression shaping, Note Grids, and per-note articulation (`legato`, `glide`,
    // `vibrato`) are all executed canonically without unsupported-field diagnostics.
    assert!(
        !diags
            .iter()
            .any(|d| matches!(d, PatternPlaybackDiagnostic::InvalidArticulation { .. }))
    );
    assert!(diags.iter().any(|d| matches!(
        d,
        PatternPlaybackDiagnostic::OverhangClippedAtLoopEnd { note: Some(n), .. } if *n == n2_id
    )));
    assert!(diags.iter().any(|d| matches!(
        d,
        PatternPlaybackDiagnostic::ZeroDuration { note: Some(n) } if *n == n3_id
    )));

    let mut pcm = vec![0.0f32; 2048 * 2];
    assert!(
        player
            .render(&mut pcm)
            .unwrap()
            .event_diagnostics
            .is_empty()
    );
    assert!(peak_abs(&pcm) > 0.01);
    player.interrupt().unwrap();
}

#[test]
fn repeated_keys_and_wrap_preserve_exact_timing_for_gaps_below_at_and_above_quantum() {
    let rate = DeviceSampleRate::new(48_000).unwrap();
    let bpm = 187.5; // 16 frames per tick -> 4 ticks = 64 frames == QUANTUM_FRAMES
    let (mut service, pattern_id, instrument_id) = open_subtractive_service(bpm, 256);

    let rev = service.snapshot().revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::new(vec![
                    ProjectOperation::AddNote {
                        pattern: PatternTarget::Existing(pattern_id),
                        draft: note_draft(0, 32, 60, 0.9),
                    },
                    ProjectOperation::AddNote {
                        pattern: PatternTarget::Existing(pattern_id),
                        draft: note_draft(32, 32, 60, 0.9),
                    },
                    ProjectOperation::AddNote {
                        pattern: PatternTarget::Existing(pattern_id),
                        draft: note_draft(65, 31, 60, 0.9),
                    },
                    ProjectOperation::AddNote {
                        pattern: PatternTarget::Existing(pattern_id),
                        draft: note_draft(100, 40, 60, 0.9),
                    },
                    ProjectOperation::AddNote {
                        pattern: PatternTarget::Existing(pattern_id),
                        draft: note_draft(148, 108, 60, 0.9),
                    },
                ]),
            )
            .unwrap()
            .effect(),
        OperationEffect::Complete
    );

    let snap = service.snapshot();
    let mut player =
        PatternLoopPlayback::prepare_pattern(&snap, pattern_id, instrument_id, rate).unwrap();
    let sub_q: Vec<_> = player
        .diagnostics()
        .iter()
        .filter_map(|d| match d {
            PatternPlaybackDiagnostic::RetriggerWithinQuantum {
                gap_frames,
                across_wrap,
                ..
            } => Some((*gap_frames, *across_wrap)),
            _ => None,
        })
        .collect();
    assert!(sub_q.contains(&(FrameCount::ZERO, false)));
    assert!(sub_q.contains(&(FrameCount::new(16), false)));
    assert!(sub_q.contains(&(FrameCount::ZERO, true)));
    assert_eq!(sub_q.len(), 3);
    assert_eq!(QUANTUM_FRAMES, 64);

    let two_passes = usize::try_from(player.clock().loop_frames().as_u64() * 2).unwrap();
    let mut pcm = vec![0.0f32; two_passes * 2];
    let progress = player.render(&mut pcm).unwrap();
    assert_eq!(progress.wraps_completed, LoopWrapCount::new(2));
    assert!(peak_abs(&pcm) > 0.01);
    player.interrupt().unwrap();
}

#[test]
fn note_grid_euclidean_and_chord_play_and_hot_edit_without_clock_reset() {
    let rate = DeviceSampleRate::new(48_000).unwrap();
    let (mut service, pattern_id, instrument_id) = open_seeded_subtractive_service(120.0, 960, 7);

    // Create two Note Grids: one attached to the unplaced pattern, one unrelated.
    let rev = service.snapshot().revision().expected();
    let r = service
        .execute(
            rev,
            AtomicEdit::new(vec![
                ProjectOperation::Grid(GridEdit::CreateNote),
                ProjectOperation::Grid(GridEdit::CreateNote),
            ]),
        )
        .unwrap();
    let created = r.created();
    assert_eq!(created[0].kind(), EntityKind::Graph);
    assert_eq!(created[1].kind(), EntityKind::Graph);
    let grid_id = GraphId::try_from(created[0].ordinal().as_u64()).unwrap();
    let unrelated_grid_id = GraphId::try_from(created[1].ordinal().as_u64()).unwrap();

    // Populate `grid_id` with Euclidean(steps=4, pulses=2, step_length=240) -> Chord([0, 7]).
    let rev = service.snapshot().revision().expected();
    let r = service
        .execute(
            rev,
            AtomicEdit::new(vec![
                ProjectOperation::Grid(GridEdit::AddNote {
                    graph: grid_id,
                    config: NoteGridConfig::Euclidean {
                        steps: EuclideanStepCount::new(4),
                        pulses: EuclideanPulseCount::new(2),
                        rotation: EuclideanRotation::new(0),
                        step_length: TickSpan::new(240),
                        pitch: MidiNote::new(60).unwrap(),
                        velocity: vel(0.85),
                    },
                    position: None,
                }),
                ProjectOperation::Grid(GridEdit::AddNote {
                    graph: grid_id,
                    config: NoteGridConfig::Chord {
                        intervals: vec![ChromaticInterval::new(0), ChromaticInterval::new(7)],
                        strum: TickSpan::new(0),
                        direction: StrumDirection::Up,
                        selection: ChordSelection::All,
                        mode: perty_project::note_grid::ChordMode::Chromatic,
                        root: perty_project::note_grid::PitchClass::try_from(0).unwrap(),
                        mask: perty_project::note_grid::ScaleMask::try_from(0b1010_1011_0101)
                            .unwrap(),
                        inversion: perty_project::note_grid::ChordInversion::ZERO,
                        out_of_range: perty_project::note_grid::NoteRangePolicy::Clamp,
                    },
                    position: None,
                }),
            ]),
        )
        .unwrap();
    assert_eq!(r.created()[0].kind(), EntityKind::Node);
    assert_eq!(r.created()[1].kind(), EntityKind::Node);
    let euclid_node = NodeId::try_from(r.created()[0].ordinal().as_u64()).unwrap();
    let chord_node = NodeId::try_from(r.created()[1].ordinal().as_u64()).unwrap();

    let rev = service.snapshot().revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::new(vec![
                    ProjectOperation::Grid(GridEdit::NoteCable {
                        graph: grid_id,
                        from: euclid_node,
                        to: chord_node,
                        signal: NoteSignal::Notes,
                        input: NoteInput::Notes,
                    }),
                    ProjectOperation::Grid(GridEdit::Output {
                        graph: grid_id,
                        output: NoteGridOutput::Node(chord_node),
                    }),
                    ProjectOperation::Musical(MusicalEdit::SetPatternProperties {
                        pattern: PatternTarget::Existing(pattern_id),
                        properties: PatternProperties {
                            name: "Euclid Pattern".to_owned(),
                            description: String::new(),
                            length: ClipLength::try_from(960).unwrap(),
                            note_graph: Some(grid_id),
                        },
                    }),
                ]),
            )
            .unwrap()
            .effect(),
        OperationEffect::Complete
    );

    let snap0 = service.snapshot();
    // Pattern has ZERO authored notes, yet Euclidean + Chord must generate real audio!
    assert!(snap0.document().data().patterns[0].notes.is_empty());
    let mut player =
        PatternLoopPlayback::prepare_pattern(&snap0, pattern_id, instrument_id, rate).unwrap();
    assert!(
        !player
            .diagnostics()
            .iter()
            .any(|d| matches!(d, PatternPlaybackDiagnostic::InvalidArticulation { .. }))
    );

    let mut pcm0 = vec![0.0f32; 6_000 * 2];
    let p0 = player.render(&mut pcm0).unwrap();
    assert!(p0.event_diagnostics.is_empty());
    assert!(peak_abs(&pcm0) > 0.01, "Euclidean+Chord must sound");
    let frame_before_edit = player.clock().rendered_frames();

    // Editing an UNRELATED Note Grid must classify as EditorOnly and not touch playback.
    let rev = snap0.revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::single(ProjectOperation::Grid(GridEdit::AddNote {
                    graph: unrelated_grid_id,
                    config: NoteGridConfig::Chord {
                        intervals: vec![
                            ChromaticInterval::new(0),
                            ChromaticInterval::new(4),
                            ChromaticInterval::new(7),
                        ],
                        strum: TickSpan::new(0),
                        direction: StrumDirection::Up,
                        selection: ChordSelection::All,
                        mode: perty_project::note_grid::ChordMode::Chromatic,
                        root: perty_project::note_grid::PitchClass::try_from(0).unwrap(),
                        mask: perty_project::note_grid::ScaleMask::try_from(0b1010_1011_0101)
                            .unwrap(),
                        inversion: perty_project::note_grid::ChordInversion::ZERO,
                        out_of_range: perty_project::note_grid::NoteRangePolicy::Clamp,
                    },
                    position: None,
                })),
            )
            .unwrap()
            .effect(),
        OperationEffect::Complete
    );
    let snap1 = service.snapshot();
    assert_eq!(
        classify_pattern_update(&snap0, &snap1, pattern_id, instrument_id),
        PatternUpdateClassification::EditorOnly
    );
    let r_unrelated = player.apply_snapshot_update(&snap0, &snap1).unwrap();
    assert_eq!(r_unrelated.outcome, PatternUpdateOutcome::EditorOnlyNoOp);

    // Hot-editing the REFERENCED Note Grid (adding a 3rd chord tone via a second Chord node)
    // must classify as PatternNotesChanged and hot-update mid-pass WITHOUT resetting clock!
    let rev = snap1.revision().expected();
    let added = service
        .execute(
            rev,
            AtomicEdit::single(ProjectOperation::Grid(GridEdit::AddNote {
                graph: grid_id,
                config: NoteGridConfig::Chord {
                    intervals: vec![
                        ChromaticInterval::new(0),
                        ChromaticInterval::new(4),
                        ChromaticInterval::new(7),
                        ChromaticInterval::new(12),
                    ],
                    strum: TickSpan::new(0),
                    direction: StrumDirection::Up,
                    selection: ChordSelection::All,
                    mode: perty_project::note_grid::ChordMode::Chromatic,
                    root: perty_project::note_grid::PitchClass::try_from(0).unwrap(),
                    mask: perty_project::note_grid::ScaleMask::try_from(0b1010_1011_0101).unwrap(),
                    inversion: perty_project::note_grid::ChordInversion::ZERO,
                    out_of_range: perty_project::note_grid::NoteRangePolicy::Clamp,
                },
                position: None,
            })),
        )
        .unwrap();
    assert_eq!(added.created()[0].kind(), EntityKind::Node);
    let richer_chord = NodeId::try_from(added.created()[0].ordinal().as_u64()).unwrap();
    let rev = service.snapshot().revision().expected();
    let old_edge = service
        .snapshot()
        .document()
        .data()
        .note_graphs
        .iter()
        .find(|g| g.id == grid_id)
        .unwrap()
        .edges[0]
        .id;
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::new(vec![
                    ProjectOperation::Grid(GridEdit::Disconnect {
                        graph: grid_id,
                        edge: old_edge,
                    }),
                    ProjectOperation::Grid(GridEdit::NoteCable {
                        graph: grid_id,
                        from: euclid_node,
                        to: richer_chord,
                        signal: NoteSignal::Notes,
                        input: NoteInput::Notes,
                    }),
                    ProjectOperation::Grid(GridEdit::Output {
                        graph: grid_id,
                        output: NoteGridOutput::Node(richer_chord),
                    }),
                ]),
            )
            .unwrap()
            .effect(),
        OperationEffect::Complete
    );
    let snap2 = service.snapshot();
    assert_eq!(
        classify_pattern_update(&snap1, &snap2, pattern_id, instrument_id),
        PatternUpdateClassification::PatternNotesChanged {
            length_changed: false
        }
    );
    let report = player.apply_snapshot_update(&snap1, &snap2).unwrap();
    assert_eq!(report.outcome, PatternUpdateOutcome::AppliedMidPass);
    // Clock did NOT reset!
    assert_eq!(player.clock().rendered_frames(), frame_before_edit);
    // Newly added chord tones at tick 0 (missed) and tick 480 (reachable) both reported!
    assert!(
        report
            .deadlines
            .iter()
            .any(|d| matches!(d, RenderDeadlineCheck::ReachableInCurrentPass { .. }))
    );
    assert!(
        report
            .deadlines
            .iter()
            .any(|d| matches!(d, RenderDeadlineCheck::MissedCurrentPass { .. }))
    );

    let mut pcm1 = vec![0.0f32; 18_000 * 2];
    assert!(
        player
            .render(&mut pcm1)
            .unwrap()
            .event_diagnostics
            .is_empty()
    );
    assert!(peak_abs(&pcm1) > 0.01);
    player.interrupt().unwrap();
}

#[test]
fn expression_shaping_and_pass_varying_probability_are_deterministic_across_wraps() {
    let rate = DeviceSampleRate::new(48_000).unwrap();
    let (mut service, pattern_id, instrument_id) = open_seeded_subtractive_service(120.0, 480, 123);

    // Add a note with 50% probability + accent(1.6) + gate(0.5).
    let rev = service.snapshot().revision().expected();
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
                        velocity: vel(0.5),
                        legato: false,
                        glide: None,
                        expression: Some(NoteExpression {
                            vibrato: None,
                            accent: Some(
                                LinearGain::try_from(perty_core::units::Gain::new(1.6).unwrap())
                                    .unwrap(),
                            ),
                            gate: Some(UnitValue::try_from(0.5).unwrap()),
                            ghost: false,
                            probability: Some(UnitValue::try_from(0.5).unwrap()),
                        }),
                        ornament: None,
                        note_graph: None,
                    },
                }),
            )
            .unwrap()
            .effect(),
        OperationEffect::Complete
    );
    let snap = service.snapshot();

    let mut player_a =
        PatternLoopPlayback::prepare_pattern(&snap, pattern_id, instrument_id, rate).unwrap();
    let mut player_b =
        PatternLoopPlayback::prepare_pattern(&snap, pattern_id, instrument_id, rate).unwrap();

    // Render 8 passes (~4s at 120 BPM, 480 ticks = 24,000 frames/pass) and inspect per-pass peaks.
    let pass_frames = usize::try_from(player_a.clock().loop_frames().as_u64()).unwrap();
    let mut peaks_a = Vec::new();
    let mut peaks_b = Vec::new();
    for _ in 0..8 {
        let mut buf_a = vec![0.0f32; pass_frames * 2];
        let mut buf_b = vec![0.0f32; pass_frames * 2];
        assert!(
            player_a
                .render(&mut buf_a)
                .unwrap()
                .event_diagnostics
                .is_empty()
        );
        assert!(
            player_b
                .render(&mut buf_b)
                .unwrap()
                .event_diagnostics
                .is_empty()
        );
        assert_eq!(buf_a, buf_b, "pass-varying playback must be bit-identical");
        peaks_a.push(peak_abs(&buf_a));
        peaks_b.push(peak_abs(&buf_b));
    }
    // Across 8 passes at p=0.5, we must see BOTH sounding passes AND gated passes!
    let sounded = peaks_a.iter().filter(|&&p| p > 0.01).count();
    assert!(
        (1..8).contains(&sounded),
        "expected pass-varying probability across 8 passes, got peaks {peaks_a:?}"
    );
    player_a.interrupt().unwrap();
    player_b.interrupt().unwrap();
}

#[test]
fn a_running_loop_takes_a_probability_with_default_seed() {
    let rate = DeviceSampleRate::new(48_000).unwrap();
    let (mut service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    // Base snapshot has default seed and a plain note -> prepares and plays fine!
    let rev = service.snapshot().revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::single(ProjectOperation::AddNote {
                    pattern: PatternTarget::Existing(pattern_id),
                    draft: note_draft(0, 240, 60, 0.85),
                }),
            )
            .unwrap()
            .effect(),
        OperationEffect::Complete
    );
    let snap0 = service.snapshot();
    assert_eq!(snap0.document().data().seed, ProjectSeed::DEFAULT);
    let mut player =
        PatternLoopPlayback::prepare_pattern(&snap0, pattern_id, instrument_id, rate).unwrap();

    let rev = snap0.revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::single(ProjectOperation::AddNote {
                    pattern: PatternTarget::Existing(pattern_id),
                    draft: NoteDraft {
                        start: ClipTick::new(480),
                        duration: Some(TickSpan::new(240)),
                        pitch: MidiNote::new(64).unwrap(),
                        velocity: vel(0.85),
                        legato: false,
                        glide: None,
                        expression: Some(NoteExpression {
                            vibrato: None,
                            accent: None,
                            gate: None,
                            ghost: false,
                            probability: Some(UnitValue::try_from(0.5).unwrap()),
                        }),
                        ornament: None,
                        note_graph: None,
                    },
                }),
            )
            .unwrap()
            .effect(),
        OperationEffect::Complete
    );
    let snap1 = service.snapshot();
    assert_eq!(snap1.document().data().seed, ProjectSeed::DEFAULT);
    let _update = player.apply_snapshot_update(&snap0, &snap1).unwrap();
    assert_eq!(player.snapshot_revision(), snap1.revision());

    let mut pcm = vec![0.0f32; 2048 * 2];
    assert!(
        player
            .render(&mut pcm)
            .unwrap()
            .event_diagnostics
            .is_empty()
    );
    assert!(peak_abs(&pcm) > 0.01);
    player.interrupt().unwrap();
}
