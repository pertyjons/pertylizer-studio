//! Recorded note replacement.
use super::*;

#[test]
fn recorded_note_replace_is_onset_only_and_preserves_crossing_notes_and_tie_order() {
    let (mut core, _, _) = core(limits());
    let initial = core.snapshot();
    let pattern = initial.document().data().patterns[0].id;
    let original = initial.document().data().patterns[0].notes[0].clone();
    let window = NoteCommitWindow::new(
        perty_project::notes::ClipTick::new(0),
        perty_project::notes::ClipTick::new(200),
    )
    .unwrap();
    let drafts = [0, 25, 50, 100]
        .into_iter()
        .map(|start| RecordedNoteDraft {
            start: perty_project::notes::ClipTick::new(start),
            duration: perty_project::notes::TickSpan::new(150),
            pitch: perty_core::midi::MidiNote::new(60_u8).unwrap(),
            velocity: original.velocity,
        })
        .collect();
    let inserted = core
        .execute(
            initial.revision().expected(),
            AtomicEdit::single(ProjectOperation::CommitNotes(NoteCommit {
                pattern,
                window,
                mode: NoteCommitMode::Overdub,
                notes: drafts,
            })),
        )
        .unwrap();
    assert_eq!(inserted.effect(), OperationEffect::Complete);
    assert_eq!(inserted.created().len(), 4);
    let before = core.snapshot();
    let keep: Vec<_> = before.document().data().patterns[0]
        .notes
        .iter()
        .filter(|n| n.start.as_u64() < 25 || n.start.as_u64() >= 100)
        .cloned()
        .collect();
    let mut expected_order = before.document().data().patterns[0].note_order.clone();
    let removed: BTreeSet<_> = before.document().data().patterns[0]
        .notes
        .iter()
        .filter(|n| n.start.as_u64() >= 25 && n.start.as_u64() < 100)
        .map(|n| n.id)
        .collect();
    expected_order.retain(|id| !removed.contains(id));
    let window = NoteCommitWindow::new(
        perty_project::notes::ClipTick::new(25),
        perty_project::notes::ClipTick::new(100),
    )
    .unwrap();
    let draft = RecordedNoteDraft {
        start: perty_project::notes::ClipTick::new(50),
        duration: perty_project::notes::TickSpan::new(200),
        pitch: perty_core::midi::MidiNote::new(72_u8).unwrap(),
        velocity: original.velocity,
    };
    let committed = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::CommitNotes(NoteCommit {
                pattern,
                window,
                mode: NoteCommitMode::Replace,
                notes: vec![draft.clone(), draft],
            })),
        )
        .unwrap();
    assert_eq!(committed.effect(), OperationEffect::Complete);
    assert_eq!(committed.created().len(), 2);
    let after = core.snapshot();
    let actual = &after.document().data().patterns[0];
    for note in keep {
        assert!(actual.notes.contains(&note));
    }
    assert!(actual.notes.iter().all(|n| !removed.contains(&n.id)));
    assert_eq!(&actual.note_order[..expected_order.len()], expected_order);
    assert_eq!(actual.note_order.len(), expected_order.len() + 2);
    assert!(
        actual
            .notes
            .iter()
            .filter(|n| n.pitch == perty_core::midi::MidiNote::new(72_u8).unwrap())
            .all(|n| !n.legato
                && n.glide.is_none()
                && n.expression.is_none()
                && n.ornament.is_none()
                && n.note_graph.is_none())
    );
}
#[test]
fn recorded_note_replace_retained_editor_references_and_invalid_insertions_refuse_atomically() {
    let (mut core, _, _) = core(limits());
    let before = core.snapshot();
    let pattern = before.document().data().patterns[0].id;
    let note = before.document().data().patterns[0].notes[0].clone();
    let pinned = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Editor(EditorEdit::SetNoteLane {
                note: note.id,
                lane: Some(perty_project::editor::VoiceLaneIndex::new(0)),
            })),
        )
        .unwrap();
    assert_eq!(pinned.effect(), OperationEffect::Complete);
    let before = core.snapshot();
    let window = NoteCommitWindow::new(
        note.start,
        perty_project::notes::ClipTick::new(note.start.as_u64() + 10),
    )
    .unwrap();
    let commit = NoteCommit {
        pattern,
        window,
        mode: NoteCommitMode::Replace,
        notes: vec![RecordedNoteDraft {
            start: note.start,
            duration: perty_project::notes::TickSpan::new(20),
            pitch: note.pitch,
            velocity: note.velocity,
        }],
    };
    let denied = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::CommitNotes(commit)),
        )
        .unwrap();
    assert_unchanged(&core, &before, &denied);
    assert_eq!(denied.diagnostics()[0].code, DiagnosticCode::ReferenceInUse);
    let denied = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::CommitNotes(NoteCommit {
                pattern,
                window,
                mode: NoteCommitMode::Overdub,
                notes: vec![RecordedNoteDraft {
                    start: window.end(),
                    duration: perty_project::notes::TickSpan::new(0),
                    pitch: note.pitch,
                    velocity: note.velocity,
                }],
            })),
        )
        .unwrap();
    assert_unchanged(&core, &before, &denied);
    let empty = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::CommitNotes(NoteCommit {
                pattern,
                window,
                mode: NoteCommitMode::Overdub,
                notes: vec![],
            })),
        )
        .unwrap();
    assert_unchanged(&core, &before, &empty);
    assert!(empty.diagnostics().is_empty());
}

#[test]
fn recorded_replace_refuses_to_discard_a_same_transaction_creation_as_an_invalid_intent() {
    let (mut core, _, _) = core(limits());
    let before = core.snapshot();
    let pattern = &before.document().data().patterns[0];
    let note = &pattern.notes[0];
    let window = NoteCommitWindow::new(
        note.start,
        perty_project::notes::ClipTick::new(note.start.as_u64() + 1),
    )
    .unwrap();
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::AddNote {
                    pattern: PatternTarget::Existing(pattern.id),
                    draft: note_factory(note),
                },
                ProjectOperation::CommitNotes(NoteCommit {
                    pattern: pattern.id,
                    window,
                    mode: NoteCommitMode::Replace,
                    notes: vec![],
                }),
            ]),
        )
        .unwrap();
    assert_unchanged(&core, &before, &result);
    assert_eq!(
        result.diagnostics()[0].code,
        DiagnosticCode::InvalidOperation
    );
    assert!(core.history().is_empty());
}
