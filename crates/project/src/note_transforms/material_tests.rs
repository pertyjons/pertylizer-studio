//! Complete material and peak checks against the frozen execution pipeline.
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
use perty_core::Semitones;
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
fn compare(
    doc: &ProjectDocument,
    placement: PlacementId,
    cap: NoteTransformLimits,
    windowed: bool,
) {
    let pass = PlacementPass::new(0);
    let transport = TransportPass::new(3);
    let window = GeneratorWindow::new(LocalNoteTick::new(-2), LocalNoteTick::new(240)).unwrap();
    let (sources, controls, _) = doc
        .prepare_generation_inputs(
            NotePipelineTarget::Placement(placement),
            pass,
            transport,
            cap,
        )
        .unwrap();
    let scripts = doc
        .prepare_script_cache(|| controls.keys().copied(), cap.graph, cap.work)
        .unwrap();
    let binding = doc.placement_clock_binding(placement, pass).unwrap();
    let clock = doc
        .prepare_placement_note_clock(placement, pass, NoteClockSegmentCount::new(64))
        .unwrap();
    let input = || Preparation {
        stream_domain: windowed.then_some(
            GeneratorWindow::new(LocalNoteTick::new(1), LocalNoteTick::new(125)).unwrap(),
        ),
        random: Some(NoteRandomContext::new(doc.data().seed.unwrap())),
        sources: Some(sources.clone()),
        controls: Some(&controls),
        scripts: Some(&scripts),
        generation: Some(GenerationContext {
            target: NotePipelineTarget::Placement(placement),
            placement_pass: pass,
            transport_pass: transport,
            window,
        }),
        arpeggiation: Some(ArpeggiationContext {
            binding: binding.into(),
            clock: Some(clock.project_clock()),
        }),
    };
    let actual = doc.prepare_transform_material(
        NotePipelineTarget::Placement(placement),
        pass,
        transport,
        cap,
        input(),
    );
    let old = material_original::OriginalExecution(doc).prepare_transform_material(
        placement,
        pass,
        transport,
        cap,
        input(),
    );
    match (actual, old) {
        (Ok(actual), Ok(old)) => {
            assert_eq!(actual, old);
            let quote = NoteMaterialStorageQuote::for_limits(cap).unwrap();
            for note in actual.0.notes() {
                assert!(note.occurrence().path().len() <= quote.max_path_steps().get());
            }
            for reject in &actual.0.stream_rejections {
                assert!(reject.occurrence().path().len() <= quote.max_path_steps().get());
            }
        }
        (Err(actual), Err(old)) => assert_eq!(format!("{actual:?}"), format!("{old:?}")),
        _ => panic!("old/new execution outcome differs"),
    }
}
#[test]
fn deterministic_seeded_generated_and_script_execution_matches_frozen_pipeline() {
    let families = [
        vec![r#"{"chord":{"selection":"all","intervals":[0,0,7,4],"strum":3,"direction":"down"}}"#.to_owned(),
             r#"{"delay":{"version":2,"delay":5,"repeats":2,"feedback":0.5}}"#.to_owned(),
             r#"{"ratchet":{"step_length":2,"count":3,"decay":0.7}}"#.to_owned()],
        vec![r#"{"probability_gate":{"probability":0.5,"seed":"7"}}"#.to_owned(),
             r#"{"humanize":{"velocity":0.3,"gate":0.8,"seed":"11"}}"#.to_owned()],
        vec![r#"{"euclidean":{"steps":4,"pulses":3,"rotation":1,"step_length":60,"pitch":60,"velocity":0.75}}"#.to_owned(),
             r#"{"delay":{"version":2,"delay":1,"repeats":1,"feedback":1.0}}"#.to_owned()],
        vec![r#"{"script":{"source":"out.pitch = note_pitch + 1\nout.vel = note_vel * 0.5"}}"#.to_owned()],
    ];
    for configs in families {
        for shared in [false, true] {
            let (doc, placement) = setup(&configs, shared);
            for windowed in [false, true] {
                for material in [0, 5, 6, 17, 256] {
                    let mut cap = limits();
                    cap.material = NoteMaterialCount::new(material);
                    for work in [16_384, 1_000_000] {
                        cap.work = NoteTransformWork::new(work);
                        compare(&doc, placement, cap, windowed);
                    }
                }
            }
        }
    }
}
#[test]
fn arpeggiator_modes_latch_custom_velocity_and_tied_pitch_order_match_original() {
    for mode in [
        "up",
        "down",
        "up_down",
        "down_up",
        "random",
        "as_played",
        "chord",
        "custom",
    ] {
        for latch in [false, true] {
            for velocity in ["as_played", "ramp_up", "ramp_down"] {
                let config = format!(
                    r#"{{"arpeggiator":{{"mode":"{mode}","rate":{{"ticks":30}},"octaves":2,"gate":0.5,"swing":0.2,"velocity":"{velocity}","latch":{latch},"legato":true,"continuous_phase":true,"custom":[0,7,-5]}}}}"#
                );
                let (doc, placement) = setup(&[config], false);
                compare(&doc, placement, limits(), false);
                compare(&doc, placement, limits(), true);
            }
        }
    }
}

fn empty_ledger(cap: NoteTransformLimits, window: Option<GeneratorWindow>) -> Ledger<'static> {
    Ledger {
        stream_domain: window,
        stream_rejections: reserve_metadata(
            if window.is_some() {
                cap.material.get()
            } else {
                0
            },
            "stream rejections",
        )
        .unwrap(),
        limits: cap,
        work: NoteTransformWork::new(0),
        random: None,
        probability_rejections: NoteMaterialCount::new(0),
        script_rejections: NoteMaterialCount::new(0),
        generation: None,
        arpeggiation: None,
    }
}
#[test]
fn real_builders_sort_ties_move_paths_and_refuse_growth_without_hidden_copies() {
    let (doc, placement) = setup(&[], false);
    let sources = doc
        .prepare_note_sources(
            placement,
            PlacementPass::new(0),
            TransportPass::new(0),
            limits().sources,
        )
        .unwrap();
    let cap = NoteMaterialCount::new(sources.ornamented().len());
    let mut expected = sources.ornamented().to_vec();
    expected.reverse();
    let mut subject = None;
    let construction = allocation_counter::measure(|| {
        let mut buffer = MaterialBuffer::prepare(cap).unwrap();
        for note in expected.iter() {
            buffer.push(note.try_copy().unwrap()).unwrap();
        }
        subject = Some(buffer);
    });
    let mut buffer = subject.unwrap();
    assert_eq!(
        construction.bytes_total,
        buffer.backing_bytes().unwrap().as_u64()
    );
    let extra = expected[0].try_copy().unwrap();
    let full = allocation_counter::measure(|| {
        assert_eq!(
            buffer.push(extra),
            Err(NoteTransformError::StorageCapacity("material builder"))
        );
    });
    assert_eq!(full.count_total, 0);
    expected.sort_by_key(NoteSourceRecord::onset);
    let mut output = None;
    let sorted = allocation_counter::measure(|| {
        output = Some(buffer.finish().unwrap());
    });
    let output = output.unwrap();
    assert_eq!(output, expected);
    assert_eq!(output.capacity(), cap.get());
    assert_eq!(
        sorted.bytes_total,
        u64::try_from(cap.get() * size_of::<NoteSourceRecord>()).unwrap()
    );
}
#[test]
fn bounded_real_execution_peak_and_rejection_retention_fit_the_quote() {
    let families = [
        r#"{"delay":{"version":2,"delay":5,"repeats":2,"feedback":0.5}}"#,
        r#"{"arpeggiator":{"mode":"chord","rate":{"ticks":30},"octaves":2,"gate":0.5,"swing":0.2,"velocity":"as_played","latch":true,"legato":false,"continuous_phase":true,"custom":[]}}"#,
    ];
    for config in families {
        let (doc, placement) = setup(&[config.to_owned()], false);
        let cap = limits();
        let (sources, controls, _) = doc
            .prepare_generation_inputs(
                NotePipelineTarget::Placement(placement),
                PlacementPass::new(0),
                TransportPass::new(0),
                cap,
            )
            .unwrap();
        let graph = doc.data().patterns[0].note_graph.unwrap();
        let program = doc
            .prepare_transform_program(
                graph,
                cap.graph,
                controls.get(&graph),
                ProgramCapabilities {
                    seeded: true,
                    generation: true,
                    arpeggiation: true,
                    scripts: None,
                },
            )
            .unwrap();
        let window = GeneratorWindow::new(LocalNoteTick::new(0), LocalNoteTick::new(240)).unwrap();
        let binding = doc
            .placement_clock_binding(placement, PlacementPass::new(0))
            .unwrap();
        let mut quote = None;
        let quote_info = allocation_counter::measure(|| {
            quote = Some(NoteMaterialStorageQuote::for_limits(cap).unwrap());
        });
        assert_eq!(quote_info.count_total, 0);
        let mut actual = None;
        let info = allocation_counter::measure(|| {
            let mut state = empty_ledger(
                cap,
                Some(GeneratorWindow::new(LocalNoteTick::new(1), LocalNoteTick::new(125)).unwrap()),
            );
            state.random = Some(NoteRandomContext::new(doc.data().seed.unwrap()));
            state.generation = Some(GenerationContext {
                target: NotePipelineTarget::Placement(placement),
                placement_pass: PlacementPass::new(0),
                transport_pass: TransportPass::new(0),
                window,
            });
            state.arpeggiation = Some(ArpeggiationContext {
                binding: binding.into(),
                clock: None,
            });
            let mut seeded = MaterialBuffer::prepare(cap.material).unwrap();
            let mut notes = reserve_metadata(cap.material.get(), "test input").unwrap();
            for source in sources.ornamented() {
                seeded.push(source.try_copy().unwrap()).unwrap();
                push_metadata(&mut notes, source.try_copy().unwrap(), "test input").unwrap();
            }
            let notes = doc
                .run_transforms(
                    &program,
                    NoteHost::Pattern(doc.data().patterns[0].id),
                    notes,
                    &mut state,
                    &[],
                )
                .unwrap();
            actual = Some((notes, state.stream_rejections));
            drop(seeded);
        });
        assert!(info.bytes_max <= quote.unwrap().peak_backing_bytes().as_u64());
        let (notes, rejected) = actual.unwrap();
        assert!(!notes.is_empty());
        assert!(rejected.capacity() <= cap.material.get());
        assert!(!rejected.is_empty());
    }
}
#[test]
fn material_work_boundaries_and_rejection_order_match_original() {
    let configs = [r#"{"delay":{"version":2,"delay":5,"repeats":2,"feedback":0.5}}"#.to_owned()];
    let (doc, placement) = setup(&configs, true);
    for material in [5, 6, 17, 18, 53, 54] {
        for work in [1, 5, 6, 7, 16, 17, 18, 32, 64, 128, 256] {
            let mut cap = limits();
            cap.material = NoteMaterialCount::new(material);
            cap.work = NoteTransformWork::new(work);
            compare(&doc, placement, cap, false);
            compare(&doc, placement, cap, true);
        }
    }
}

#[test]
fn note_then_pattern_paths_reach_the_quoted_depth_and_physical_arp_keeps_clock_semantics() {
    let chord =
        r#"{"chord":{"selection":"all","intervals":[0],"strum":0,"direction":"up"}}"#.to_owned();
    let (doc, placement) = setup(&[chord.clone(), chord], true);
    let mut cap = limits();
    cap.graph.nodes = 2.try_into().unwrap();
    cap.graph.edges = 1.try_into().unwrap();
    compare(&doc, placement, cap, true);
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
        Some(
            NoteMaterialStorageQuote::for_limits(cap)
                .unwrap()
                .max_path_steps()
                .get()
        )
    );
    let config = r#"{"arpeggiator":{"mode":"up_down","rate":{"milli_hertz":5000},"octaves":2,"gate":0.5,"swing":0.2,"velocity":"ramp_up","latch":true,"legato":true,"continuous_phase":true,"custom":[]}}"#.to_owned();
    let (doc, placement) = setup(&[config], false);
    compare(&doc, placement, limits(), false);
    compare(&doc, placement, limits(), true);
}

#[test]
fn branching_allocates_only_the_new_path_and_filtering_moves_it_without_allocation() {
    let chord =
        r#"{"chord":{"selection":"all","intervals":[0],"strum":0,"direction":"up"}}"#.to_owned();
    let (doc, placement) = setup(&[chord], true);
    let sources = doc
        .prepare_note_sources(
            placement,
            PlacementPass::new(0),
            TransportPass::new(0),
            limits().sources,
        )
        .unwrap();
    let source = sources
        .ornamented()
        .iter()
        .find(|note| !note.occurrence().path().is_empty())
        .unwrap();
    let before = source.clone();
    let NoteOrigin::Authored(id) = source.occurrence().origin() else {
        panic!()
    };
    let node = doc
        .data()
        .note_graphs
        .iter()
        .find(|graph| graph.id == source.note_graph().unwrap())
        .unwrap()
        .nodes[0]
        .id;
    let mut branched = None;
    let info = allocation_counter::measure(|| {
        branched = Some(
            doc.branch(
                source,
                NoteHost::Note(id),
                node,
                EmissionRole::ChordTone(EmissionOrdinal::new(0)),
                0,
            )
            .unwrap(),
        );
    });
    let branched = branched.unwrap();
    assert_eq!(source, &before);
    assert_eq!(info.count_total, 1);
    assert_eq!(
        info.bytes_total,
        u64::try_from((source.occurrence().path().len() + 1) * size_of::<EmissionStep>()).unwrap()
    );
    let mut notes = vec![branched];
    let mut state = empty_ledger(
        limits(),
        Some(GeneratorWindow::new(LocalNoteTick::new(1000), LocalNoteTick::new(1001)).unwrap()),
    );
    let expected = notes[0].occurrence().clone();
    let info = allocation_counter::measure(|| {
        state
            .filter_stream(&mut notes, NoteStreamBoundary::Input)
            .unwrap();
    });
    assert_eq!(info.count_total, 0);
    assert!(notes.is_empty());
    assert_eq!(state.stream_rejections[0].occurrence(), &expected);
}
#[test]
fn failed_real_preparations_release_all_new_material_and_paths() {
    let (doc, placement) = setup(
        &[r#"{"delay":{"version":2,"delay":5,"repeats":2,"feedback":0.5}}"#.to_owned()],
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
        let mut result = None;
        let info = allocation_counter::measure(|| {
            result = Some(doc.prepare_scripted_note_transforms(
                placement,
                PlacementPass::new(0),
                TransportPass::new(0),
                window,
                cap,
                NoteClockSegmentCount::new(64),
            ));
        });
        assert!(result.unwrap().is_err());
        assert_eq!(info.bytes_current, 0);
    }
}

mod fanout_tests;
