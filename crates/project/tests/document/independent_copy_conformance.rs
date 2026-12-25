use super::*;
use complete_copy_conformance::{all_fixture, all_roots, limits};
use perty_project::authoring::{
    NamespaceGenerationError,
    copy::{
        CopyAdmissionError, CopyByteCount, CopyChoiceCount, CopyEntityCount, CopyModelError,
        IndependentCopyError,
    },
    revision::{
        DocumentRevisionOwner, InstanceMintError, OpenInstanceCount, OpenInstanceRegistry,
        ProjectSnapshot, RevisionError,
    },
};
use std::collections::BTreeMap;
fn registry() -> OpenInstanceRegistry {
    OpenInstanceRegistry::new(OpenInstanceCount::new(32))
}
fn open(
    registry: &mut OpenInstanceRegistry,
    candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> DocumentRevisionOwner {
    registry
        .open_with(candidate, assets, |b| {
            b.fill(1);
            Ok(())
        })
        .unwrap()
}
fn duplicate(
    registry: &mut OpenInstanceRegistry,
    source: ProjectSnapshot,
) -> DocumentRevisionOwner {
    registry
        .copy_independent_with(
            source,
            &[],
            limits(),
            |b| {
                b.fill(42);
                Ok(())
            },
            |b| {
                b.fill(2);
                Ok(())
            },
        )
        .unwrap()
}
// Independent serialized-field oracle: only named identity fields may change.
// Script parameter-local identities, seed strings and every other value stay exact.
fn compare_fields(
    source: &serde_json::Value,
    target: &serde_json::Value,
    path: &str,
    key: &str,
    map: &BTreeMap<String, String>,
) {
    use serde_json::Value;
    match (source, target) {
        (Value::Object(a), Value::Object(b)) => {
            assert_eq!(
                a.keys().collect::<Vec<_>>(),
                b.keys().collect::<Vec<_>>(),
                "{path}"
            );
            for (k, v) in a {
                compare_fields(v, &b[k], &format!("{path}.{k}"), k, map);
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{path}");
            for (i, (a, b)) in a.iter().zip(b).enumerate() {
                compare_fields(a, b, &format!("{path}[{i}]"), key, map);
            }
        }
        (Value::String(a), Value::String(b)) => {
            let identity_key = [
                "id",
                "channel",
                "patch",
                "note_graph",
                "from",
                "to",
                "node",
                "graph",
                "instrument",
                "instance",
                "tuning",
                "default_tuning",
                "map",
                "sample",
                "bus",
                "pattern",
                "track",
                "clip",
                "slot",
                "focused_instrument",
                "note",
                "note_order",
                "effect_order",
                "insert_order",
                "members",
                "state",
                "target",
            ]
            .contains(&key)
                && !path.contains("parameter_state")
                && map.contains_key(a);
            if identity_key {
                assert_eq!(map.get(a), Some(b), "{path}");
            } else {
                assert_eq!(a, b, "{path}");
            }
        }
        (Value::Number(a), Value::Number(b)) => {
            assert_eq!(a, b, "{path}");
            if a.is_f64() || b.is_f64() {
                assert_eq!(
                    a.as_f64().map(f64::to_bits),
                    b.as_f64().map(f64::to_bits),
                    "{path}"
                );
            }
        }
        _ => assert_eq!(source, target, "{path}"),
    }
}
#[test]
fn complete_copy_preserves_every_field_modulo_fresh_ids_and_exact_asset_leases() {
    for symbolic in [false, true] {
        let (mut candidate, assets) = all_fixture();
        if symbolic {
            candidate.instruments[0].performance.tuning = TuningSelection::ProjectDefault {};
        }
        if symbolic {
            candidate.seed = None;
        }
        candidate.instruments[0].performance.glide_override = None;
        let mut registry = registry();
        let owner = open(&mut registry, candidate, assets);
        let source = owner.snapshot();
        let source_census = source.document().identity_table().unwrap();
        let entities: Vec<_> = source_census
            .owned_closure(all_roots(source.document().data()))
            .unwrap()
            .entities()
            .collect();
        let expected_assets: Vec<_> = source
            .assets()
            .iter()
            .map(|a| (a.id(), a.encoding(), a.bytes().to_vec()))
            .collect();
        let before = source.revision();
        let copied = duplicate(&mut registry, source.clone());
        let snapshot = copied.snapshot();
        assert_eq!(snapshot.revision().ordinal().as_u64(), 0);
        assert_ne!(snapshot.revision().instance(), before.instance());
        assert_ne!(
            snapshot.document().data().allocation.namespace(),
            source.document().data().allocation.namespace()
        );
        assert_eq!(
            snapshot.document().data().allocation.high_water().as_u64(),
            u64::try_from(entities.len()).unwrap() + 4
        );
        let new_census = snapshot.document().identity_table().unwrap();
        let new_entities: Vec<_> = new_census
            .owned_closure(all_roots(snapshot.document().data()))
            .unwrap()
            .entities()
            .collect();
        assert_eq!(new_entities.len(), entities.len());
        let mut map = BTreeMap::new();
        for (i, (old, new)) in entities.iter().zip(&new_entities).enumerate() {
            assert_eq!(new.ordinal().as_u64(), u64::try_from(i).unwrap() + 5);
            assert_eq!(old.kind(), new.kind());
            map.insert(old.ordinal().to_string(), new.ordinal().to_string());
        }
        let mut old_json = serde_json::to_value(source.document()).unwrap();
        let mut new_json = serde_json::to_value(snapshot.document()).unwrap();
        old_json.as_object_mut().unwrap().remove("allocation");
        new_json.as_object_mut().unwrap().remove("allocation");
        compare_fields(&old_json, &new_json, "root", "", &map);
        assert!(owner.is_current(&source));
        assert_eq!(registry.registered_count().get(), 2);
        drop(source);
        drop(owner);
        for (id, encoding, bytes) in expected_assets {
            let lease = snapshot.assets().iter().find(|a| a.id() == id).unwrap();
            assert_eq!(lease.encoding(), encoding);
            assert_eq!(lease.bytes(), bytes);
        }
    }
}
#[test]
fn source_exhausted_cursor_does_not_exhaust_a_fresh_project() {
    let (mut candidate, assets) = all_fixture();
    candidate.allocation=serde_json::from_value(json!({"namespace":candidate.allocation.namespace().to_string(),"high_water":u64::MAX.to_string()})).unwrap();
    let mut registry = registry();
    let source = open(&mut registry, candidate, assets);
    let copied = duplicate(&mut registry, source.snapshot());
    assert!(
        copied
            .snapshot()
            .document()
            .data()
            .allocation
            .high_water()
            .as_u64()
            < 1000
    );
    assert_eq!(
        source
            .snapshot()
            .document()
            .data()
            .allocation
            .high_water()
            .as_u64(),
        u64::MAX
    );
}
#[test]
fn historical_snapshot_is_copied_even_after_source_metadata_changes() {
    let (candidate, assets) = all_fixture();
    let mut registry = registry();
    let mut owner = open(&mut registry, candidate, assets);
    let captured = owner.snapshot();
    let mut changed = captured.document().candidate();
    changed.metadata.name = "Later source".into();
    let draft = owner
        .prepare(
            captured.revision().expected(),
            changed,
            captured.assets().clone(),
        )
        .unwrap();
    assert_eq!(
        owner
            .commit(draft)
            .unwrap()
            .snapshot()
            .revision()
            .ordinal()
            .as_u64(),
        1
    );
    let copied = duplicate(&mut registry, captured.clone());
    assert_eq!(
        copied.snapshot().document().data().metadata,
        captured.document().data().metadata
    );
    assert_ne!(
        copied.snapshot().document().data().metadata,
        owner.snapshot().document().data().metadata
    );
}
#[test]
fn historical_script_parameter_history_does_not_inherit_later_owner_floors() {
    use perty_project::scripts::ScriptDefinition;
    let (candidate, assets, node) = saved_script_fixture();
    let mut registry = registry();
    let mut owner = open(&mut registry, candidate, assets);
    let captured = owner.snapshot();
    let definition = script_definition(captured.document().data(), node);
    let later = definition
        .parameters()
        .reserve([ParameterKey::try_from("later_only".to_owned()).unwrap()])
        .unwrap();
    assert_ne!(&later, definition.parameters());
    let mut changed = captured.document().candidate();
    replace_script(
        &mut changed,
        node,
        ScriptDefinition::new(
            definition.domain(),
            definition.source().clone(),
            definition.state(),
            perty_project::script_parameters::ScriptParameterState::new(later.clone(), Vec::new())
                .unwrap(),
            perty_project::script_bindings::ScriptBindingTable::empty(),
        ),
    );
    let draft = owner
        .prepare(
            captured.revision().expected(),
            changed,
            captured.assets().clone(),
        )
        .unwrap();
    assert_eq!(
        script_definition(
            owner.commit(draft).unwrap().snapshot().document().data(),
            node
        )
        .parameters(),
        &later
    );
    let copied = duplicate(&mut registry, captured.clone());
    let snapshot = copied.snapshot();
    let copied_node = snapshot.document().data().instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Script(_)))
        .unwrap();
    assert_eq!(
        script_definition(snapshot.document().data(), copied_node.id).parameters(),
        definition.parameters()
    );
    assert_ne!(
        script_definition(snapshot.document().data(), copied_node.id).parameters(),
        &later
    );
    assert_ne!(
        snapshot.document().data().allocation.namespace(),
        captured.document().data().allocation.namespace()
    );
}
#[test]
fn source_and_caller_exclusions_retry_and_collision_never_mints_an_instance() {
    let (candidate, assets) = all_fixture();
    let mut registry = registry();
    let owner = open(&mut registry, candidate, assets);
    let source = owner.snapshot();
    let excluded = ProjectNamespace::from_bytes([88; 16]);
    let mut draws = 0;
    let mut final_draws = 0;
    let copied = registry
        .copy_independent_with(
            source.clone(),
            &[excluded],
            limits(),
            |b| {
                draws += 1;
                b.copy_from_slice(&match draws {
                    1 => *source.document().data().allocation.namespace().as_bytes(),
                    2 => *excluded.as_bytes(),
                    _ => [42; 16],
                });
                Ok(())
            },
            |b| {
                final_draws += 1;
                b.fill(2);
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(draws, 3);
    assert_eq!(final_draws, 1);
    assert_eq!(
        copied
            .snapshot()
            .document()
            .data()
            .allocation
            .namespace()
            .as_bytes(),
        &[42; 16]
    );
    let mut draws = 0;
    let count = registry.registered_count();
    let result = registry.copy_independent_with(
        source.clone(),
        &[],
        limits(),
        |b| {
            draws += 1;
            b.copy_from_slice(source.document().data().allocation.namespace().as_bytes());
            Ok(())
        },
        |_| panic!("instance minted before namespace admission"),
    );
    assert!(matches!(
        result,
        Err(IndependentCopyError::Namespace(
            NamespaceGenerationError::CollisionLimit
        ))
    ));
    assert_eq!(draws, 8);
    assert_eq!(registry.registered_count(), count);
    assert!(owner.is_current(&source));
}
#[test]
fn namespace_entropy_and_final_instance_failures_leave_registry_and_source_unchanged() {
    let (candidate, assets) = all_fixture();
    let mut registry = registry();
    let owner = open(&mut registry, candidate, assets);
    let source = owner.snapshot();
    let error = getrandom::Error::UNSUPPORTED;
    assert!(matches!(
        registry.copy_independent_with(
            source.clone(),
            &[],
            limits(),
            |_| Err(error),
            |_| panic!("instance entropy requested")
        ),
        Err(IndependentCopyError::Namespace(
            NamespaceGenerationError::Entropy(_)
        ))
    ));
    assert!(matches!(
        registry.copy_independent_with(
            source.clone(),
            &[],
            limits(),
            |b| {
                b.fill(42);
                Ok(())
            },
            |_| Err(error)
        ),
        Err(IndependentCopyError::Open(RevisionError::Mint(
            InstanceMintError::Entropy(_)
        )))
    ));
    let mut draws = 0;
    assert!(matches!(
        registry.copy_independent_with(
            source.clone(),
            &[],
            limits(),
            |b| {
                b.fill(42);
                Ok(())
            },
            |b| {
                draws += 1;
                b.fill(1);
                Ok(())
            }
        ),
        Err(IndependentCopyError::Open(RevisionError::Mint(
            InstanceMintError::CollisionLimit
        )))
    ));
    assert_eq!(draws, 8);
    assert_eq!(registry.registered_count().get(), 1);
    assert!(owner.is_current(&source));
    let mut full = OpenInstanceRegistry::new(OpenInstanceCount::new(0));
    assert!(matches!(
        full.copy_independent_with(
            source.clone(),
            &[],
            limits(),
            |b| {
                b.fill(42);
                Ok(())
            },
            |_| panic!("full registry requests entropy")
        ),
        Err(IndependentCopyError::Open(RevisionError::Mint(
            InstanceMintError::Capacity
        )))
    ));
    assert_eq!(full.registered_count().get(), 0);
    assert!(owner.is_current(&source));
}
#[test]
fn each_resource_refusal_precedes_final_mint_and_zero_source_limit_precedes_namespace() {
    let (mut candidate, assets) = all_fixture();
    candidate.instruments[0].performance.tuning = TuningSelection::ProjectDefault {};
    let mut registry = registry();
    let owner = open(&mut registry, candidate, assets);
    let source = owner.snapshot();
    for kind in 0..5 {
        let mut limited = limits();
        match kind {
            0 => limited.selected_entities = CopyEntityCount::new(0),
            1 => limited.binding_choices = CopyChoiceCount::new(0),
            2 => limited.captured_document_bytes = CopyByteCount::new(0),
            3 => limited.prepared_document_bytes = CopyByteCount::new(0),
            _ => limited.referenced_asset_bytes = CopyByteCount::new(0),
        }
        let mut draws = 0;
        let result = registry.copy_independent_with(
            source.clone(),
            &[],
            limited,
            |b| {
                draws += 1;
                b.fill(42);
                Ok(())
            },
            |_| panic!("mint before quota"),
        );
        let Err(IndependentCopyError::Model(CopyModelError::Admission(error))) = result else {
            panic!("unexpected quota result: {result:?}")
        };
        assert!(matches!(
            (kind, error),
            (0, CopyAdmissionError::SelectedEntities { .. })
                | (1, CopyAdmissionError::BindingChoices { .. })
                | (2, CopyAdmissionError::CapturedDocumentBytes { .. })
                | (3, CopyAdmissionError::PreparedDocumentBytes { .. })
                | (4, CopyAdmissionError::ReferencedAssetBytes { .. })
        ));
        assert_eq!(draws, usize::from(kind != 2));
        assert_eq!(registry.registered_count().get(), 1);
        assert!(owner.is_current(&source));
    }
    let copied = duplicate(&mut registry, source.clone());
    assert_eq!(copied.snapshot().revision().ordinal().as_u64(), 0);
    assert!(owner.is_current(&source));
}
