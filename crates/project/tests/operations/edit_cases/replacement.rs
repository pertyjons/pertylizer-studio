//! Patch and song replacement.
use super::*;

#[test]
fn patch_replacement_preserves_owner_identities_and_refuses_dangling_references_atomically() {
    let mut f = routed();
    let draft = instrument_factory(&f).patch;
    let before = f.core.snapshot();
    let original = before.document().data().instruments[0].clone();
    let replace = || ProjectOperation::ReplaceInstrumentPatch {
        instrument: f.instrument,
        draft: Box::new(draft.clone()),
    };
    let result = f
        .core
        .execute(before.revision().expected(), AtomicEdit::single(replace()))
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(result.compile_impact(), CompileImpact::Plan);
    assert_eq!(result.created().len(), 3); // two nodes and one edge; no phantom graph ID
    let after = f.core.snapshot();
    let current = &after.document().data().instruments[0];
    assert_eq!(current.id, original.id);
    assert_eq!(current.patch.id, original.patch.id);
    assert_eq!(current.patch.graph.id, original.patch.graph.id);
    assert_eq!(current.channel, original.channel);
    assert_eq!(current.performance, original.performance);
    let node = current.patch.graph.nodes[0].id;
    let graph = current.patch.graph.id;
    let lane = f
        .core
        .execute(
            after.revision().expected(),
            AtomicEdit::single(ProjectOperation::Automation(AutomationEdit::Create(
                AutomationLaneDraft::Project {
                    target: absolute(node),
                    points: points(),
                },
            ))),
        )
        .unwrap();
    assert_eq!(lane.effect(), OperationEffect::Complete);
    let referenced = f.core.snapshot();
    let denied = f
        .core
        .execute(
            referenced.revision().expected(),
            AtomicEdit::single(replace()),
        )
        .unwrap();
    assert_unchanged(&f.core, &referenced, &denied);
    assert!(
        denied
            .diagnostics()
            .iter()
            .any(|d| d.code == DiagnosticCode::ReferenceInUse)
    );
    let lane = referenced.document().data().automation[0].id;
    let accepted = f
        .core
        .execute(
            referenced.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Delete(DeleteEntity::AutomationLane {
                    owner: AutomationLaneOwner::Project,
                    lane,
                }),
                replace(),
            ]),
        )
        .unwrap();
    assert_eq!(accepted.effect(), OperationEffect::Complete);
    assert_eq!(
        f.core.snapshot().document().data().instruments[0]
            .patch
            .graph
            .id,
        graph
    );
    assert!(
        !f.core.snapshot().document().data().instruments[0]
            .patch
            .graph
            .nodes
            .iter()
            .any(|n| n.id == node)
    );
    let current = f.core.snapshot();
    let stale = f
        .core
        .execute(before.revision().expected(), AtomicEdit::single(replace()))
        .unwrap();
    assert_unchanged(&f.core, &current, &stale);
}

fn song_reset(snapshot: &ProjectSnapshot) -> ProjectOperation {
    ProjectOperation::ResetSong(SongReset {
        name: "Replacement song".into(),
        tempo: perty_project::transport::TempoBpm::try_from(137.0).unwrap(),
        meter: snapshot.document().data().transport.default_meter,
        master_volume: LinearGain::try_from(Gain::UNITY).unwrap(),
    })
}
#[test]
fn song_replacement_publishes_new_arrangement_and_clears_old_bus_chains_as_one_revision() {
    let mut f = routed();
    let before = f.core.snapshot();
    let pattern = pattern_factory(&before);
    let mut track = match create_track() {
        ProjectOperation::CreateTrack(draft) => draft,
        _ => unreachable!(),
    };
    if let CreateTrack::Instrument { instrument, .. } = &mut track {
        *instrument = Some(f.instrument);
    }
    let replacement = AtomicEdit::new(vec![
        song_reset(&before),
        ProjectOperation::CreatePattern(pattern),
        ProjectOperation::CreateTrack(track),
        ProjectOperation::PlaceClip(PlaceClip {
            source: ClipSource::LocalPattern {
                pattern: OperationPosition::new(1),
                transpose: Transpose::try_from(perty_core::Semitones::ZERO).unwrap(),
                gain: LinearGain::try_from(Gain::UNITY).unwrap(),
            },
            track: TrackTarget::CreatedBy(OperationPosition::new(2)),
            start: SongTick::new(0),
            length_override: None,
            loop_mode: LoopMode::Clip,
            node_bindings: vec![],
        }),
    ]);
    let result = f
        .core
        .execute(before.revision().expected(), replacement)
        .unwrap();
    assert_eq!(
        result.effect(),
        OperationEffect::Complete,
        "{:?}",
        result.diagnostics()
    );
    assert_eq!(f.core.history().len(), 1);
    assert_eq!(result.compile_impact(), CompileImpact::Plan);
    assert!(result.affected().contains(&AffectedReference::Song));
    let after = f.core.snapshot();
    let data = after.document().data();
    assert_eq!(data.metadata.name, "Replacement song");
    assert_eq!(data.transport.default_tempo.as_f64(), 137.0);
    assert!(data.returns.is_empty());
    assert!(data.master.effects.nodes.is_empty());
    assert!(data.master.effect_order.is_empty());
    assert_eq!(data.master.id, before.document().data().master.id);
    assert_eq!(data.instruments, before.document().data().instruments);
    assert_eq!(data.sampling, before.document().data().sampling);
    assert_eq!(
        (
            data.patterns.len(),
            data.tracks.len(),
            data.placements.len()
        ),
        (1, 1, 1)
    );
    assert_ne!(data.patterns[0].id, before.document().data().patterns[0].id);
    assert_ne!(data.tracks[0].id(), before.document().data().tracks[0].id());
    assert!(data.automation_clips.is_empty());
    assert!(data.automation.is_empty());
    let stale = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(song_reset(&before)),
        )
        .unwrap();
    assert_unchanged(&f.core, &after, &stale);
    assert_compound_history_round_trip(&mut f.core, &before, &after);
}

#[test]
fn song_replacement_invalid_final_placement_rolls_back_reset_factories_and_identity_allocation() {
    let mut f = routed();
    let before = f.core.snapshot();
    let result = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                song_reset(&before),
                ProjectOperation::CreatePattern(pattern_factory(&before)),
                ProjectOperation::PlaceClip(PlaceClip {
                    source: ClipSource::LocalPattern {
                        pattern: OperationPosition::new(1),
                        transpose: Transpose::try_from(perty_core::Semitones::ZERO).unwrap(),
                        gain: LinearGain::try_from(Gain::UNITY).unwrap(),
                    },
                    track: TrackTarget::Existing(before.document().data().tracks[0].id()),
                    start: SongTick::new(0),
                    length_override: None,
                    loop_mode: LoopMode::Clip,
                    node_bindings: vec![],
                }),
            ]),
        )
        .unwrap();
    assert_unchanged(&f.core, &before, &result);
    let misplaced = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![create_track(), song_reset(&before)]),
        )
        .unwrap();
    assert_unchanged(&f.core, &before, &misplaced);
}

#[test]
fn patch_replacement_refuses_staged_children_as_invalid_intent_without_publication() {
    let mut f = routed();
    let draft = instrument_factory(&f).patch;
    let instrument = f.instrument;
    let replace = || ProjectOperation::ReplaceInstrumentPatch {
        instrument,
        draft: Box::new(draft.clone()),
    };
    let seed = f
        .core
        .execute(
            f.core.snapshot().revision().expected(),
            AtomicEdit::single(replace()),
        )
        .unwrap();
    assert_eq!(seed.effect(), OperationEffect::Complete);
    let before = f.core.snapshot();
    let graph = &before.document().data().instruments[0].patch.graph;
    let history_units = f.core.history().len();
    let position = f.core.history_position();
    let cases = [
        vec![
            ProjectOperation::AddNode {
                graph: GraphTarget::Existing(graph.id),
                draft: draft.graph.nodes[0].clone(),
            },
            replace(),
        ],
        vec![replace(), replace()],
        vec![
            ProjectOperation::Graph(GraphEdit::Connect(GraphConnection {
                graph: graph.id,
                from: GraphEndpoint {
                    node: graph.nodes[1].id,
                    port: port("out"),
                },
                to: GraphEndpoint {
                    node: graph.nodes[0].id,
                    port: port("in"),
                },
            })),
            replace(),
        ],
    ];
    for operations in cases {
        let denied = f
            .core
            .execute(before.revision().expected(), AtomicEdit::new(operations))
            .unwrap();
        assert_unchanged(&f.core, &before, &denied);
        assert_eq!(
            denied.diagnostics()[0].code,
            DiagnosticCode::InvalidOperation
        );
        assert_eq!(
            denied.diagnostics()[0].path,
            DiagnosticPath::Operation(OperationPosition::new(1))
        );
        assert_eq!(f.core.history().len(), history_units);
        assert_eq!(f.core.history_position(), position);
    }
    // Refusal does not consume persistent IDs or prevent an ordinary retry.
    let retry = f
        .core
        .execute(before.revision().expected(), AtomicEdit::single(replace()))
        .unwrap();
    assert_eq!(retry.effect(), OperationEffect::Complete);
    assert_eq!(
        retry.created()[0].ordinal().as_u64(),
        before.document().data().allocation.high_water().as_u64() + 1
    );
}
