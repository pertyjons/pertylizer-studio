//! Document edits while the loop plays.
use super::*;

#[test]
fn editor_only_set_note_lane_and_row_grid_do_not_reset_clock() {
    let rate = DeviceSampleRate::new(48_000).unwrap();
    let (mut service, pattern_id, instrument_id) = open_subtractive_service(128.0, 1920);
    let rev0 = service.read().snapshot().revision().expected();
    assert_eq!(
        service
            .execute(
                rev0,
                AtomicEdit::single(ProjectOperation::AddNote {
                    pattern: PatternTarget::Existing(pattern_id),
                    draft: note_draft(0, 480, 60, 0.8),
                }),
            )
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );
    let snap_before = service.read().snapshot().clone();
    let note_id = snap_before.document().data().patterns[0].notes[0].id;

    let mut player =
        PatternLoopPlayback::prepare_pattern(&snap_before, pattern_id, instrument_id, rate)
            .unwrap();
    let mut buf = vec![0.0f32; 512 * 2];
    assert!(
        player
            .render(&mut buf)
            .unwrap()
            .event_diagnostics
            .is_empty()
    );
    let before_pos = player.clock().producer_position().unwrap();

    // Perform editor-only SetNoteLane + SetRowGrid mutations.
    let rev1 = snap_before.revision().expected();
    assert_eq!(
        service
            .execute(
                rev1,
                AtomicEdit::new(vec![
                    ProjectOperation::Editor(EditorEdit::SetNoteLane {
                        note: note_id,
                        lane: Some(VoiceLaneIndex::new(2)),
                    }),
                    ProjectOperation::Editor(EditorEdit::SetRowGrid(EditorRowGrid {
                        rows: EditorRowCount::try_from(16).unwrap(),
                        ticks_per_row: EditorTicksPerRow::try_from(120).unwrap(),
                    })),
                ]),
            )
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );
    let snap_after = service.read().snapshot().clone();

    assert_eq!(
        classify_pattern_update(&snap_before, &snap_after, pattern_id, instrument_id),
        PatternUpdateClassification::EditorOnly
    );
    let report = player
        .apply_snapshot_update(&snap_before, &snap_after)
        .unwrap();
    assert_eq!(report.outcome, PatternUpdateOutcome::EditorOnlyNoOp);
    assert_eq!(player.clock().producer_position().unwrap(), before_pos);
    player.interrupt().unwrap();
}

#[test]
fn mid_pass_update_reports_reachable_vs_missed_deadline_and_plays_in_correct_pass() {
    let rate = DeviceSampleRate::new(48_000).unwrap();
    let (mut service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    let snap0 = service.read().snapshot().clone();
    let mut player =
        PatternLoopPlayback::prepare_pattern(&snap0, pattern_id, instrument_id, rate).unwrap();

    // Advance producer to frame 12,000 (halfway through pass 0, tick 480).
    let mut half = vec![0.0f32; 12_000 * 2];
    assert!(
        player
            .render(&mut half)
            .unwrap()
            .event_diagnostics
            .is_empty()
    );
    assert_eq!(peak_abs(&half), 0.0);
    assert_eq!(
        player.clock().producer_position().unwrap().frame_in_pass(),
        FrameCount::new(12_000)
    );

    let rev = snap0.revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::new(vec![
                    ProjectOperation::AddNote {
                        pattern: PatternTarget::Existing(pattern_id),
                        draft: note_draft(100, 100, 60, 0.9),
                    },
                    ProjectOperation::AddNote {
                        pattern: PatternTarget::Existing(pattern_id),
                        draft: note_draft(600, 100, 67, 0.9),
                    },
                ]),
            )
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );
    let snap1 = service.read().snapshot().clone();
    let report = player.apply_snapshot_update(&snap0, &snap1).unwrap();
    assert_eq!(report.outcome, PatternUpdateOutcome::AppliedMidPass);
    assert_eq!(report.deadlines.len(), 2);
    assert!(matches!(
        report.deadlines[0],
        RenderDeadlineCheck::MissedCurrentPass {
            missed_pass,
            next_pass,
            onset_frame,
            producer_frame,
            late_by_frames,
        } if missed_pass == LoopPassIndex::new(0)
            && next_pass == LoopPassIndex::new(1)
            && onset_frame == FrameCount::new(2500)
            && producer_frame == FrameCount::new(12_000)
            && late_by_frames == FrameCount::new(9500)
    ));
    assert!(matches!(
        report.deadlines[1],
        RenderDeadlineCheck::ReachableInCurrentPass {
            pass,
            onset_frame,
            margin_frames,
        } if pass == LoopPassIndex::new(0)
            && onset_frame == FrameCount::new(15_000)
            && margin_frames == FrameCount::new(3000)
    ));

    let mut pre_future = vec![0.0f32; 2800 * 2];
    assert!(
        player
            .render(&mut pre_future)
            .unwrap()
            .event_diagnostics
            .is_empty()
    );
    assert_eq!(peak_abs(&pre_future), 0.0);

    let mut rest_of_pass0 = vec![0.0f32; 9200 * 2];
    let p0 = player.render(&mut rest_of_pass0).unwrap();
    assert_eq!(p0.wraps_completed, LoopWrapCount::new(1));
    assert!(peak_abs(&rest_of_pass0) > 0.01);

    let mut pass1_early = vec![0.0f32; 6000 * 2];
    assert!(
        player
            .render(&mut pass1_early)
            .unwrap()
            .event_diagnostics
            .is_empty()
    );
    assert!(peak_abs(&pass1_early[5000..]) > 0.01);
    player.interrupt().unwrap();
}

#[test]
fn apply_snapshot_update_rejects_mismatched_base_revision_and_skips_unplayable_deadlines() {
    let rate = DeviceSampleRate::new(48_000).unwrap();
    let (mut service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    let snap0 = service.read().snapshot().clone();
    let mut player =
        PatternLoopPlayback::prepare_pattern(&snap0, pattern_id, instrument_id, rate).unwrap();

    // Advance snapshot to snap1 with an unplayable zero-duration note -> deadlines must be empty!
    let rev0 = snap0.revision().expected();
    assert_eq!(
        service
            .execute(
                rev0,
                AtomicEdit::single(ProjectOperation::AddNote {
                    pattern: PatternTarget::Existing(pattern_id),
                    draft: note_draft(480, 0, 60, 0.8),
                }),
            )
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );
    let snap1 = service.read().snapshot().clone();
    let r1 = player.apply_snapshot_update(&snap0, &snap1).unwrap();
    assert_eq!(r1.outcome, PatternUpdateOutcome::AppliedMidPass);
    assert!(r1.deadlines.is_empty());

    // Passing stale `snap0` as `before` now that player holds `snap1` MUST refuse!
    assert!(player.apply_snapshot_update(&snap0, &snap1).is_err());

    // Editing `master.volume` on the SAME open instance MUST return RequiresRecompile
    // (GraphRoute::Audition consumes `master`) and MUST NOT advance `snapshot_revision`.
    let master_id = snap1.document().data().master.id;
    assert_eq!(
        service
            .execute(
                snap1.revision().expected(),
                AtomicEdit::single(ProjectOperation::Routing(RoutingEdit::SetMasterVolume {
                    master: master_id,
                    volume: perty_project::values::LinearGain::try_from(
                        perty_core::Gain::new(0.5).unwrap(),
                    )
                    .unwrap(),
                })),
            )
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );
    let snap2 = service.read().snapshot().clone();
    assert!(matches!(
        classify_pattern_update(&snap1, &snap2, pattern_id, instrument_id),
        PatternUpdateClassification::RequiresRecompile { reason } if reason.contains("master")
    ));
    let master_report = player.apply_snapshot_update(&snap1, &snap2).unwrap();
    assert!(matches!(
        master_report.outcome,
        PatternUpdateOutcome::RequiresRecompile { .. }
    ));
    assert_eq!(player.snapshot_revision(), snap1.revision());
    player.interrupt().unwrap();
}

#[test]
fn live_lane_rejects_channel_mute_and_unmatched_monitor_release() {
    let (mut service, pattern, instrument) = open_subtractive_service(120., 960);
    let base = service.read().snapshot().clone();
    let mut player = PatternLoopPlayback::prepare_pattern(
        &base,
        pattern,
        instrument,
        DeviceSampleRate::DVD_QUALITY,
    )
    .unwrap();
    let channel = &base.document().data().instruments[0].channel;
    let mut mix = channel.mix.clone();
    mix.mute = !mix.mute;
    let _result = service
        .execute(
            base.revision().expected(),
            AtomicEdit::single(ProjectOperation::Routing(RoutingEdit::SetChannelMix {
                instrument,
                channel: channel.id,
                mix,
            })),
        )
        .unwrap();
    let report = player
        .apply_sequencer_update(&base, service.read().snapshot())
        .unwrap();
    assert!(matches!(
        report.outcome,
        PatternUpdateOutcome::RequiresRecompile { .. }
    ));
    assert_eq!(player.snapshot_revision(), base.revision());
    assert_eq!(
        player.monitor_note_off(MidiNote::C4),
        MonitorDispatchOutcome::Refused(MonitorRefusalReason::UnmatchedRelease)
    );
    assert!(
        player
            .render(&mut [0.; 512])
            .unwrap()
            .event_diagnostics
            .is_empty()
    );
}

#[test]
fn seek_chase_reserves_quota_before_later_edges() {
    let (service, pattern, instrument) = open_subtractive_service(120., 960);
    let base = service.read().snapshot().clone();
    let mut player = PatternLoopPlayback::prepare_pattern(
        &base,
        pattern,
        instrument,
        DeviceSampleRate::DVD_QUALITY,
    )
    .unwrap();
    let mut notes = vec![OverlayNote {
        start: ClipTick::new(0),
        duration: TickSpan::new(500),
        pitch: MidiNote::C4,
        velocity: vel(0.9),
    }];
    for start in [101, 105, 109, 113] {
        for key in 61..=68 {
            notes.push(OverlayNote {
                start: ClipTick::new(start),
                duration: TickSpan::new(1),
                pitch: MidiNote::new(key).unwrap(),
                velocity: vel(0.9),
            });
        }
    }
    let _report = player
        .set_take_overlay(OverlayTakeId::try_new(1).unwrap(), notes)
        .unwrap();
    player.seek(ClipTick::new(100)).unwrap();
    let progress = player.render(&mut [0.; 1024]).unwrap();
    assert!(progress.event_diagnostics.iter().all(
        |d| d.reason != perty_render::owned_patch::jobs::LoopEventReason::SameFrameQuotaReached
    ));
    assert_eq!(player.active_sequenced_notes(), 1);
}

#[test]
fn over_quota_seek_reports_excess_gates_and_keeps_playing() {
    let (service, pattern, instrument) = open_subtractive_service(120., 960);
    let base = service.read().snapshot().clone();
    let mut player = PatternLoopPlayback::prepare_pattern(
        &base,
        pattern,
        instrument,
        DeviceSampleRate::DVD_QUALITY,
    )
    .unwrap();
    let notes = (24..=100)
        .map(|key| OverlayNote {
            start: ClipTick::new(0),
            duration: TickSpan::new(480),
            pitch: MidiNote::new(key).unwrap(),
            velocity: vel(0.7),
        })
        .collect();
    let _report = player
        .set_take_overlay(OverlayTakeId::try_new(1).unwrap(), notes)
        .unwrap();
    player.seek(ClipTick::new(240)).unwrap();
    let progress = player.render(&mut [0.; 512]).unwrap();
    assert!(progress.event_diagnostics.iter().any(
        |d| d.reason == perty_render::owned_patch::jobs::LoopEventReason::SameFrameQuotaReached
    ));
    let _progress = player.render(&mut [0.; 512]).unwrap();
    assert!(player.is_playing());
}

#[test]
fn live_script_value_can_change_but_removing_it_requires_recompile() {
    use perty_project::{
        authoring::{
            application::ApplicationReservation,
            operations::{GraphTarget, HistoryDirection, NativeNodeFactory, NodeDraft},
            parameter_fields::{ParameterOwner, nodes},
        },
        scripts::ScriptDomain,
        values::ParameterKey,
    };
    let (mut service, pattern, instrument) = open_subtractive_service(120., 960);
    let initial = service.read().snapshot().clone();
    let graph = initial.document().data().instruments[0].patch.graph.id;
    let add = ProjectOperation::AddNode {
        graph: GraphTarget::Existing(graph),
        draft: NodeDraft {
            description: "Loop test".into(),
            factory: NativeNodeFactory::Script {
                domain: ScriptDomain::Control,
                source: "param a = 0.1 [0, 1]\nout = a".to_owned().into(),
                reserve_names: vec![ParameterKey::try_from("a".to_owned()).unwrap()],
            },
        },
    };
    let _added = service
        .execute(initial.revision().expected(), AtomicEdit::single(add))
        .unwrap();
    let base = service.read().snapshot().clone();
    let (_, node, owner) = nodes(base.document())
        .find(|(id, _, owner)| *id == graph && matches!(owner, ParameterOwner::Script { .. }))
        .unwrap();
    let edit = owner.operation(node, "/parameters/0", "0.5").unwrap();
    let mut player = PatternLoopPlayback::prepare_pattern(
        &base,
        pattern,
        instrument,
        DeviceSampleRate::DVD_QUALITY,
    )
    .unwrap();
    let _applied = service
        .execute(base.revision().expected(), AtomicEdit::single(edit))
        .unwrap();
    let after = service.read().snapshot().clone();
    let report = player.apply_sequencer_update(&base, &after).unwrap();
    assert_eq!(report.outcome, PatternUpdateOutcome::EditorOnlyNoOp);
    let undo = service
        .prepare_history(after.revision().expected(), HistoryDirection::Undo)
        .unwrap();
    let ApplicationReservation::Ready(reserved) = service.reserve(undo) else {
        panic!("undo unavailable")
    };
    let (operation, _) = reserved.publish().into_parts();
    assert_eq!(operation.effect(), OperationEffect::Complete);
    let report = player
        .apply_sequencer_update(&after, service.read().snapshot())
        .unwrap();
    assert!(matches!(
        report.outcome,
        PatternUpdateOutcome::RequiresRecompile { .. }
    ));
    assert_eq!(player.snapshot_revision(), after.revision());
}

#[test]
fn hot_edit_after_loop_wrap_reports_only_newly_added_onsets_not_existing_notes() {
    let rate = DeviceSampleRate::new(48_000).unwrap();
    let (mut service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);

    // Start with two existing notes on pass 0.
    let rev = service.read().snapshot().revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::new(vec![
                    ProjectOperation::AddNote {
                        pattern: PatternTarget::Existing(pattern_id),
                        draft: note_draft(0, 120, 60, 0.85),
                    },
                    ProjectOperation::AddNote {
                        pattern: PatternTarget::Existing(pattern_id),
                        draft: note_draft(480, 120, 64, 0.85),
                    },
                ]),
            )
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );
    let snap0 = service.read().snapshot().clone();
    let mut player =
        PatternLoopPlayback::prepare_pattern(&snap0, pattern_id, instrument_id, rate).unwrap();

    // Render 1 full pass + 4,000 frames into pass 1 (past the first wrap!).
    let pass_frames = usize::try_from(player.clock().loop_frames().as_u64()).unwrap();
    let mut buf = vec![0.0f32; (pass_frames + 4_000) * 2];
    let progress = player.render(&mut buf).unwrap();
    assert_eq!(progress.wraps_completed, LoopWrapCount::new(1));
    assert_eq!(progress.producer.pass(), LoopPassIndex::new(1));
    assert!(progress.pass_diagnostics.is_empty());

    // Now add ONE new note at tick 720 (frame 18,000) during pass 1.
    let rev = snap0.revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::single(ProjectOperation::AddNote {
                    pattern: PatternTarget::Existing(pattern_id),
                    draft: note_draft(720, 120, 67, 0.85),
                }),
            )
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );
    let snap1 = service.read().snapshot().clone();
    let report = player.apply_snapshot_update(&snap0, &snap1).unwrap();
    assert_eq!(report.outcome, PatternUpdateOutcome::AppliedMidPass);
    // ONLY the 1 newly added note must appear in deadlines — NOT the 2 unchanged notes from pass 0!
    assert_eq!(report.deadlines.len(), 1);
    assert!(matches!(
        report.deadlines[0],
        RenderDeadlineCheck::ReachableInCurrentPass {
            pass,
            onset_frame,
            ..
        } if pass == LoopPassIndex::new(1) && onset_frame == FrameCount::new(18_000)
    ));
    player.interrupt().unwrap();
}

/// The first seed arrives while a loop plays. Notes take it in the running pass, and a
/// Script needs a new program, because it was compiled with the old one.
#[test]
fn a_new_project_seed_reaches_the_notes_and_not_a_running_script() {
    use perty_project::{
        authoring::operations::{GraphTarget, NativeNodeFactory, NodeDraft},
        scripts::ScriptDomain,
    };
    for script in [false, true] {
        let (mut service, pattern, instrument) = if script {
            open_seeded_subtractive_service(120.0, 960, 1)
        } else {
            open_subtractive_service(120.0, 960)
        };
        let rate = DeviceSampleRate::DVD_QUALITY;
        let mut edit = |operations: Vec<ProjectOperation>| {
            let revision = service.read().snapshot().revision().expected();
            let reply = service
                .execute(revision, AtomicEdit::new(operations))
                .unwrap();
            assert_eq!(reply.operation().effect(), OperationEffect::Complete);
            service.read().snapshot().clone()
        };
        let mut chance = note_draft(480, 240, 64, 0.85);
        chance.expression = Some(NoteExpression {
            vibrato: None,
            accent: None,
            gate: None,
            ghost: false,
            probability: Some(UnitValue::MAX),
        });
        let note = |draft| ProjectOperation::AddNote {
            pattern: PatternTarget::Existing(pattern),
            draft,
        };
        let mut before = edit(vec![note(note_draft(0, 240, 60, 0.85))]);
        if script {
            let graph = before.document().data().instruments[0].patch.graph.id;
            before = edit(vec![ProjectOperation::AddNode {
                graph: GraphTarget::Existing(graph),
                draft: NodeDraft {
                    description: String::new(),
                    factory: NativeNodeFactory::Script {
                        domain: ScriptDomain::Control,
                        source: "out = 0.5".to_owned().into(),
                        reserve_names: Vec::new(),
                    },
                },
            }]);
        }
        let mut player =
            PatternLoopPlayback::prepare_pattern(&before, pattern, instrument, rate).unwrap();
        let mut pcm = vec![0.0; 2048];
        let _progress = player.render(&mut pcm).unwrap();
        let at = player.clock().rendered_frames();

        let after = edit(vec![
            ProjectOperation::SetProjectSeed(ProjectSeed::new(2)),
            note(chance),
        ]);
        let report = player.apply_snapshot_update(&before, &after).unwrap();
        if script {
            assert!(matches!(
                report.outcome,
                PatternUpdateOutcome::RequiresRecompile { .. }
            ));
            assert_eq!(player.snapshot_revision(), before.revision());
        } else {
            assert_eq!(report.outcome, PatternUpdateOutcome::AppliedMidPass);
            assert_eq!(player.snapshot_revision(), after.revision());
            assert_eq!(player.clock().rendered_frames(), at);
        }
        player.interrupt().unwrap();
    }
}

/// A seed on its own changes which passes play, and does so in the running pass.
#[test]
fn a_new_seed_alone_changes_the_draws_of_a_running_loop() {
    let (mut service, pattern, instrument) = open_seeded_subtractive_service(120.0, 960, 1);
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut edit = |operation| {
        let revision = service.read().snapshot().revision().expected();
        let reply = service
            .execute(revision, AtomicEdit::single(operation))
            .unwrap();
        assert_eq!(reply.operation().effect(), OperationEffect::Complete);
        service.read().snapshot().clone()
    };
    let mut chance = note_draft(240, 240, 64, 0.85);
    chance.expression = Some(NoteExpression {
        vibrato: None,
        accent: None,
        gate: None,
        ghost: false,
        probability: Some(UnitValue::try_from(0.5).unwrap()),
    });
    let before = edit(ProjectOperation::AddNote {
        pattern: PatternTarget::Existing(pattern),
        draft: chance,
    });
    let after = edit(ProjectOperation::SetProjectSeed(ProjectSeed::new(2)));
    // One pass is 24,000 frames, and the note sounds in its middle.
    let passes = |player: &mut PatternLoopPlayback, rendered: usize| {
        let mut pcm = vec![0.0; 48_000 * 24 - rendered * 2];
        let _progress = player.render(&mut pcm).unwrap();
        (0..24)
            .map(|pass| {
                let at = pass * 48_000 + 16_000 - rendered * 2;
                pcm[at..at + 4_000].iter().any(|sample| sample.abs() > 1e-3)
            })
            .collect::<Vec<_>>()
    };
    let prepare = |snapshot| {
        PatternLoopPlayback::prepare_pattern(snapshot, pattern, instrument, rate).unwrap()
    };
    let old = passes(&mut prepare(&before), 0);
    let new = passes(&mut prepare(&after), 0);
    assert_ne!(old, new);
    let mut player = prepare(&before);
    let _progress = player.render(&mut [0.0; 2048]).unwrap();
    let report = player.apply_sequencer_update(&before, &after).unwrap();
    assert_eq!(report.outcome, PatternUpdateOutcome::AppliedMidPass);
    assert_eq!(passes(&mut player, 1024), new);
}

/// The master volume travels by the live lane too, so notes edited after it, or a take
/// applied after it, still reach the running loop.
#[test]
fn a_live_master_volume_does_not_stop_later_notes() {
    use perty_project::authoring::operations::RoutingEdit;
    let (mut service, pattern, instrument) = open_subtractive_service(120.0, 960);
    let mut edit = |operation| {
        let revision = service.read().snapshot().revision().expected();
        let reply = service
            .execute(revision, AtomicEdit::single(operation))
            .unwrap();
        assert_eq!(reply.operation().effect(), OperationEffect::Complete);
        service.read().snapshot().clone()
    };
    let before = edit(ProjectOperation::AddNote {
        pattern: PatternTarget::Existing(pattern),
        draft: note_draft(0, 240, 60, 0.85),
    });
    let bus = before.document().data().master.id;
    let _volume = edit(ProjectOperation::Routing(RoutingEdit::SetMasterVolume {
        master: bus,
        volume: LinearGain::try_from(perty_core::Gain::new(0.5).unwrap()).unwrap(),
    }));
    let after = edit(ProjectOperation::AddNote {
        pattern: PatternTarget::Existing(pattern),
        draft: note_draft(480, 240, 64, 0.85),
    });
    let prepare = || {
        let rate = DeviceSampleRate::DVD_QUALITY;
        PatternLoopPlayback::prepare_pattern(&before, pattern, instrument, rate).unwrap()
    };
    let mut player = prepare();
    let report = player.apply_sequencer_update(&before, &after).unwrap();
    assert_eq!(report.outcome, PatternUpdateOutcome::AppliedMidPass);
    let mut player = prepare();
    let take = OverlayTakeId::try_new(1).unwrap();
    let report = player
        .commit_overlay_revision(&before, &after, take)
        .unwrap();
    assert_eq!(report.outcome, PatternUpdateOutcome::AppliedMidPass);
    // Without the live lane, the new volume needs a new program.
    let report = prepare().apply_snapshot_update(&before, &after).unwrap();
    assert!(matches!(
        report.outcome,
        PatternUpdateOutcome::RequiresRecompile { .. }
    ));
}

/// `service`'s project with one property of its instrument changed.
fn with_property(
    service: &mut ApplicationService<()>,
    instrument: InstrumentId,
    property: perty_project::authoring::operations::InstrumentProperty,
) -> perty_project::authoring::revision::ProjectSnapshot {
    use perty_project::authoring::operations::InstrumentEdit;
    let revision = service.read().snapshot().revision().expected();
    let edit = InstrumentEdit::SetProperty {
        instrument,
        property,
    };
    let _receipt = service
        .execute(
            revision,
            AtomicEdit::single(ProjectOperation::Instrument(edit)),
        )
        .unwrap();
    service.read().snapshot().clone()
}

/// The peak over the end of a pass, long after every key is up, and whether a note was
/// refused. `starts` gives the onset of each key.
fn crowded(
    mode: perty_project::document::AllocationMode,
    starts: impl Iterator<Item = (u8, u64)>,
) -> (f32, bool) {
    use perty_project::authoring::operations::InstrumentProperty;
    let (mut service, pattern, instrument) = open_subtractive_service(120., 960);
    let property = InstrumentProperty::AllocationMode(mode);
    let base = with_property(&mut service, instrument, property);
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut player =
        PatternLoopPlayback::prepare_pattern(&base, pattern, instrument, rate).unwrap();
    let notes = starts
        .map(|(key, start)| OverlayNote {
            start: ClipTick::new(start),
            duration: TickSpan::new(480 - start),
            pitch: MidiNote::new(key).unwrap(),
            velocity: vel(0.7),
        })
        .collect();
    let _report = player
        .set_take_overlay(OverlayTakeId::try_new(1).unwrap(), notes)
        .unwrap();
    let mut pcm = vec![0.; 23_500 * 2];
    let progress = player.render(&mut pcm).unwrap();
    // A Mono voice ends the old note first, so a refused onset leaves it silent.
    let silent = peak_abs(&pcm[..11_000 * 2]) < 0.001;
    assert!(!silent || mode == perty_project::document::AllocationMode::Mono);
    assert_eq!(player.active_sequenced_notes(), 0);
    let refused = progress.event_diagnostics.iter().any(|d| {
        matches!(
            d.reason,
            perty_render::owned_patch::jobs::LoopEventReason::EngineRefused(_)
        )
    });
    (peak_abs(&pcm[23_000 * 2..]), refused)
}

#[test]
fn a_crowded_loop_plays_on_when_one_voice_takes_every_note() {
    use perty_project::document::AllocationMode::{Legato, Mono};
    for mode in [Legato, Mono] {
        let (tail, refused) = crowded(mode, std::iter::once((60, 0)));
        assert!(!refused);
        // All at once, and one after another so that every release returns to a held key.
        let together = crowded(mode, (40..80).map(|key| (key, 0)));
        let returning = crowded(mode, (40..80).map(|key| (key, u64::from(80 - key) * 8)));
        for (left, refused) in [together, returning] {
            assert!(refused, "{mode:?}");
            assert!(left <= tail * 2.0, "{mode:?}: {left} after {tail}");
        }
    }
}

#[test]
fn a_seek_into_a_note_sounds_once_whatever_stops_and_edits_come_between() {
    use perty_project::authoring::operations::InstrumentProperty;
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Between {
        Nothing,
        SecondStop,
        Panic,
        StopInFade(usize),
        /// The stop and the start come without a block between them.
        PauseInFade(usize),
        /// One frame is rendered between the seek and the edit.
        FrameBeforeEdit,
        StopAfterFade,
        NoSeek,
    }
    for between in [
        Between::Nothing,
        Between::SecondStop,
        Between::Panic,
        Between::StopInFade(20),
        Between::StopInFade(30),
        Between::StopInFade(64),
        Between::PauseInFade(30),
        Between::FrameBeforeEdit,
        Between::StopAfterFade,
        Between::NoSeek,
    ] {
        let playing = !matches!(
            between,
            Between::Nothing | Between::SecondStop | Between::Panic | Between::NoSeek
        );
        let (mut service, pattern, instrument) = open_subtractive_service(120., 960);
        let mut base = service.read().snapshot().clone();
        if matches!(between, Between::PauseInFade(_)) {
            // A new Unison note ends the old ones, so the order of the notes is heard.
            let mode = perty_project::document::AllocationMode::Unison;
            let property = InstrumentProperty::AllocationMode(mode);
            base = with_property(&mut service, instrument, property);
        }
        let rate = DeviceSampleRate::DVD_QUALITY;
        let mut player =
            PatternLoopPlayback::prepare_pattern(&base, pattern, instrument, rate).unwrap();
        // The second note starts 25 frames after the position of the seek, in the fade.
        let note = |start| OverlayNote {
            start: ClipTick::new(start),
            duration: TickSpan::new(800),
            pitch: MidiNote::C4,
            velocity: vel(0.9),
        };
        let _report = player
            .set_take_overlay(OverlayTakeId::try_new(1).unwrap(), vec![note(0), note(101)])
            .unwrap();
        let mut pcm = [0.; 1024];
        if between != Between::FrameBeforeEdit {
            let _progress = player.render(&mut pcm).unwrap();
        }
        if !playing {
            player.stop_playback().unwrap();
        }
        if between != Between::NoSeek {
            player.seek(ClipTick::new(100)).unwrap();
        }
        if between == Between::FrameBeforeEdit {
            let _progress = player.render(&mut pcm[..2]).unwrap();
        }
        let up = Transpose::try_from(Semitones::new(12.0).unwrap()).unwrap();
        let next = with_property(&mut service, instrument, InstrumentProperty::Transpose(up));
        player
            .replace_running(&next, &std::collections::BTreeMap::new())
            .unwrap();
        match between {
            Between::NoSeek => {}
            Between::Nothing => {
                let _progress = player.render(&mut pcm).unwrap();
                assert!(!player.is_replacing());
            }
            Between::SecondStop => player.stop_playback().unwrap(),
            Between::Panic => player.panic().unwrap(),
            Between::PauseInFade(frames) => {
                let _progress = player.render(&mut pcm[..frames * 2]).unwrap();
                player.stop_playback().unwrap();
            }
            Between::FrameBeforeEdit => {
                let _progress = player.render(&mut pcm[..128]).unwrap();
                assert!(!player.is_replacing());
                player.stop_playback().unwrap();
            }
            Between::StopInFade(_) | Between::StopAfterFade => {
                let frames = match between {
                    Between::StopInFade(frames) => frames,
                    _ => 512,
                };
                let _progress = player.render(&mut pcm[..frames * 2]).unwrap();
                assert_eq!(player.is_replacing(), frames < 64);
                player.stop_playback().unwrap();
                let _progress = player.render(&mut pcm).unwrap();
                assert!(!player.is_replacing());
            }
        }
        player.resume_playback().unwrap();
        // Long enough for the end of a stopped note to fade out.
        for _ in 0..25 {
            let _progress = player.render(&mut pcm).unwrap();
        }
        // A stop ends notes that have sounded, and going on does not start them again.
        let expected = match between {
            Between::StopAfterFade => 0,
            // The second note starts later, after the pause.
            Between::NoSeek => 1,
            _ => 2,
        };
        assert_eq!(player.active_sequenced_notes(), expected, "{between:?}");
        assert_eq!(peak_abs(&pcm) > 0.01, expected > 0, "{between:?}");
        // No note is left without its release.
        player.stop_playback().unwrap();
        for _ in 0..100 {
            let progress = player.render(&mut pcm).unwrap();
            assert!(progress.event_diagnostics.is_empty(), "{between:?}");
        }
        assert!(pcm.iter().all(|sample| sample.abs() < 1e-3), "{between:?}");
    }
}

#[test]
fn a_loop_sounds_the_same_in_blocks_of_every_size() {
    use perty_project::{
        authoring::operations::InstrumentProperty,
        document::AllocationMode::{self, Legato, Mono, Polyphonic},
    };
    let play = |mode: AllocationMode, edited: bool, odd_blocks: bool| {
        let (mut service, pattern, instrument) = open_subtractive_service(120., 959);
        let property = InstrumentProperty::AllocationMode(mode);
        let base = with_property(&mut service, instrument, property);
        let rate = DeviceSampleRate::DVD_QUALITY;
        let mut player =
            PatternLoopPlayback::prepare_pattern(&base, pattern, instrument, rate).unwrap();
        // One tick is 25 frames, so several notes lie in one quantum, and a pass of 959 ticks
        // is not a whole number of quanta.
        let notes = [
            (1, 1, 60),
            (2, 1, 64),
            (4, 1, 67),
            (5, 300, 60),
            (958, 1, 72),
        ]
        .map(|(start, duration, key)| OverlayNote {
            start: ClipTick::new(start),
            duration: TickSpan::new(duration),
            pitch: MidiNote::new(key).unwrap(),
            velocity: vel(0.9),
        })
        .to_vec();
        let _report = player
            .set_take_overlay(OverlayTakeId::try_new(1).unwrap(), notes)
            .unwrap();
        if edited {
            // The notes at the start of the first pass then start in the fade.
            let up = Transpose::try_from(Semitones::new(12.0).unwrap()).unwrap();
            let next = with_property(&mut service, instrument, InstrumentProperty::Transpose(up));
            player
                .replace_running(&next, &std::collections::BTreeMap::new())
                .unwrap();
        }
        let mut pcm = Vec::new();
        let mut size = 0;
        while pcm.len() < 60_000 * 2 {
            size = if odd_blocks { size % 97 + 1 } else { 256 };
            let mut block = vec![0.; size * 2];
            let progress = player.render(&mut block).unwrap();
            assert!(progress.event_diagnostics.is_empty(), "{mode:?}");
            pcm.extend(block);
        }
        // Every note has its release.
        player.stop_playback().unwrap();
        let mut end = vec![0.; 48_000];
        let progress = player.render(&mut end).unwrap();
        assert!(progress.event_diagnostics.is_empty(), "{mode:?}");
        assert!(peak_abs(&end[47_000..]) < 1e-3, "{mode:?}");
        pcm.truncate(60_000 * 2);
        pcm
    };
    for mode in [Polyphonic, Mono, Legato] {
        for edited in [false, true] {
            let (whole, odd) = (play(mode, edited, false), play(mode, edited, true));
            assert!(peak_abs(&whole) > 0.01, "{mode:?}");
            let first = whole.iter().zip(&odd).position(|(a, b)| a != b);
            assert_eq!(first, None, "{mode:?}, edited: {edited}");
        }
    }
}

#[test]
fn a_stop_takes_back_the_notes_that_have_not_been_heard() {
    use perty_project::{authoring::operations::InstrumentProperty, document::AllocationMode};
    let prepare_as = |start: u64, duration: u64, mode: AllocationMode| {
        let (mut service, pattern, instrument) = open_subtractive_service(120., 960);
        let property = InstrumentProperty::AllocationMode(mode);
        let base = with_property(&mut service, instrument, property);
        let rate = DeviceSampleRate::DVD_QUALITY;
        let mut player =
            PatternLoopPlayback::prepare_pattern(&base, pattern, instrument, rate).unwrap();
        let note = OverlayNote {
            start: ClipTick::new(start),
            duration: TickSpan::new(duration),
            pitch: MidiNote::C4,
            velocity: vel(0.9),
        };
        let _report = player
            .set_take_overlay(OverlayTakeId::try_new(1).unwrap(), vec![note])
            .unwrap();
        let up = Transpose::try_from(Semitones::new(12.0).unwrap()).unwrap();
        let next = with_property(&mut service, instrument, InstrumentProperty::Transpose(up));
        (player, next)
    };
    let prepare = |start| prepare_as(start, 800, AllocationMode::Unison);
    let mut pcm = [0.; 1024];

    // The first quantum is silent, so the note of the seek is not heard before the stop,
    // neither in the running loop nor in the one that is fading in.
    for edited in [false, true] {
        let (mut player, next) = prepare(0);
        player.seek(ClipTick::new(100)).unwrap();
        if edited {
            player
                .replace_running(&next, &std::collections::BTreeMap::new())
                .unwrap();
        }
        let frames = if edited { 30 } else { 64 };
        let _progress = player.render(&mut pcm[..frames * 2]).unwrap();
        player.stop_playback().unwrap();
        for _ in 0..20 {
            let progress = player.render(&mut pcm).unwrap();
            assert!(progress.event_diagnostics.is_empty());
            assert!(pcm.iter().all(|sample| *sample == 0.), "edited: {edited}");
        }
        player.resume_playback().unwrap();
        let _progress = player.render(&mut pcm).unwrap();
        let _progress = player.render(&mut pcm).unwrap();
        assert_eq!(player.active_sequenced_notes(), 1);
        assert!(peak_abs(&pcm) > 0.01);
    }

    // A take that is removed before its note has been played ends that note as well. The
    // note starts at frame 25.
    let (mut player, _) = prepare(1);
    let _progress = player.render(&mut pcm[..60]).unwrap();
    let _report = player
        .set_take_overlay(OverlayTakeId::try_new(1).unwrap(), Vec::new())
        .unwrap();
    for _ in 0..40 {
        let progress = player.render(&mut pcm).unwrap();
        assert!(progress.event_diagnostics.is_empty());
    }
    assert!(peak_abs(&pcm) < 1e-3);

    // A panic ends the sequenced note first. A Mono voice would else go back to it. That note
    // ends by itself in the second case at frame 500, in the quantum after the panic.
    for duration in [800, 20] {
        let (mut player, _) = prepare_as(0, duration, AllocationMode::Mono);
        let _progress = player.render(&mut pcm[..512]).unwrap();
        let _outcome = player.monitor_note_on(MidiNote::new(67).unwrap(), vel(0.9));
        let _progress = player.render(&mut pcm[..512]).unwrap();
        player.panic().unwrap();
        let mut end = vec![0.; 4096 * 2];
        let _progress = player.render(&mut end).unwrap();
        let frames = end.as_chunks::<2>().0;
        let rises = frames
            .windows(2)
            .filter(|pair| pair[0][0] <= 0. && pair[1][0] > 0.)
            .count();
        // The end of G4, at 392 Hz, has 33 periods in 4096 frames. C4 has 22.
        assert!((31..=35).contains(&rises), "{duration}: {rises}");
    }

    // A removed take does not take the voice from a key either. Its note starts at frame 500.
    let (mut player, _) = prepare(20);
    let _progress = player.render(&mut pcm).unwrap();
    player
        .clear_take_overlay(OverlayTakeId::try_new(1).unwrap())
        .unwrap();
    let _outcome = player.monitor_note_on(MidiNote::new(67).unwrap(), vel(0.9));
    for _ in 0..40 {
        let _progress = player.render(&mut pcm).unwrap();
    }
    assert!(peak_abs(&pcm) > 0.01);

    // The note starts at frame 525. It must not take the voice from a key pressed later.
    let (mut player, _) = prepare(21);
    let _progress = player.render(&mut pcm).unwrap();
    let _progress = player.render(&mut pcm[..28]).unwrap();
    player.stop_playback().unwrap();
    let _outcome = player.monitor_note_on(MidiNote::new(67).unwrap(), vel(0.9));
    for _ in 0..40 {
        let _progress = player.render(&mut pcm).unwrap();
    }
    assert!(peak_abs(&pcm) > 0.01);
}

#[test]
fn a_seek_or_an_edit_leaves_the_other_notes_alone() {
    use perty_project::{
        authoring::operations::InstrumentProperty,
        document::AllocationMode::{self, Legato, Mono, Polyphonic},
    };
    // Each note is a take of its own.
    let prepare = |mode: AllocationMode, notes: &[(u64, u64, u8)]| {
        let (mut service, pattern, instrument) = open_subtractive_service(120., 960);
        let property = InstrumentProperty::AllocationMode(mode);
        let base = with_property(&mut service, instrument, property);
        let rate = DeviceSampleRate::DVD_QUALITY;
        let mut player =
            PatternLoopPlayback::prepare_pattern(&base, pattern, instrument, rate).unwrap();
        for (take, (start, duration, key)) in (1..).zip(notes) {
            let note = OverlayNote {
                start: ClipTick::new(*start),
                duration: TickSpan::new(*duration),
                pitch: MidiNote::new(*key).unwrap(),
                velocity: vel(0.9),
            };
            let _report = player
                .set_take_overlay(OverlayTakeId::try_new(take).unwrap(), vec![note])
                .unwrap();
        }
        player
    };
    let mut block = [0.; 512];

    // The upper note has the voice. A seek ends both notes, and the voice does not go back to
    // the lower one, whether the end of the upper one was queued already or not.
    for mode in [Mono, Legato] {
        for end in [20, 60] {
            let mut player = prepare(mode, &[(0, 70, 60), (4, end - 4, 67)]);
            let _progress = player.render(&mut block).unwrap();
            let _progress = player.render(&mut block).unwrap();
            player.seek(ClipTick::new(200)).unwrap();
            let mut pcm = vec![0.; 4096 * 2];
            let _progress = player.render(&mut pcm).unwrap();
            let rises = pcm
                .as_chunks::<2>()
                .0
                .windows(2)
                .filter(|pair| pair[0][0] <= 0. && pair[1][0] > 0.)
                .count();
            // 392 Hz has 33 periods in 4096 frames, and 262 Hz has 22.
            assert!((31..=35).contains(&rises), "{mode:?}, {end}: {rises}");
        }
    }

    // The first note starts at frame 6350 and ends with the block at frame 6400. It sounds the
    // same when another take is removed at that moment.
    let play = |edited: bool| {
        let mut player = prepare(Polyphonic, &[(254, 2, 60), (900, 10, 67)]);
        let mut block = [0.; 512];
        for _ in 0..25 {
            let _progress = player.render(&mut block).unwrap();
        }
        if edited {
            player
                .clear_take_overlay(OverlayTakeId::try_new(2).unwrap())
                .unwrap();
        }
        let mut pcm = vec![0.; 4096 * 2];
        let _progress = player.render(&mut pcm).unwrap();
        pcm
    };
    let plain = play(false);
    assert!(peak_abs(&plain) > 0.01);
    assert!(plain == play(true));
}
