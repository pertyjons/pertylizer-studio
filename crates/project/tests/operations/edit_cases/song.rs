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
