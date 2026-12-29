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
        FadeHeard,
    }
    for between in [
        Between::Nothing,
        Between::SecondStop,
        Between::Panic,
        Between::FadeHeard,
    ] {
        let (mut service, pattern, instrument) = open_subtractive_service(120., 960);
        let base = service.read().snapshot().clone();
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
        let _progress = player.render(&mut pcm).unwrap();
        if between != Between::FadeHeard {
            player.stop_playback().unwrap();
        }
        player.seek(ClipTick::new(100)).unwrap();
        let up = Transpose::try_from(Semitones::new(12.0).unwrap()).unwrap();
        let next = with_property(&mut service, instrument, InstrumentProperty::Transpose(up));
        player
            .replace_running(&next, &std::collections::BTreeMap::new())
            .unwrap();
        match between {
            Between::Nothing => {
                let _progress = player.render(&mut pcm).unwrap();
                assert!(!player.is_replacing());
            }
            Between::SecondStop => player.stop_playback().unwrap(),
            Between::Panic => player.panic().unwrap(),
            Between::FadeHeard => {
                let _progress = player.render(&mut pcm[..40]).unwrap();
                assert!(player.is_replacing());
                player.stop_playback().unwrap();
                let _progress = player.render(&mut pcm).unwrap();
                assert!(!player.is_replacing());
            }
        }
        player.resume_playback().unwrap();
        let _progress = player.render(&mut pcm).unwrap();
        // A stop ends a note that has sounded, and going on does not start it again.
        let expected = if between == Between::FadeHeard { 1 } else { 2 };
        assert_eq!(player.active_sequenced_notes(), expected, "{between:?}");
    }
}
