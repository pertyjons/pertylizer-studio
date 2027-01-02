//! Strum, quantize, delay and ratchet transforms.
use super::*;

#[test]
fn humanize_large_duration_overflow_refuses_without_saturation_or_mutation() {
    use perty_project::note_transforms::*;
    let (document, assets, placement) = transform_fixture(vec![transform_config(
        r#"{"humanize":{"velocity":0.0,"gate":1.0,"seed":"1"}}"#,
    )]);
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].start = ClipTick::new(0);
    candidate.patterns[0].notes[0].duration = Some(TickSpan::new(u64::MAX));
    let mut overflow = false;
    let mut fits = false;
    for seed in 0..16 {
        candidate.seed = ProjectSeed::new(seed);
        let document = candidate.clone().validate(&assets).unwrap();
        let before = serde_json::to_vec(&document.candidate()).unwrap();
        match seeded_transform(&document, placement, 0, 0) {
            Ok(_) => fits = true,
            Err(NoteTransformError::Arithmetic { .. }) => overflow = true,
            Err(error) => panic!("unexpected refusal: {error}"),
        }
        assert_eq!(serde_json::to_vec(&document.candidate()).unwrap(), before);
    }
    assert!(overflow && fits);
}

#[test]
fn same_shared_graph_runs_in_note_scope_before_pattern_scope_without_aliasing() {
    use perty_project::occurrence::*;
    let (document, assets, placement) = transform_fixture(vec![transform_config(
        r#"{"chord":{"selection":"all","intervals":[0,4],"strum":0,"direction":"up","mode":"chromatic","root":0,"mask":2741,"inversion":0,"out_of_range":"clamp"}}"#,
    )]);
    let mut candidate = document.candidate();
    let graph = candidate.note_graphs[0].id;
    let id = candidate.patterns[0].notes[0].id;
    candidate.patterns[0].notes[0].note_graph = Some(graph);
    let document = candidate.validate(&assets).unwrap();
    let result = transform(&document, placement, transform_limits()).unwrap();
    let scoped: Vec<_> = result
        .notes()
        .iter()
        .filter(|n| n.occurrence().origin() == NoteOrigin::Authored(id))
        .collect();
    assert_eq!(scoped.len(), 4);
    assert_eq!(result.notes().len(), 6);
    for note in scoped {
        assert!(
            matches!(note.occurrence().path(), [EmissionStep::Node { host: NoteHost::Note(owner), .. }, EmissionStep::Node { host: NoteHost::Pattern(_), .. }] if *owner == id)
        );
    }
    let identities: std::collections::BTreeSet<_> =
        result.notes().iter().map(|n| n.occurrence()).collect();
    assert_eq!(identities.len(), 6);
}

#[test]
fn strum_retimes_actual_upstream_ornaments_and_keeps_authored_tone_ordinals() {
    use perty_project::occurrence::*;
    let (document, assets, placement) = transform_fixture(vec![transform_config(
        r#"{"chord":{"selection":"all","intervals":[7,0,7,4],"strum":3,"direction":"down","mode":"chromatic","root":0,"mask":2741,"inversion":0,"out_of_range":"clamp"}}"#,
    )]);
    let mut candidate = document.candidate();
    let note = &mut candidate.patterns[0].notes[0];
    note.start = ClipTick::new(0);
    let id = note.id;
    let mut ornament = source_ornament();
    ornament.pitch_offset = PitchOffset::try_from(Semitones::new(0.0).unwrap()).unwrap();
    note.ornament = Some(ornament);
    let result = transform(
        &candidate.validate(&assets).unwrap(),
        placement,
        transform_limits(),
    )
    .unwrap();
    let raw_main: Vec<_> = result
        .notes()
        .iter()
        .filter(|n| {
            n.occurrence().origin() == NoteOrigin::Authored(id) && n.occurrence().path().len() == 1
        })
        .collect();
    assert_eq!(
        raw_main
            .iter()
            .map(|n| (n.onset().get(), n.pitch().as_u8()))
            .collect::<Vec<_>>(),
        [(0, 67), (3, 67), (6, 64), (9, 60)]
    );
    let ordinals: Vec<_> = raw_main
        .iter()
        .map(|n| match n.occurrence().path()[0] {
            EmissionStep::Node {
                role: EmissionRole::ChordTone(index),
                ..
            } => index.get(),
            _ => panic!(),
        })
        .collect();
    assert_eq!(ordinals, [0, 2, 3, 1]);
    assert!(
        result
            .notes()
            .iter()
            .any(|n| n.onset().get() < 0 && n.occurrence().path().len() == 2)
    );
    assert_eq!(result.notes().len(), 16);
}

#[test]
fn quantize_handles_ties_empty_masks_and_midi_edges_without_renaming_sources() {
    let (document, assets, placement) = transform_fixture(vec![transform_config(
        r#"{"scale_quantize":{"root":0,"mask":1}}"#,
    )]);
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].pitch = MidiNote::new(66).unwrap();
    candidate.patterns[0].notes[1].pitch = MidiNote::MAX;
    let result = transform(
        &candidate.validate(&assets).unwrap(),
        placement,
        transform_limits(),
    )
    .unwrap();
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| n.pitch().as_u8())
            .collect::<Vec<_>>(),
        [72, 120]
    );
    assert!(
        result
            .notes()
            .iter()
            .all(|n| n.occurrence().path().is_empty())
    );
    let mut candidate = document.candidate();
    candidate.note_graphs[0].nodes[0].config =
        transform_config(r#"{"scale_quantize":{"root":0,"mask":0}}"#);
    let result = transform(
        &candidate.validate(&assets).unwrap(),
        placement,
        transform_limits(),
    )
    .unwrap();
    assert_eq!(result.notes(), result.sources().ornamented());
}

#[test]
fn nested_delays_retain_full_tails_zero_velocity_and_unique_same_key_branches() {
    let delay = transform_config(r#"{"delay":{"delay":7680,"repeats":16,"feedback":0.0}}"#);
    let (document, _assets, placement) =
        transform_fixture(vec![delay.clone(), delay.clone(), delay]);
    let result = transform(&document, placement, transform_limits()).unwrap();
    assert_eq!(result.notes().len(), 2 * 17_usize.pow(3));
    assert_eq!(
        result.notes().last().unwrap().onset().get(),
        20 + 3 * 16 * 7680
    );
    let identities: std::collections::BTreeSet<_> =
        result.notes().iter().map(|n| n.occurrence()).collect();
    assert_eq!(identities.len(), result.notes().len());
    assert!(
        result
            .notes()
            .iter()
            .filter(|n| !n.occurrence().path().is_empty())
            .all(|n| n.velocity().as_unit() == UnitValue::MIN)
    );
    assert!(result.notes().iter().any(|n| n.duration().is_none()));
}

#[test]
fn ratchet_clips_finite_gates_and_distinguishes_explicit_zero_from_indefinite() {
    use perty_project::occurrence::NoteOrigin;
    let (document, assets, placement) = transform_fixture(vec![transform_config(
        r#"{"ratchet":{"step_length":10,"count":4,"decay":0.5}}"#,
    )]);
    let result = transform(&document, placement, transform_limits()).unwrap();
    let first = document.data().patterns[0].notes[0].id;
    let finite: Vec<_> = result
        .notes()
        .iter()
        .filter(|n| n.occurrence().origin() == NoteOrigin::Authored(first))
        .collect();
    assert_eq!(
        finite
            .iter()
            .map(|n| (n.onset().get(), n.duration().unwrap().as_u64()))
            .collect::<Vec<_>>(),
        [(10, 10), (20, 10), (30, 5)]
    );
    assert_eq!(
        finite
            .iter()
            .map(|n| n.velocity().as_unit().as_normalized().as_f32())
            .collect::<Vec<_>>(),
        [1.0, 0.5, 0.25]
    );
    assert_eq!(result.notes().len(), 7);
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].duration = Some(TickSpan::new(0));
    let result = transform(
        &candidate.validate(&assets).unwrap(),
        placement,
        transform_limits(),
    )
    .unwrap();
    let zero: Vec<_> = result
        .notes()
        .iter()
        .filter(|n| n.occurrence().origin() == NoteOrigin::Authored(first))
        .collect();
    assert_eq!(zero.len(), 1);
    assert_eq!(zero[0].duration(), Some(TickSpan::new(0)));
    assert_eq!(result.notes().len(), 5);
}

#[test]
fn active_unsupported_nodes_and_fanout_refuse_even_on_empty_material() {
    use perty_project::{note_grid::NoteGridConfig, note_transforms::*};
    let (document, assets, placement) = transform_fixture(vec![transform_config(
        r#"{"script":{"source":"invalid retained source"}}"#,
    )]);
    let graph = &document.data().note_graphs[0];
    assert_eq!(
        transform(&document, placement, transform_limits()),
        Err(NoteTransformError::Unsupported {
            graph: graph.id,
            node: graph.nodes[0].id
        })
    );
    let mut no_sources = transform_limits();
    no_sources.sources = perty_project::note_sources::NoteSourceCount::new(0);
    assert!(matches!(
        transform(&document, placement, no_sources),
        Err(NoteTransformError::Sources(
            perty_project::note_sources::NoteSourceError::Capacity { .. }
        ))
    ));
    let mut candidate = document.candidate();
    candidate.note_graphs[0].nodes[0].config = NoteGridConfig::Chord {
        intervals: vec![],
        selection: perty_project::note_grid::ChordSelection::All,
        strum: TickSpan::new(0),
        direction: perty_project::note_grid::StrumDirection::Up,
        mode: perty_project::note_grid::ChordMode::Chromatic,
        root: perty_project::note_grid::PitchClass::try_from(0).unwrap(),
        mask: perty_project::note_grid::ScaleMask::try_from(0b1010_1011_0101).unwrap(),
        inversion: perty_project::note_grid::ChordInversion::ZERO,
        out_of_range: perty_project::note_grid::NoteRangePolicy::Clamp,
    };
    let silent = candidate.clone().validate(&assets).unwrap();
    assert!(
        transform(&silent, placement, transform_limits())
            .unwrap()
            .notes()
            .is_empty()
    );
    let next = candidate.note_graphs[0].nodes[1].id;
    let last = candidate.note_graphs[0].nodes[0].id;
    candidate.note_graphs[0].output = perty_project::note_grid::NoteGridOutput::Node(next);
    candidate.note_graphs[0].nodes[1].config =
        transform_config(r#"{"ratchet":{"step_length":10,"count":17,"decay":1.0}}"#);
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    candidate.note_graphs[0]
        .edges
        .push(perty_project::note_grid::NoteGridEdge {
            id: mint(&mut batch),
            from: last,
            to: next,
            signal: perty_project::note_grid::NoteSignal::Notes,
            input: perty_project::note_grid::NoteInput::Notes,
        });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let invalid = candidate.clone().validate(&assets).unwrap();
    assert!(
        matches!(transform(&invalid, placement, transform_limits()), Err(NoteTransformError::FanOut { node, .. }) if node == next)
    );
    candidate.note_graphs[0].nodes[1].config = transform_config(
        r#"{"chord":{"selection":"all","intervals":[0,0,0,0,0,0,0,0,0],"strum":0,"direction":"up","mode":"chromatic","root":0,"mask":2741,"inversion":0,"out_of_range":"clamp"}}"#,
    );
    let invalid = candidate.validate(&assets).unwrap();
    assert!(matches!(transform(&invalid, placement, transform_limits()),
        Err(NoteTransformError::FanOut { node, required, capacity })
        if node == next && required.get() == 9 && capacity.get() == 8));
}

#[test]
fn transform_budgets_refuse_whole_results_without_changing_document() {
    use perty_project::note_transforms::*;
    let (document, assets, placement) = transform_fixture(vec![transform_config(
        r#"{"chord":{"selection":"all","intervals":[0,4,7],"strum":0,"direction":"up","mode":"chromatic","root":0,"mask":2741,"inversion":0,"out_of_range":"clamp"}}"#,
    )]);
    let before = serde_json::to_vec(&document.candidate()).unwrap();
    let mut limits = transform_limits();
    limits.material = NoteMaterialCount::new(5);
    assert!(matches!(
        transform(&document, placement, limits),
        Err(NoteTransformError::Material { .. })
    ));
    limits = transform_limits();
    limits.work = NoteTransformWork::new(0);
    assert!(matches!(
        transform(&document, placement, limits),
        Err(NoteTransformError::Work { .. })
    ));
    let complete = transform(&document, placement, transform_limits()).unwrap();
    limits.work = complete.work();
    assert_eq!(complete, transform(&document, placement, limits).unwrap());
    limits.work = NoteTransformWork::new(complete.work().get() - 1);
    assert!(matches!(
        transform(&document, placement, limits),
        Err(NoteTransformError::Work { .. })
    ));
    assert_eq!(serde_json::to_vec(&document.candidate()).unwrap(), before);
    let mut candidate = document.candidate();
    let graph = candidate.note_graphs[0].id;
    candidate.patterns[0].note_graph = None;
    for note in &mut candidate.patterns[0].notes {
        note.note_graph = Some(graph);
    }
    let notes_only = candidate.validate(&assets).unwrap();
    let mut limits = transform_limits();
    limits.material = NoteMaterialCount::new(5);
    // Each note's three-record result fits, but merging the two must still refuse.
    assert!(matches!(transform(&notes_only, placement, limits),
        Err(NoteTransformError::Material { node: None, required, .. }) if required.get() == 6));
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].pitch = MidiNote::MAX;
    let outside = candidate.validate(&assets).unwrap();
    let clamped = transform(&outside, placement, transform_limits()).unwrap();
    assert!(
        clamped
            .notes()
            .iter()
            .take(3)
            .all(|note| note.pitch() == MidiNote::MAX)
    );
}

#[test]
fn large_strum_offsets_remain_signed_local_material_for_later_time_admission() {
    let (document, _assets, placement) = transform_fixture(vec![transform_config(
        r#"{"chord":{"selection":"all","intervals":[0,4],"strum":18446744073709551615,"direction":"up","mode":"chromatic","root":0,"mask":2741,"inversion":0,"out_of_range":"clamp"}}"#,
    )]);
    let result = transform(&document, placement, transform_limits()).unwrap();
    assert_eq!(result.notes().len(), 4);
    assert_eq!(
        result.notes().last().unwrap().onset().get(),
        i128::from(u64::MAX) + 20
    );
}

#[test]
fn source_output_bypasses_inactive_nodes_and_intrinsic_noops_keep_identity() {
    let (document, _assets, placement) = transform_fixture(vec![]);
    let bypass = transform(&document, placement, transform_limits()).unwrap();
    assert_eq!(bypass.notes(), bypass.sources().ornamented());
    for config in [
        r#"{"delay":{"delay":0,"repeats":16,"feedback":0.0}}"#,
        r#"{"ratchet":{"step_length":0,"count":16,"decay":0.0}}"#,
        r#"{"ratchet":{"step_length":10,"count":0,"decay":0.0}}"#,
        r#"{"ratchet":{"step_length":10,"count":1,"decay":0.0}}"#,
    ] {
        let (document, _assets, placement) = transform_fixture(vec![transform_config(config)]);
        let result = transform(&document, placement, transform_limits()).unwrap();
        assert_eq!(result.notes(), result.sources().ornamented());
    }
}
