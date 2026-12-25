mod hosted_references {
    use super::*;
    use perty_project::{mod_matrix::ModulationSource, scripts::ScriptDefinition};
    fn script_value(state: ScriptStateId, target: NodeId) -> Value {
        json!({"version":2,"domain":"control","source":"out = 0","state":state,
            "parameter_state":{"history":{"next":"2","entries":[{"name":"first","id":"0"},{"name":"retired","id":"1"}]},"values":[{"id":"0","value":0.25}]},
            "bindings":{"rows":[{"selector":{"module":"unused","instance":1,"member":"out"},"target":{"signal":{"node":target,"port":"out"}}}]}})
    }
    fn reference_fixture() -> (ProjectCandidate, CanonicalAssets, NodeId, NodeId) {
        let (mut candidate, assets) = grid_fixture();
        let target = candidate.mod_grids[0].data().nodes[0].id;
        let authority = AllocationAuthority::open(candidate.allocation.clone());
        let mut batch = authority.begin();
        let script: NodeId = mint(&mut batch);
        let state: ScriptStateId = mint(&mut batch);
        let matrix: NodeId = mint(&mut batch);
        let child: NodeId = mint(&mut batch);
        let child_state: ScriptStateId = mint(&mut batch);
        let other_graph: GraphId = mint(&mut batch);
        let other_node: NodeId = mint(&mut batch);
        let other_config = candidate.mod_grids[0].data().nodes[0].config.clone();
        let mut child_definition = script_value(child_state, target);
        child_definition["bindings"]["rows"][0]["target"] = json!({"parameter":{
            "address":{"script":{"node":script,"parameter":"1"}},"layer":"base","representation":"physical"}});
        let mut root_definition = script_value(state, target);
        root_definition["bindings"]["rows"].as_array_mut().unwrap().push(json!({
            "selector":{"module":"nested","instance":1,"member":"knob"},
            "target":{"parameter":{"address":{"script":{"node":child,"parameter":"1"}},"layer":"base","representation":"physical"}}
        }));
        let definition = json!({"mod_matrix":{"grid_size":"Grid2x2","slots":(0..16).map(|position|json!({
            "position":position,"source":if position==0 {json!({"signal":{"node":target,"port":"out"}})} else {Value::Null},
            "destination":if position==0 {json!({"node":script,"parameter":{"script":"0"}})} else {Value::Null},
            "amount":0.25,"enabled":true,"script":if position==0 {json!({"id":child,"description":"nested state","definition":child_definition})} else {Value::Null}
        })).collect::<Vec<_>>()}});
        change_grid(&mut candidate, |grid| {
            grid.nodes.push(ModGridNode {
                id: script,
                description: "root state".into(),
                config: ModGridConfig::Module {
                    definition: Box::new(
                        serde_json::from_value(json!({"script":root_definition})).unwrap(),
                    ),
                    seed: None,
                },
            });
            grid.nodes.push(ModGridNode {
                id: matrix,
                description: "matrix".into(),
                config: ModGridConfig::Module {
                    definition: Box::new(serde_json::from_value(definition).unwrap()),
                    seed: None,
                },
            });
        });
        candidate.mod_grids.push(
            ModGridDefinition::try_from(ModGridCandidate {
                version: perty_project::mod_grid::ModGridVersion,
                id: other_graph,
                name: "other local scope".into(),
                description: String::new(),
                color: None,
                scope: ModGridScope::Global,
                assigned_tracks: Vec::new(),
                nodes: vec![ModGridNode {
                    id: other_node,
                    description: String::new(),
                    config: other_config,
                }],
                edges: Vec::new(),
            })
            .unwrap(),
        );
        candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
        (candidate, assets, script, matrix)
    }
    fn definitions(candidate: &ProjectCandidate) -> Vec<(NodeId, ScriptDefinition)> {
        let mut scripts = Vec::new();
        for node in &candidate.mod_grids[0].data().nodes {
            if let ModGridConfig::Module { definition, .. } = &node.config {
                match definition.as_ref() {
                    NodeDefinition::Script(script) => scripts.push((node.id, script.clone())),
                    NodeDefinition::ModMatrix(matrix) => {
                        for child in matrix
                            .slots()
                            .iter()
                            .filter_map(|slot| slot.script.as_ref())
                        {
                            scripts.push((child.id(), child.definition().clone()));
                        }
                    }
                    _ => {}
                }
            }
        }
        scripts
    }
    #[test]
    fn root_and_nested_references_validate_reload_and_copy_the_exact_owned_closure() {
        let (candidate, assets, _, _) = reference_fixture();
        let original = definitions(&candidate);
        assert_eq!(original.len(), 2);
        let mut registry = registry();
        let owner = open(&mut registry, 11, candidate, assets);
        let snapshot = owner.snapshot();
        for (_, script) in &original {
            script
                .bindings()
                .validate_targets(
                    snapshot.document(),
                    snapshot.document().data().mod_grids[0].data().id,
                )
                .unwrap();
        }
        let encoded = serde_json::to_string(snapshot.document()).unwrap();
        let decoded = ProjectDocument::decode_json(
            &encoded,
            snapshot.assets(),
            perty_project::json::CanonicalJsonLimits {
                bytes: perty_project::json::CanonicalJsonBytes::new(encoded.len()),
                depth: perty_project::json::CanonicalJsonDepth::MAX,
            },
        )
        .unwrap();
        assert_eq!(decoded.data(), snapshot.document().data());
        let copied = registry
            .copy_independent_with(
                snapshot.clone(),
                &[],
                limits(),
                |b| {
                    b.fill(52);
                    Ok(())
                },
                |b| {
                    b.fill(53);
                    Ok(())
                },
            )
            .unwrap();
        let target = copied.snapshot();
        let fresh = definitions(target.document().data());
        assert_eq!(fresh.len(), 2);
        for ((old_id, old), (new_id, new)) in original.iter().zip(&fresh) {
            assert_ne!(
                (snapshot.document().data().allocation.namespace(), old_id),
                (target.document().data().allocation.namespace(), new_id)
            );
            assert_ne!(
                (
                    snapshot.document().data().allocation.namespace(),
                    old.state()
                ),
                (target.document().data().allocation.namespace(), new.state())
            );
            assert_eq!(old.parameter_state(), new.parameter_state());
            assert_eq!(old.source(), new.source());
            new.bindings()
                .validate_targets(
                    target.document(),
                    target.document().data().mod_grids[0].data().id,
                )
                .unwrap();
            for reference in new.bindings().referenced_nodes() {
                target
                    .document()
                    .identity_table()
                    .unwrap()
                    .require(reference)
                    .unwrap();
            }
        }
        let matrix = target.document().data().mod_grids[0]
            .data()
            .nodes
            .iter()
            .find_map(|node| {
                if let ModGridConfig::Module { definition, .. } = &node.config
                    && let NodeDefinition::ModMatrix(matrix) = definition.as_ref()
                {
                    Some(matrix)
                } else {
                    None
                }
            })
            .unwrap();
        let Some(ModulationSource::Signal { node, .. }) = matrix.slots()[0].source.as_ref() else {
            panic!()
        };
        target
            .document()
            .identity_table()
            .unwrap()
            .require(*node)
            .unwrap();
        assert_eq!(
            matrix.slots()[0].destination.as_ref().unwrap().node,
            fresh[0].0
        );
    }
    #[test]
    fn local_root_and_nested_histories_survive_deletion_and_historical_restore_without_later_values()
     {
        let (candidate, assets, root, matrix) = reference_fixture();
        let mut registry = registry();
        let mut owner = open(&mut registry, 12, candidate, assets);
        let before = owner.snapshot();
        let mut value = serde_json::to_value(before.document().candidate()).unwrap();
        for node in value["mod_grids"][0]["nodes"].as_array_mut().unwrap() {
            if node["config"].get("module").is_none() {
                continue;
            }
            let definition = &mut node["config"]["module"]["definition"];
            let script = if node_kind(definition) == "script" {
                &mut definition["script"]
            } else if node_kind(definition) == "mod_matrix" {
                &mut definition["mod_matrix"]["slots"][0]["script"]["definition"]
            } else {
                continue;
            };
            script["parameter_state"]["history"]["next"] = json!("3");
            script["parameter_state"]["history"]["entries"]
                .as_array_mut()
                .unwrap()
                .push(json!({"name":"later","id":"2"}));
            script["parameter_state"]["values"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id":"2","value":0.75}));
        }
        let changed = serde_json::from_value(value).unwrap();
        let draft = owner
            .prepare(
                before.revision().expected(),
                changed,
                before.assets().clone(),
            )
            .unwrap();
        let _publication = owner.commit(draft).unwrap();
        let current = owner.snapshot();
        let mut deleted = current.document().candidate();
        change_grid(&mut deleted, |grid| {
            grid.nodes
                .retain(|node| node.id != root && node.id != matrix)
        });
        let draft = owner
            .prepare(
                current.revision().expected(),
                deleted,
                current.assets().clone(),
            )
            .unwrap();
        let _publication = owner.commit(draft).unwrap();
        let current = owner.snapshot();
        let draft = owner
            .prepare(
                current.revision().expected(),
                before.document().candidate(),
                before.assets().clone(),
            )
            .unwrap();
        let _publication = owner.commit(draft).unwrap();
        for (_, script) in definitions(owner.snapshot().document().data()) {
            assert_eq!(script.parameters().entries().len(), 3);
            assert!(
                script
                    .parameter_state()
                    .value(perty_project::scripts::ScriptParameterId::new(2))
                    .is_none()
            );
        }
        for (_, script) in definitions(before.document().data()) {
            assert_eq!(script.parameters().entries().len(), 2);
        }
    }
    fn node_kind(definition: &Value) -> &str {
        definition
            .as_object()
            .and_then(|d| d.keys().next())
            .map_or("", String::as_str)
    }
    #[test]
    fn cheap_cross_graph_missing_and_wrong_script_parameter_roles_refuse_including_unused_bindings()
    {
        let (candidate, assets, root, matrix) = reference_fixture();
        assert!(candidate.clone().validate(&assets).is_ok());
        let cheap = candidate.mod_grids[0]
            .data()
            .nodes
            .iter()
            .find(|node| matches!(node.config, ModGridConfig::Macro { .. }))
            .unwrap()
            .id;
        let outside = candidate.instruments[0].patch.graph.nodes[0].id;
        let other_grid = candidate.mod_grids[1].data().nodes[0].id;
        let child = definitions(&candidate)[1].0;
        for target in [
            cheap,
            outside,
            other_grid,
            child,
            NodeId::try_from(999_999).unwrap(),
        ] {
            let mut raw = serde_json::to_value(&candidate).unwrap();
            let node = raw["mod_grids"][0]["nodes"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|n| n["id"] == json!(root))
                .unwrap();
            node["config"]["module"]["definition"]["script"]["bindings"]["rows"][0]["target"] =
                json!({"signal":{"node":target,"port":"out"}});
            let bad: ProjectCandidate = serde_json::from_value(raw).unwrap();
            assert!(bad.validate(&assets).is_err());
            let mut raw = serde_json::to_value(&candidate).unwrap();
            let node = raw["mod_grids"][0]["nodes"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|n| n["id"] == json!(matrix))
                .unwrap();
            node["config"]["module"]["definition"]["mod_matrix"]["slots"][0]["source"]["signal"]
                ["node"] = json!(target);
            let bad: ProjectCandidate = serde_json::from_value(raw).unwrap();
            assert!(bad.validate(&assets).is_err());
        }
        for parameter in [
            json!({"script":"0"}),
            json!({"native":"first"}),
            json!({"script":"90"}),
        ] {
            let valid = parameter == json!({"script":"0"});
            for source in [false, true] {
                let mut raw = serde_json::to_value(&candidate).unwrap();
                let node = raw["mod_grids"][0]["nodes"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|node| node["id"] == json!(matrix))
                    .unwrap();
                let slot = &mut node["config"]["module"]["definition"]["mod_matrix"]["slots"][0];
                if source {
                    slot["source"] = json!({"parameter":{"address":{"node":root,"parameter":parameter},"layer":"base"}});
                } else {
                    slot["destination"]["parameter"] = parameter.clone();
                }
                let bad: ProjectCandidate = serde_json::from_value(raw).unwrap();
                let result = bad.validate(&assets);
                if valid {
                    assert!(result.is_ok());
                } else {
                    assert!(matches!(
                        result,
                        Err(DocumentError::ParameterReference { .. })
                    ));
                }
            }
        }
    }
    #[test]
    fn nested_child_and_state_identity_aliases_refuse_before_publication() {
        let (candidate, assets, root, matrix) = reference_fixture();
        let scripts = definitions(&candidate);
        for mode in 0..3 {
            let mut raw = serde_json::to_value(&candidate).unwrap();
            let parent = raw["mod_grids"][0]["nodes"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|node| node["id"] == json!(matrix))
                .unwrap();
            let child =
                &mut parent["config"]["module"]["definition"]["mod_matrix"]["slots"][0]["script"];
            match mode {
                0 => child["id"] = json!(root),
                1 => child["id"] = json!(matrix),
                _ => child["definition"]["state"] = json!(scripts[0].1.state()),
            }
            let bad: ProjectCandidate = serde_json::from_value(raw).unwrap();
            assert!(bad.validate(&assets).is_err(), "mode={mode}");
        }
    }
}
