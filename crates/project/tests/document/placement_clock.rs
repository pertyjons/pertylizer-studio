//! Placement clocks, repeats and tempo snapshots.
use super::*;

fn placement_clock_fixture(
    mode: perty_project::timeline::LoopMode,
    length: Option<u64>,
    start: u64,
) -> (ProjectDocument, CanonicalAssets, PlacementId) {
    use perty_project::timeline::Placement;
    let (document, assets, placement) = occurrence_fixture();
    let mut candidate = document.candidate();
    let Some(Placement::Pattern(placed)) = candidate
        .placements
        .iter_mut()
        .find(|p| p.id() == placement)
    else {
        panic!("musical placement");
    };
    placed.start = SongTick::new(start);
    placed.loop_mode = mode;
    placed.length_override = length.map(TickSpan::new);
    let pattern = placed.pattern;
    candidate
        .patterns
        .iter_mut()
        .find(|p| p.id == pattern)
        .unwrap()
        .length = 960.try_into().unwrap();
    candidate.transport.default_tempo = TempoBpm::try_from(120.0).unwrap();
    candidate.transport.tempo_changes.clear();
    (candidate.validate(&assets).unwrap(), assets, placement)
}

#[test]
fn placement_clock_repeat_uses_source_period_and_shortens_last_pass() {
    use perty_project::{
        occurrence::{LocalNoteTick, PlacementPass},
        timeline::LoopMode,
    };
    let (document, _, placement) = placement_clock_fixture(LoopMode::Repeat, Some(2500), 1920);
    for (pass, origin, end) in [(0, 1920, 960), (1, 2880, 960), (2, 3840, 580)] {
        let binding = document
            .placement_clock_binding(placement, PlacementPass::new(pass))
            .unwrap();
        assert_eq!(binding.placement(), placement);
        assert_eq!(binding.pass().get(), pass);
        assert_eq!(binding.origin().as_i128(), origin);
        assert_eq!(binding.local_end(), LocalNoteTick::new(end));
        assert_eq!(
            binding.song_tick(LocalNoteTick::new(10)).unwrap().as_i128(),
            origin + 10
        );
    }
    assert_eq!(
        document.placement_clock_binding(placement, PlacementPass::new(3)),
        Err(PlacementNoteClockError::Unoccupied {
            placement,
            pass: PlacementPass::new(3)
        })
    );
}

#[test]
fn placement_clock_clip_extension_never_creates_another_source_pass() {
    use perty_project::{occurrence::PlacementPass, timeline::LoopMode};
    let (document, _, placement) = placement_clock_fixture(LoopMode::Clip, Some(2500), 1920);
    let first = document
        .placement_clock_binding(placement, PlacementPass::new(0))
        .unwrap();
    assert_eq!(first.local_end().get(), 960);
    assert_eq!(
        document.placement_clock_binding(placement, PlacementPass::new(1)),
        Err(PlacementNoteClockError::Unoccupied {
            placement,
            pass: PlacementPass::new(1)
        })
    );
    let (short, _, placement) = placement_clock_fixture(LoopMode::Clip, Some(15), 1920);
    assert_eq!(
        short
            .placement_clock_binding(placement, PlacementPass::new(0))
            .unwrap()
            .local_end()
            .get(),
        15
    );
}

#[test]
fn placement_clock_zero_override_is_empty_and_absence_is_one_period() {
    use perty_project::{occurrence::PlacementPass, timeline::LoopMode};
    for mode in [LoopMode::Clip, LoopMode::Repeat] {
        let (empty, _, placement) = placement_clock_fixture(mode, Some(0), 0);
        let pass = PlacementPass::new(0);
        // Occupancy refusal precedes even an undersized tempo-map capacity.
        assert_eq!(
            empty.prepare_placement_note_clock(placement, pass, NoteClockSegmentCount::new(0)),
            Err(PlacementNoteClockError::Unoccupied { placement, pass })
        );
        let (default, _, placement) = placement_clock_fixture(mode, None, 0);
        assert_eq!(
            default
                .placement_clock_binding(placement, pass)
                .unwrap()
                .local_end()
                .get(),
            960
        );
        assert!(matches!(
            default.placement_clock_binding(placement, PlacementPass::new(1)),
            Err(PlacementNoteClockError::Unoccupied { .. })
        ));
    }
}

#[test]
fn placement_clock_full_width_pass_product_never_aliases_an_occupied_pass() {
    use perty_project::{occurrence::PlacementPass, timeline::LoopMode};
    let (document, assets, placement) = placement_clock_fixture(LoopMode::Repeat, Some(1), 0);
    let mut candidate = document.candidate();
    for pattern in &mut candidate.patterns {
        pattern.length = u64::MAX.try_into().unwrap();
    }
    let document = candidate.validate(&assets).unwrap();
    let before = serde_json::to_value(document.candidate()).unwrap();
    let pass = PlacementPass::new(u64::MAX);
    assert_eq!(
        document.prepare_placement_note_clock(placement, pass, NoteClockSegmentCount::new(0)),
        Err(PlacementNoteClockError::Unoccupied { placement, pass })
    );
    assert_eq!(
        document
            .placement_clock_binding(placement, PlacementPass::new(0))
            .unwrap()
            .local_end()
            .get(),
        1
    );
    assert_eq!(serde_json::to_value(document.candidate()).unwrap(), before);
}

#[test]
fn placement_clock_lead_ins_and_tails_read_their_actual_song_tempo() {
    use perty_project::{
        occurrence::{LocalNoteTick, PlacementPass},
        timeline::LoopMode,
    };
    let (document, assets, placement) = placement_clock_fixture(LoopMode::Clip, None, 960);
    let mut candidate = document.candidate();
    candidate.transport.tempo_changes = vec![
        TempoChange {
            at: SongTick::new(960),
            bpm: 60.0.try_into().unwrap(),
            shape: TempoShape::Step,
        },
        TempoChange {
            at: SongTick::new(1920),
            bpm: 240.0.try_into().unwrap(),
            shape: TempoShape::Step,
        },
    ];
    let clock = candidate
        .validate(&assets)
        .unwrap()
        .prepare_placement_note_clock(
            placement,
            PlacementPass::new(0),
            NoteClockSegmentCount::new(3),
        )
        .unwrap();
    for (local, seconds, tempo) in [
        (-1920, -0.5, 120.0),
        (-960, 0.0, 120.0),
        (0, 0.5, 60.0),
        (1440, 1.625, 240.0),
    ] {
        assert_eq!(
            clock
                .seconds_at(LocalNoteTick::new(local))
                .unwrap()
                .as_f64(),
            seconds
        );
        assert_eq!(
            clock.tempo_at(LocalNoteTick::new(local)).unwrap().as_f64(),
            tempo
        );
    }
    assert_eq!(
        clock
            .interval_seconds(LocalNoteTick::new(0), LocalNoteTick::new(1440))
            .unwrap()
            .as_f64(),
        1.125
    );
    assert_eq!(
        clock
            .binding()
            .before_half(LocalNoteTick::new(0))
            .unwrap()
            .as_ticks_f64(),
        959.5
    );
    assert_eq!(
        clock
            .binding()
            .after_half(LocalNoteTick::new(-961))
            .unwrap()
            .as_ticks_f64(),
        -0.5
    );
}

#[test]
fn placement_clock_integrates_period_ramps_across_the_local_interval() {
    use perty_project::{
        occurrence::{LocalNoteTick, PlacementPass},
        timeline::LoopMode,
    };
    let (document, assets, placement) = placement_clock_fixture(LoopMode::Clip, None, 480);
    let mut candidate = document.candidate();
    candidate.transport.tempo_changes = vec![
        TempoChange {
            at: SongTick::new(0),
            bpm: 120.0.try_into().unwrap(),
            shape: TempoShape::LinearPeriod,
        },
        TempoChange {
            at: SongTick::new(1920),
            bpm: 60.0.try_into().unwrap(),
            shape: TempoShape::Step,
        },
    ];
    let clock = candidate
        .validate(&assets)
        .unwrap()
        .prepare_placement_note_clock(
            placement,
            PlacementPass::new(0),
            NoteClockSegmentCount::new(2),
        )
        .unwrap();
    assert_eq!(
        clock.seconds_at(LocalNoteTick::new(0)).unwrap().as_f64(),
        0.28125
    );
    assert_eq!(
        clock.seconds_at(LocalNoteTick::new(960)).unwrap().as_f64(),
        1.03125
    );
    assert_eq!(
        clock
            .interval_seconds(LocalNoteTick::new(0), LocalNoteTick::new(960))
            .unwrap()
            .as_f64(),
        0.75
    );
}

#[test]
fn placement_clock_snapshot_survives_document_tempo_and_position_edits() {
    use perty_project::{
        occurrence::{LocalNoteTick, PlacementPass},
        timeline::{LoopMode, Placement},
    };
    let (document, assets, placement) = placement_clock_fixture(LoopMode::Repeat, Some(1920), 960);
    let pass = PlacementPass::new(1);
    let clock = document
        .prepare_placement_note_clock(placement, pass, NoteClockSegmentCount::new(1))
        .unwrap();
    let mut candidate = document.candidate();
    candidate.transport.default_tempo = 60.0.try_into().unwrap();
    if let Some(Placement::Pattern(placed)) = candidate
        .placements
        .iter_mut()
        .find(|p| p.id() == placement)
    {
        placed.start = SongTick::new(0);
    }
    let changed = candidate
        .validate(&assets)
        .unwrap()
        .prepare_placement_note_clock(placement, pass, NoteClockSegmentCount::new(1))
        .unwrap();
    assert_eq!(
        clock.seconds_at(LocalNoteTick::new(0)).unwrap().as_f64(),
        1.0
    );
    assert_eq!(
        changed.seconds_at(LocalNoteTick::new(0)).unwrap().as_f64(),
        1.0
    );
    assert_eq!(clock.binding().origin().as_i128(), 1920);
    assert_eq!(changed.binding().origin().as_i128(), 960);
    assert_eq!(
        clock.tempo_at(LocalNoteTick::new(0)).unwrap().as_f64(),
        120.0
    );
    assert_eq!(
        changed.tempo_at(LocalNoteTick::new(0)).unwrap().as_f64(),
        60.0
    );
    assert_eq!(
        clock.seconds_at(LocalNoteTick::new(960)).unwrap().as_f64(),
        1.5
    );
    assert_eq!(
        changed
            .seconds_at(LocalNoteTick::new(960))
            .unwrap()
            .as_f64(),
        2.0
    );
}

#[test]
fn placement_clock_keeps_structural_and_exact_clock_domains_distinct() {
    use perty_project::{
        occurrence::{LocalNoteTick, PlacementPass},
        timeline::LoopMode,
    };
    let (document, _, placement) = placement_clock_fixture(LoopMode::Clip, None, (1_u64 << 52) + 1);
    let pass = PlacementPass::new(0);
    let binding = document.placement_clock_binding(placement, pass).unwrap();
    assert_eq!(
        binding.song_tick(LocalNoteTick::new(0)).unwrap().as_i128(),
        (1_i128 << 52) + 1
    );
    assert!(matches!(
        document.prepare_placement_note_clock(placement, pass, NoteClockSegmentCount::new(0)),
        Err(PlacementNoteClockError::Clock(
            NoteClockError::Position { .. }
        ))
    ));
    assert_eq!(
        binding.song_tick(LocalNoteTick::new(i128::MAX)),
        Err(PlacementNoteClockError::Point {
            local: LocalNoteTick::new(i128::MAX)
        })
    );
    assert!(matches!(
        binding.at_tick(LocalNoteTick::new(i128::MIN)),
        Err(PlacementNoteClockError::Clock(
            NoteClockError::Position { .. }
        ))
    ));
}

#[test]
fn placement_clock_refuses_missing_and_nonmusical_placements() {
    use perty_project::{occurrence::PlacementPass, timeline::Placement};
    let (candidate, assets) = timeline_fixture();
    let automation = candidate
        .placements
        .iter()
        .find(|p| matches!(p, Placement::Automation(_)))
        .unwrap()
        .id();
    let document = candidate.validate(&assets).unwrap();
    assert_eq!(
        document.prepare_placement_note_clock(
            automation,
            PlacementPass::new(0),
            NoteClockSegmentCount::new(0)
        ),
        Err(PlacementNoteClockError::Placement {
            placement: automation
        })
    );
    let (document, assets, placement) =
        placement_clock_fixture(perty_project::timeline::LoopMode::Clip, None, 0);
    let mut candidate = document.candidate();
    candidate.placements.clear();
    let document = candidate.validate(&assets).unwrap();
    assert_eq!(
        document.placement_clock_binding(placement, PlacementPass::new(0)),
        Err(PlacementNoteClockError::Placement { placement })
    );
}

#[test]
fn placement_clock_binds_shared_pattern_by_placement_identity() {
    use perty_project::{
        occurrence::{LocalNoteTick, PlacementPass},
        timeline::{LoopMode, Placement},
    };
    let (document, assets, first) = placement_clock_fixture(LoopMode::Repeat, Some(1920), 0);
    let mut candidate = document.candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let second = mint(&mut batch);
    let Some(Placement::Pattern(mut placed)) = candidate.placements.first().cloned() else {
        panic!("musical placement");
    };
    placed.id = second;
    placed.start = SongTick::new(3840);
    candidate.placements.insert(0, Placement::Pattern(placed));
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let document = candidate.validate(&assets).unwrap();
    let first = document
        .prepare_placement_note_clock(first, PlacementPass::new(1), NoteClockSegmentCount::new(1))
        .unwrap();
    let second = document
        .prepare_placement_note_clock(second, PlacementPass::new(1), NoteClockSegmentCount::new(1))
        .unwrap();
    assert_eq!(first.binding().origin().as_i128(), 960);
    assert_eq!(second.binding().origin().as_i128(), 4800);
    assert_eq!(
        first.seconds_at(LocalNoteTick::new(0)).unwrap().as_f64(),
        0.5
    );
    assert_eq!(
        second.seconds_at(LocalNoteTick::new(0)).unwrap().as_f64(),
        2.5
    );
}
