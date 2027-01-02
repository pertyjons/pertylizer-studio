//! Note transforms through the real pipeline.
use super::*;
use crate::{
    authoring::AllocationAuthority,
    canonical_test_fixture as fixture,
    note_grid::{NoteGrid, NoteGridEdge, NoteGridNode, NoteGridOutput, NoteInput, NoteSignal},
    notes::{
        ClipTick, Ornament, OrnamentDynamics, OrnamentHitCount, OrnamentPlacement, OrnamentSpacing,
    },
    values::PitchOffset,
};
use perty_core::units::Semitones;
pub(super) fn limits() -> NoteTransformLimits {
    NoteTransformLimits {
        graph: NoteGridAnalysisLimits {
            nodes: 32.try_into().unwrap(),
            edges: 64.try_into().unwrap(),
        },
        sources: NoteSourceCount::new(1024),
        material: NoteMaterialCount::new(256),
        work: NoteTransformWork::new(1_000_000),
    }
}
pub(super) fn setup(configs: &[String], shared: bool) -> (ProjectDocument, PlacementId) {
    let (mut data, assets) = fixture::fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let graph = batch.allocate().unwrap();
    let nodes: Vec<_> = configs
        .iter()
        .map(|text| NoteGridNode {
            id: batch.allocate().unwrap(),
            description: String::new(),
            config: serde_json::from_str(text).unwrap(),
        })
        .collect();
    let edges = nodes
        .windows(2)
        .map(|pair| NoteGridEdge {
            id: batch.allocate().unwrap(),
            from: pair[0].id,
            to: pair[1].id,
            signal: NoteSignal::Notes,
            input: NoteInput::Notes,
        })
        .collect();
    let output = nodes
        .last()
        .map_or(NoteGridOutput::Source, |node| NoteGridOutput::Node(node.id));
    data.note_graphs.push(NoteGrid {
        id: graph,
        name: String::new(),
        description: String::new(),
        color: None,
        nodes,
        edges,
        output,
    });
    data.patterns[0].note_graph = Some(graph);
    let mut template = data.patterns[0].notes[0].clone();
    template.duration = Some(TickSpan::new(160));
    template.ornament = Some(Ornament {
        count: OrnamentHitCount::new(2),
        spacing: TickSpan::new(1),
        spacing_curve: OrnamentSpacing::Even,
        dynamics: OrnamentDynamics::Flat,
        placement: OrnamentPlacement::OnBeat,
        pitch_offset: PitchOffset::try_from(Semitones::ZERO).unwrap(),
        grace_gate: UnitValue::try_from(0.5).unwrap(),
    });
    template.note_graph = shared.then_some(graph);
    data.patterns[0].notes.clear();
    for index in 0..3 {
        let mut note = template.clone();
        if index > 0 {
            note.id = batch.allocate().unwrap();
        }
        note.start = ClipTick::new(if index == 1 { 120 } else { 0 });
        note.pitch = MidiNote::new(if index == 2 { 60 } else { 64 }).unwrap();
        data.patterns[0].notes.push(note);
    }
    data.patterns[0].note_order = data.patterns[0]
        .notes
        .iter()
        .rev()
        .map(|note| note.id)
        .collect();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let placement = data.placements[0].id();
    (data.validate(&assets).unwrap(), placement)
}

#[test]
fn note_then_pattern_paths_hold_every_step() {
    let chord =
        r#"{"chord":{"selection":"all","intervals":[0],"strum":0,"direction":"up","mode":"chromatic","root":0,"mask":2741,"inversion":0,"out_of_range":"clamp"}}"#.to_owned();
    let (doc, placement) = setup(&[chord.clone(), chord], true);
    let mut cap = limits();
    cap.graph.nodes = 2.try_into().unwrap();
    cap.graph.edges = 1.try_into().unwrap();
    let result = doc
        .prepare_scripted_note_transforms(
            placement,
            PlacementPass::new(0),
            TransportPass::new(0),
            GeneratorWindow::new(LocalNoteTick::new(0), LocalNoteTick::new(240)).unwrap(),
            cap,
            NoteClockSegmentCount::new(64),
        )
        .unwrap();
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|note| note.occurrence().path().len())
            .max(),
        // One step for the ornament and one per node in each of the two scopes.
        Some(5)
    );
}

#[test]
fn material_and_work_limits_refuse_the_preparation() {
    let (doc, placement) = setup(
        &[r#"{"delay":{"delay":5,"repeats":2,"feedback":0.5}}"#.to_owned()],
        true,
    );
    let window = GeneratorWindow::new(LocalNoteTick::new(0), LocalNoteTick::new(240)).unwrap();
    for (material, work) in [
        (5, 1_000_000),
        (6, 1_000_000),
        (256, 1),
        (256, 16),
        (256, 32),
    ] {
        let mut cap = limits();
        cap.material = NoteMaterialCount::new(material);
        cap.work = NoteTransformWork::new(work);
        let result = doc.prepare_scripted_note_transforms(
            placement,
            PlacementPass::new(0),
            TransportPass::new(0),
            window,
            cap,
            NoteClockSegmentCount::new(64),
        );
        assert!(result.is_err());
    }
}

mod fanout_tests;
