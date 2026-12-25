//! Instrument, pattern and local graph factories.
use super::*;

fn factory_graph(nodes: usize) -> GraphDraft {
    GraphDraft {
        nodes: (0..nodes)
            .map(|_| NodeDraft {
                description: "Factory amplifier".into(),
                factory: NativeNodeFactory::Amplifier(AmplifierDefinition {
                    level: LinearGain::try_from(Gain::new(0.75).unwrap()).unwrap(),
                    pan: Pan::CENTER,
                    cv_bipolar: false,
                }),
            })
            .collect(),
        connections: if nodes > 1 {
            vec![FactoryConnection {
                from: FactoryEndpoint {
                    node: FactoryNodePosition::new(0),
                    port: port("out"),
                },
                to: FactoryEndpoint {
                    node: FactoryNodePosition::new(1),
                    port: port("in"),
                },
            }]
        } else {
            vec![]
        },
        output: if nodes > 0 {
            Some(FactoryEndpoint {
                node: FactoryNodePosition::new(nodes - 1),
                port: port("out"),
            })
        } else {
            None
        },
    }
}
pub(super) fn instrument_factory(f: &RoutingFixture) -> InstrumentDraft {
    let snapshot = f.core.snapshot();
    let source = &snapshot.document().data().instruments[0];
    let Track::Instrument(track) = &snapshot.document().data().tracks[0] else {
        panic!()
    };
    InstrumentDraft {
        name: "New independent instrument".into(),
        description: "Complete authored native factory".into(),
        category: source.category,
        color: source.color,
        performance: source.performance.clone(),
        trim: source.trim,
        patch: PatchDraft {
            metadata: source.patch.metadata.clone(),
            output_trim: source.patch.output_trim,
            graph: factory_graph(2),
        },
        channel: ChannelDraft {
            mix: source.channel.mix.clone(),
            graph: factory_graph(1),
            order: vec![FactoryNodePosition::new(0)],
        },
        track: Some(BoundTrackDraft {
            metadata: track.metadata.clone(),
            mix: track.mix.clone(),
            sends: track.sends.clone(),
        }),
    }
}
pub(super) fn note_factory(note: &perty_project::notes::Note) -> NoteDraft {
    NoteDraft {
        start: note.start,
        duration: note.duration,
        pitch: note.pitch,
        velocity: note.velocity,
        legato: note.legato,
        glide: note.glide.clone(),
        expression: note.expression.clone(),
        ornament: note.ornament.clone(),
        note_graph: note.note_graph,
    }
}
pub(super) fn pattern_factory(snapshot: &ProjectSnapshot) -> PatternDraft {
    let pattern = &snapshot.document().data().patterns[0];
    PatternDraft {
        name: "Factory pattern".into(),
        description: "Retained complete notes".into(),
        length: pattern.length,
        note_graph: pattern.note_graph,
        notes: vec![note_factory(&pattern.notes[0])],
    }
}
#[test]
fn instrument_pattern_notes_and_placement_factory_publish_one_complete_atomic_revision() {
    let mut f = routed();
    let before = f.core.snapshot();
    let instrument = instrument_factory(&f);
    let note = before.document().data().patterns[0].notes[0].clone();
    let result = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::CreateInstrument(Box::new(instrument.clone())),
                ProjectOperation::CreatePattern(pattern_factory(&before)),
                ProjectOperation::AddNote {
                    pattern: PatternTarget::CreatedBy(OperationPosition::new(1)),
                    draft: note_factory(&note),
                },
                ProjectOperation::PlaceClip(PlaceClip {
                    source: ClipSource::LocalPattern {
                        pattern: OperationPosition::new(1),
                        transpose: Transpose::try_from(perty_core::Semitones::ZERO).unwrap(),
                        gain: LinearGain::try_from(Gain::UNITY).unwrap(),
                    },
                    track: TrackTarget::CreatedBy(OperationPosition::new(0)),
                    start: SongTick::new(960),
                    length_override: None,
                    loop_mode: LoopMode::Clip,
                    node_bindings: vec![],
                }),
            ]),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(f.core.history().len(), 1);
    assert_eq!(result.compile_impact(), CompileImpact::Plan);
    let after = f.core.snapshot();
    let data = after.document().data();
    let created = data
        .instruments
        .iter()
        .find(|i| i.name == instrument.name)
        .unwrap();
    assert_eq!(created.description, instrument.description);
    assert_eq!(created.performance, instrument.performance);
    assert_eq!(created.patch.metadata, instrument.patch.metadata);
    assert_eq!(created.channel.mix, instrument.channel.mix);
    assert_eq!(created.patch.graph.nodes.len(), 2);
    assert_eq!(created.patch.graph.edges.len(), 1);
    assert_eq!(
        created.patch.graph.edges[0].from.node,
        created.patch.graph.nodes[0].id
    );
    assert_eq!(
        created.patch.graph.edges[0].to.node,
        created.patch.graph.nodes[1].id
    );
    assert_eq!(
        created.channel.insert_order,
        vec![created.channel.inserts.nodes[0].id]
    );
    let pattern = data
        .patterns
        .iter()
        .find(|p| p.name == "Factory pattern")
        .unwrap();
    assert_eq!(pattern.notes.len(), 2);
    assert_eq!(
        pattern.note_order,
        pattern.notes.iter().map(|n| n.id).collect::<Vec<_>>()
    );
    for actual in &pattern.notes {
        let mut expected = note.clone();
        expected.id = actual.id;
        assert_eq!(&expected, actual);
    }
    let placement = data.placements.last().unwrap();
    let perty_project::timeline::Placement::Pattern(placement) = placement else {
        panic!()
    };
    assert_eq!(placement.pattern, pattern.id);
    let Track::Instrument(track) = data.tracks.last().unwrap() else {
        panic!()
    };
    assert_eq!(track.instrument, Some(created.id));
    assert_eq!(placement.track, track.id);
    assert!(result.created().iter().all(
        |id| id.ordinal().as_u64() > before.document().data().allocation.high_water().as_u64()
    ));
}
#[test]
fn final_invalid_factory_note_and_local_endpoint_roll_back_every_created_object() {
    let mut f = routed();
    let before = f.core.snapshot();
    let instrument = instrument_factory(&f);
    let mut bad_note = note_factory(&before.document().data().patterns[0].notes[0]);
    bad_note.start = perty_project::notes::ClipTick::new(u64::MAX);
    bad_note.duration = Some(perty_project::notes::TickSpan::new(1));
    let result = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::CreateInstrument(Box::new(instrument.clone())),
                ProjectOperation::CreatePattern(pattern_factory(&before)),
                ProjectOperation::AddNote {
                    pattern: PatternTarget::CreatedBy(OperationPosition::new(1)),
                    draft: bad_note,
                },
            ]),
        )
        .unwrap();
    assert_unchanged(&f.core, &before, &result);
    assert_eq!(f.core.history().len(), 0);
    let mut invalid = instrument;
    invalid.patch.graph.output.as_mut().unwrap().node = FactoryNodePosition::new(100);
    let result = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::CreateInstrument(Box::new(invalid))),
        )
        .unwrap();
    assert_unchanged(&f.core, &before, &result);
}
#[test]
fn factories_never_authorize_predicted_graph_node_or_pattern_ids() {
    let mut f = routed();
    let before = f.core.snapshot();
    let high = before.document().data().allocation.high_water().as_u64();
    let graph = GraphId::try_from(high + 4).unwrap();
    let node = NodeId::try_from(high + 5).unwrap();
    for operation in [
        ProjectOperation::AddNode {
            graph: GraphTarget::Existing(graph),
            draft: factory_graph(1).nodes.remove(0),
        },
        ProjectOperation::SetParameterBase {
            graph,
            node,
            value: ParameterBaseValue::AmplifierPan(Pan::CENTER),
        },
    ] {
        let result = f
            .core
            .execute(
                before.revision().expected(),
                AtomicEdit::new(vec![
                    ProjectOperation::CreateInstrument(Box::new(instrument_factory(&f))),
                    operation,
                ]),
            )
            .unwrap();
        assert_unchanged(&f.core, &before, &result);
        assert_eq!(
            result.diagnostics()[0].code,
            DiagnosticCode::ReferenceMissing
        );
    }
    let pattern = PatternId::try_from(high + 1).unwrap();
    let result = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::CreatePattern(pattern_factory(&before)),
                ProjectOperation::AddNote {
                    pattern: PatternTarget::Existing(pattern),
                    draft: note_factory(&before.document().data().patterns[0].notes[0]),
                },
            ]),
        )
        .unwrap();
    assert_unchanged(&f.core, &before, &result);
}

#[test]
fn local_node_outputs_connect_configure_and_publish_exact_configuration_atomically() {
    let (mut core, graph, first, second) = pair();
    let before = core.snapshot();
    let config = AmplifierDefinition {
        level: LinearGain::try_from(Gain::new(0.625).unwrap()).unwrap(),
        pan: Pan::try_from(0.375).unwrap(),
        cv_bipolar: true,
    };
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::AddNode {
                    graph: GraphTarget::Existing(graph),
                    draft: factory_graph(1).nodes.remove(0),
                },
                ProjectOperation::LocalGraph(LocalGraphEdit::Connect {
                    graph: GraphTarget::Existing(graph),
                    from: LocalEndpoint {
                        node: NodeTarget::Existing(first),
                        port: port("out"),
                    },
                    to: LocalEndpoint {
                        node: NodeTarget::AddedBy(OperationPosition::new(0)),
                        port: port("in"),
                    },
                }),
                ProjectOperation::SetNodeConfiguration {
                    graph: GraphTarget::Existing(graph),
                    node: NodeTarget::AddedBy(OperationPosition::new(0)),
                    configuration: NativeNodeFactory::Amplifier(config.clone()),
                },
                ProjectOperation::LocalGraph(LocalGraphEdit::SetOutput {
                    graph: GraphTarget::Existing(graph),
                    output: Some(LocalEndpoint {
                        node: NodeTarget::AddedBy(OperationPosition::new(0)),
                        port: port("out"),
                    }),
                }),
                ProjectOperation::LocalGraph(LocalGraphEdit::SetEffectOrder {
                    graph: GraphTarget::Existing(graph),
                    order: vec![
                        NodeTarget::Existing(second),
                        NodeTarget::AddedBy(OperationPosition::new(0)),
                        NodeTarget::Existing(first),
                    ],
                }),
            ]),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(core.history().len(), 1);
    let after = core.snapshot();
    let node = after.document().data().master.effects.nodes.last().unwrap();
    assert_eq!(node.definition, NodeDefinition::Amplifier(config));
    assert_eq!(
        after.document().data().master.effect_order,
        vec![second, node.id, first]
    );
    assert_eq!(
        after.document().data().master.effects.edges[0].to.node,
        node.id
    );
    let changed = core
        .execute(
            after.revision().expected(),
            AtomicEdit::single(ProjectOperation::SetNodeDescription {
                graph: GraphTarget::Existing(graph),
                node: NodeTarget::Existing(node.id),
                description: "Presentation only".into(),
            }),
        )
        .unwrap();
    assert_eq!(changed.effect(), OperationEffect::Complete);
    assert_eq!(changed.compile_impact(), CompileImpact::None);
}
#[test]
fn instrument_local_outputs_bind_existing_track_and_editor_focus_without_guessed_ids() {
    let mut f = routed();
    let before = f.core.snapshot();
    let track = before.document().data().tracks[0].id();
    let mut draft = instrument_factory(&f);
    draft.track = None;
    let result = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::CreateInstrument(Box::new(draft)),
                ProjectOperation::BindInstrument {
                    track: TrackTarget::Existing(track),
                    instrument: Some(InstrumentTarget::CreatedBy(OperationPosition::new(0))),
                },
                ProjectOperation::Editor(EditorEdit::SetFocusedInstrument(Some(
                    InstrumentTarget::CreatedBy(OperationPosition::new(0)),
                ))),
                ProjectOperation::SetNodeDescription {
                    graph: GraphTarget::Instrument {
                        operation: OperationPosition::new(0),
                        graph: InstrumentGraph::Patch,
                    },
                    node: NodeTarget::Instrument {
                        operation: OperationPosition::new(0),
                        graph: InstrumentGraph::Patch,
                        node: FactoryNodePosition::new(1),
                    },
                    description: "Qualified factory node".into(),
                },
            ]),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert!(
        result
            .affected()
            .contains(&AffectedReference::ProjectEditor)
    );
    let after = f.core.snapshot();
    let id = after.document().data().editor.focused_instrument.unwrap();
    let copy = after
        .document()
        .data()
        .instruments
        .iter()
        .find(|i| i.id == id)
        .unwrap();
    assert_eq!(
        copy.patch.graph.nodes[1].description,
        "Qualified factory node"
    );
    let Track::Instrument(bound) = &after.document().data().tracks[0] else {
        panic!()
    };
    assert_eq!(bound.instrument, Some(id));
    let refused = f
        .core
        .execute(
            after.revision().expected(),
            AtomicEdit::single(ProjectOperation::SetNodeDescription {
                graph: GraphTarget::Existing(copy.channel.inserts.id),
                node: NodeTarget::Existing(copy.patch.graph.nodes[0].id),
                description: "Wrong owner".into(),
            }),
        )
        .unwrap();
    assert_unchanged(&f.core, &after, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
}

#[test]
fn local_wrong_kind_forward_and_cross_graph_dependencies_refuse_the_entire_transaction() {
    let mut f = routed();
    let before = f.core.snapshot();
    let graph = before.document().data().master.effects.id;
    let denied = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::LocalGraph(LocalGraphEdit::SetOutput {
                    graph: GraphTarget::Existing(graph),
                    output: Some(LocalEndpoint {
                        node: NodeTarget::AddedBy(OperationPosition::new(1)),
                        port: port("out"),
                    }),
                }),
                ProjectOperation::AddNode {
                    graph: GraphTarget::Existing(graph),
                    draft: factory_graph(1).nodes.remove(0),
                },
            ]),
        )
        .unwrap();
    assert_unchanged(&f.core, &before, &denied);
    let denied = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::CreateInstrument(Box::new(instrument_factory(&f))),
                ProjectOperation::LocalGraph(LocalGraphEdit::SetOutput {
                    graph: GraphTarget::Instrument {
                        operation: OperationPosition::new(0),
                        graph: InstrumentGraph::Channel,
                    },
                    output: Some(LocalEndpoint {
                        node: NodeTarget::Instrument {
                            operation: OperationPosition::new(0),
                            graph: InstrumentGraph::Patch,
                            node: FactoryNodePosition::new(0),
                        },
                        port: port("out"),
                    }),
                }),
            ]),
        )
        .unwrap();
    assert_unchanged(&f.core, &before, &denied);
    assert_eq!(
        denied.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
}

#[test]
fn incremental_instrument_graph_factory_uses_only_qualified_local_outputs() {
    let mut f = routed();
    let before = f.core.snapshot();
    let mut draft = instrument_factory(&f);
    draft.patch.graph = factory_graph(0);
    draft.channel.graph = factory_graph(0);
    draft.channel.order.clear();
    draft.track = None;
    let graph = GraphTarget::Instrument {
        operation: OperationPosition::new(0),
        graph: InstrumentGraph::Patch,
    };
    let result = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::CreateInstrument(Box::new(draft)),
                ProjectOperation::AddNode {
                    graph,
                    draft: factory_graph(1).nodes.remove(0),
                },
                ProjectOperation::AddNode {
                    graph,
                    draft: factory_graph(1).nodes.remove(0),
                },
                ProjectOperation::LocalGraph(LocalGraphEdit::Connect {
                    graph,
                    from: LocalEndpoint {
                        node: NodeTarget::AddedBy(OperationPosition::new(1)),
                        port: port("out"),
                    },
                    to: LocalEndpoint {
                        node: NodeTarget::AddedBy(OperationPosition::new(2)),
                        port: port("in"),
                    },
                }),
                ProjectOperation::LocalGraph(LocalGraphEdit::SetOutput {
                    graph,
                    output: Some(LocalEndpoint {
                        node: NodeTarget::AddedBy(OperationPosition::new(2)),
                        port: port("out"),
                    }),
                }),
            ]),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(f.core.history().len(), 1);
    let after = f.core.snapshot();
    let created = after.document().data().instruments.last().unwrap();
    assert_eq!(created.patch.graph.nodes.len(), 2);
    assert_eq!(created.patch.graph.edges.len(), 1);
    assert_eq!(
        created.patch.graph.output.as_ref().unwrap().node,
        created.patch.graph.nodes[1].id
    );
}
