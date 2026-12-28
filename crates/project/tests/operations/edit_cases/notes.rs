//! Note, pattern and placement edits.
use super::*;

#[test]
fn note_pitch_edits_require_exact_pattern_ownership_and_preserve_other_note_values() {
    let (mut candidate, assets, _, _) = fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let other_pattern = batch.allocate().unwrap();
    let mut other = candidate.patterns[0].clone();
    other.id = other_pattern;
    other.notes.clear();
    other.note_order.clear();
    candidate.patterns.push(other);
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    let mut core = ApplicationCore::new(owner, limits()).unwrap();
    let before = core.snapshot();
    let pattern = before.document().data().patterns[0].id;
    let note = before.document().data().patterns[0].notes[0].id;
    let pitch = perty_core::MidiNote::new(72_u8).unwrap();
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::SetNotePitch {
                pattern: other_pattern,
                note,
                pitch,
            }),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    assert_eq!(
        refused.diagnostics()[0].path,
        DiagnosticPath::Entity(EntityIdentity::of(note))
    );
    let changed = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::SetNotePitch {
                pattern,
                note,
                pitch,
            }),
        )
        .unwrap();
    assert_eq!(changed.effect(), OperationEffect::Complete);
    assert_eq!(changed.compile_impact(), CompileImpact::Plan);
    assert_eq!(
        changed.affected(),
        &[AffectedReference::Entity(EntityIdentity::of(note))]
    );
    assert!(changed.created().is_empty());
    let after = core.snapshot();
    let mut restored = after.document().data().patterns[0].notes[0].clone();
    restored.pitch = before.document().data().patterns[0].notes[0].pitch;
    assert_eq!(restored, before.document().data().patterns[0].notes[0]);
    assert_eq!(
        after.document().data().patterns[0].note_order,
        before.document().data().patterns[0].note_order
    );
    let unchanged = core
        .execute(
            after.revision().expected(),
            AtomicEdit::single(ProjectOperation::SetNotePitch {
                pattern,
                note,
                pitch,
            }),
        )
        .unwrap();
    assert_unchanged(&core, &after, &unchanged);
    assert!(unchanged.diagnostics().is_empty());
}
#[test]
fn note_replacement_pattern_shortening_and_explicit_editor_cleanup_preserve_authored_data() {
    let (mut core, _, _) = core(limits());
    let before = core.snapshot();
    let pattern = before.document().data().patterns[0].id;
    let note = before.document().data().patterns[0].notes[0].id;
    let lane = perty_project::editor::VoiceLaneIndex::new(1);
    let editor = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Editor(EditorEdit::SetNoteLane {
                note,
                lane: Some(lane),
            })),
        )
        .unwrap();
    assert_eq!(editor.effect(), OperationEffect::Complete);
    assert_eq!(editor.compile_impact(), CompileImpact::None);
    assert_eq!(editor.affected(), &[AffectedReference::ProjectEditor]);
    let snapshot = core.snapshot();
    let mut draft = note_factory(&snapshot.document().data().patterns[0].notes[0]);
    draft.start = perty_project::notes::ClipTick::new(4000);
    draft.pitch = perty_core::MidiNote::new(79_u8).unwrap();
    let edited = core
        .execute(
            snapshot.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Musical(MusicalEdit::ReplaceNote {
                    pattern: PatternTarget::Existing(pattern),
                    note,
                    draft: draft.clone(),
                }),
                ProjectOperation::Musical(MusicalEdit::SetPatternProperties {
                    pattern: PatternTarget::Existing(pattern),
                    properties: PatternProperties {
                        name: "Shortened".into(),
                        description: "Hidden onset retained".into(),
                        length: perty_project::patterns::ClipLength::try_from(32).unwrap(),
                        note_graph: snapshot.document().data().patterns[0].note_graph,
                    },
                }),
            ]),
        )
        .unwrap();
    assert_eq!(edited.effect(), OperationEffect::Complete);
    let snapshot = core.snapshot();
    let actual = &snapshot.document().data().patterns[0].notes[0];
    assert_eq!(actual.start, draft.start);
    assert_eq!(actual.pitch, draft.pitch);
    assert_eq!(actual.glide, draft.glide);
    assert_eq!(actual.expression, draft.expression);
    assert_eq!(actual.ornament, draft.ornament);
    let denied = core
        .execute(
            snapshot.revision().expected(),
            AtomicEdit::single(ProjectOperation::Delete(DeleteEntity::Note {
                pattern,
                note,
            })),
        )
        .unwrap();
    assert_unchanged(&core, &snapshot, &denied);
    assert_eq!(denied.diagnostics()[0].code, DiagnosticCode::ReferenceInUse);
    let deleted = core
        .execute(
            snapshot.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Delete(DeleteEntity::Note { pattern, note }),
                ProjectOperation::Editor(EditorEdit::SetNoteLane { note, lane: None }),
            ]),
        )
        .unwrap();
    assert_eq!(deleted.effect(), OperationEffect::Complete);
    assert!(
        deleted
            .affected()
            .contains(&AffectedReference::ProjectEditor)
    );
    assert!(
        core.snapshot().document().data().patterns[0]
            .notes
            .is_empty()
    );
    assert!(
        core.snapshot().document().data().patterns[0]
            .note_order
            .is_empty()
    );
}
#[test]
fn pattern_deletion_requires_placement_cleanup_and_keeps_the_allocation_floor() {
    let (mut core, _, _) = core(limits());
    let before = core.snapshot();
    let pattern = before.document().data().patterns[0].id;
    let denied = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Delete(DeleteEntity::Pattern(pattern))),
        )
        .unwrap();
    assert_unchanged(&core, &before, &denied);
    assert_eq!(denied.diagnostics()[0].code, DiagnosticCode::ReferenceInUse);
    let placement = before.document().data().placements[0].id();
    let removed = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Delete(DeleteEntity::Placement(placement)),
                ProjectOperation::Delete(DeleteEntity::Pattern(pattern)),
            ]),
        )
        .unwrap();
    assert_eq!(removed.effect(), OperationEffect::Complete);
    assert!(core.snapshot().document().data().patterns.is_empty());
    assert_eq!(
        core.snapshot().document().data().allocation,
        before.document().data().allocation
    );
}

#[test]
fn placement_retiming_preserves_identity_and_refuses_overflow() {
    use perty_project::timeline::Placement;
    let (mut core, _, _) = core(limits());
    let before = core.snapshot();
    let track = before.document().data().tracks[0].id();
    let initial = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(placement(&before, TrackTarget::Existing(track))),
        )
        .unwrap();
    assert_eq!(initial.effect(), OperationEffect::Complete);
    let placed = core.snapshot();
    let Placement::Pattern(p) = placed.document().data().placements.last().unwrap() else {
        panic!()
    };
    let edit = |start| {
        AtomicEdit::single(ProjectOperation::Musical(MusicalEdit::SetPlacement {
            placement: p.id,
            track,
            start: SongTick::new(start),
            length_override: Some(perty_project::notes::TickSpan::new(1920)),
            loop_mode: LoopMode::Repeat,
            transpose: p.transpose,
            gain: p.gain,
        }))
    };
    let invalid = core
        .execute(placed.revision().expected(), edit(u64::MAX))
        .unwrap();
    assert_unchanged(&core, &placed, &invalid);
    let result = core
        .execute(placed.revision().expected(), edit(3840))
        .unwrap();
    assert_eq!(result.compile_impact(), CompileImpact::Plan);
    assert!(result.created().is_empty());
    let moved = core.snapshot();
    let Placement::Pattern(q) = moved.document().data().placements.last().unwrap() else {
        panic!()
    };
    assert_eq!(q.id, p.id);
    assert_eq!(q.pattern, p.pattern);
    assert_eq!(q.start, SongTick::new(3840));
    assert_eq!(q.loop_mode, LoopMode::Repeat);
}

#[test]
fn a_note_is_added_with_its_voice_in_one_edit() {
    let (candidate, assets, _, _) = fixture();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    let mut core = ApplicationCore::new(owner, limits()).unwrap();
    let before = core.snapshot();
    let pattern = &before.document().data().patterns[0];
    let source = &pattern.notes[0];
    let lane = perty_project::editor::VoiceLaneIndex::new(3);
    let added = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::AddNoteInLane {
                pattern: PatternTarget::Existing(pattern.id),
                draft: NoteDraft {
                    start: source.start,
                    duration: source.duration,
                    pitch: source.pitch,
                    velocity: source.velocity,
                    legato: false,
                    glide: None,
                    expression: None,
                    ornament: None,
                    note_graph: None,
                },
                lane,
            }),
        )
        .unwrap();
    assert!(added.diagnostics().is_empty());
    let after = core.snapshot();
    let data = after.document().data();
    let note = *data.patterns[0].note_order.last().unwrap();
    assert_ne!(Some(&note), pattern.note_order.last());
    let given = data.editor.note_lanes.iter().find(|l| l.note == note);
    assert_eq!(given.unwrap().lane, lane);
    // The new note is the only change of the pattern.
    let mut rest = data.patterns[0].clone();
    rest.notes.retain(|n| n.id != note);
    rest.note_order.retain(|id| *id != note);
    assert_eq!(rest, *pattern);
}
