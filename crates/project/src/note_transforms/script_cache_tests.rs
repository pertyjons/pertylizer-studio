use super::*;
#[test]
fn typed_compiler_diagnostic_slots_cover_oversized_preflight() {
    let quote = perty_script::PortableCompileStorageQuote::for_source(&" ".repeat(4097)).unwrap();
    assert_eq!(quote.diagnostic_slots().get(), 1);
    let (program, diags) = perty_script::compile_note_portable(&" ".repeat(4097)).unwrap();
    assert!(program.is_none());
    assert_eq!(diags.len(), 1);
}

use crate::{
    authoring::AllocationAuthority,
    canonical_test_fixture as fixture,
    note_grid::{NoteGrid, NoteGridEdge, NoteGridNode, NoteGridOutput, NoteInput, NoteSignal},
    values::PortKey,
};
fn setup(
    specs: &[(&[&str], Option<&str>)],
    control_steps: usize,
) -> (ProjectDocument, Vec<GraphId>, GraphId, PlacementId) {
    let (mut data, assets) = fixture::fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let mut ids = Vec::new();
    for (sources, inactive) in specs {
        let graph = batch.allocate().unwrap();
        ids.push(graph);
        let mut nodes: Vec<_> = sources
            .iter()
            .map(|source| NoteGridNode {
                id: batch.allocate().unwrap(),
                description: String::new(),
                config: NoteGridConfig::Script {
                    source: (*source).to_owned(),
                },
            })
            .collect();
        let mut edges: Vec<_> = nodes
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
            .map_or(NoteGridOutput::Source, |n| NoteGridOutput::Node(n.id));
        if control_steps > 0 && !nodes.is_empty() {
            let control=NoteGridNode{id:batch.allocate().unwrap(),description:String::new(),config:serde_json::from_value(serde_json::json!({"step_lfo":{"steps":vec![0.5;control_steps],"step_length":120}})).unwrap()};
            for node in &nodes {
                edges.push(NoteGridEdge {
                    id: batch.allocate().unwrap(),
                    from: control.id,
                    to: node.id,
                    signal: NoteSignal::Value,
                    input: NoteInput::Control(PortKey::try_from("in1".to_owned()).unwrap()),
                });
            }
            nodes.push(control);
        }
        if let Some(source) = inactive {
            nodes.push(NoteGridNode {
                id: batch.allocate().unwrap(),
                description: String::new(),
                config: NoteGridConfig::Script {
                    source: (*source).to_owned(),
                },
            });
        }
        data.note_graphs.push(NoteGrid {
            id: graph,
            name: String::new(),
            description: String::new(),
            color: None,
            nodes,
            edges,
            output,
        });
    }
    data.patterns[0].note_graph = ids.first().copied();
    data.patterns[0].notes[0].note_graph = ids.first().copied();
    let missing = batch.allocate().unwrap();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let placement = data.placements[0].id();
    (data.validate(&assets).unwrap(), ids, missing, placement)
}
fn limits() -> NoteTransformLimits {
    material_tests::limits()
}
fn compare_programs(actual: &ScriptCache<'_>, old: &script_cache_original::OriginalCache<'_>) {
    assert_eq!(actual.work, old.work);
    assert_eq!(
        actual.programs.keys().copied().collect::<Vec<_>>(),
        old.programs.keys().copied().collect::<Vec<_>>()
    );
    for (node, new) in actual.programs.iter() {
        let old = &old.programs[node];
        assert_eq!(new.graph, old.graph);
        assert_eq!(new.work, old.work);
        assert_eq!(new.diagnostics, old.diagnostics);
        assert_eq!(new.cached_program().code(), old.cached_program().code());
        assert_eq!(
            new.cached_program()
                .constants()
                .iter()
                .map(|f| f.to_bits())
                .collect::<Vec<_>>(),
            old.cached_program()
                .constants()
                .iter()
                .map(|f| f.to_bits())
                .collect::<Vec<_>>()
        );
        assert_eq!(new.cached_program().inputs(), old.cached_program().inputs());
    }
}
fn retained(cache: &ScriptCache<'_>) -> u64 {
    cache.programs.backing_bytes().unwrap().as_u64()
        + cache
            .programs
            .iter()
            .map(|(_, s)| {
                s.cached_program()
                    .retained_backing_bytes()
                    .unwrap()
                    .as_u64()
                    + u64::try_from(
                        s.diagnostics.capacity() * size_of::<perty_script::Diagnostic>()
                            + s.diagnostics
                                .iter()
                                .map(|d| d.message.capacity())
                                .sum::<usize>(),
                    )
                    .unwrap()
            })
            .sum::<u64>()
}
fn compare(doc: &ProjectDocument, graphs: &[GraphId], cap: NoteTransformLimits) {
    let mut quote = None;
    let measured = allocation_counter::measure(|| {
        quote = Some(
            doc.note_script_cache_storage_quote(graphs, cap.graph)
                .unwrap(),
        );
    });
    assert_eq!(measured.count_total, 0);
    let quote = quote.unwrap();
    let mut actual = None;
    let measured = allocation_counter::measure(|| {
        actual = Some(doc.prepare_script_cache(|| graphs.iter().copied(), cap.graph, cap.work));
    });
    assert!(measured.bytes_max <= quote.construction_backing_bound().as_u64());
    let old = script_cache_original::prepare(doc, graphs.iter().copied(), cap.graph, cap.work);
    match (actual.unwrap(), old) {
        (Ok(actual), Ok(old)) => {
            compare_programs(&actual, &old);
            assert_eq!(
                u64::try_from(measured.bytes_current).unwrap(),
                retained(&actual)
            );
            assert!(retained(&actual) <= quote.retained_backing_bound().as_u64());
            let expected = script_cache_original::diagnostics(&old);
            let mut diagnostics = None;
            let transfer = allocation_counter::measure(|| {
                diagnostics = Some(actual.into_diagnostics().unwrap());
            });
            let diagnostics = diagnostics.unwrap();
            assert_eq!(diagnostics, expected);
            assert_eq!(diagnostics.capacity(), diagnostics.len());
            assert_eq!(transfer.count_total, u64::from(!diagnostics.is_empty()));
            assert_eq!(
                transfer.bytes_total,
                u64::try_from(diagnostics.len() * size_of::<NoteScriptDiagnostic>()).unwrap()
            );
        }
        (Err(actual), Err(old)) => {
            assert_eq!(actual, old);
            let bytes = if let ScriptedNoteTransformError::Script {
                cause: NoteScriptError::Compilation { diagnostics },
                ..
            } = &actual
            {
                diagnostics.capacity() * size_of::<perty_script::Diagnostic>()
                    + diagnostics
                        .iter()
                        .map(|d| d.message.capacity())
                        .sum::<usize>()
            } else {
                0
            };
            assert_eq!(
                u64::try_from(measured.bytes_current).unwrap(),
                u64::try_from(bytes).unwrap()
            );
            assert!(u64::try_from(bytes).unwrap() <= quote.retained_backing_bound().as_u64());
        }
        _ => panic!("cache outcome changed"),
    }
}
#[test]
fn real_cache_replacements_work_control_errors_and_diagnostics_match_original() {
    let warning = "arr a = [0,1]\nout.pitch = a[99]\nout.vel = in1";
    for source in [
        "out.vel = note_vel",
        warning,
        "out.vel = missing",
        "out.vel = 1\nout.vel = 2",
        "",
    ] {
        for steps in [0, 3, 65] {
            let (doc, ids, missing, _) = setup(
                &[
                    (
                        &[source, "out.pitch = note_pitch+1"],
                        Some("out.no = missing"),
                    ),
                    (&[warning], None),
                ],
                steps,
            );
            for graphs in [
                ids.clone(),
                vec![ids[1], ids[0]],
                vec![ids[0], ids[0], ids[1]],
                vec![ids[0], missing],
                vec![missing, ids[0]],
            ] {
                let exact = script_cache_original::prepare(
                    &doc,
                    graphs.iter().copied(),
                    limits().graph,
                    limits().work,
                )
                .ok()
                .map_or(source.len() + 1, |cache| cache.work.get());
                for work in [
                    0,
                    source.len(),
                    source.len() + 1,
                    exact.saturating_sub(1),
                    exact,
                    1_000_000,
                ] {
                    let mut cap = limits();
                    cap.work = NoteTransformWork::new(work);
                    compare(&doc, &graphs, cap);
                }
            }
        }
    }
}
#[test]
fn import_inventory_and_first_refusal_match_original_with_inactive_and_bad_graphs() {
    let oversized = " ".repeat(4097);
    let (doc, ids, missing, _) = setup(
        &[
            (&["arr a = [0,1]\nout.pitch = a[99]"], Some(&oversized)),
            (&["out.vel = missing"], Some("@")),
        ],
        0,
    );
    for graphs in [
        ids.clone(),
        vec![ids[1], ids[0]],
        vec![ids[0], ids[0]],
        vec![ids[1], missing],
        vec![missing, ids[1]],
        Vec::new(),
    ] {
        for nodes in [1, 32] {
            let mut cap = limits();
            cap.graph.nodes = nodes.try_into().unwrap();
            let quote = doc
                .note_script_cache_storage_quote(&graphs, cap.graph)
                .unwrap();
            let mut actual = None;
            let measured = allocation_counter::measure(|| {
                actual = Some(doc.check_imported_note_graph_sources(
                    || graphs.iter().copied(),
                    cap.graph,
                    cap.work,
                ));
            });
            assert!(measured.bytes_max <= quote.construction_backing_bound().as_u64());
            match (
                actual.unwrap(),
                script_cache_original::imported(&doc, graphs.iter().copied(), cap.graph, cap.work),
            ) {
                (Ok(actual), Ok(old)) => {
                    assert_eq!(actual.diagnostics, old.diagnostics);
                    assert_eq!(actual.inactive_scripts, old.inactive_scripts);
                }
                (Err(actual), Err(old)) => assert_eq!(actual, old),
                _ => panic!("import outcome changed"),
            }
        }
    }
}
#[test]
fn cached_programs_from_the_original_builder_produce_complete_identical_material() {
    let (doc, ids, _, placement) = setup(
        &[(
            &[
                "out.pitch = note_pitch+1\nout.vel = in1",
                "arr a = [0,1]\nout.pitch = a[99]+note_pitch",
            ],
            None,
        )],
        3,
    );
    let cap = limits();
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
    let new = doc
        .prepare_script_cache(|| ids.iter().copied(), cap.graph, cap.work)
        .unwrap();
    let old =
        script_cache_original::prepare(&doc, ids.iter().copied(), cap.graph, cap.work).unwrap();
    let mut old_programs = FixedMap::prepare(
        NotePreparationEntries::new(old.programs.len()),
        "oracle cache adapter",
    )
    .unwrap();
    for (node, script) in old.programs {
        let _replaced = old_programs.insert(node, script).unwrap();
    }
    let old = ScriptCache {
        programs: old_programs,
        work: old.work,
    };
    let binding = doc.placement_clock_binding(placement, pass).unwrap();
    let clock = doc
        .prepare_placement_note_clock(placement, pass, NoteClockSegmentCount::new(64))
        .unwrap();
    let prepare = |scripts| Preparation {
        stream_domain: None,
        random: Some(NoteRandomContext::new(doc.data().seed.unwrap())),
        sources: Some(sources.clone()),
        controls: Some(&controls),
        scripts: Some(scripts),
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
    assert_eq!(
        doc.prepare_transform_material(
            NotePipelineTarget::Placement(placement),
            pass,
            transport,
            cap,
            prepare(&new),
        )
        .unwrap(),
        doc.prepare_transform_material(
            NotePipelineTarget::Placement(placement),
            pass,
            transport,
            cap,
            prepare(&old),
        )
        .unwrap()
    );
    let actual = doc
        .prepare_scripted_note_transforms(
            placement,
            pass,
            transport,
            window,
            cap,
            NoteClockSegmentCount::new(64),
        )
        .unwrap();
    assert_eq!(actual.diagnostics(), new.into_diagnostics().unwrap());
}

#[test]
fn diagnostic_reservation_and_invalid_grants_release_all_cached_owners() {
    let (doc, ids, _, _) = setup(&[(&["arr a = [0,1]\nout.pitch = a[99]"], None)], 0);
    let cap = limits();
    for mode in 0..3 {
        let measured = allocation_counter::measure(|| {
            let cache = doc
                .prepare_script_cache(|| ids.iter().copied(), cap.graph, cap.work)
                .unwrap();
            let result = cache.into_diagnostics_with(|count| match mode {
                0 => {
                    let mut actual = Vec::<NoteScriptDiagnostic>::new();
                    actual.try_reserve_exact(usize::MAX).map_err(|_| {
                        NoteTransformError::StorageAllocation("injected diagnostic reservation")
                    })?;
                    Ok(actual)
                }
                1 => reserve_metadata(count + 1, "injected diagnostic overgrant"),
                _ => {
                    let mut out = reserve_metadata(count, "injected nonempty diagnostic grant")?;
                    push_metadata(
                        &mut out,
                        NoteScriptDiagnostic {
                            graph: ids[0],
                            node: doc
                                .data()
                                .note_graphs
                                .iter()
                                .find(|g| g.id == ids[0])
                                .unwrap()
                                .nodes[0]
                                .id,
                            diagnostic: perty_script::Diagnostic::error(
                                perty_script::Span::new(0, 0),
                                "injected",
                            ),
                        },
                        "injected nonempty",
                    )?;
                    Ok(out)
                }
            });
            match mode {
                0 => assert!(matches!(
                    result,
                    Err(NoteTransformError::StorageAllocation(
                        "injected diagnostic reservation"
                    ))
                )),
                _ => assert!(matches!(
                    result,
                    Err(NoteTransformError::StorageCapacity(
                        "script diagnostic output"
                    ))
                )),
            }
        });
        assert_eq!(measured.bytes_current, 0);
    }
}
#[test]
fn inactive_source_output_and_bad_topology_preserve_inventory_and_first_error() {
    let oversized = " ".repeat(4097);
    let (doc, ids, _, _) = setup(&[(&[], Some(&oversized))], 0);
    compare(&doc, &ids, limits());
    let actual = doc
        .check_imported_note_graph_sources(|| ids.iter().copied(), limits().graph, limits().work)
        .unwrap();
    assert!(actual.diagnostics.is_empty());
    assert_eq!(actual.inactive_scripts.len(), 1);
    let (doc, ids, _, _) = setup(
        &[
            (&["out.vel = missing"], None),
            (&["out.vel = 1", "out.vel = 1"], None),
        ],
        0,
    );
    let mut data = doc.candidate();
    let graph = data
        .note_graphs
        .iter_mut()
        .find(|g| g.id == ids[1])
        .unwrap();
    // Reuse the existing edge ID: change its writer into a self-cycle.
    graph.edges[0].from = graph.edges[0].to;
    let assets = fixture::fixture().1;
    let doc = data.validate(&assets).unwrap();
    compare(&doc, &ids, limits());
    compare(&doc, &[ids[1], ids[0]], limits());
    for graphs in [ids.clone(), vec![ids[1], ids[0]]] {
        let actual = doc.check_imported_note_graph_sources(
            || graphs.iter().copied(),
            limits().graph,
            limits().work,
        );
        let old = script_cache_original::imported(
            &doc,
            graphs.iter().copied(),
            limits().graph,
            limits().work,
        );
        match (actual, old) {
            (Err(actual), Err(old)) => assert_eq!(actual, old),
            _ => panic!("bad topology must refuse"),
        }
    }
}
