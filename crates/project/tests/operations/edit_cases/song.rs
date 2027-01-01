//! The name of the song and the tempo it starts with.
use super::*;
use perty_project::transport::{TempoBpm, TempoChange, TempoShape};

fn bpm(value: f64) -> TempoBpm {
    TempoBpm::try_from(value).unwrap()
}

#[test]
fn the_song_name_and_its_first_tempo_change_and_return_with_undo() {
    let at = |quarters| SongTick::new(quarters * SongTick::TICKS_PER_QUARTER);
    let change = |quarters, value| TempoChange {
        at: at(quarters),
        bpm: bpm(value),
        shape: TempoShape::Step,
    };
    for changes in [
        vec![change(4, 90.0)],
        vec![change(0, 100.0), change(4, 90.0)],
    ] {
        let (mut candidate, assets, _, _) = fixture();
        candidate.transport.tempo_changes = changes;
        let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
            .open(candidate, assets)
            .unwrap();
        let mut core = ApplicationCore::new(owner, limits()).unwrap();
        let before = core.snapshot();
        let operations = [
            ProjectOperation::SetSongName("Another song".into()),
            ProjectOperation::SetSongTempo(bpm(133.5)),
        ];
        let edit = AtomicEdit::new(operations.into());
        let expected = before.revision().expected();
        let result = core.execute(expected, edit.clone()).unwrap();
        assert_eq!(result.effect(), OperationEffect::Complete);
        assert_eq!(result.affected(), &[AffectedReference::Song]);
        let after = core.snapshot();
        let mut expected = before.document().candidate();
        expected.metadata.name = "Another song".into();
        expected.transport.default_tempo = bpm(133.5);
        if let [first, _] = &mut expected.transport.tempo_changes[..] {
            first.bpm = bpm(133.5);
        }
        assert_eq!(after.document().data(), &expected);
        assert_eq!(expected.transport.start_tempo(), bpm(133.5));

        let equal = core.execute(after.revision().expected(), edit).unwrap();
        assert_unchanged(&core, &after, &equal);
        assert_compound_history_round_trip(&mut core, &before, &after);
    }
}

#[test]
fn a_section_is_made_changed_and_removed_with_undo() {
    use perty_project::{
        authoring::operations::SectionDraft,
        transport::{SectionKind, SectionLength},
    };
    let (mut candidate, assets, _, _) = fixture();
    candidate.transport.sections.clear();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    let mut core = ApplicationCore::new(owner, limits()).unwrap();
    let draft = |name: &str, kind, start| SectionDraft {
        name: name.into(),
        kind,
        start: SongTick::new(start),
        length: SectionLength::try_from(3840).unwrap(),
        color: perty_project::values::ProjectColor::new([1, 2, 3, 255]),
    };
    let verse = draft("", SectionKind::Verse, 7680);
    let intro = draft("Start", SectionKind::Intro, 0);
    let empty = core.snapshot();
    let make = AtomicEdit::new(vec![
        ProjectOperation::CreateSection(verse.clone()),
        ProjectOperation::CreateSection(intro.clone()),
    ]);
    let made = (core.execute(empty.revision().expected(), make)).unwrap();
    assert_eq!((made.created().len(), made.affected().len()), (2, 2));
    let after = core.snapshot();
    // They are kept in the order of the song.
    let sections = after.document().data().transport.sections.clone();
    let drafts: Vec<_> = sections.iter().map(SectionDraft::from).collect();
    assert_eq!(drafts, [intro, verse.clone()]);
    assert_eq!(sections[0].end(), SongTick::new(3840));
    assert_compound_history_round_trip(&mut core, &empty, &after);

    // Moving the first one behind the other changes their order.
    let moved = draft("Ending", SectionKind::Outro, 11_520);
    let before = core.snapshot();
    let edit = |draft: &SectionDraft| {
        AtomicEdit::single(ProjectOperation::SetSection {
            section: sections[0].id,
            draft: draft.clone(),
        })
    };
    let result = (core.execute(before.revision().expected(), edit(&moved))).unwrap();
    assert_eq!(result.affected().len(), 1);
    let after = core.snapshot();
    let drafts = |snapshot: &ProjectSnapshot| -> Vec<_> {
        let sections = &snapshot.document().data().transport.sections;
        sections.iter().map(SectionDraft::from).collect()
    };
    assert_eq!(drafts(&after), [verse.clone(), moved.clone()]);
    let equal = (core.execute(after.revision().expected(), edit(&moved))).unwrap();
    assert_unchanged(&core, &after, &equal);
    assert_compound_history_round_trip(&mut core, &before, &after);

    // A section cannot end later than a song can count.
    let late = draft("", SectionKind::Solo, u64::MAX);
    let current = core.snapshot();
    let refused = (core.execute(current.revision().expected(), edit(&late))).unwrap();
    assert_unchanged(&core, &current, &refused);
    assert!(!refused.diagnostics().is_empty());

    let remove = AtomicEdit::single(ProjectOperation::Delete(DeleteEntity::Section(
        sections[0].id,
    )));
    let removed = core.execute(current.revision().expected(), remove.clone());
    assert_eq!(removed.unwrap().effect(), OperationEffect::Complete);
    let after = core.snapshot();
    assert_eq!(drafts(&after), [verse]);
    assert_compound_history_round_trip(&mut core, &current, &after);
    let current = core.snapshot();
    for gone in [remove, edit(&moved)] {
        let refused = (core.execute(current.revision().expected(), gone)).unwrap();
        assert_unchanged(&core, &current, &refused);
        let code = refused.diagnostics()[0].code;
        assert_eq!(code, DiagnosticCode::ReferenceMissing);
    }
}
