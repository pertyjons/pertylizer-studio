//! Constructive conformance for typed owner-local parameter references.
use perty_project::choices::ModMatrixGridSize;
use perty_project::{
    authoring::{AllocationAuthority, AllocationBatch},
    automation::{
        AbsoluteTarget, ProjectAutomationLane, SongTick, TargetOwner, TrackAutomationLane,
        TrackLaneTarget,
    },
    document::{AutomationTrack, Track},
    graph::{GraphNode, NodeDefinition},
    identity::PersistentId,
    mod_matrix::{
        ModMatrixDefinition, ModMatrixPosition, ModMatrixSlot, ModulationParameter,
        ModulationParameterLayer, ModulationSource,
    },
    patterns::ClipLength,
    script_bindings::ScriptBindingTable,
    script_parameters::ScriptParameterState,
    scripts::{ScriptDefinition, ScriptDomain},
    timeline::{
        AutomationClip, AutomationPlacement, ClipLane, ClipTargetResolution, LoopMode, NodeBinding,
        NodeBindingSlot, Placement, RelativeTarget, ResolvedClipTarget,
    },
    values::{BipolarAmount, ParameterKey},
};
fn mint<I: PersistentId>(batch: &mut AllocationBatch) -> I {
    batch.allocate().unwrap()
}
fn key() -> perty_project::parameter_reference::ParameterSelector {
    perty_project::scripts::ScriptParameterId::new(0).into()
}
fn fixture() -> (
    perty_project::document::ProjectCandidate,
    perty_project::assets::CanonicalAssets,
    perty_project::identity::NodeId,
) {
    let (original, assets) = super::asset_boundaries::fixture();
    let mut candidate = original.candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let script = ScriptDefinition::new(
        ScriptDomain::AudioMono,
        "param active = 0.5\nout = active".to_owned().into(),
        mint(&mut batch),
        ScriptParameterState::new(
            perty_project::scripts::ScriptParameterHistory::empty()
                .reserve([
                    ParameterKey::try_from("active".to_owned()).unwrap(),
                    ParameterKey::try_from("retired".to_owned()).unwrap(),
                ])
                .unwrap(),
            vec![],
        )
        .unwrap(),
        ScriptBindingTable::empty(),
    );
    assert_eq!(script.parameters().entries().len(), 2);
    let node = candidate.instruments[0].patch.graph.nodes[0].id;
    candidate.instruments[0].patch.graph.nodes[0].definition = NodeDefinition::Script(script);
    let Track::Instrument(track) = &mut candidate.tracks[0] else {
        panic!()
    };
    track.instrument = Some(candidate.instruments[0].id);
    let instrument_track = track.id;
    let metadata = track.metadata.clone();
    track.automation.push(TrackAutomationLane {
        id: mint(&mut batch),
        target: TrackLaneTarget::Absolute(AbsoluteTarget {
            owner: TargetOwner::Node(node),
            parameter: key(),
        }),
        points: vec![],
    });
    candidate.automation.push(ProjectAutomationLane {
        id: mint(&mut batch),
        target: AbsoluteTarget {
            owner: TargetOwner::Node(node),
            parameter: key(),
        },
        points: vec![],
    });
    let control_track = mint(&mut batch);
    candidate.tracks.push(Track::Automation(AutomationTrack {
        id: control_track,
        metadata,
        enabled: true,
        target: Some(TargetOwner::Node(node)),
        automation: vec![TrackAutomationLane {
            id: mint(&mut batch),
            target: TrackLaneTarget::ThisTarget(key()),
            points: vec![],
        }],
    }));
    let pattern_slot = mint(&mut batch);
    candidate.patterns[0].node_slots = vec![NodeBindingSlot {
        id: pattern_slot,
        name: "DSP Script".into(),
    }];
    candidate.patterns[0].automation.push(ClipLane {
        id: mint(&mut batch),
        target: RelativeTarget::Node {
            slot: pattern_slot,
            parameter: key(),
        },
        points: vec![],
    });
    let Placement::Pattern(p) = &mut candidate.placements[0] else {
        panic!()
    };
    p.node_bindings = vec![NodeBinding {
        slot: pattern_slot,
        node: Some(node),
    }];
    let clip_slot = mint(&mut batch);
    let clip = AutomationClip {
        id: mint(&mut batch),
        name: "Script targets".into(),
        description: String::new(),
        length: ClipLength::try_from(960).unwrap(),
        node_slots: vec![NodeBindingSlot {
            id: clip_slot,
            name: "DSP Script".into(),
        }],
        lanes: vec![
            ClipLane {
                id: mint(&mut batch),
                target: RelativeTarget::Node {
                    slot: clip_slot,
                    parameter: key(),
                },
                points: vec![],
            },
            ClipLane {
                id: mint(&mut batch),
                target: RelativeTarget::ThisTarget(key()),
                points: vec![],
            },
        ],
    };
    for track in [instrument_track, control_track] {
        candidate
            .placements
            .push(Placement::Automation(AutomationPlacement {
                id: mint(&mut batch),
                clip: clip.id,
                track,
                start: SongTick::new(0),
                length_override: None,
                loop_mode: LoopMode::Clip,
                node_bindings: vec![NodeBinding {
                    slot: clip_slot,
                    node: Some(node),
                }],
            }));
    }
    candidate.automation_clips.push(clip);
    let slots = (0..16)
        .map(|position| ModMatrixSlot {
            position: ModMatrixPosition::try_from(position).unwrap(),
            source: (position == 0).then(|| ModulationSource::Parameter {
                address: ModulationParameter {
                    node,
                    parameter: key(),
                },
                layer: ModulationParameterLayer::Base,
            }),
            destination: (position == 0).then(|| ModulationParameter {
                node,
                parameter: key(),
            }),
            amount: BipolarAmount::try_from(0.5).unwrap(),
            enabled: position == 0,
            script: None,
        })
        .collect();
    candidate.instruments[0].patch.graph.nodes.push(GraphNode {
        id: mint(&mut batch),
        description: String::new(),
        definition: NodeDefinition::ModMatrix(Box::new(
            ModMatrixDefinition::new(ModMatrixGridSize::Grid1x1, slots).unwrap(),
        )),
    });
    let grid = perty_project::mod_grid::ModGridCandidate {
        version: perty_project::mod_grid::ModGridVersion,
        id: mint(&mut batch),
        name: "Explicit Script control".into(),
        description: String::new(),
        color: None,
        scope: perty_project::mod_grid::ModGridScope::Global,
        assigned_tracks: vec![control_track, instrument_track, control_track],
        nodes: vec![perty_project::mod_grid::ModGridNode {
            id: mint(&mut batch),
            description: String::new(),
            config: perty_project::mod_grid::ModGridConfig::Target {
                target: perty_project::mod_grid::ModGridTarget::Absolute(AbsoluteTarget {
                    owner: TargetOwner::Node(node),
                    parameter: key(),
                }),
                amount: perty_project::mod_grid::TargetRelativeDepth::try_from(0.5).unwrap(),
                combine: perty_project::mod_grid::ModCombine::Add,
            },
        }],
        edges: vec![],
    };
    candidate.mod_grids.push(grid.try_into().unwrap());
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets, node)
}

use perty_project::{
    document::{DocumentError, ProjectCandidate, ProjectDocument},
    mod_grid::{ModGridConfig, ModGridTarget},
    parameter_reference::{ParameterReferenceError, ParameterSelector},
    scripts::ScriptParameterId,
};
#[derive(Debug, Clone, Copy)]
enum Family {
    Project,
    Track,
    TrackThis,
    Pattern,
    ClipNode,
    ClipThis,
    MatrixSource,
    MatrixDestination,
    ModGrid,
}
const FAMILIES: [Family; 9] = [
    Family::Project,
    Family::Track,
    Family::TrackThis,
    Family::Pattern,
    Family::ClipNode,
    Family::ClipThis,
    Family::MatrixSource,
    Family::MatrixDestination,
    Family::ModGrid,
];
impl Family {
    fn field(self) -> &'static str {
        match self {
            Self::Project => "project.automation.parameter",
            Self::Track => "track.automation.parameter",
            Self::TrackThis => "track.this_target.parameter",
            Self::Pattern | Self::ClipNode => "placement.node.parameter",
            Self::ClipThis => "placement.this_target.parameter",
            Self::MatrixSource => "mod_matrix.source.parameter",
            Self::MatrixDestination => "mod_matrix.destination.parameter",
            Self::ModGrid => "mod_grid.target.parameter",
        }
    }
    fn set(self, candidate: &mut ProjectCandidate, parameter: ParameterSelector) {
        match self {
            Self::Project => candidate.automation[0].target.parameter = parameter,
            Self::Track => {
                let Track::Instrument(track) = &mut candidate.tracks[0] else {
                    panic!()
                };
                let TrackLaneTarget::Absolute(target) = &mut track.automation[0].target else {
                    panic!()
                };
                target.parameter = parameter;
            }
            Self::TrackThis => {
                let Track::Automation(track) = &mut candidate.tracks[1] else {
                    panic!()
                };
                track.automation[0].target = TrackLaneTarget::ThisTarget(parameter);
            }
            Self::Pattern => {
                let RelativeTarget::Node {
                    parameter: target, ..
                } = &mut candidate.patterns[0].automation[0].target
                else {
                    panic!()
                };
                *target = parameter;
            }
            Self::ClipNode => {
                let RelativeTarget::Node {
                    parameter: target, ..
                } = &mut candidate.automation_clips[0].lanes[0].target
                else {
                    panic!()
                };
                *target = parameter;
            }
            Self::ClipThis => {
                candidate.automation_clips[0].lanes[1].target =
                    RelativeTarget::ThisTarget(parameter)
            }
            Self::MatrixSource | Self::MatrixDestination => {
                let definition = &mut candidate.instruments[0]
                    .patch
                    .graph
                    .nodes
                    .iter_mut()
                    .find(|n| matches!(n.definition, NodeDefinition::ModMatrix(_)))
                    .unwrap()
                    .definition;
                let NodeDefinition::ModMatrix(matrix) = definition else {
                    panic!()
                };
                let mut slots = matrix.slots().to_vec();
                match self {
                    Self::MatrixSource => {
                        let Some(ModulationSource::Parameter { address, .. }) =
                            &mut slots[0].source
                        else {
                            panic!()
                        };
                        address.parameter = parameter;
                    }
                    Self::MatrixDestination => {
                        slots[0].destination.as_mut().unwrap().parameter = parameter
                    }
                    _ => unreachable!(),
                }
                *definition = NodeDefinition::ModMatrix(Box::new(
                    ModMatrixDefinition::new(matrix.grid_size(), slots).unwrap(),
                ));
            }
            Self::ModGrid => {
                let mut grid = candidate.mod_grids[0].candidate();
                let ModGridConfig::Target {
                    target: ModGridTarget::Absolute(target),
                    ..
                } = &mut grid.nodes[0].config
                else {
                    panic!()
                };
                target.parameter = parameter;
                candidate.mod_grids[0] = grid.try_into().unwrap();
            }
        }
    }
}
fn assert_local_resolution(document: &ProjectDocument, id: ScriptParameterId) {
    let data = document.data();
    let node = data.instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Script(_)))
        .unwrap()
        .id;
    for placement in &data.placements {
        let (lane, expected) = match placement {
            Placement::Pattern(_) => (
                &data.patterns[0].automation[0],
                ResolvedClipTarget::Node {
                    node,
                    parameter: id.into(),
                },
            ),
            Placement::Automation(p) => {
                let track = data.tracks.iter().find(|t| t.id() == p.track).unwrap();
                if matches!(track, Track::Instrument(_)) {
                    (
                        &data.automation_clips[0].lanes[0],
                        ResolvedClipTarget::Node {
                            node,
                            parameter: id.into(),
                        },
                    )
                } else {
                    (
                        &data.automation_clips[0].lanes[1],
                        ResolvedClipTarget::BoundTarget {
                            owner: TargetOwner::Node(node),
                            parameter: id.into(),
                        },
                    )
                }
            }
        };
        assert_eq!(
            document
                .resolve_clip_target(placement.id(), lane.id)
                .unwrap(),
            ClipTargetResolution::Resolved(expected)
        );
    }
}
#[test]
fn every_parameter_target_preserves_active_and_retired_script_ids() {
    let (base, assets, _) = fixture();
    for id in [ScriptParameterId::new(0), ScriptParameterId::new(1)] {
        let mut candidate = base.clone();
        for family in FAMILIES {
            family.set(&mut candidate, id.into());
        }
        let requested = candidate.clone();
        let document = candidate.validate(&assets).unwrap();
        // Node/pool canonical ordering is validated independently by root tests.
        assert_eq!(document.data().automation, requested.automation);
        assert_local_resolution(&document, id);
        let bytes = serde_json::to_vec(&document).unwrap();
        let restored = serde_json::from_slice::<ProjectCandidate>(&bytes)
            .unwrap()
            .validate(&assets)
            .unwrap();
        assert_eq!(serde_json::to_vec(&restored).unwrap(), bytes);
        assert_local_resolution(&restored, id);
    }
}
#[test]
fn every_bound_target_rejects_native_names_and_unreserved_script_ids() {
    let (base, assets, node) = fixture();
    for family in FAMILIES {
        for (selector, cause) in [
            (
                ParameterSelector::Native(ParameterKey::try_from("active".to_owned()).unwrap()),
                ParameterReferenceError::NativeOnScript,
            ),
            (
                ParameterSelector::Script(ScriptParameterId::new(2)),
                ParameterReferenceError::Unreserved(ScriptParameterId::new(2)),
            ),
        ] {
            let mut candidate = base.clone();
            family.set(&mut candidate, selector);
            assert!(
                matches!(candidate.validate(&assets),Err(DocumentError::ParameterReference { field, owner:TargetOwner::Node(target), cause:actual }) if field==family.field() && target==node && actual==cause),
                "{family:?}"
            );
        }
    }
}
#[test]
fn unbound_script_intent_is_checked_on_each_explicit_binding() {
    use perty_project::timeline::BindingUnavailable;
    let (mut candidate, assets, node) = fixture();
    let unknown = ScriptParameterId::new(u16::MAX);
    for family in [
        Family::TrackThis,
        Family::Pattern,
        Family::ClipNode,
        Family::ClipThis,
    ] {
        family.set(&mut candidate, unknown.into());
    }
    let Track::Automation(track) = &mut candidate.tracks[1] else {
        panic!()
    };
    track.target = None;
    for placement in &mut candidate.placements {
        let bindings = match placement {
            Placement::Pattern(p) => &mut p.node_bindings,
            Placement::Automation(p) => &mut p.node_bindings,
        };
        for binding in bindings {
            binding.node = None;
        }
    }
    let document = candidate.validate(&assets).unwrap();
    let p = &document.data().placements[0];
    let slot = p.bindings()[0].slot;
    assert_eq!(
        document
            .resolve_clip_target(p.id(), document.data().patterns[0].automation[0].id)
            .unwrap(),
        ClipTargetResolution::Unavailable(BindingUnavailable::UnassignedNodeSlot(slot))
    );
    for bind_track in [false, true] {
        let mut candidate = document.candidate();
        let expected_field = if bind_track {
            let Track::Automation(track) = &mut candidate.tracks[1] else {
                panic!()
            };
            track.target = Some(TargetOwner::Node(node));
            "track.this_target.parameter"
        } else {
            let Placement::Pattern(p) = &mut candidate.placements[0] else {
                panic!()
            };
            p.node_bindings[0].node = Some(node);
            "placement.node.parameter"
        };
        assert!(
            matches!(candidate.validate(&assets),Err(DocumentError::ParameterReference{field,cause:ParameterReferenceError::Unreserved(id),..}) if field==expected_field && id==unknown)
        );
    }
}
#[test]
fn independent_copy_remaps_script_owners_and_retains_local_parameter_ids() {
    use perty_project::authoring::{
        copy::{CopyByteCount, CopyChoiceCount, CopyEntityCount, CopyLimits},
        revision::{OpenInstanceCount, OpenInstanceRegistry},
    };
    let (candidate, assets, old_node) = fixture();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(2));
    let source = registry
        .open_with(candidate, assets, |b| {
            b.fill(81);
            Ok(())
        })
        .unwrap();
    let before = source.snapshot();
    let bytes = serde_json::to_vec(before.document()).unwrap();
    let limits = CopyLimits {
        selected_entities: CopyEntityCount::new(10000),
        binding_choices: CopyChoiceCount::new(10000),
        captured_document_bytes: CopyByteCount::new(10_000_000),
        prepared_document_bytes: CopyByteCount::new(10_000_000),
        referenced_asset_bytes: CopyByteCount::new(10_000_000),
    };
    let copied = registry
        .copy_independent_with(
            before.clone(),
            &[],
            limits,
            |b| {
                b.fill(82);
                Ok(())
            },
            |b| {
                b.fill(83);
                Ok(())
            },
        )
        .unwrap();
    let snapshot = copied.snapshot();
    assert_ne!(
        snapshot.document().data().allocation.namespace(),
        before.document().data().allocation.namespace()
    );
    assert_eq!(serde_json::to_vec(before.document()).unwrap(), bytes);
    assert_local_resolution(snapshot.document(), ScriptParameterId::new(0));
    let copied_data = snapshot.document().data();
    assert_eq!(
        copied_data.mod_grids[0].data().assigned_tracks,
        vec![
            copied_data.tracks[1].id(),
            copied_data.tracks[0].id(),
            copied_data.tracks[1].id()
        ]
    );
    let TargetOwner::Node(new_node) = snapshot.document().data().automation[0].target.owner else {
        panic!()
    };
    // Full persistent identity is namespace plus ordinal; a repeated local number
    // is permitted only under the newly remapped explicit owner.
    let old_namespace = before.document().data().allocation.namespace();
    let new_namespace = snapshot.document().data().allocation.namespace();
    assert_ne!((old_namespace, old_node), (new_namespace, new_node));
    assert_eq!(
        snapshot.document().data().automation[0].target.parameter,
        key()
    );
}

#[test]
fn old_string_parameter_fields_fail_in_every_persisted_target_family() {
    let (candidate, _, _) = fixture();
    let value = serde_json::to_value(&candidate).unwrap();
    let matrix = candidate.instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .position(|n| matches!(n.definition, NodeDefinition::ModMatrix(_)))
        .unwrap();
    let mut paths = vec![
        "/automation/0/target/parameter".to_owned(),
        "/tracks/0/instrument/automation/0/target/absolute/parameter".to_owned(),
        "/tracks/1/automation/automation/0/target/this_target".to_owned(),
        "/patterns/0/automation/0/target/node/parameter".to_owned(),
        "/automation_clips/0/lanes/0/target/node/parameter".to_owned(),
        "/automation_clips/0/lanes/1/target/this_target".to_owned(),
        "/mod_grids/0/nodes/0/config/target/target/absolute/parameter".to_owned(),
    ];
    paths.push(format!("/instruments/0/patch/graph/nodes/{matrix}/definition/mod_matrix/slots/0/source/parameter/address/parameter"));
    paths.push(format!("/instruments/0/patch/graph/nodes/{matrix}/definition/mod_matrix/slots/0/destination/parameter"));
    for path in paths {
        let mut old = value.clone();
        let selector = old.pointer_mut(&path).unwrap();
        assert_eq!(*selector, serde_json::json!({"script":"0"}), "{path}");
        *selector = serde_json::json!("active");
        assert!(
            serde_json::from_value::<ProjectCandidate>(old).is_err(),
            "{path}"
        );
    }
}
#[test]
fn script_ids_are_validated_against_the_explicit_owner_and_failed_publication_is_atomic() {
    use perty_project::{
        authoring::revision::{OpenInstanceCount, OpenInstanceRegistry, RevisionError},
        scripts::ScriptParameterHistory,
        timeline::BindingUnavailable,
    };
    let (mut candidate, assets, old_node) = fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let other_node = candidate.instruments[1].patch.graph.nodes[0].id;
    let history = ScriptParameterHistory::empty()
        .reserve([ParameterKey::try_from("different_name".to_owned()).unwrap()])
        .unwrap();
    candidate.instruments[1].patch.graph.nodes[0].definition =
        NodeDefinition::Script(ScriptDefinition::new(
            ScriptDomain::AudioMono,
            "param different_name = 0.5\nout = different_name"
                .to_owned()
                .into(),
            mint(&mut batch),
            ScriptParameterState::new(history, vec![]).unwrap(),
            ScriptBindingTable::empty(),
        ));
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let mut owner = registry
        .open_with(candidate, assets.clone(), |b| {
            b.fill(84);
            Ok(())
        })
        .unwrap();
    let before = owner.snapshot();
    let bytes = serde_json::to_vec(before.document()).unwrap();
    let mut invalid = before.document().candidate();
    Family::Pattern.set(&mut invalid, ScriptParameterId::new(1).into());
    let Placement::Pattern(placement) = &mut invalid.placements[0] else {
        panic!()
    };
    placement.node_bindings[0].node = Some(other_node);
    let Err(RevisionError::Document(error)) =
        owner.prepare(before.revision().expected(), invalid, assets.clone())
    else {
        panic!("unreserved ID must fail whole-candidate preparation")
    };
    assert!(
        matches!(*error,DocumentError::ParameterReference {field:"placement.node.parameter",owner:TargetOwner::Node(node),cause:ParameterReferenceError::Unreserved(id)} if node==other_node && id==ScriptParameterId::new(1))
    );
    assert_eq!(owner.snapshot().revision(), before.revision());
    assert_eq!(
        serde_json::to_vec(owner.snapshot().document()).unwrap(),
        bytes
    );
    let mut explicit = before.document().candidate();
    let Placement::Pattern(placement) = &mut explicit.placements[0] else {
        panic!()
    };
    placement.node_bindings[0].node = Some(other_node);
    let placement_id = placement.id;
    let staged = owner
        .prepare(before.revision().expected(), explicit, assets)
        .unwrap();
    let publication = owner.commit(staged).unwrap();
    let document = publication.snapshot().document();
    let lane = &document.data().patterns[0].automation[0];
    // ID zero exists in both histories with different names. Binding the slot
    // explicitly selects its owner, while source-context ownership still refuses.
    assert_eq!(
        document.resolve_clip_target(placement_id, lane.id).unwrap(),
        ClipTargetResolution::Unavailable(BindingUnavailable::DifferentSourceOwner {
            node: other_node,
            instrument: document.data().instruments[0].id
        })
    );
    assert_ne!(old_node, other_node);
}

#[test]
fn mod_grid_version_two_normal_dependency_preserves_all_sequence_roles_and_rejects_old_input() {
    use perty_project::mod_grid::ModGridDefinition;
    use serde_json::json;
    let raw = json!({"version":2,"id":"10","name":"Ordered","description":"Independent consumer","color":null,
    "scope":"track","assigned_tracks":["200","100","200"],
    "nodes":[
        {"id":"50","description":"Later target first","config":{"target":{"target":{"relative":"this_track_pitch"},"amount":1.0,"combine":"add"}}},
        {"id":"20","description":"Macro","config":{"macro":{"name":"M","value":0.5}}},
        {"id":"30","description":"Earlier target last","config":{"target":{"target":{"relative":"this_track_pitch"},"amount":2.0,"combine":"add"}}}
    ],"edges":[
        {"id":"90","from":{"node":"20","port":"out"},"to":{"node":"50","port":"in"}},
        {"id":"70","from":{"node":"20","port":"out"},"to":{"node":"30","port":"in"}}
    ]});
    let decoded: ModGridDefinition = serde_json::from_str(&raw.to_string()).unwrap();
    assert_eq!(serde_json::to_value(&decoded).unwrap(), raw);
    assert_eq!(
        serde_json::from_str::<ModGridDefinition>(&serde_json::to_string(&decoded).unwrap())
            .unwrap(),
        decoded
    );
    let mut missing = raw.clone();
    missing.as_object_mut().unwrap().remove("version");
    assert!(
        serde_json::from_str::<ModGridDefinition>(&missing.to_string())
            .unwrap_err()
            .to_string()
            .contains("missing field `version`")
    );
    for value in [
        json!(null),
        json!(1),
        json!(-1),
        json!(3),
        json!(2.0),
        json!("2"),
        json!(true),
        json!(4_294_967_296_u64),
    ] {
        let mut bad = raw.clone();
        bad["version"] = value;
        assert!(serde_json::from_str::<ModGridDefinition>(&bad.to_string()).is_err());
    }
    let mut unknown = raw;
    unknown["order"] = json!([]);
    assert!(
        serde_json::from_str::<ModGridDefinition>(&unknown.to_string())
            .unwrap_err()
            .to_string()
            .contains("unknown field")
    );
}
