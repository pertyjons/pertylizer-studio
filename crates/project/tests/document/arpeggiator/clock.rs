//! Physical, tick and tempo-driven arpeggiator clocks.
use super::*;

#[test]
fn arpeggiator_integer_swing_gate_and_minimum_rate_are_exact() {
    use perty_project::note_grid::NoteGridConfig;
    let mut config = arp_config("up", json!({"ticks":5}));
    let NoteGridConfig::Arpeggiator(ref mut arp) = config else {
        panic!()
    };
    arp.swing = UnitValue::MAX;
    let (document, _, placement) = arp_fixture(vec![config]);
    let result = arpeggiate(&document, placement, 0, 20).unwrap();
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| (n.onset().get(), n.duration().unwrap().as_u64()))
            .collect::<Vec<_>>(),
        vec![(0, 5), (7, 3), (10, 5), (17, 3)]
    );
    assert!(
        serde_json::from_value::<NoteGridConfig>(json!({"arpeggiator": {
            "mode":"up","rate":{"ticks":0},"octaves":1,"gate":0.0,"swing":0.0,
            "velocity":"as_played","latch":false,"legato":false,"continuous_phase":false,"custom":[]
        }}))
        .is_err()
    );
    let mut config = arp_config("up", json!({"ticks":1}));
    let NoteGridConfig::Arpeggiator(ref mut arp) = config else {
        panic!()
    };
    arp.gate = UnitValue::MIN;
    let (document, _, placement) = arp_fixture(vec![config]);
    assert_eq!(
        arpeggiate(&document, placement, 0, 4)
            .unwrap()
            .notes()
            .iter()
            .map(|n| (n.onset().get(), n.duration().unwrap().as_u64()))
            .collect::<Vec<_>>(),
        vec![(0, 1), (1, 1), (2, 1), (3, 1)]
    );
}

#[test]
fn arpeggiator_latch_reset_continuous_phase_and_adjacent_windows() {
    use perty_project::note_grid::NoteGridConfig;
    let (document, assets, placement) = arp_fixture(vec![arp_config("up", json!({"ticks":10}))]);
    let mut candidate = document.candidate();
    for note in &mut candidate.patterns[0].notes {
        note.start = ClipTick::new(3);
        note.duration = Some(TickSpan::new(12));
    }
    let document = candidate.validate(&assets).unwrap();
    assert_eq!(
        arpeggiate(&document, placement, 0, 40)
            .unwrap()
            .notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        vec![3, 13]
    );
    let mut candidate = document.candidate();
    let NoteGridConfig::Arpeggiator(arp) = &mut candidate.note_graphs[0].nodes[0].config else {
        panic!()
    };
    arp.latch = true;
    let latched = candidate.validate(&assets).unwrap();
    let all = arpeggiate(&latched, placement, 0, 40).unwrap();
    let left = arpeggiate(&latched, placement, 0, 20).unwrap();
    let right = arpeggiate(&latched, placement, 20, 40).unwrap();
    assert_eq!(
        all.notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        vec![3, 13, 23, 33]
    );
    assert_eq!(all.notes(), [left.notes(), right.notes()].concat());
    let mut candidate = latched.candidate();
    let NoteGridConfig::Arpeggiator(arp) = &mut candidate.note_graphs[0].nodes[0].config else {
        panic!()
    };
    arp.continuous_phase = true;
    let continuous = candidate.validate(&assets).unwrap();
    assert_eq!(
        arpeggiate(&continuous, placement, 0, 40)
            .unwrap()
            .notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        vec![10, 20, 30]
    );
}

#[test]
fn arpeggiator_physical_grid_is_drift_free_and_gate_search_keeps_tails() {
    let (document, _, placement) =
        arp_fixture(vec![arp_config("up", json!({"milli_hertz":50_000}))]);
    let result = arpeggiate(&document, placement, 0, 300).unwrap();
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        vec![0, 38, 77, 115, 154, 192, 230, 269]
    );
    assert_eq!(
        result.notes().last().unwrap().duration().unwrap().as_u64(),
        38
    );
    let left = arpeggiate(&document, placement, 0, 154).unwrap();
    let right = arpeggiate(&document, placement, 154, 300).unwrap();
    assert_eq!(result.notes(), [left.notes(), right.notes()].concat());
    let single = arpeggiate(&document, placement, 0, 1).unwrap();
    assert_eq!(single.notes()[0].duration(), Some(TickSpan::new(38)));
}

#[test]
fn arpeggiator_physical_rate_integrates_period_ramps() {
    let (document, assets, placement) =
        arp_fixture(vec![arp_config("up", json!({"milli_hertz":50_000}))]);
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
    let document = candidate.validate(&assets).unwrap();
    let result = arpeggiate(&document, placement, 0, 300).unwrap();
    for (ordinal, note) in result.notes().iter().enumerate() {
        let tick = f64::from(i32::try_from(note.onset().get()).unwrap());
        let seconds = 0.02 * f64::from(u32::try_from(ordinal).unwrap());
        let time = |t: f64| t / 1920.0 + t * t / 7_372_800.0;
        assert!(
            time(tick - 0.5) <= seconds && seconds < time(tick + 0.5),
            "step={ordinal} tick={tick}"
        );
    }
    assert_ne!(result.notes()[7].onset().get(), 269);
}

#[test]
fn arpeggiator_refuses_colliding_physical_pulses_and_preserves_document() {
    use perty_project::{
        note_arpeggiator::ArpeggiatorError, note_transforms::ArpeggiatedNoteTransformError,
    };
    let (document, _, placement) =
        arp_fixture(vec![arp_config("up", json!({"milli_hertz":u32::MAX}))]);
    let before = serde_json::to_value(document.candidate()).unwrap();
    assert!(matches!(
        arpeggiate(&document, placement, 0, 1),
        Err(ArpeggiatedNoteTransformError::Arpeggiator {
            cause: ArpeggiatorError::Collision { .. },
            ..
        })
    ));
    assert_eq!(serde_json::to_value(document.candidate()).unwrap(), before);
}

#[test]
fn arpeggiator_named_divisions_and_full_u64_tick_products_are_exact() {
    use perty_project::note_grid::NoteGridConfig;
    for (rate, length) in [
        ("quarter", 960),
        ("quarter_dotted", 1440),
        ("quarter_triplet", 640),
        ("eighth", 480),
        ("eighth_dotted", 720),
        ("eighth_triplet", 320),
        ("sixteenth", 240),
        ("sixteenth_dotted", 360),
        ("sixteenth_triplet", 160),
        ("thirty_second", 120),
        ("thirty_second_dotted", 180),
        ("thirty_second_triplet", 80),
    ] {
        let (document, _, placement) = arp_fixture(vec![arp_config("up", json!(rate))]);
        let result = arpeggiate(&document, placement, 0, 3 * length + 1).unwrap();
        assert_eq!(
            result
                .notes()
                .iter()
                .map(|n| n.onset().get())
                .collect::<Vec<_>>(),
            vec![0, length, 2 * length, 3 * length]
        );
    }
    let mut config = arp_config("up", json!({"ticks":u64::MAX}));
    let NoteGridConfig::Arpeggiator(arp) = &mut config else {
        panic!()
    };
    arp.gate = unit(0.5);
    arp.swing = UnitValue::MAX;
    let (document, _, placement) = arp_fixture(vec![config]);
    assert_eq!(
        arpeggiate(&document, placement, 0, 1).unwrap().notes()[0].duration(),
        Some(TickSpan::new((1_u64 << 63) - 1))
    );
}

#[test]
fn arpeggiator_physical_swing_and_half_tick_ties_have_one_owner() {
    use perty_project::note_grid::NoteGridConfig;
    let mut config = arp_config("up", json!({"milli_hertz":50_000}));
    let NoteGridConfig::Arpeggiator(arp) = &mut config else {
        panic!()
    };
    arp.swing = UnitValue::MAX;
    let (document, _, placement) = arp_fixture(vec![config]);
    let result = arpeggiate(&document, placement, 0, 155).unwrap();
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| (n.onset().get(), n.duration().unwrap().as_u64()))
            .collect::<Vec<_>>(),
        vec![(0, 38), (58, 19), (77, 38), (134, 20), (154, 38)]
    );
    let (document, _, placement) =
        arp_fixture(vec![arp_config("up", json!({"milli_hertz":256_000}))]);
    let all = arpeggiate(&document, placement, 0, 31).unwrap();
    assert_eq!(
        all.notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        vec![0, 8, 15, 23, 30]
    );
    assert_eq!(
        all.notes(),
        [
            arpeggiate(&document, placement, 0, 8).unwrap().notes(),
            arpeggiate(&document, placement, 8, 31).unwrap().notes()
        ]
        .concat()
    );
}

#[test]
fn arpeggiator_refuses_zero_physical_rate_and_accepts_one_millihertz() {
    use perty_project::note_grid::NoteGridConfig;
    assert!(
        serde_json::from_value::<NoteGridConfig>(json!({"arpeggiator": {
            "mode":"up","rate":{"milli_hertz":0},"octaves":1,"gate":0.0,"swing":0.0,
            "velocity":"as_played","latch":false,"legato":false,"continuous_phase":false,"custom":[]
        }}))
        .is_err()
    );
    let mut config = arp_config("up", json!({"milli_hertz":1}));
    let NoteGridConfig::Arpeggiator(arp) = &mut config else {
        panic!()
    };
    arp.gate = UnitValue::MIN;
    let (document, _, placement) = arp_fixture(vec![config]);
    let one = arpeggiate(&document, placement, 0, 100).unwrap();
    assert_eq!(one.notes().len(), 1);
    assert_eq!(one.notes()[0].duration(), Some(TickSpan::new(1)));
}

#[test]
fn arpeggiator_refuses_collapsed_physical_clock_points() {
    use perty_project::{
        note_arpeggiator::ArpeggiatorError, note_transforms::ArpeggiatedNoteTransformError,
        timeline::Placement,
    };
    let (document, assets, placement) =
        arp_fixture(vec![arp_config("up", json!({"milli_hertz":50_000}))]);
    let mut candidate = document.candidate();
    candidate.transport.default_tempo = 3.34e-307.try_into().unwrap();
    candidate.transport.tempo_changes = vec![TempoChange {
        at: SongTick::new(960),
        bpm: 1e100.try_into().unwrap(),
        shape: TempoShape::Step,
    }];
    let Placement::Pattern(placed) = candidate
        .placements
        .iter_mut()
        .find(|p| p.id() == placement)
        .unwrap()
    else {
        panic!()
    };
    placed.start = SongTick::new(960);
    let document = candidate.validate(&assets).unwrap();
    assert!(matches!(
        arpeggiate(&document, placement, 0, 1),
        Err(ArpeggiatedNoteTransformError::Arpeggiator {
            cause: ArpeggiatorError::Precision,
            ..
        })
    ));
}

#[test]
fn arpeggiator_physical_grid_reads_the_tempo_at_each_placement_pass() {
    use perty_project::{note_generation::GeneratorWindow, occurrence::*, timeline::Placement};
    let (document, assets, placement) =
        arp_fixture(vec![arp_config("up", json!({"milli_hertz":50_000}))]);
    let mut candidate = document.candidate();
    let length = candidate.patterns[0].length.as_u64();
    let Placement::Pattern(placed) = candidate
        .placements
        .iter_mut()
        .find(|p| p.id() == placement)
        .unwrap()
    else {
        panic!()
    };
    placed.length_override = Some(TickSpan::new(length * 2));
    candidate.transport.tempo_changes = vec![TempoChange {
        at: SongTick::new(length),
        bpm: 60.0.try_into().unwrap(),
        shape: TempoShape::Step,
    }];
    let document = candidate.validate(&assets).unwrap();
    let prepare = |pass| {
        document
            .prepare_arpeggiated_note_transforms(
                placement,
                PlacementPass::new(pass),
                TransportPass::new(0),
                GeneratorWindow::new(LocalNoteTick::new(0), LocalNoteTick::new(100)).unwrap(),
                transform_limits(),
                NoteClockSegmentCount::new(2),
            )
            .unwrap()
    };
    assert_eq!(
        prepare(0)
            .notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        vec![0, 38, 77]
    );
    assert_eq!(
        prepare(1)
            .notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        vec![0, 19, 38, 58, 77, 96]
    );
}

#[test]
fn arpeggiator_continuous_grid_extends_before_zero_for_tick_and_physical_rates() {
    use perty_project::note_grid::NoteGridConfig;
    for rate in [json!({"ticks":1}), json!({"milli_hertz":1_920_000})] {
        let mut config = arp_config("up", rate);
        let NoteGridConfig::Arpeggiator(arp) = &mut config else {
            panic!()
        };
        arp.continuous_phase = true;
        let (document, assets, placement) = arp_fixture(vec![config]);
        let mut candidate = document.candidate();
        for note in &mut candidate.patterns[0].notes {
            note.start = ClipTick::new(1);
            note.ornament = Some(source_ornament());
        }
        let document = candidate.validate(&assets).unwrap();
        assert_eq!(
            arpeggiate(&document, placement, -4, 2)
                .unwrap()
                .notes()
                .iter()
                .map(|n| (n.onset().get(), n.pitch().as_u8()))
                .collect::<Vec<_>>(),
            vec![(-3, 67), (-1, 74), (1, 64)]
        );
    }
}

#[test]
fn arpeggiator_tick_and_inactive_physical_nodes_do_not_read_tempo() {
    use perty_project::{
        note_generation::GeneratorWindow, note_grid::NoteGridConfig, occurrence::*,
    };
    let (document, assets, placement) = arp_fixture(vec![arp_config("up", json!({"ticks":10}))]);
    let mut candidate = document.candidate();
    candidate.transport.tempo_changes = vec![TempoChange {
        at: SongTick::new((1_u64 << 52) + 1),
        bpm: 1e100.try_into().unwrap(),
        shape: TempoShape::Step,
    }];
    // An inactive millihertz node is retained but has no execution dependency.
    candidate.note_graphs[0].nodes[2].config = arp_config("up", json!({"milli_hertz":50_000}));
    let document = candidate.validate(&assets).unwrap();
    let prepare = |document: &ProjectDocument| {
        document.prepare_arpeggiated_note_transforms(
            placement,
            PlacementPass::new(0),
            TransportPass::new(0),
            GeneratorWindow::new(LocalNoteTick::new(0), LocalNoteTick::new(20)).unwrap(),
            transform_limits(),
            NoteClockSegmentCount::new(0),
        )
    };
    assert_eq!(prepare(&document).unwrap().notes().len(), 2);
    let mut candidate = document.candidate();
    candidate.patterns[0].note_graph = None;
    assert_eq!(
        prepare(&candidate.validate(&assets).unwrap())
            .unwrap()
            .notes()
            .len(),
        3
    );
    let mut candidate = document.candidate();
    let NoteGridConfig::Arpeggiator(arp) = &mut candidate.note_graphs[0].nodes[0].config else {
        panic!()
    };
    arp.rate = perty_project::note_grid::ArpRate::MilliHertz(
        perty_project::note_grid::ArpMilliHertz::try_from(50_000).unwrap(),
    );
    assert!(prepare(&candidate.validate(&assets).unwrap()).is_err());
}

#[test]
fn arpeggiator_signed_swing_keeps_an_in_range_onset_with_out_of_range_base() {
    use perty_project::note_grid::NoteGridConfig;
    let mut config = arp_config("up", json!({"ticks":3}));
    let NoteGridConfig::Arpeggiator(arp) = &mut config else {
        panic!()
    };
    arp.continuous_phase = true;
    arp.swing = UnitValue::MAX;
    let (document, assets, placement) = arp_fixture(vec![euclidean(4, 4, 0, 1), config]);
    let mut candidate = document.candidate();
    candidate.patterns[0].notes.clear();
    candidate.patterns[0].note_order.clear();
    candidate.editor.note_lanes.clear();
    let document = candidate.validate(&assets).unwrap();
    let result = arpeggiate(&document, placement, i128::MIN, i128::MIN + 4).unwrap();
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| (n.onset().get(), n.duration().unwrap().as_u64()))
            .collect::<Vec<_>>(),
        vec![(i128::MIN, 2), (i128::MIN + 2, 3)]
    );
}
