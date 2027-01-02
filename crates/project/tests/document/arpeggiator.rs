//! Arpeggiator modes, octaves, clocks and budgets.
use super::*;

mod clock;
mod octaves;

pub(super) fn arp_config(mode: &str, rate: Value) -> perty_project::note_grid::NoteGridConfig {
    serde_json::from_value(json!({"arpeggiator": {
        "mode":mode,"rate":rate,"octaves":1,"gate":1.0,"swing":0.0,
        "velocity":"as_played","latch":false,"legato":false,
        "continuous_phase":false,"custom":[0,7,12]
    }}))
    .unwrap()
}
pub(super) fn arp_fixture(
    configs: Vec<perty_project::note_grid::NoteGridConfig>,
) -> (ProjectDocument, CanonicalAssets, PlacementId) {
    let (document, assets, placement) = transform_fixture(configs);
    let mut candidate = document.candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let mut third = candidate.patterns[0].notes[0].clone();
    third.id = mint(&mut batch);
    candidate.patterns[0].note_order.push(third.id);
    candidate.patterns[0].notes.push(third);
    candidate.patterns[0].note_order = candidate.patterns[0].notes.iter().map(|n| n.id).collect();
    for (note, pitch) in candidate.patterns[0].notes.iter_mut().zip([64, 60, 67]) {
        note.start = ClipTick::new(0);
        note.duration = Some(TickSpan::new(10_000));
        note.pitch = MidiNote::new(pitch).unwrap();
        note.ornament = None;
        note.expression = None;
        note.glide = None;
        note.legato = false;
    }
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    candidate.transport.default_tempo = 120.0.try_into().unwrap();
    candidate.transport.tempo_changes.clear();
    (candidate.validate(&assets).unwrap(), assets, placement)
}
pub(super) fn arpeggiate(
    document: &ProjectDocument,
    placement: PlacementId,
    start: i128,
    end: i128,
) -> Result<
    perty_project::note_transforms::PreparedSeededNoteTransforms,
    perty_project::note_transforms::ArpeggiatedNoteTransformError,
> {
    use perty_project::{note_generation::GeneratorWindow, occurrence::*};
    document.prepare_arpeggiated_note_transforms(
        placement,
        PlacementPass::new(0),
        TransportPass::new(0),
        GeneratorWindow::new(LocalNoteTick::new(start), LocalNoteTick::new(end)).unwrap(),
        transform_limits(),
        NoteClockSegmentCount::new(32),
    )
}

#[test]
fn arpeggiator_all_ordered_modes_and_custom_cycles_execute() {
    for (mode, expected) in [
        ("up", vec![60, 64, 67, 60, 64, 67]),
        ("down", vec![67, 64, 60, 67, 64, 60]),
        ("up_down", vec![60, 64, 67, 64, 60, 64]),
        ("down_up", vec![67, 64, 60, 64, 67, 64]),
        ("as_played", vec![64, 60, 67, 64, 60, 67]),
        ("custom", vec![60, 67, 72, 60, 67, 72]),
    ] {
        let (document, _, placement) = arp_fixture(vec![arp_config(mode, json!({"ticks":10}))]);
        let result = arpeggiate(&document, placement, 0, 60).unwrap();
        assert_eq!(
            result
                .notes()
                .iter()
                .map(|n| n.pitch().as_u8())
                .collect::<Vec<_>>(),
            expected,
            "{mode}"
        );
        assert_eq!(
            result
                .notes()
                .iter()
                .map(|n| n.onset().get())
                .collect::<Vec<_>>(),
            vec![0, 10, 20, 30, 40, 50]
        );
        assert!(
            result
                .notes()
                .iter()
                .all(|n| n.duration() == Some(TickSpan::new(10)))
        );
    }
}

#[test]
fn arpeggiator_chord_octaves_velocities_and_legato_keep_full_occurrences() {
    use perty_project::{
        note_grid::{ArpOctaves, ArpVelocity, NoteGridConfig},
        occurrence::*,
    };
    let mut config = arp_config("chord", json!({"ticks":10}));
    let NoteGridConfig::Arpeggiator(ref mut arp) = config else {
        panic!()
    };
    arp.octaves = ArpOctaves::try_from(2).unwrap();
    arp.legato = true;
    arp.velocity = ArpVelocity::RampUp;
    let (document, _, placement) = arp_fixture(vec![config]);
    let result = arpeggiate(&document, placement, 0, 20).unwrap();
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| n.pitch().as_u8())
            .collect::<Vec<_>>(),
        vec![64, 60, 67, 76, 72, 79]
    );
    assert!(
        result
            .notes()
            .iter()
            .all(|n| n.legato() && n.glide().is_none() && n.expression().is_none())
    );
    assert!(
        result.notes()[..3]
            .iter()
            .all(|n| n.velocity().as_unit() == unit(0.4))
    );
    assert!(
        result.notes()[3..]
            .iter()
            .all(|n| n.velocity().as_unit() == UnitValue::MAX)
    );
    let names: std::collections::BTreeSet<_> =
        result.notes().iter().map(|n| n.occurrence()).collect();
    assert_eq!(names.len(), 6);
    for note in result.notes() {
        assert!(
            matches!(note.occurrence().path().last(),Some(EmissionStep::Node { role:EmissionRole::ArpeggiatorVoice { step_tick,.. },.. }) if *step_tick==note.onset())
        );
    }
}

#[test]
fn arpeggiator_composes_actual_chord_strum_and_downstream_delay() {
    let configs = vec![
        transform_config(
            r#"{"chord":{"selection":"all","intervals":[0,4,7],"strum":7,"direction":"up","mode":"chromatic","root":0,"mask":2741,"inversion":0,"out_of_range":"clamp"}}"#,
        ),
        arp_config("up", json!({"ticks":5})),
        transform_config(r#"{"delay":{"delay":2,"repeats":1,"feedback":1.0}}"#),
    ];
    let (document, assets, placement) = arp_fixture(configs);
    let mut candidate = document.candidate();
    for note in candidate.patterns[0].notes.iter_mut().skip(1) {
        note.duration = Some(TickSpan::new(0));
    }
    let document = candidate.validate(&assets).unwrap();
    let result = arpeggiate(&document, placement, 0, 11).unwrap();
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| (n.onset().get(), n.pitch().as_u8()))
            .collect::<Vec<_>>(),
        vec![(0, 64), (2, 64), (5, 64), (7, 64), (10, 64), (12, 64)]
    );
    assert!(
        result
            .notes()
            .iter()
            .all(|n| n.occurrence().path().len() >= 2)
    );
    assert!(generated(&document, placement, 0, 11, transform_limits()).is_err());
}

#[test]
fn arpeggiator_random_choices_are_stable_across_storage_order_and_windows() {
    let (document, assets, placement) = arp_fixture(vec![arp_config("random", json!({"ticks":3}))]);
    let result = arpeggiate(&document, placement, 0, 120).unwrap();
    let mut candidate = document.candidate();
    candidate.patterns[0].notes.reverse();
    candidate.note_graphs[0].nodes.reverse();
    candidate.note_graphs[0].edges.reverse();
    let changed = candidate.validate(&assets).unwrap();
    assert_eq!(result, arpeggiate(&changed, placement, 0, 120).unwrap());
    let left = arpeggiate(&document, placement, 0, 60).unwrap();
    let right = arpeggiate(&document, placement, 60, 120).unwrap();
    assert_eq!(result.notes(), [left.notes(), right.notes()].concat());
    assert!(
        result
            .notes()
            .windows(2)
            .any(|n| n[0].pitch() != n[1].pitch())
    );
}

#[test]
fn arpeggiator_empty_custom_and_ignored_custom_data_are_distinct() {
    use perty_project::{
        note_grid::{ArpMode, ChromaticInterval, NoteGridConfig},
        note_transforms::{ArpeggiatedNoteTransformError, NoteTransformError},
    };
    let mut config = arp_config("custom", json!({"ticks":2}));
    let NoteGridConfig::Arpeggiator(arp) = &mut config else {
        panic!()
    };
    arp.custom.clear();
    let (document, assets, placement) = arp_fixture(vec![config]);
    assert!(
        arpeggiate(&document, placement, 0, 10)
            .unwrap()
            .notes()
            .is_empty()
    );
    let mut candidate = document.candidate();
    let NoteGridConfig::Arpeggiator(arp) = &mut candidate.note_graphs[0].nodes[0].config else {
        panic!()
    };
    arp.custom = vec![ChromaticInterval::new(0); 17];
    let over = candidate.validate(&assets).unwrap();
    assert!(matches!(
        arpeggiate(&over, placement, 0, 1),
        Err(ArpeggiatedNoteTransformError::Transform(
            NoteTransformError::FanOut { .. }
        ))
    ));
    let mut candidate = over.candidate();
    let NoteGridConfig::Arpeggiator(arp) = &mut candidate.note_graphs[0].nodes[0].config else {
        panic!()
    };
    arp.mode = ArpMode::Up;
    assert_eq!(
        arpeggiate(&candidate.validate(&assets).unwrap(), placement, 0, 1)
            .unwrap()
            .notes()
            .len(),
        1
    );
}

#[test]
fn arpeggiator_no_duration_sustains_and_zero_duration_holds_nothing() {
    let (document, assets, placement) = arp_fixture(vec![arp_config("up", json!({"ticks":10}))]);
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].duration = None;
    for note in candidate.patterns[0].notes.iter_mut().skip(1) {
        note.duration = Some(TickSpan::new(0));
    }
    let document = candidate.validate(&assets).unwrap();
    let result = arpeggiate(&document, placement, 90, 111).unwrap();
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| (n.onset().get(), n.pitch().as_u8()))
            .collect::<Vec<_>>(),
        vec![(90, 64), (100, 64), (110, 64)]
    );
    assert!(
        arpeggiate(&document, placement, 10, 10)
            .unwrap()
            .notes()
            .is_empty()
    );
}

#[test]
fn arpeggiator_note_hosts_apply_whole_articulation_probability() {
    use perty_project::occurrence::{EmissionStep, NoteHost};
    let (document, assets, placement) = arp_fixture(vec![arp_config("up", json!({"ticks":10}))]);
    let mut candidate = document.candidate();
    let graph = candidate.patterns[0].note_graph.take().unwrap();
    for note in &mut candidate.patterns[0].notes {
        note.note_graph = Some(graph);
    }
    candidate.patterns[0].notes[0].expression = Some(
        serde_json::from_value(
            json!({"vibrato":null,"accent":null,"gate":null,"ghost":false,"probability":0.0}),
        )
        .unwrap(),
    );
    let document = candidate.validate(&assets).unwrap();
    let result = arpeggiate(&document, placement, 0, 20).unwrap();
    assert_eq!(result.notes().len(), 4);
    assert!(result.notes().iter().all(|n| matches!(
        n.occurrence().path().last(),
        Some(EmissionStep::Node {
            host: NoteHost::Note(_),
            ..
        })
    )));
    assert!(result.notes().iter().all(|n| n.pitch().as_u8() != 64));
}

#[test]
fn arpeggiator_work_material_and_held_capacity_refuse_without_truncation() {
    use perty_project::{note_generation::GeneratorWindow, note_transforms::*, occurrence::*};
    let (document, _, placement) =
        arp_fixture(vec![arp_config("chord", json!({"milli_hertz":50_000}))]);
    let prepare = |document: &ProjectDocument, limits| {
        document.prepare_arpeggiated_note_transforms(
            placement,
            PlacementPass::new(0),
            TransportPass::new(0),
            GeneratorWindow::new(LocalNoteTick::new(0), LocalNoteTick::new(100)).unwrap(),
            limits,
            NoteClockSegmentCount::new(32),
        )
    };
    let mut limits = transform_limits();
    limits.work = NoteTransformWork::new(30);
    assert!(matches!(
        prepare(&document, limits),
        Err(ArpeggiatedNoteTransformError::Transform(
            NoteTransformError::Work { node: Some(_), .. }
        ))
    ));
    let mut limits = transform_limits();
    limits.material = NoteMaterialCount::new(3);
    assert!(matches!(
        prepare(&document, limits),
        Err(ArpeggiatedNoteTransformError::Transform(
            NoteTransformError::Material { node: Some(_), .. }
        ))
    ));
    let (document, assets, placement) = arp_fixture(vec![arp_config("up", json!({"ticks":10}))]);
    let mut candidate = document.candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    for _ in 3..40 {
        let mut note = candidate.patterns[0].notes[0].clone();
        note.id = mint(&mut batch);
        candidate.patterns[0].note_order.push(note.id);
        candidate.patterns[0].notes.push(note);
    }
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let document = candidate.validate(&assets).unwrap();
    assert!(
        matches!(arpeggiate(&document,placement,0,1),Err(ArpeggiatedNoteTransformError::Transform(NoteTransformError::FanOut { required,capacity,.. })) if required.get()==40 && capacity.get()==16)
    );
}

#[test]
fn arpeggiator_consumes_finite_euclidean_material_without_authored_sources() {
    let (document, assets, placement) = arp_fixture(vec![
        euclidean(4, 4, 0, 10),
        arp_config("up", json!({"ticks":2})),
    ]);
    let mut candidate = document.candidate();
    candidate.patterns[0].notes.clear();
    candidate.patterns[0].note_order.clear();
    candidate.editor.note_lanes.clear();
    let document = candidate.validate(&assets).unwrap();
    let result = arpeggiate(&document, placement, 0, 30).unwrap();
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        (0..30).step_by(2).collect::<Vec<_>>()
    );
    assert!(result.notes().iter().all(|n| matches!(
        n.occurrence().origin(),
        perty_project::occurrence::NoteOrigin::Generated { .. }
    )));
}

#[test]
fn arpeggiator_keeps_negative_ornament_sources_and_refuses_out_of_range_pitch() {
    use perty_project::{
        note_grid::{ArpOctaves, NoteGridConfig},
        note_transforms::*,
    };
    let (document, assets, placement) = arp_fixture(vec![arp_config("up", json!({"ticks":1}))]);
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].start = ClipTick::new(1);
    candidate.patterns[0].notes[0].ornament = Some(source_ornament());
    for note in candidate.patterns[0].notes.iter_mut().skip(1) {
        note.duration = Some(TickSpan::new(0));
    }
    let negative = candidate.validate(&assets).unwrap();
    assert_eq!(
        arpeggiate(&negative, placement, -4, 2)
            .unwrap()
            .notes()
            .iter()
            .map(|n| (n.onset().get(), n.pitch().as_u8()))
            .collect::<Vec<_>>(),
        vec![(-3, 71), (-1, 71), (1, 64)]
    );
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].pitch = MidiNote::new(127).unwrap();
    for note in candidate.patterns[0].notes.iter_mut().skip(1) {
        note.duration = Some(TickSpan::new(0));
    }
    let NoteGridConfig::Arpeggiator(arp) = &mut candidate.note_graphs[0].nodes[0].config else {
        panic!()
    };
    arp.octaves = ArpOctaves::try_from(2).unwrap();
    let high = candidate.validate(&assets).unwrap();
    assert!(matches!(
        arpeggiate(&high, placement, 0, 2),
        Err(ArpeggiatedNoteTransformError::Transform(
            NoteTransformError::Pitch { .. }
        ))
    ));
}

#[test]
fn arpeggiator_chord_neighbor_edits_preserve_child_identity_and_randomness() {
    use perty_project::occurrence::NoteOrigin;
    let (document, assets, placement) = arp_fixture(vec![
        arp_config("chord", json!({"ticks":10})),
        transform_config(r#"{"humanize":{"velocity":0.5,"gate":0.5,"seed":"0"}}"#),
    ]);
    let b = document.data().patterns[0].notes[1].id;
    let before = arpeggiate(&document, placement, 0, 20).unwrap();
    let original = before
        .notes()
        .iter()
        .find(|n| n.onset().get() == 10 && n.occurrence().origin() == NoteOrigin::Authored(b))
        .unwrap();
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].duration = Some(TickSpan::new(5));
    let changed = candidate.validate(&assets).unwrap();
    let after = arpeggiate(&changed, placement, 0, 20).unwrap();
    let retained = after
        .notes()
        .iter()
        .find(|n| n.onset().get() == 10 && n.occurrence().origin() == NoteOrigin::Authored(b))
        .unwrap();
    assert_eq!(original, retained);
}

#[test]
fn arpeggiator_equal_pitch_modes_keep_authored_tie_order() {
    for mode in ["up", "down"] {
        let (document, assets, placement) =
            arp_fixture(vec![arp_config(mode, json!({"ticks":10}))]);
        let mut candidate = document.candidate();
        for (note, velocity) in candidate.patterns[0]
            .notes
            .iter_mut()
            .take(2)
            .zip([0.2, 0.8])
        {
            note.pitch = MidiNote::new(60).unwrap();
            note.velocity = NoteVelocity::new(unit(velocity));
        }
        candidate.patterns[0].notes[2].duration = Some(TickSpan::new(0));
        let document = candidate.validate(&assets).unwrap();
        let result = arpeggiate(&document, placement, 0, 20).unwrap();
        assert_eq!(
            result
                .notes()
                .iter()
                .map(|n| n.velocity().as_unit())
                .collect::<Vec<_>>(),
            vec![unit(0.2), unit(0.8)]
        );
    }
}

#[test]
fn arpeggiator_reads_upstream_echo_records_and_runs_after_note_scope() {
    use perty_project::occurrence::{EmissionStep, NoteHost};
    let (document, assets, placement) = arp_fixture(vec![
        transform_config(r#"{"delay":{"delay":2,"repeats":1,"feedback":0.5}}"#),
        arp_config("as_played", json!({"ticks":1})),
    ]);
    let mut candidate = document.candidate();
    for note in candidate.patterns[0].notes.iter_mut().skip(1) {
        note.duration = Some(TickSpan::new(0));
    }
    let document = candidate.validate(&assets).unwrap();
    let result = arpeggiate(&document, placement, 0, 5).unwrap();
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| n.velocity().as_unit())
            .collect::<Vec<_>>(),
        vec![
            UnitValue::MAX,
            UnitValue::MAX,
            UnitValue::MAX,
            unit(0.5),
            UnitValue::MAX
        ]
    );
    assert_eq!(result.notes()[3].occurrence().path().len(), 2);
    let (document, assets, placement) = arp_fixture(vec![arp_config("up", json!({"ticks":10}))]);
    let mut candidate = document.candidate();
    let graph = candidate.patterns[0].note_graph.unwrap();
    for note in &mut candidate.patterns[0].notes {
        note.note_graph = Some(graph);
    }
    let document = candidate.validate(&assets).unwrap();
    let result = arpeggiate(&document, placement, 0, 20).unwrap();
    assert_eq!(result.notes().len(), 2);
    assert!(result.notes().iter().all(|n| matches!(
        n.occurrence().path(),
        [
            EmissionStep::Node {
                host: NoteHost::Note(_),
                ..
            },
            EmissionStep::Node {
                host: NoteHost::Pattern(_),
                ..
            }
        ]
    )));
}
