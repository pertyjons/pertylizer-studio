use super::*;
use perty_project::{
    authoring::{copy::*, revision::*},
    automation::AbsoluteTarget,
    mod_grid::*,
    timeline::{MixParameter, RelativeTarget},
};

mod copy;

fn open(
    registry: &mut OpenInstanceRegistry,
    token: u8,
    candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> DocumentRevisionOwner {
    registry
        .open_with(candidate, assets, |b| {
            b.fill(token);
            Ok(())
        })
        .unwrap()
}
fn registry() -> OpenInstanceRegistry {
    OpenInstanceRegistry::new(OpenInstanceCount::new(32))
}
fn limits() -> CopyLimits {
    complete_copy_conformance::limits()
}
fn policies() -> CopyPolicies {
    CopyPolicies {
        project: RootProjectIntentCopy::KeepDestination,
        master: MasterBusCopy::KeepDestination,
        clock: TransportClockCopy::KeepDestination,
        editor: EditorProjectIntentCopy::KeepDestination,
    }
}
fn mapped<I: PersistentId>(plan: &CopyIdentityPlan, id: I) -> I {
    plan.remap_owned(&plan.qualify_owned(id).unwrap()).unwrap()
}
fn patch_sampler(data: &ProjectCandidate) -> NodeId {
    data.instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|node| matches!(node.definition, NodeDefinition::Sampler(_)))
        .unwrap()
        .id
}
fn grid_fixture() -> (ProjectCandidate, CanonicalAssets) {
    let (candidate, assets) = super::fixture();
    enrich(candidate, assets)
}
pub(super) fn enrich(
    mut candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> (ProjectCandidate, CanonicalAssets) {
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let grid: GraphId = mint(&mut batch);
    let lfo: NodeId = mint(&mut batch);
    let sampler: NodeId = mint(&mut batch);
    let knob: NodeId = mint(&mut batch);
    let clock: NodeId = mint(&mut batch);
    let midi: NodeId = mint(&mut batch);
    let track_tap: NodeId = mint(&mut batch);
    let channel_tap: NodeId = mint(&mut batch);
    let bus_tap: NodeId = mint(&mut batch);
    let local_target: NodeId = mint(&mut batch);
    let track_target: NodeId = mint(&mut batch);
    let instance_target: NodeId = mint(&mut batch);
    let patch_target: NodeId = mint(&mut batch);
    let bus_target: NodeId = mint(&mut batch);
    let relative: NodeId = mint(&mut batch);
    let tracks: Vec<_> = candidate
        .tracks
        .iter()
        .filter_map(|t| {
            if let Track::Instrument(t) = t {
                Some(t.id)
            } else {
                None
            }
        })
        .collect();
    let instance = &candidate.instruments[0];
    let module: NodeDefinition = serde_json::from_value(
        json!({"lfo":{"waveform":"Triangle","rate":0.5,"depth":0.625,
        "phase":0.125,"tempo_sync":false,"sync_division":0.25,"retrigger":false}}),
    )
    .unwrap();
    let sampler_definition = instance
        .patch
        .graph
        .nodes
        .iter()
        .find_map(|n| {
            if let NodeDefinition::Sampler(value) = &n.definition {
                Some(NodeDefinition::Sampler(value.clone()))
            } else {
                None
            }
        })
        .unwrap();
    let target = |owner, parameter: &str| ModGridConfig::Target {
        target: ModGridTarget::Absolute(AbsoluteTarget {
            owner,
            parameter: ParameterKey::try_from(parameter.to_owned()).unwrap().into(),
        }),
        amount: TargetRelativeDepth::try_from(-12.5).unwrap(),
        combine: ModCombine::Add,
    };
    let configs = vec![
        (
            lfo,
            ModGridConfig::Module {
                definition: Box::new(module),
                seed: Some(ModModuleSeed::new(u64::MAX)),
            },
        ),
        (
            sampler,
            ModGridConfig::Module {
                definition: Box::new(sampler_definition),
                seed: None,
            },
        ),
        (
            knob,
            ModGridConfig::Macro {
                name: grid.as_u64().to_string(),
                value: UnitValue::try_from(0.375).unwrap(),
            },
        ),
        (
            clock,
            ModGridConfig::Transport {
                source: ModTransportSource::BeatPhase,
            },
        ),
        (
            midi,
            ModGridConfig::MidiCc {
                version: ModMidiCcVersion,
                cc: perty_core::MidiCcNumber::new(127).unwrap(),
                channel: ModMidiChannelSelection::ChannelRequest(ModMidiChannelRequest::new(255)),
            },
        ),
        (
            track_tap,
            ModGridConfig::AudioTap {
                source: ModGridAudioTap::TrackSourceChannel {
                    track: tracks[1],
                    position: TapPosition::PreFader,
                },
            },
        ),
        (
            channel_tap,
            ModGridConfig::AudioTap {
                source: ModGridAudioTap::Point(AudioTap {
                    owner: AudioTapOwner::Channel(instance.channel.id),
                    position: TapPosition::PostEffects,
                }),
            },
        ),
        (
            bus_tap,
            ModGridConfig::AudioTap {
                source: ModGridAudioTap::Point(AudioTap {
                    owner: AudioTapOwner::Bus(candidate.returns[0].id),
                    position: TapPosition::PreFader,
                }),
            },
        ),
        (
            local_target,
            target(TargetOwner::Node(patch_sampler(&candidate)), "start_offset"),
        ),
        (
            track_target,
            target(TargetOwner::Track(tracks[1]), "volume"),
        ),
        (
            instance_target,
            target(TargetOwner::Instance(instance.id), "trim"),
        ),
        (
            patch_target,
            target(TargetOwner::Patch(instance.patch.id), "output_trim"),
        ),
        (
            bus_target,
            target(TargetOwner::Bus(candidate.master.id), "volume"),
        ),
        (
            relative,
            ModGridConfig::Target {
                target: ModGridTarget::Relative(RelativeTarget::ThisTrackPerformanceMix(
                    MixParameter::Pan,
                )),
                amount: TargetRelativeDepth::try_from(0.25).unwrap(),
                combine: ModCombine::Add,
            },
        ),
    ];
    let nodes: Vec<_> = configs
        .into_iter()
        .map(|(id, config)| ModGridNode {
            id,
            description: "Same display label".to_owned(),
            config,
        })
        .collect();
    let layout = GraphLayout {
        version: perty_project::editor::EditorLayoutVersion,
        id: mint(&mut batch),
        scope: perty_project::editor::EditorLayoutScope::Graph { graph: grid },
        nodes: (0_i16..)
            .zip(nodes.iter())
            .map(|(index, node)| NodeLayout {
                node: node.id,
                position: CanvasPosition {
                    x: CanvasCoordinate::try_from(f32::from(index) * 1.25).unwrap(),
                    y: CanvasCoordinate::try_from(-3.5).unwrap(),
                },
            })
            .collect(),
        groups: vec![],
        viewport: None,
    };
    let mut edge = |from, to| ModGridEdge {
        id: mint(&mut batch),
        from: GraphEndpoint {
            node: from,
            port: port("out"),
        },
        to: GraphEndpoint {
            node: to,
            port: port("in"),
        },
    };
    let edges = vec![
        edge(lfo, local_target),
        edge(knob, track_target),
        edge(clock, relative),
    ];
    candidate.mod_grids.push(
        ModGridDefinition::try_from(ModGridCandidate {
            version: perty_project::mod_grid::ModGridVersion,
            id: grid,
            name: "Canonical modulation".to_owned(),
            description: "Every reference role".to_owned(),
            color: Some(ProjectColor::new([1, 2, 3, 255])),
            scope: ModGridScope::Track,
            assigned_tracks: vec![tracks[0]],
            nodes,
            edges,
        })
        .unwrap(),
    );
    candidate.editor.layouts.push(layout);
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets)
}
fn change_grid(candidate: &mut ProjectCandidate, change: impl FnOnce(&mut ModGridCandidate)) {
    let mut grid = candidate.mod_grids[0].candidate();
    change(&mut grid);
    candidate.mod_grids[0] = ModGridDefinition::try_from(grid).unwrap();
}
#[test]
fn saved_root_pool_is_required_round_trips_and_joins_global_identity_and_editor_census() {
    let (candidate, assets) = grid_fixture();
    let document = candidate.validate(&assets).unwrap();
    let saved = serde_json::to_vec(&document).unwrap();
    let restored = serde_json::from_slice::<ProjectCandidate>(&saved)
        .unwrap()
        .validate(&assets)
        .unwrap();
    assert_eq!(restored, document);
    let grid = &restored.data().mod_grids[0];
    assert!(grid.data().nodes.iter().any(|node| matches!(
        node.config,
        ModGridConfig::MidiCc {
            version: ModMidiCcVersion,
            channel: ModMidiChannelSelection::ChannelRequest(request),
            ..
        } if request.as_u8() == 255
    )));
    let census = restored.identity_table().unwrap();
    census
        .require_owner(grid.data().id, EntityOwner::Document)
        .unwrap();
    for node in &grid.data().nodes {
        census
            .require_owner(
                node.id,
                EntityOwner::Entity(EntityIdentity::of(grid.data().id)),
            )
            .unwrap();
    }
    for edge in &grid.data().edges {
        census
            .require_owner(
                edge.id,
                EntityOwner::Entity(EntityIdentity::of(grid.data().id)),
            )
            .unwrap();
    }
    assert!(restored.dsp_graph(grid.data().id).is_none());
    let mut json: Value = serde_json::from_slice(&saved).unwrap();
    json.as_object_mut().unwrap().remove("mod_grids");
    assert!(
        serde_json::from_str::<ProjectCandidate>(&json.to_string())
            .unwrap_err()
            .to_string()
            .contains("missing field `mod_grids`")
    );
    let mut reversed = restored.candidate();
    change_grid(&mut reversed, |g| {
        g.nodes.reverse();
        g.edges.reverse();
        g.assigned_tracks.reverse();
    });
    assert_ne!(
        serde_json::to_vec(&reversed.validate(&assets).unwrap()).unwrap(),
        saved
    );
    let mut duplicate = restored.candidate();
    let authority = AllocationAuthority::open(duplicate.allocation.clone());
    let mut batch = authority.begin();
    let mut second = grid.candidate();
    second.id = mint(&mut batch);
    duplicate
        .mod_grids
        .push(ModGridDefinition::try_from(second).unwrap());
    duplicate.allocation = batch.candidate_snapshot(&authority).unwrap();
    assert!(matches!(
        duplicate.validate(&assets),
        Err(DocumentError::Identity(
            IdentityTableError::Duplicate { .. }
        ))
    ));
    let mut layout = restored.candidate();
    let foreign = layout.instruments[0].patch.graph.nodes[0].id;
    layout
        .editor
        .layouts
        .iter_mut()
        .find(|l| l.scope.graph() == Some(grid.data().id))
        .unwrap()
        .nodes[0]
        .node = foreign;
    assert!(matches!(
        layout.validate(&assets),
        Err(DocumentError::Reference {
            error: IdentityTableError::OwnerMismatch { .. },
            ..
        })
    ));
}
#[test]
fn dormant_external_references_and_tap_roles_are_validated_before_snapshot_creation() {
    let (candidate, assets) = grid_fixture();
    let original = candidate.validate(&assets).unwrap();
    for case in 0..8 {
        let mut candidate = original.candidate();
        let wrong = NodeId::try_from(candidate.patterns[0].notes[0].id.as_u64()).unwrap();
        let wrong_track = TrackId::try_from(candidate.master.id.as_u64()).unwrap();
        let wrong_channel = ChannelId::try_from(candidate.master.id.as_u64()).unwrap();
        let missing = TrackId::try_from(candidate.allocation.high_water().as_u64() + 1).unwrap();
        let automation = candidate
            .tracks
            .iter()
            .find_map(|t| {
                if let Track::Automation(t) = t {
                    Some(t.id)
                } else {
                    None
                }
            })
            .unwrap();
        let map = SampleMapId::try_from(candidate.master.id.as_u64()).unwrap();
        change_grid(&mut candidate, |g| {
            g.scope = ModGridScope::Global;
            match case {
                0 => g.assigned_tracks = vec![wrong_track],
                1 => g.assigned_tracks = vec![missing],
                2 => {
                    let ModGridConfig::AudioTap {
                        source: ModGridAudioTap::TrackSourceChannel { track, .. },
                    } = &mut g.nodes[5].config
                    else {
                        panic!()
                    };
                    *track = wrong_track;
                }
                3 => {
                    let ModGridConfig::AudioTap {
                        source: ModGridAudioTap::Point(tap),
                    } = &mut g.nodes[6].config
                    else {
                        panic!()
                    };
                    tap.owner = AudioTapOwner::Channel(wrong_channel);
                }
                4 => {
                    let ModGridConfig::Target {
                        target: ModGridTarget::Absolute(target),
                        ..
                    } = &mut g.nodes[8].config
                    else {
                        panic!()
                    };
                    target.owner = TargetOwner::Node(wrong);
                }
                5 => {
                    let ModGridConfig::AudioTap {
                        source: ModGridAudioTap::TrackSourceChannel { track, .. },
                    } = &mut g.nodes[5].config
                    else {
                        panic!()
                    };
                    *track = automation;
                }
                6 => {
                    let ModGridConfig::Module { definition, .. } = &mut g.nodes[1].config else {
                        panic!()
                    };
                    let NodeDefinition::Sampler(s) = definition.as_mut() else {
                        panic!()
                    };
                    s.map = map;
                }
                _ => {
                    let ModGridConfig::Target {
                        target: ModGridTarget::Absolute(target),
                        ..
                    } = &mut g.nodes[12].config
                    else {
                        panic!()
                    };
                    target.owner = TargetOwner::Bus(BusId::try_from(99999).unwrap());
                }
            }
        });
        let error = candidate.validate(&assets).unwrap_err();
        if case == 5 {
            assert!(matches!(error, DocumentError::ModGridTapRole { .. }));
        } else {
            assert!(
                matches!(error, DocumentError::Reference { .. }),
                "{case}: {error:?}"
            );
        }
    }
    let mut unbound = original.candidate();
    let track = match unbound.mod_grids[0].data().nodes[5].config {
        ModGridConfig::AudioTap {
            source: ModGridAudioTap::TrackSourceChannel { track, .. },
        } => track,
        _ => panic!(),
    };
    let Track::Instrument(value) = unbound.tracks.iter_mut().find(|t| t.id() == track).unwrap()
    else {
        panic!()
    };
    value.instrument = None;
    let unbound = unbound.validate(&assets).unwrap();
    assert!(
        matches!(unbound.data().tracks.iter().find(|t| t.id() == track), Some(Track::Instrument(value)) if value.instrument.is_none())
    );
}
#[test]
fn mod_grid_nodes_cannot_widen_existing_automation_or_placement_roles() {
    use perty_project::timeline::{
        LoopMode, NodeBinding, NodeBindingSlot, PatternPlacement, Placement,
    };
    let (mut candidate, assets) = grid_fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let slot = mint(&mut batch);
    candidate.patterns[0].node_slots.push(NodeBindingSlot {
        id: slot,
        name: "Slot".into(),
    });
    candidate
        .placements
        .push(Placement::Pattern(PatternPlacement {
            id: mint(&mut batch),
            pattern: candidate.patterns[0].id,
            track: candidate.tracks[0].id(),
            start: SongTick::new(0),
            length_override: None,
            loop_mode: LoopMode::Clip,
            transpose: Transpose::try_from(Semitones::new(0.0).unwrap()).unwrap(),
            gain: gain(1.0),
            node_bindings: vec![NodeBinding {
                slot,
                node: Some(candidate.instruments[0].patch.graph.nodes[0].id),
            }],
        }));
    let lane = TrackAutomationLane {
        id: mint(&mut batch),
        target: TrackLaneTarget::Absolute(candidate.automation[0].target.clone()),
        points: vec![],
    };
    let Track::Instrument(track) = &mut candidate.tracks[0] else {
        panic!()
    };
    track.automation.push(lane);
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    assert_eq!(
        candidate
            .clone()
            .validate(&assets)
            .unwrap()
            .data()
            .mod_grids
            .len(),
        1
    );
    for node in &candidate.mod_grids[0].data().nodes {
        for context in 0..5 {
            let mut bad = candidate.clone();
            match context {
                0 => bad.automation[0].target.owner = TargetOwner::Node(node.id),
                1 => {
                    let Track::Instrument(track) = &mut bad.tracks[0] else {
                        panic!()
                    };
                    let TrackLaneTarget::Absolute(target) = &mut track.automation[0].target else {
                        panic!()
                    };
                    target.owner = TargetOwner::Node(node.id);
                }
                2 => {
                    let track = bad
                        .tracks
                        .iter_mut()
                        .find_map(|track| {
                            if let Track::Automation(track) = track {
                                Some(track)
                            } else {
                                None
                            }
                        })
                        .unwrap();
                    track.target = Some(TargetOwner::Node(node.id));
                }
                3 => {
                    let Placement::Pattern(placement) = &mut bad.placements[0] else {
                        panic!()
                    };
                    placement.node_bindings[0].node = Some(node.id);
                }
                4 => change_grid(&mut bad, |grid| {
                    let ModGridConfig::Target {
                        target: ModGridTarget::Absolute(target),
                        ..
                    } = &mut grid.nodes[8].config
                    else {
                        panic!()
                    };
                    target.owner = TargetOwner::Node(node.id);
                }),
                _ => unreachable!(),
            }
            assert!(
                matches!(bad.validate(&assets), Err(DocumentError::NodeRole { target, .. }) if target == EntityIdentity::of(node.id)),
                "node {:?}, context {context}",
                node.id
            );
        }
    }
}
#[test]
fn mod_grids_cannot_fill_pattern_or_note_grid_reference_roles() {
    let (candidate, assets) = grid_fixture();
    let graph = candidate.mod_grids[0].data().id;
    for field in ["pattern.note_graph", "note.note_graph"] {
        let mut bad = candidate.clone();
        if field == "pattern.note_graph" {
            bad.patterns[0].note_graph = Some(graph);
        } else {
            bad.patterns[0].notes[0].note_graph = Some(graph);
        }
        assert!(
            matches!(bad.validate(&assets), Err(DocumentError::GraphRole { field: actual, target }) if actual == field && target == EntityIdentity::of(graph))
        );
    }
}
#[test]
fn mod_grid_nodes_do_not_allow_script_bindings_to_escape_their_dsp_graph() {
    let (mut candidate, assets) = grid_fixture();
    let target = candidate.mod_grids[0].data().nodes[0].id;
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let node: NodeId = mint(&mut batch);
    let state: ScriptStateId = mint(&mut batch);
    let definition = serde_json::from_value(
        json!({"version":2,"domain":"control","source":"out = 0","state":state,
        "parameter_state":{"history":{"next":"0","entries":[]},"values":[]},
        "bindings":{"rows":[{"selector":{"module":"outside","instance":1,"member":"out"},
            "target":{"signal":{"node":target,"port":"out"}}}]}}),
    )
    .unwrap();
    candidate.instruments[0].patch.graph.nodes.push(GraphNode {
        id: node,
        description: String::new(),
        definition: NodeDefinition::Script(definition),
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    assert!(
        matches!(candidate.validate(&assets),Err(DocumentError::ScriptBinding { owner, .. }) if owner == node)
    );
}
include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/support/mod_grid_reference_models.rs"
));
