use super::*;
use crate::{app::arrangement, document::Error, song::Song};
use perty_project::timeline::LoopMode;

type Checked<T = ()> = Result<T, Error>;
const BAR: u64 = phrase::BAR.as_u64();

/// The first track has Rise for a bar and a half, Answer over its second half, and the
/// start of Rise again. Each entry is a start, a length and whether the clip repeats.
fn song() -> Checked<ProjectSnapshot> {
    let mut song = arrangement::lab()?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let track = arrangement::tracks(&snapshot).next().ok_or("track")?.id;
    let (rise, answer) = (data.patterns[0].id, data.patterns[1].id);
    let clips = [
        (rise, 0, BAR * 3 / 2, LoopMode::Repeat),
        (answer, BAR, BAR, LoopMode::Clip),
        (rise, 2 * BAR + 100, 1200, LoopMode::Repeat),
    ];
    let mut ids = Vec::new();
    for (at, clip) in clips.iter().enumerate() {
        let apart = SongTick::new((at as u64 + 8) * BAR);
        ids.push(arrangement::place_link(&mut song, track, apart, clip.0)?);
    }
    let mut data = song.core.snapshot().document().candidate();
    for (id, (_, start, length, mode)) in ids.iter().zip(clips) {
        let found = data.placements.iter_mut().find(|p| p.id() == *id);
        let Some(Placement::Pattern(placed)) = found else {
            return Err("clip".into());
        };
        placed.start = SongTick::new(start);
        placed.length_override = Some(TickSpan::new(length));
        placed.loop_mode = mode;
    }
    Ok(Song::of(data)?.core.snapshot())
}

fn whole(plan: &Plan) -> Window {
    plan.window(0, plan.count(), plan.slots.clone())
}

#[test]
fn clips_that_overlap_get_groups_and_others_share_one() -> Checked {
    let snapshot = song()?;
    let plan = Plan::of(&snapshot, STEP, None);
    let lanes: Vec<_> = plan
        .groups
        .iter()
        .map(|g| (g.lane, g.clips.len()))
        .collect();
    // The second track is empty and still has a voice.
    assert_eq!(lanes, [(0, 2), (1, 1), (0, 0)]);
    assert_eq!(plan.slots.len(), 6);
    assert_eq!(plan.slots[2], Slot::Clips(1));
    let ends = plan.groups[0].clips.iter().map(|clip| clip.end.as_u64());
    assert_eq!(ends.collect::<Vec<_>>(), [BAR * 3 / 2, 2 * BAR + 1300]);
    assert_eq!(plan.count() as u64, (2 * BAR + 1300).div_ceil(240));
    Ok(())
}

#[test]
fn a_view_reads_the_passes_that_are_heard_in_it() -> Checked {
    let snapshot = song()?;
    let plan = Plan::of(&snapshot, STEP, None);
    let starts = |window: &Window, group: usize| -> Vec<(usize, u64, u64, u64)> {
        (window.cells.iter())
            .filter(|((_, g, _), _)| *g == group)
            .flat_map(|((row, ..), hits)| hits.iter().map(move |hit| (*row, hit)))
            .map(|(row, hit)| (row, hit.pass.get(), hit.start.as_u64(), hit.end.as_u64()))
            .collect()
    };
    let all = whole(&plan);
    assert_eq!(
        starts(&all, 0),
        [
            (0, 0, 0, 480),
            (4, 0, 960, 1440),
            (8, 0, 1920, 2400),
            (12, 0, 2880, 3360),
            // Half a pass more, and then the clip that is cut in its second note.
            (16, 1, 3840, 4320),
            (20, 1, 4800, 5280),
            (32, 0, 7780, 8260),
            (36, 0, 8740, 8980),
        ]
    );
    assert_eq!(starts(&all, 1).len(), 4);
    assert_eq!(all.passes.keys().collect::<Vec<_>>(), [&(16, 0)]);
    assert!(all.held.contains(&(1, 0, 0)) && !all.held.contains(&(2, 0, 0)));

    // Any part of the song is the same as that part of the whole.
    for first in 0..plan.count() {
        let part = plan.window(first, 3, plan.slots.clone());
        let within = |row: usize| (first..first + 3).contains(&row);
        let cells: BTreeMap<_, _> = (all.cells.iter()).filter(|(k, _)| within(k.0)).collect();
        assert_eq!(part.cells.iter().collect::<BTreeMap<_, _>>(), cells);
        let held: Vec<_> = all.held.iter().filter(|k| within(k.0)).collect();
        assert_eq!(part.held.iter().collect::<Vec<_>>(), held, "{first}");
        let passes: Vec<_> = all.passes.keys().filter(|k| within(k.0)).collect();
        assert_eq!(part.passes.keys().collect::<Vec<_>>(), passes, "{first}");
    }
    Ok(())
}

/// Two starts in one song row are both there, even if the pattern alone keeps them apart.
#[test]
fn a_clip_off_the_rows_can_gather_notes() -> Checked {
    let mut data = song()?.document().candidate();
    let rise = &mut data.patterns[0].notes;
    rise.truncate(2);
    for (note, start) in rise.iter_mut().zip([230, 240]) {
        note.start = ClipTick::new(start);
        note.duration = Some(TickSpan::new(10));
    }
    let kept: Vec<_> = rise.iter().map(|note| note.id).collect();
    data.patterns[0].note_order.retain(|id| kept.contains(id));
    let snapshot = Song::of(data)?.core.snapshot();
    let plan = Plan::of(&snapshot, STEP, None);
    let window = whole(&plan);
    let count = |row| window.cells.get(&(row, 0, 0)).map_or(0, Vec::len);
    // The last clip starts 100 ticks into row 32.
    assert_eq!([0, 1, 32, 33].map(count), [1, 1, 0, 2]);
    Ok(())
}

/// The row between two clips is about the one that starts there.
#[test]
fn a_row_is_about_the_clip_that_starts_in_it() -> Checked {
    let mut data = song()?.document().candidate();
    for (placement, start) in data.placements.iter_mut().zip([0, 300, 9000]) {
        let Placement::Pattern(placed) = placement else {
            return Err("clip".into());
        };
        placed.start = SongTick::new(start);
        placed.length_override = Some(TickSpan::new(300));
    }
    let plan = Plan::of(&Song::of(data)?.core.snapshot(), STEP, None);
    let labels = [0, 1, 2, 3].map(|row| plan.clip(0, row).map(|clip| clip.label.as_str()));
    assert_eq!(labels, [Some("Rise"), Some("Answer"), Some("Answer"), None]);
    Ok(())
}

/// A pattern of one tick fills every row to the end, and the rows say that there is more.
#[test]
fn many_passes_in_a_row_do_not_hide_the_next_rows() -> Checked {
    let mut data = song()?.document().candidate();
    let rise = &mut data.patterns[0];
    rise.length = ClipLength::try_from(1)?;
    rise.notes.truncate(1);
    rise.notes[0].duration = Some(TickSpan::new(1));
    let kept = rise.notes[0].id;
    rise.note_order.retain(|id| *id == kept);
    let plan = Plan::of(&Song::of(data)?.core.snapshot(), STEP, None);
    let all = whole(&plan);
    for row in (0..24).chain(32..37) {
        assert!(all.dense.contains(&(row, 0, 0)), "{row}");
        assert!(!all.held.contains(&(row, 0, 0)), "{row}");
    }
    assert_eq!(all.cells.get(&(24, 0, 0)), None);
    let pass = |row| all.passes.get(&(row, 0)).map(|pass| pass.get());
    assert_eq!([0, 1, 20].map(pass), [Some(1), Some(240), Some(4800)]);
    Ok(())
}

/// Columns out of view are not read.
#[test]
fn only_the_columns_in_view_are_read() -> Checked {
    let plan = Plan::of(&song()?, STEP, None);
    let window = plan.window(0, plan.count(), [Slot::Voice(1, 0)]);
    assert!(window.passes.is_empty());
    assert!(window.cells.keys().all(|(_, group, _)| *group == 1) && !window.cells.is_empty());
    Ok(())
}

#[test]
fn an_empty_arrangement_has_a_bar_of_rows() -> Checked {
    let snapshot = arrangement::lab()?.core.snapshot();
    let plan = Plan::of(&snapshot, STEP, None);
    assert_eq!(plan.count(), 16);
    assert!(plan.window(0, 16, plan.slots.clone()).cells.is_empty());
    assert_eq!(plan.slots.len(), 4);
    Ok(())
}

#[test]
fn a_view_shows_a_note_that_sounds_on_under_a_later_one() -> Checked {
    let mut data = song()?.document().candidate();
    let pattern = &mut data.patterns[0];
    for (note, (start, length)) in pattern.notes.iter_mut().zip([(0, 1400), (480, 240)]) {
        note.start = ClipTick::new(start);
        note.duration = Some(TickSpan::new(length));
        data.editor
            .note_lanes
            .push(perty_project::editor::NoteLaneIntent {
                note: note.id,
                lane: VoiceLaneIndex::new(0),
            });
    }
    let plan = Plan::of(&Song::of(data)?.core.snapshot(), STEP, None);
    let window = plan.window(5, 1, plan.slots.clone());
    assert!(window.covered.contains(&(5, 0, 0)));
    assert!(!window.held.contains(&(5, 0, 0)));
    Ok(())
}
