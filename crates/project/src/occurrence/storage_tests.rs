//! Borrowed-prefix identity equivalence and exact output-path allocation.
use super::*;
use crate::canonical_test_fixture as fixture;
use crate::{
    authoring::AllocationAuthority,
    identity::AllocationState,
    note_grid::{NoteGrid, NoteGridNode, NoteGridOutput},
};
fn setup() -> (ProjectDocument, crate::assets::CanonicalAssets, Vec<NodeId>) {
    let (mut data, assets) = fixture::fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let graph = batch.allocate().unwrap();
    let configs = [
        r#"{"chord":{"selection":"all","intervals":[0,4,7],"strum":0,"direction":"up"}}"#,
        r#"{"delay":{"version":2,"delay":120,"repeats":3,"feedback":0.5}}"#,
        r#"{"ratchet":{"step_length":30,"count":4,"decay":0.5}}"#,
        r#"{"euclidean":{"steps":8,"pulses":3,"rotation":1,"step_length":120,"pitch":65,"velocity":0.7}}"#,
    ];
    let nodes: Vec<_> = configs
        .into_iter()
        .map(|text| NoteGridNode {
            id: batch.allocate().unwrap(),
            description: String::new(),
            config: serde_json::from_str(text).unwrap(),
        })
        .collect();
    let ids = nodes.iter().map(|n| n.id).collect();
    data.note_graphs.push(NoteGrid {
        id: graph,
        name: String::new(),
        description: String::new(),
        color: None,
        nodes,
        edges: Vec::new(),
        output: NoteGridOutput::Source,
    });
    data.patterns[0].note_graph = Some(graph);
    data.patterns[0].notes[0].note_graph = Some(graph);
    data.patterns[0].notes[0].ornament=Some(serde_json::from_str(r#"{"count":3,"spacing":2,"spacing_curve":"even","dynamics":"flat","placement":"on_beat","pitch_offset":0.0,"grace_gate":0.5}"#).unwrap());
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    (data.validate(&assets).unwrap(), assets, ids)
}
fn raw(doc: &ProjectDocument) -> LogicalNoteOccurrence {
    doc.note_occurrence(
        doc.data().placements[0].id(),
        doc.data().patterns[0].notes[0].id,
        PlacementPass::new(2),
        TransportPass::new(3),
    )
    .unwrap()
}
fn steps(doc: &ProjectDocument, nodes: &[NodeId]) -> Vec<EmissionStep> {
    let mut steps = vec![
        EmissionStep::Ornament {
            hit: EmissionOrdinal::new(0),
        },
        EmissionStep::Ornament {
            hit: EmissionOrdinal::new(1),
        },
        EmissionStep::Ornament {
            hit: EmissionOrdinal::new(3),
        },
    ];
    let pattern = doc.data().patterns[0].id;
    let note = doc.data().patterns[0].notes[0].id;
    for host in [NoteHost::Note(note), NoteHost::Pattern(pattern)] {
        for (node, role) in [
            (nodes[0], EmissionRole::ChordTone(EmissionOrdinal::new(0))),
            (nodes[0], EmissionRole::ChordTone(EmissionOrdinal::new(3))),
            (nodes[1], EmissionRole::DelayEcho(EmissionOrdinal::new(1))),
            (nodes[1], EmissionRole::DelayEcho(EmissionOrdinal::new(0))),
            (nodes[2], EmissionRole::RatchetHit(EmissionOrdinal::new(0))),
        ] {
            steps.push(EmissionStep::Node { host, node, role });
        }
    }
    steps
}
fn check(
    doc: &ProjectDocument,
    source: &LogicalNoteOccurrence,
    step: EmissionStep,
) -> Option<LogicalNoteOccurrence> {
    let mut validation = None;
    let counted = allocation_counter::measure(|| {
        validation = Some(doc.check_occurrence(source));
    });
    assert_eq!(counted.count_total, 0);
    assert_eq!(validation.unwrap(), original::check_occurrence(doc, source));
    let mut result = None;
    let counted = allocation_counter::measure(|| {
        result = Some(doc.append_note_emission(source, step));
    });
    let result = result.unwrap();
    assert_eq!(result, original::append(doc, source, step));
    match result {
        Ok(output) => {
            let bytes = u64::try_from(path_layout(output.path.len()).unwrap().size()).unwrap();
            assert_eq!(counted.bytes_total, bytes);
            assert_eq!(counted.bytes_max, bytes);
            assert_eq!(u64::try_from(counted.bytes_current).unwrap(), bytes);
            assert_eq!(output.path.capacity(), output.path.len());
            Some(output)
        }
        Err(_) => {
            assert_eq!(counted.count_total, 0);
            None
        }
    }
}
#[test]
fn borrowed_prefixes_and_fallible_appends_match_original_staging_kinds_and_normalization() {
    let (doc, _, nodes) = setup();
    let seed = raw(&doc);
    let choices = steps(&doc, &nodes);
    let generated = doc
        .generated_occurrence(
            seed.placement.unwrap(),
            NoteHost::Note(doc.data().patterns[0].notes[0].id),
            nodes[3],
            LocalNoteTick::new(-1),
            seed.placement_pass,
            seed.transport_pass,
        )
        .unwrap();
    let mut sources = vec![seed, generated];
    for _ in 0..3 {
        let mut next = Vec::new();
        for source in &sources {
            for step in &choices {
                if let Some(output) = check(&doc, source, *step) {
                    next.push(output);
                }
            }
        }
        sources = next;
    }
    let mut forged = raw(&doc);
    forged.path.push(EmissionStep::Ornament {
        hit: EmissionOrdinal::new(0),
    });
    assert_eq!(
        doc.check_occurrence(&forged),
        Err(OccurrenceError::NonCanonicalPath)
    );
    for step in choices {
        drop(check(&doc, &forged, step));
    }
}
#[test]
fn stale_namespace_removed_changed_nodes_and_noncanonical_prefixes_allocate_nothing_on_refusal() {
    let (doc, assets, nodes) = setup();
    let source = raw(&doc);
    let step = steps(&doc, &nodes)[3];
    let derived = doc.append_note_emission(&source, step).unwrap();
    let mut changed = doc.candidate();
    changed.note_graphs[0].nodes.retain(|n| n.id != nodes[0]);
    let removed = changed.validate(&assets).unwrap();
    assert!(check(&removed, &derived, step).is_none());
    let mut changed = doc.candidate();
    changed.note_graphs[0].nodes[0].config = doc.data().note_graphs[0].nodes[1].config.clone();
    let changed = changed.validate(&assets).unwrap();
    assert!(check(&changed, &derived, step).is_none());
    let mut foreign = doc.candidate();
    foreign.allocation = AllocationState::new(ProjectNamespace::from_bytes([88; 16]))
        .with_high_water(foreign.allocation.high_water());
    let foreign = foreign.validate(&assets).unwrap();
    assert!(check(&foreign, &derived, step).is_none());
    let mut noncanonical = source.clone();
    noncanonical.path.push(EmissionStep::Ornament {
        hit: EmissionOrdinal::new(0),
    });
    assert!(check(&doc, &noncanonical, step).is_none());
}
#[test]
fn occurrence_storage_uses_real_reservation_failures_and_rejects_overgrants_before_copy() {
    let (doc, _, _) = setup();
    let source = raw(&doc);
    let before = source.clone();
    assert!(matches!(
        path_layout(usize::MAX),
        Err(OccurrenceError::StorageLayout)
    ));
    let failure = Vec::<u8>::new().try_reserve_exact(usize::MAX).unwrap_err();
    assert_eq!(
        source.copy_with_allocator(None, |_, _| Err(failure)),
        Err(OccurrenceError::StorageAllocation)
    );
    assert_eq!(
        source.copy_with_allocator(None, |path, count| path.try_reserve_exact(count + 1)),
        Err(OccurrenceError::StorageCapacity)
    );
    assert_eq!(source, before);
}
