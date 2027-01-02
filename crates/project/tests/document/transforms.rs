//! Deterministic and seeded note transforms.
use super::*;

pub(super) fn occurrence_fixture() -> (ProjectDocument, CanonicalAssets, PlacementId) {
    use perty_project::timeline::*;
    let (mut candidate, assets) = note_grid_fixture();
    let graph = candidate.note_graphs[0].id;
    for note in &mut candidate.patterns[0].notes {
        note.note_graph = Some(graph);
    }
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let placement = mint(&mut batch);
    candidate.placements = vec![Placement::Pattern(PatternPlacement {
        id: placement,
        pattern: candidate.patterns[0].id,
        track: candidate.tracks[0].id(),
        start: SongTick::new(0),
        length_override: None,
        loop_mode: LoopMode::Repeat,
        transpose: Transpose::try_from(Semitones::new(0.0).unwrap()).unwrap(),
        gain: gain(1.0),
        node_bindings: vec![],
    })];
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate.validate(&assets).unwrap(), assets, placement)
}

pub(super) fn source_ornament() -> Ornament {
    Ornament {
        count: OrnamentHitCount::new(3),
        spacing: TickSpan::new(2),
        spacing_curve: OrnamentSpacing::Even,
        dynamics: OrnamentDynamics::Flat,
        placement: OrnamentPlacement::LeadIn,
        pitch_offset: PitchOffset::try_from(Semitones::new(7.0).unwrap()).unwrap(),
        grace_gate: unit(0.5),
    }
}

pub(super) fn transform_config(text: &str) -> perty_project::note_grid::NoteGridConfig {
    serde_json::from_str(text).unwrap()
}

pub(super) fn transform_fixture(
    configs: Vec<perty_project::note_grid::NoteGridConfig>,
) -> (ProjectDocument, CanonicalAssets, PlacementId) {
    use perty_project::note_grid::*;
    let (document, assets, placement) = occurrence_fixture();
    let mut candidate = document.candidate();
    for (index, note) in candidate.patterns[0].notes.iter_mut().enumerate() {
        note.note_graph = None;
        note.start = ClipTick::new(10 + u64::try_from(index).unwrap() * 10);
        note.duration = if index == 0 {
            Some(TickSpan::new(25))
        } else {
            None
        };
        note.pitch = MidiNote::C4;
        note.velocity = NoteVelocity::new(UnitValue::MAX);
    }
    let graph = &mut candidate.note_graphs[0];
    let ids: Vec<_> = graph
        .nodes
        .iter()
        .take(configs.len())
        .map(|n| n.id)
        .collect();
    for (node, config) in graph.nodes.iter_mut().zip(configs) {
        node.config = config;
    }
    graph.edges.truncate(ids.len().saturating_sub(1));
    for (edge, pair) in graph.edges.iter_mut().zip(ids.windows(2)) {
        edge.from = pair[0];
        edge.to = pair[1];
        edge.signal = NoteSignal::Notes;
        edge.input = NoteInput::Notes;
    }
    graph.output = ids
        .last()
        .copied()
        .map_or(NoteGridOutput::Source, NoteGridOutput::Node);
    (candidate.validate(&assets).unwrap(), assets, placement)
}

pub(super) fn transform_limits() -> perty_project::note_transforms::NoteTransformLimits {
    use perty_project::{note_sources::NoteSourceCount, note_transforms::*};
    NoteTransformLimits {
        graph: note_grid_limits(),
        sources: NoteSourceCount::new(1000),
        material: NoteMaterialCount::new(10000),
        work: NoteTransformWork::new(100000),
    }
}

pub(super) fn transform(
    document: &ProjectDocument,
    placement: PlacementId,
    limits: perty_project::note_transforms::NoteTransformLimits,
) -> Result<
    perty_project::note_transforms::PreparedNoteTransforms,
    perty_project::note_transforms::NoteTransformError,
> {
    use perty_project::occurrence::*;
    document.prepare_note_transforms(
        placement,
        PlacementPass::new(1),
        TransportPass::new(2),
        limits,
    )
}

#[test]
fn deterministic_graph_transforms_follow_edges_and_ignore_declaration_order() {
    let configs = vec![
        transform_config(
            r#"{"chord":{"selection":"all","intervals":[0,4,7],"strum":0,"direction":"up","mode":"chromatic","root":0,"mask":2741,"inversion":0,"out_of_range":"clamp"}}"#,
        ),
        transform_config(r#"{"delay":{"delay":10,"repeats":2,"feedback":0.5}}"#),
    ];
    let (document, assets, placement) = transform_fixture(configs);
    let result = transform(&document, placement, transform_limits()).unwrap();
    assert_eq!(result.notes().len(), 18);
    assert_eq!(result.sources().raw().len(), 2);
    assert!(
        result
            .notes()
            .windows(2)
            .all(|pair| pair[0].onset() <= pair[1].onset())
    );
    let identities: std::collections::BTreeSet<_> =
        result.notes().iter().map(|n| n.occurrence()).collect();
    assert_eq!(identities.len(), 18);
    let mut changed = document.candidate();
    changed.note_graphs[0].nodes.reverse();
    changed.note_graphs[0].edges.reverse();
    changed.patterns[0].notes.reverse();
    let changed = changed.validate(&assets).unwrap();
    assert_eq!(
        result,
        transform(&changed, placement, transform_limits()).unwrap()
    );
}

pub(super) fn seeded_transform(
    document: &ProjectDocument,
    placement: PlacementId,
    pass: u64,
    transport: u64,
) -> Result<
    perty_project::note_transforms::PreparedSeededNoteTransforms,
    perty_project::note_transforms::NoteTransformError,
> {
    use perty_project::occurrence::*;
    document.prepare_seeded_note_transforms(
        placement,
        PlacementPass::new(pass),
        TransportPass::new(transport),
        transform_limits(),
    )
}

pub(super) fn seeded_projection(
    result: &perty_project::note_transforms::PreparedSeededNoteTransforms,
) -> std::collections::BTreeMap<
    (
        perty_project::occurrence::NoteOrigin,
        Vec<perty_project::occurrence::EmissionStep>,
    ),
    (u32, Option<TickSpan>),
> {
    result
        .notes()
        .iter()
        .map(|n| {
            (
                (n.occurrence().origin(), n.occurrence().path().to_vec()),
                (
                    n.velocity().as_unit().as_normalized().as_f32().to_bits(),
                    n.duration(),
                ),
            )
        })
        .collect()
}

#[test]
fn a_seeded_transform_that_varies_nothing_keeps_the_notes() {
    use perty_project::note_transforms::*;
    let (document, assets, placement) = transform_fixture(vec![transform_config(
        r#"{"humanize":{"velocity":0.0,"gate":0.0,"seed":"0"}}"#,
    )]);
    assert!(matches!(
        transform(&document, placement, transform_limits()),
        Err(NoteTransformError::Unsupported { .. })
    ));
    let mut candidate = document.candidate();
    candidate.seed = ProjectSeed::new(0);
    let explicit = candidate.validate(&assets).unwrap();
    let result = seeded_transform(&explicit, placement, 0, 0).unwrap();
    assert_eq!(result.notes(), result.sources().ornamented());
    assert_eq!(result.probability_rejections().get(), 0);
    assert_eq!(
        result,
        seeded_transform(&explicit, placement, 0, 0).unwrap()
    );
}

/// Different project seeds change seeded transforms deterministically.
#[test]
fn project_seed_controls_seeded_transforms_deterministically() {
    let (document, assets, placement) = transform_fixture(vec![transform_config(
        r#"{"humanize":{"velocity":0.4,"gate":0.4,"seed":"0"}}"#,
    )]);
    let play = |seed: u64| {
        let mut candidate = document.candidate();
        candidate.seed = ProjectSeed::new(seed);
        let document = candidate.validate(&assets).unwrap();
        seeded_projection(&seeded_transform(&document, placement, 0, 0).unwrap())
    };
    assert_eq!(play(1), play(1));
    assert_ne!(play(1), play(2));
}

#[test]
fn humanize_draws_survive_storage_tie_order_and_pass_changes() {
    let (document, assets, placement) = transform_fixture(vec![transform_config(
        r#"{"humanize":{"velocity":0.4,"gate":0.4,"seed":"18446744073709551615"}}"#,
    )]);
    let mut candidate = document.candidate();
    for note in &mut candidate.patterns[0].notes {
        note.start = ClipTick::new(10);
        note.velocity = NoteVelocity::new(unit(0.5));
        note.duration = Some(TickSpan::new(1000));
    }
    let document = candidate.validate(&assets).unwrap();
    let baseline = seeded_transform(&document, placement, 1, 2).unwrap();
    assert_eq!(
        seeded_projection(&baseline),
        seeded_projection(&seeded_transform(&document, placement, 9, 8).unwrap())
    );
    let mut reordered = document.candidate();
    reordered.patterns[0].notes.reverse();
    reordered.patterns[0].note_order.reverse();
    reordered.note_graphs[0].nodes.reverse();
    reordered.note_graphs[0].edges.reverse();
    let reordered = reordered.validate(&assets).unwrap();
    assert_eq!(
        seeded_projection(&baseline),
        seeded_projection(&seeded_transform(&reordered, placement, 1, 2).unwrap())
    );
    let mut changed = document.candidate();
    changed.seed = ProjectSeed::new(1);
    let changed = changed.validate(&assets).unwrap();
    assert_ne!(
        seeded_projection(&baseline),
        seeded_projection(&seeded_transform(&changed, placement, 1, 2).unwrap())
    );
    assert!(
        baseline
            .notes()
            .iter()
            .all(|n| n.occurrence().path().is_empty())
    );
}

#[test]
fn humanize_velocity_and_gate_use_independent_draws_and_keep_absence_and_zero() {
    let (document, assets, placement) = transform_fixture(vec![transform_config(
        r#"{"humanize":{"velocity":0.5,"gate":0.5,"seed":"123"}}"#,
    )]);
    let mut candidate = document.candidate();
    for note in &mut candidate.patterns[0].notes {
        note.velocity = NoteVelocity::new(unit(0.5));
    }
    let document = candidate.validate(&assets).unwrap();
    let baseline = seeded_transform(&document, placement, 0, 0).unwrap();
    let mut velocity_only = document.candidate();
    velocity_only.note_graphs[0].nodes[0].config =
        transform_config(r#"{"humanize":{"velocity":0.5,"gate":0.0,"seed":"123"}}"#);
    let velocity_only =
        seeded_transform(&velocity_only.validate(&assets).unwrap(), placement, 0, 0).unwrap();
    assert_eq!(
        baseline
            .notes()
            .iter()
            .map(|n| n.velocity())
            .collect::<Vec<_>>(),
        velocity_only
            .notes()
            .iter()
            .map(|n| n.velocity())
            .collect::<Vec<_>>()
    );
    let mut gate_only = document.candidate();
    gate_only.note_graphs[0].nodes[0].config =
        transform_config(r#"{"humanize":{"velocity":0.0,"gate":0.5,"seed":"123"}}"#);
    let gate_only =
        seeded_transform(&gate_only.validate(&assets).unwrap(), placement, 0, 0).unwrap();
    assert_eq!(
        baseline
            .notes()
            .iter()
            .map(|n| n.duration())
            .collect::<Vec<_>>(),
        gate_only
            .notes()
            .iter()
            .map(|n| n.duration())
            .collect::<Vec<_>>()
    );
    assert_eq!(baseline.notes()[1].duration(), None);
    let mut zero = document.candidate();
    zero.patterns[0].notes[0].duration = Some(TickSpan::new(0));
    let zero = seeded_transform(&zero.validate(&assets).unwrap(), placement, 0, 0).unwrap();
    assert_eq!(zero.notes()[0].duration(), Some(TickSpan::new(0)));
}

#[test]
fn per_note_probability_filters_whole_articulations_and_rerolls_passes() {
    use perty_project::occurrence::NoteOrigin;
    let (document, assets, placement) = transform_fixture(vec![transform_config(
        r#"{"chord":{"selection":"all","intervals":[0,4,7],"strum":0,"direction":"up","mode":"chromatic","root":0,"mask":2741,"inversion":0,"out_of_range":"clamp"}}"#,
    )]);
    let mut candidate = document.candidate();
    let graph = candidate.note_graphs[0].id;
    let note = &mut candidate.patterns[0].notes[0];
    let id = note.id;
    note.note_graph = Some(graph);
    note.ornament = Some(source_ornament());
    note.expression = Some(NoteExpression {
        vibrato: None,
        accent: None,
        gate: None,
        ghost: false,
        probability: Some(UnitValue::MIN),
    });
    let blocked = candidate.clone().validate(&assets).unwrap();
    assert_eq!(
        transform(&blocked, placement, transform_limits())
            .unwrap()
            .notes()
            .len(),
        30
    );
    let result = seeded_transform(&blocked, placement, 0, 0).unwrap();
    assert_eq!(result.notes().len(), 3);
    assert_eq!(result.probability_rejections().get(), 3);
    candidate.patterns[0].notes[0]
        .expression
        .as_mut()
        .unwrap()
        .probability = Some(UnitValue::MAX);
    let all = seeded_transform(
        &candidate.clone().validate(&assets).unwrap(),
        placement,
        0,
        0,
    )
    .unwrap();
    assert_eq!(all.notes().len(), 30);
    assert_eq!(all.probability_rejections().get(), 0);
    candidate.patterns[0].notes[0]
        .expression
        .as_mut()
        .unwrap()
        .probability = Some(unit(0.5));
    let document = candidate.validate(&assets).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for pass in 0..32 {
        let result = seeded_transform(&document, placement, pass, 0).unwrap();
        let count = result
            .notes()
            .iter()
            .filter(|n| n.occurrence().origin() == NoteOrigin::Authored(id))
            .count();
        assert!(count == 0 || count == 27);
        seen.insert(count);
    }
    assert_eq!(seen, std::collections::BTreeSet::from([0, 27]));
}

#[test]
fn graph_probability_masks_repeat_across_passes_and_thresholds_reuse_draws() {
    let (document, assets, placement) = transform_fixture(vec![
        transform_config(
            r#"{"chord":{"selection":"all","intervals":[0,4,7],"strum":0,"direction":"up","mode":"chromatic","root":0,"mask":2741,"inversion":0,"out_of_range":"clamp"}}"#,
        ),
        transform_config(r#"{"probability_gate":{"probability":0.5,"seed":"123"}}"#),
    ]);
    let baseline = seeded_transform(&document, placement, 1, 2).unwrap();
    assert_eq!(
        seeded_projection(&baseline),
        seeded_projection(&seeded_transform(&document, placement, 9, 8).unwrap())
    );
    assert_eq!(
        baseline.notes().len() + baseline.probability_rejections().get(),
        6
    );
    let mut sets = vec![];
    for threshold in [0.0, 0.25, 0.75, 1.0] {
        let mut candidate = document.candidate();
        candidate.note_graphs[0].nodes[1].config = transform_config(&format!(
            r#"{{"probability_gate":{{"probability":{threshold},"seed":"123"}}}}"#
        ));
        let result =
            seeded_transform(&candidate.validate(&assets).unwrap(), placement, 1, 2).unwrap();
        sets.push(
            seeded_projection(&result)
                .into_keys()
                .collect::<std::collections::BTreeSet<_>>(),
        );
    }
    assert!(sets[0].is_empty());
    assert_eq!(sets[3].len(), 6);
    assert!(sets.windows(2).all(|pair| pair[0].is_subset(&pair[1])));
}

#[test]
fn seeded_probability_does_not_ignore_connected_control_inputs() {
    use perty_project::{note_grid::*, note_transforms::*};
    let (document, assets, placement) = transform_fixture(vec![transform_config(
        r#"{"probability_gate":{"probability":1.0,"seed":"0"}}"#,
    )]);
    let mut candidate = document.candidate();
    let graph = &mut candidate.note_graphs[0];
    let node = graph.nodes[0].id;
    let source = graph.nodes[7].id;
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    graph.edges.push(NoteGridEdge {
        id: mint(&mut batch),
        from: source,
        to: node,
        signal: NoteSignal::Value,
        input: NoteInput::Control(port("threshold")),
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let controlled = candidate.validate(&assets).unwrap();
    assert!(
        matches!(seeded_transform(&controlled, placement, 0, 0), Err(NoteTransformError::Unsupported { node: rejected, .. }) if rejected == node)
    );
}
