use super::{
    gesture::{Gesture, proposal},
    *,
};
use crate::components::interval::Zone;

const BARS: u64 = BAR.as_u64();

fn section(id: u64, start: u64, end: u64) -> Result<Section, Error> {
    Ok(Section {
        id: SectionId::try_from(id)?,
        name: String::new(),
        kind: SectionKind::Verse,
        start: SongTick::new(start),
        length: SectionLength::try_from(end - start)?,
        color: color(SectionKind::Verse),
    })
}

#[test]
fn a_drag_keeps_sections_apart() -> Result<(), Error> {
    // Bars 1-2 and bars 5-8, counted from 1.
    let [first, second] = [section(1, 0, 2 * BARS)?, section(2, 4 * BARS, 8 * BARS)?];
    let (a, b) = (first.id, second.id);
    let all = [first, second];
    let span = |gesture, from, to| {
        proposal(&all, gesture, from, to)
            .map(|(start, end)| (start.as_u64() / BARS, end.as_u64() / BARS))
    };
    let free = Gesture::Create(SongTick::new(3 * BARS + 100));
    assert_eq!(span(free, 3, 2), Ok((2, 4)));
    // Drawing stops at the neighbours.
    assert_eq!(span(free, 3, 9), Ok((3, 4)));
    assert_eq!(span(free, 3, 0), Ok((2, 4)));
    assert_eq!(
        span(Gesture::Create(SongTick::new(9 * BARS)), 9, 11),
        Ok((9, 12))
    );

    assert_eq!(span(Gesture::Edit(b, Zone::Body), 5, 4), Ok((3, 7)));
    assert_eq!(
        span(Gesture::Edit(b, Zone::Body), 5, 2),
        Err("Another section is there")
    );
    assert_eq!(span(Gesture::Edit(a, Zone::Body), 1, 9), Ok((8, 10)));
    assert_eq!(span(Gesture::Edit(a, Zone::Body), 1, 0), Ok((0, 2)));

    assert_eq!(span(Gesture::Edit(a, Zone::End), 1, 7), Ok((0, 4)));
    assert_eq!(span(Gesture::Edit(b, Zone::End), 7, 0), Ok((4, 5)));
    assert_eq!(span(Gesture::Edit(b, Zone::Start), 4, 0), Ok((2, 8)));
    assert_eq!(span(Gesture::Edit(b, Zone::Start), 4, 11), Ok((7, 8)));
    Ok(())
}

#[test]
fn a_type_names_and_colors_a_section_that_has_neither() -> Result<(), Error> {
    let mut verse = section(1, 0, BARS)?;
    assert_eq!(title(&verse), "Verse");
    let chorus = retyped(&verse, SectionKind::Chorus);
    assert_eq!(chorus.color, color(SectionKind::Chorus));
    verse.name = "First".into();
    verse.color = ProjectColor::new([1, 2, 3, 255]);
    assert_eq!(title(&verse), "First");
    let chorus = retyped(&verse, SectionKind::Chorus);
    assert_eq!((chorus.color, chorus.name.as_str()), (verse.color, "First"));
    Ok(())
}

#[test]
fn bars_are_not_typed_in_another_meter() -> Result<(), Error> {
    for (beats, accepted) in [(4, true), (3, false)] {
        let mut data = crate::song::Song::fixture()?;
        data["transport"]["default_meter"]["numerator"] = beats.into();
        let song = crate::song::Song::of(serde_json::from_value(data)?)?;
        let snapshot = song.core.snapshot();
        let id = snapshot.document().data().transport.sections[0].id;
        let edit = placed(&snapshot, id, SongTick::new(BARS), SongTick::new(2 * BARS));
        assert_eq!(edit.is_ok(), accepted);
    }
    Ok(())
}
