//! Generators, controls and probability.
use super::*;

pub(super) fn controlled_fixture(
    configs: Vec<perty_project::note_grid::NoteGridConfig>,
    control: perty_project::note_grid::NoteGridConfig,
    signal: perty_project::note_grid::NoteSignal,
) -> (ProjectDocument, CanonicalAssets, PlacementId) {
    use perty_project::note_grid::*;
    let receiver = configs.len() - 1;
    let (document, assets, placement) = transform_fixture(configs);
    let mut candidate = document.candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let graph = &mut candidate.note_graphs[0];
    let target = graph.nodes[receiver].id;
    let source = graph.nodes[11].id;
    graph.nodes[11].config = control;
    graph.edges.push(NoteGridEdge {
        id: mint(&mut batch),
        from: source,
        to: target,
        signal,
        input: NoteInput::Control(port("threshold")),
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate.validate(&assets).unwrap(), assets, placement)
}

pub(super) fn controlled(
    document: &ProjectDocument,
    placement: PlacementId,
) -> Result<
    perty_project::note_transforms::PreparedSeededNoteTransforms,
    perty_project::note_transforms::ControlledNoteTransformError,
> {
    use perty_project::occurrence::*;
    document.prepare_controlled_note_transforms(
        placement,
        PlacementPass::new(0),
        TransportPass::new(0),
        transform_limits(),
    )
}

pub(super) fn pass_all_gate() -> perty_project::note_grid::NoteGridConfig {
    transform_config(r#"{"probability_gate":{"probability":1.0,"seed":"0"}}"#)
}

pub(super) fn euclidean(
    steps: u32,
    pulses: u32,
    rotation: u32,
    step: u64,
) -> perty_project::note_grid::NoteGridConfig {
    transform_config(&format!(
        r#"{{"euclidean":{{"steps":{steps},"pulses":{pulses},"rotation":{rotation},"step_length":{step},"pitch":60,"velocity":0.75}}}}"#
    ))
}

pub(super) fn empty_generator_fixture(
    configs: Vec<perty_project::note_grid::NoteGridConfig>,
) -> (ProjectDocument, CanonicalAssets, PlacementId) {
    let (document, assets, placement) = transform_fixture(configs);
    let mut candidate = document.candidate();
    candidate.patterns[0].notes.clear();
    candidate.patterns[0].note_order.clear();
    candidate.editor.note_lanes.clear();
    (candidate.validate(&assets).unwrap(), assets, placement)
}

pub(super) fn generated(
    document: &ProjectDocument,
    placement: PlacementId,
    start: i128,
    end: i128,
    limits: perty_project::note_transforms::NoteTransformLimits,
) -> Result<
    perty_project::note_transforms::PreparedSeededNoteTransforms,
    perty_project::note_transforms::ControlledNoteTransformError,
> {
    use perty_project::{note_generation::GeneratorWindow, occurrence::*};
    document.prepare_generated_note_transforms(
        placement,
        PlacementPass::new(1),
        TransportPass::new(2),
        GeneratorWindow::new(LocalNoteTick::new(start), LocalNoteTick::new(end)).unwrap(),
        limits,
    )
}

#[test]
fn euclidean_generates_from_an_empty_pattern_with_full_origin_and_explicit_gate() {
    use perty_project::{note_transforms::*, occurrence::*};
    let (document, _assets, placement) = empty_generator_fixture(vec![euclidean(8, 3, 0, 10)]);
    assert!(matches!(
        controlled(&document, placement),
        Err(ControlledNoteTransformError::Transform(
            NoteTransformError::Unsupported { .. }
        ))
    ));
    let result = generated(&document, placement, 0, 80, transform_limits()).unwrap();
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        [0, 30, 60]
    );
    assert!(result.sources().raw().is_empty() && result.sources().ornamented().is_empty());
    for note in result.notes() {
        assert_eq!(note.duration(), Some(TickSpan::new(10)));
        assert_eq!(note.pitch(), MidiNote::C4);
        assert!(!note.legato() && note.glide().is_none() && note.expression().is_none());
        assert!(
            matches!(note.occurrence().origin(),NoteOrigin::Generated { host:NoteHost::Pattern(id),trigger,.. }
            if id==document.data().patterns[0].id && trigger==note.onset())
        );
        assert_eq!(
            note.occurrence().namespace(),
            document.data().allocation.namespace()
        );
    }
}

#[test]
fn signed_rotation_and_adjacent_half_open_windows_never_duplicate_a_trigger() {
    let (document, _assets, placement) = empty_generator_fixture(vec![euclidean(4, 1, 1, 10)]);
    let whole = generated(&document, placement, -40, 40, transform_limits()).unwrap();
    assert_eq!(
        whole
            .notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        [-10, 30]
    );
    let left = generated(&document, placement, -40, 0, transform_limits()).unwrap();
    let right = generated(&document, placement, 0, 40, transform_limits()).unwrap();
    let joined: Vec<_> = left.notes().iter().chain(right.notes()).cloned().collect();
    assert_eq!(whole.notes(), joined);
    assert!(
        generated(&document, placement, 0, 0, transform_limits())
            .unwrap()
            .notes()
            .is_empty()
    );
}

#[test]
fn generator_window_does_not_clip_downstream_echoes() {
    let (document, _assets, placement) = empty_generator_fixture(vec![
        euclidean(1, 1, 0, 10),
        transform_config(r#"{"delay":{"version":2,"delay":20,"repeats":1,"feedback":1.0}}"#),
    ]);
    let result = generated(&document, placement, 0, 10, transform_limits()).unwrap();
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        [0, 20]
    );
    assert_ne!(
        result.notes()[0].occurrence(),
        result.notes()[1].occurrence()
    );
}

#[test]
fn hidden_note_generators_ignore_unused_ornaments_and_keep_distinct_host_identities() {
    use perty_project::occurrence::*;
    let (document, assets, placement) = transform_fixture(vec![euclidean(1, 1, 0, 10)]);
    let mut candidate = document.candidate();
    let graph = candidate.note_graphs[0].id;
    candidate.patterns[0].note_graph = None;
    for note in &mut candidate.patterns[0].notes {
        note.start = ClipTick::new(1920);
        note.note_graph = Some(graph);
        let mut ornament = source_ornament();
        ornament.count = OrnamentHitCount::new(65);
        note.ornament = Some(ornament);
    }
    let document = candidate.clone().validate(&assets).unwrap();
    let mut limits = transform_limits();
    limits.sources = perty_project::note_sources::NoteSourceCount::new(2);
    let result = generated(&document, placement, 0, 20, limits).unwrap();
    assert_eq!(result.notes().len(), 4);
    assert!(result.sources().ornamented().is_empty());
    assert_eq!(result.sources().raw().len(), 2);
    let names: std::collections::BTreeSet<_> =
        result.notes().iter().map(|n| n.occurrence()).collect();
    assert_eq!(names.len(), 4);
    assert!(result.notes().iter().all(|n| matches!(
        n.occurrence().origin(),
        NoteOrigin::Generated {
            host: NoteHost::Note(_),
            ..
        }
    )));
    candidate.patterns[0].notes[0].expression = Some(NoteExpression {
        vibrato: None,
        accent: None,
        gate: None,
        ghost: false,
        probability: Some(UnitValue::MIN),
    });
    let gated = generated(
        &candidate.validate(&assets).unwrap(),
        placement,
        0,
        20,
        limits,
    )
    .unwrap();
    assert_eq!(gated.notes().len(), 2);
    assert_eq!(gated.probability_rejections().get(), 0); // No hypothetical generated records were materialized.
}

#[test]
fn a_pattern_generator_does_not_compile_unused_note_scripts_or_expand_their_ornaments() {
    use perty_project::note_grid::*;
    let (document, assets, placement) = transform_fixture(vec![euclidean(1, 1, 0, 10)]);
    let mut candidate = document.candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let graph_id = mint(&mut batch);
    let script = candidate.note_graphs[0].nodes.remove(9);
    candidate.note_graphs.push(NoteGrid {
        id: graph_id,
        name: "Unused invalid script".into(),
        description: String::new(),
        color: None,
        output: NoteGridOutput::Node(script.id),
        nodes: vec![script],
        edges: vec![],
    });
    for note in &mut candidate.patterns[0].notes {
        note.note_graph = Some(graph_id);
    }
    let mut ornament = source_ornament();
    ornament.count = OrnamentHitCount::new(65);
    candidate.patterns[0].notes[0].ornament = Some(ornament);
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let document = candidate.validate(&assets).unwrap();
    let mut limits = transform_limits();
    limits.sources = perty_project::note_sources::NoteSourceCount::new(2);
    let result = generated(&document, placement, 0, 20, limits).unwrap();
    assert_eq!(result.notes().len(), 2);
    assert_eq!(result.sources().raw().len(), 2);
    assert!(result.sources().ornamented().is_empty());
}

#[test]
fn euclidean_zero_laws_and_effective_pulses_do_not_truncate_stored_values() {
    for config in [
        euclidean(0, 1, 0, 10),
        euclidean(4, 0, 0, 10),
        euclidean(4, 1, 0, 0),
    ] {
        let (document, _assets, placement) = empty_generator_fixture(vec![config]);
        let mut limits = transform_limits();
        limits.work = perty_project::note_transforms::NoteTransformWork::new(0);
        assert!(
            generated(&document, placement, i128::MIN, i128::MAX, limits)
                .unwrap()
                .notes()
                .is_empty()
        );
    }
    let (document, _assets, placement) = empty_generator_fixture(vec![euclidean(4, 8, 0, 10)]);
    let result = generated(&document, placement, 0, 40, transform_limits()).unwrap();
    assert_eq!(result.notes().len(), 4);
    assert!(
        matches!(document.data().note_graphs[0].nodes[0].config,perty_project::note_grid::NoteGridConfig::Euclidean { pulses,.. } if pulses.get()==8)
    );
    let (wide, _assets, at) =
        empty_generator_fixture(vec![euclidean(u32::MAX, 1, u32::MAX - 1, 1)]);
    let rotated = generated(&wide, at, 0, 3, transform_limits()).unwrap();
    assert_eq!(
        rotated
            .notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        [1]
    );
    let (wide, _assets, at) =
        empty_generator_fixture(vec![euclidean(u32::MAX, u32::MAX, u32::MAX - 1, 1)]);
    assert_eq!(
        generated(&wide, at, 0, 3, transform_limits())
            .unwrap()
            .notes()
            .len(),
        3
    );
}

#[test]
fn sparse_generator_windows_charge_probes_and_refuse_without_a_partial_prefix() {
    use perty_project::note_transforms::*;
    let (document, _assets, placement) =
        empty_generator_fixture(vec![euclidean(1_000_000, 1, 0, 1)]);
    let before = serde_json::to_vec(&document.candidate()).unwrap();
    let mut limits = transform_limits();
    limits.work = NoteTransformWork::new(3);
    assert!(matches!(
        generated(&document, placement, 0, i128::MAX, limits),
        Err(ControlledNoteTransformError::Transform(
            NoteTransformError::Work { .. }
        ))
    ));
    let mut limits = transform_limits();
    limits.material = NoteMaterialCount::new(0);
    assert!(matches!(
        generated(&document, placement, 0, 1, limits),
        Err(ControlledNoteTransformError::Transform(
            NoteTransformError::Material { .. }
        ))
    ));
    assert_eq!(serde_json::to_vec(&document.candidate()).unwrap(), before);
}

#[test]
fn generator_boundaries_near_both_signed_extremes_do_not_wrap() {
    use perty_project::note_transforms::*;
    let (document, _assets, placement) = empty_generator_fixture(vec![euclidean(1, 1, 0, 4)]);
    let high = generated(
        &document,
        placement,
        i128::MAX - 3,
        i128::MAX,
        transform_limits(),
    );
    assert!(matches!(
        high,
        Err(ControlledNoteTransformError::Transform(
            NoteTransformError::Arithmetic { .. }
        ))
    ));
    assert!(
        generated(
            &document,
            placement,
            i128::MAX - 1,
            i128::MAX,
            transform_limits()
        )
        .unwrap()
        .notes()
        .is_empty()
    );
    let (last, _assets, last_placement) = empty_generator_fixture(vec![euclidean(1, 1, 0, 1)]);
    let fits = generated(
        &last,
        last_placement,
        i128::MAX - 1,
        i128::MAX,
        transform_limits(),
    )
    .unwrap();
    assert_eq!(fits.notes().len(), 1);
    assert_eq!(
        fits.notes()[0].onset().get() + i128::from(fits.notes()[0].duration().unwrap().as_u64()),
        i128::MAX
    );
    // A final non-pulse boundary advances beyond the domain without wrapping.
    let (silent, _assets, silent_placement) = empty_generator_fixture(vec![euclidean(4, 1, 0, 4)]);
    assert!(
        generated(
            &silent,
            silent_placement,
            i128::MAX - 3,
            i128::MAX,
            transform_limits()
        )
        .unwrap()
        .notes()
        .is_empty()
    );
    let low = generated(
        &document,
        placement,
        i128::MIN,
        i128::MIN + 5,
        transform_limits(),
    )
    .unwrap();
    assert_eq!(
        low.notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        [i128::MIN, i128::MIN + 4]
    );
}

#[test]
fn generated_onsets_flow_through_the_same_controlled_probability_stage() {
    use perty_project::note_grid::NoteSignal;
    let (document, _assets, placement) = controlled_fixture(
        vec![euclidean(1, 1, 0, 10), pass_all_gate()],
        transform_config(r#"{"note_lfo":{"shape":"square","period":20,"phase":0.0,"depth":1.0}}"#),
        NoteSignal::Value,
    );
    let result = generated(&document, placement, 0, 40, transform_limits()).unwrap();
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        [0, 20]
    );
}

#[test]
fn step_control_overrides_threshold_and_samples_retimed_delay_inputs() {
    use perty_project::note_grid::NoteSignal;
    let (document, _assets, placement) = controlled_fixture(
        vec![
            transform_config(r#"{"delay":{"version":2,"delay":10,"repeats":2,"feedback":1.0}}"#),
            pass_all_gate(),
        ],
        transform_config(r#"{"step_lfo":{"steps":[1.0,0.0],"step_length":10}}"#),
        NoteSignal::Value,
    );
    let result = controlled(&document, placement).unwrap();
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        [20, 20, 40]
    );
    assert_eq!(result.probability_rejections().get(), 3);
}

#[test]
fn lfo_value_and_gate_interfaces_both_override_the_configured_probability() {
    use perty_project::note_grid::NoteSignal;
    for signal in [NoteSignal::Value, NoteSignal::Gate] {
        let (document, _assets, placement) = controlled_fixture(
            vec![transform_config(
                r#"{"probability_gate":{"probability":0.0,"seed":"0"}}"#,
            )],
            transform_config(
                r#"{"note_lfo":{"shape":"square","period":40,"phase":0.0,"depth":1.0}}"#,
            ),
            signal,
        );
        let result = controlled(&document, placement).unwrap();
        assert_eq!(result.notes().len(), 1);
        assert_eq!(result.notes()[0].onset().get(), 10);
    }
}

#[test]
fn raw_envelope_triggers_are_not_echoes_and_do_not_leak_between_note_hosts() {
    use perty_project::note_grid::NoteSignal;
    let (document, assets, placement) = controlled_fixture(
        vec![
            transform_config(r#"{"delay":{"version":2,"delay":10,"repeats":1,"feedback":1.0}}"#),
            pass_all_gate(),
        ],
        transform_config(
            r#"{"envelope":{"attack":0,"decay":1,"peak":1.0,"trigger":"source_onset"}}"#,
        ),
        NoteSignal::Value,
    );
    let pattern = controlled(&document, placement).unwrap();
    assert_eq!(
        pattern
            .notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        [10, 20, 20]
    );
    let mut candidate = document.candidate();
    let graph = candidate.note_graphs[0].id;
    candidate.patterns[0].note_graph = None;
    for note in &mut candidate.patterns[0].notes {
        note.note_graph = Some(graph);
    }
    let scoped = controlled(&candidate.validate(&assets).unwrap(), placement).unwrap();
    assert_eq!(
        scoped
            .notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        [10, 20]
    );
}

#[test]
fn probability_rejected_authored_notes_remain_raw_envelope_triggers() {
    use perty_project::note_grid::NoteSignal;
    let (document, assets, placement) = controlled_fixture(
        vec![
            transform_config(r#"{"delay":{"version":2,"delay":10,"repeats":1,"feedback":1.0}}"#),
            pass_all_gate(),
        ],
        transform_config(
            r#"{"envelope":{"attack":0,"decay":1,"peak":1.0,"trigger":"source_onset"}}"#,
        ),
        NoteSignal::Value,
    );
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].expression = Some(NoteExpression {
        vibrato: None,
        accent: None,
        gate: None,
        ghost: false,
        probability: Some(UnitValue::MIN),
    });
    candidate.patterns[0].notes[1].start = ClipTick::new(0);
    let result = controlled(&candidate.validate(&assets).unwrap(), placement).unwrap();
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        [0, 10]
    );
    assert_eq!(result.probability_rejections().get(), 1);
}

#[test]
fn active_control_table_capacity_is_explicit_and_inactive_tables_are_retained() {
    use perty_project::{note_controls::NoteControlError, note_grid::*, note_transforms::*};
    let control = NoteGridConfig::StepLfo {
        steps: vec![UnitValue::MAX; 65],
        step_length: TickSpan::new(10),
    };
    let (document, assets, placement) =
        controlled_fixture(vec![pass_all_gate()], control, NoteSignal::Value);
    assert!(
        matches!(controlled(&document, placement), Err(ControlledNoteTransformError::Control(NoteControlError::StepCapacity { required, capacity, .. }))
        if required.get() == 65 && capacity.get() == 64)
    );
    let mut candidate = document.candidate();
    candidate.note_graphs[0].edges.clear();
    let inactive = candidate.validate(&assets).unwrap();
    assert_eq!(controlled(&inactive, placement).unwrap().notes().len(), 2);
    assert!(
        matches!(&inactive.data().note_graphs[0].nodes[11].config, NoteGridConfig::StepLfo { steps, .. } if steps.len() == 65)
    );
}

#[test]
fn control_samples_are_charged_and_budget_failure_does_not_mutate_the_document() {
    use perty_project::{note_grid::NoteSignal, note_transforms::*, occurrence::*};
    let (document, assets, placement) = controlled_fixture(
        vec![pass_all_gate()],
        transform_config(r#"{"step_lfo":{"steps":[1.0],"step_length":10}}"#),
        NoteSignal::Value,
    );
    let mut candidate = document.candidate();
    candidate.note_graphs[0].edges.clear();
    let plain = controlled(&candidate.validate(&assets).unwrap(), placement).unwrap();
    let sampled = controlled(&document, placement).unwrap();
    assert_eq!(sampled.notes(), plain.notes());
    assert_eq!(sampled.work().get(), plain.work().get() + 2);
    let mut limits = transform_limits();
    limits.work = plain.work();
    let before = serde_json::to_vec(&document.candidate()).unwrap();
    assert!(matches!(
        document.prepare_controlled_note_transforms(
            placement,
            PlacementPass::new(0),
            TransportPass::new(0),
            limits
        ),
        Err(ControlledNoteTransformError::Transform(
            NoteTransformError::Work { .. }
        ))
    ));
    assert_eq!(serde_json::to_vec(&document.candidate()).unwrap(), before);
}

#[test]
fn stream_envelope_feedback_remains_a_cycle_instead_of_a_source_fallback() {
    use perty_project::{note_grid::*, note_transforms::*};
    let (document, _assets, placement) = controlled_fixture(
        vec![pass_all_gate()],
        transform_config(
            r#"{"envelope":{"attack":0,"decay":1,"peak":1.0,"trigger":"stream_onset"}}"#,
        ),
        NoteSignal::Value,
    );
    assert_eq!(
        controlled(&document, placement),
        Err(ControlledNoteTransformError::Transform(
            NoteTransformError::Analysis(NoteGridAnalysisError::Cycle)
        ))
    );
}

#[test]
fn negative_ornament_onsets_receive_periodic_controls_before_window_selection() {
    use perty_project::note_grid::NoteSignal;
    let (document, assets, placement) = controlled_fixture(
        vec![pass_all_gate()],
        transform_config(r#"{"note_lfo":{"shape":"square","period":4,"phase":0.0,"depth":1.0}}"#),
        NoteSignal::Value,
    );
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].start = ClipTick::new(0);
    candidate.patterns[0].notes[0].ornament = Some(source_ornament());
    let result = controlled(&candidate.validate(&assets).unwrap(), placement).unwrap();
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        [-4, 0, 20]
    );
}

#[test]
fn different_placements_have_distinct_native_humanize_inputs() {
    use perty_project::timeline::Placement;
    let (document, assets, placement) = transform_fixture(vec![transform_config(
        r#"{"humanize":{"velocity":0.5,"gate":0.5,"seed":"1"}}"#,
    )]);
    let mut candidate = document.candidate();
    for note in &mut candidate.patterns[0].notes {
        note.velocity = NoteVelocity::new(unit(0.5));
    }
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let second = mint(&mut batch);
    let mut duplicate = candidate.placements[0].clone();
    let Placement::Pattern(ref mut placed) = duplicate else {
        panic!()
    };
    placed.id = second;
    candidate.placements.push(duplicate);
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let document = candidate.validate(&assets).unwrap();
    assert_ne!(
        seeded_projection(&seeded_transform(&document, placement, 0, 0).unwrap()),
        seeded_projection(&seeded_transform(&document, second, 0, 0).unwrap())
    );
}
