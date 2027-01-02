//! The name of the song, its tempo, its meter and its sections.
use super::*;
use perty_project::transport::{
    BeatDenominator, BeatsPerBar, Meter, MeterChange, TempoBpm, TempoChange, TempoShape,
};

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
fn tempo_changes_are_set_together_with_undo() {
    let point = |quarters, value, shape| TempoChange {
        at: SongTick::new(quarters * SongTick::TICKS_PER_QUARTER),
        bpm: bpm(value),
        shape,
    };
    let (mut candidate, assets, _, _) = fixture();
    candidate.transport.default_tempo = bpm(110.0);
    candidate.transport.tempo_changes.clear();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    let mut core = ApplicationCore::new(owner, limits()).unwrap();
    let points = |core: &ApplicationCore| {
        let snapshot = core.snapshot();
        snapshot.document().data().transport.tempo_points()
    };
    assert_eq!(points(&core), [point(0, 110.0, TempoShape::Step)]);
    for next in [
        vec![
            point(0, 100.0, TempoShape::Step),
            point(4, 90.0, TempoShape::LinearPeriod),
            point(8, 140.0, TempoShape::Step),
        ],
        vec![
            point(0, 100.0, TempoShape::LinearPeriod),
            point(6, 90.0, TempoShape::Step),
        ],
        vec![point(0, 120.0, TempoShape::Step)],
    ] {
        let before = core.snapshot();
        let edit = AtomicEdit::single(ProjectOperation::SetTempoPoints(next.clone()));
        let result = core.execute(before.revision().expected(), edit.clone());
        assert_eq!(result.unwrap().affected(), &[AffectedReference::Song]);
        let after = core.snapshot();
        assert_eq!(points(&core), next);
        let transport = &after.document().data().transport;
        assert_eq!(transport.default_tempo, next[0].bpm);
        let equal = core.execute(after.revision().expected(), edit).unwrap();
        assert_unchanged(&core, &after, &equal);
        assert_compound_history_round_trip(&mut core, &before, &after);
    }

    let current = core.snapshot();
    for refused in [
        vec![],
        vec![point(1, 100.0, TempoShape::Step)],
        vec![
            point(0, 100.0, TempoShape::Step),
            point(0, 90.0, TempoShape::Step),
        ],
        vec![
            point(0, 100.0, TempoShape::Step),
            point(4, 90.0, TempoShape::Step),
            point(4, 80.0, TempoShape::Step),
        ],
    ] {
        let edit = AtomicEdit::single(ProjectOperation::SetTempoPoints(refused));
        let result = core.execute(current.revision().expected(), edit).unwrap();
        assert_unchanged(&core, &current, &result);
        assert!(!result.diagnostics().is_empty());
    }
}

#[test]
fn meter_changes_are_set_together_with_undo() {
    let point = |quarters, beats, unit| MeterChange {
        at: SongTick::new(quarters * SongTick::TICKS_PER_QUARTER),
        meter: Meter {
            numerator: BeatsPerBar::try_from(beats).unwrap(),
            denominator: BeatDenominator::try_from(unit).unwrap(),
        },
    };
    let (mut candidate, assets, _, _) = fixture();
    candidate.transport.default_meter = point(0, 4, 4).meter;
    candidate.transport.meter_changes.clear();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    let mut core = ApplicationCore::new(owner, limits()).unwrap();
    let points = |core: &ApplicationCore| {
        let snapshot = core.snapshot();
        snapshot.document().data().transport.meter_points()
    };
    assert_eq!(points(&core), [point(0, 4, 4)]);
    for next in [
        vec![point(0, 4, 4), point(8, 3, 4), point(14, 7, 8)],
        vec![point(0, 6, 8)],
    ] {
        let before = core.snapshot();
        let edit = AtomicEdit::single(ProjectOperation::SetMeterPoints(next.clone()));
        let result = core.execute(before.revision().expected(), edit.clone());
        assert_eq!(result.unwrap().affected(), &[AffectedReference::Song]);
        let after = core.snapshot();
        assert_eq!(points(&core), next);
        let transport = &after.document().data().transport;
        assert_eq!(transport.default_meter, next[0].meter);
        assert_eq!(transport.meter_changes, next[1..]);
        let equal = core.execute(after.revision().expected(), edit).unwrap();
        assert_unchanged(&core, &after, &equal);
        assert_compound_history_round_trip(&mut core, &before, &after);
    }

    let current = core.snapshot();
    for refused in [
        vec![],
        vec![point(1, 3, 4)],
        vec![point(0, 4, 4), point(0, 3, 4)],
        vec![point(0, 4, 4), point(4, 3, 4), point(4, 2, 4)],
    ] {
        let edit = AtomicEdit::single(ProjectOperation::SetMeterPoints(refused));
        let result = core.execute(current.revision().expected(), edit).unwrap();
        assert_unchanged(&core, &current, &result);
        assert!(!result.diagnostics().is_empty());
    }
}

#[test]
fn a_loop_is_set_changed_and_removed_with_undo() {
    use perty_project::transport::TransportLoop;
    let (mut candidate, assets, _, _) = fixture();
    candidate.transport.loop_region = None;
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    let mut core = ApplicationCore::new(owner, limits()).unwrap();
    let region = |start, end, enabled| {
        Some(TransportLoop {
            start: SongTick::new(start),
            end: SongTick::new(end),
            enabled,
        })
    };
    for next in [region(0, 3840, true), region(960, 1920, false), None] {
        let before = core.snapshot();
        let edit = AtomicEdit::single(ProjectOperation::SetLoop(next));
        let result = core.execute(before.revision().expected(), edit.clone());
        assert_eq!(result.unwrap().affected(), &[AffectedReference::Song]);
        let after = core.snapshot();
        assert_eq!(after.document().data().transport.loop_region, next);
        let equal = core.execute(after.revision().expected(), edit).unwrap();
        assert_unchanged(&core, &after, &equal);
        assert_compound_history_round_trip(&mut core, &before, &after);
    }
    let current = core.snapshot();
    let edit = AtomicEdit::single(ProjectOperation::SetLoop(region(960, 960, true)));
    let result = core.execute(current.revision().expected(), edit).unwrap();
    assert_unchanged(&core, &current, &result);
    assert!(!result.diagnostics().is_empty());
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
    let drafts = |snapshot: &ProjectSnapshot| -> Vec<_> {
        let sections = &snapshot.document().data().transport.sections;
        sections.iter().map(SectionDraft::from).collect()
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
    assert_eq!(drafts(&after), [intro, verse.clone()]);
    let sections = after.document().data().transport.sections.clone();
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
