use super::*;
use perty_project::authoring::revision::*;
fn registry() -> OpenInstanceRegistry {
    OpenInstanceRegistry::new(OpenInstanceCount::new(16))
}
fn open(registry: &mut OpenInstanceRegistry, byte: u8) -> DocumentRevisionOwner {
    let (candidate, assets) = fixture();
    registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(byte);
            Ok(())
        })
        .unwrap()
}
fn publish_name(owner: &mut DocumentRevisionOwner, name: &str) -> ProjectSnapshot {
    let captured = owner.snapshot();
    let mut candidate = captured.document().candidate();
    candidate.metadata.name = name.to_owned();
    let prepared = owner
        .prepare(
            captured.revision().expected(),
            candidate,
            captured.assets().clone(),
        )
        .unwrap();
    let result = owner.commit(prepared).unwrap();
    assert_eq!(result.effect(), SnapshotEffect::Published);
    result.snapshot().clone()
}
#[test]
fn same_namespace_opens_have_distinct_instances_and_parsed_tokens_are_only_preconditions() {
    let mut registry = registry();
    let first = open(&mut registry, 1);
    let second = open(&mut registry, 2);
    let a = first.snapshot();
    let b = second.snapshot();
    assert_eq!(a.document(), b.document());
    assert_ne!(a.revision().instance(), b.revision().instance());
    assert_eq!(a.revision().ordinal().as_u64(), 0);
    assert_eq!(b.revision().ordinal().as_u64(), 0);
    let external = a
        .revision()
        .to_string()
        .parse::<ExpectedRevision>()
        .unwrap();
    assert!(first.check_expected(external).is_ok());
    assert!(matches!(
        second.check_expected(external),
        Err(RevisionError::ForeignInstance { .. })
    ));
    let before = serde_json::to_vec(a.document()).unwrap();
    assert_eq!(serde_json::to_vec(b.document()).unwrap(), before);
    drop(first);
    drop(a);
    let (candidate, assets) = fixture();
    let mut attempts = 0;
    assert!(matches!(
        registry.open_with(candidate, assets, |bytes| {
            attempts += 1;
            bytes.fill(1);
            Ok(())
        }),
        Err(RevisionError::Mint(InstanceMintError::CollisionLimit))
    ));
    assert_eq!(attempts, 8);
    assert_eq!(registry.registered_count().get(), 2);
}
#[test]
fn competing_preparations_publish_once_and_content_aba_does_not_revalidate_old_work() {
    let mut registry = registry();
    let mut owner = open(&mut registry, 3);
    let original = owner.snapshot();
    let mut a = original.document().candidate();
    a.metadata.name = "A".into();
    let mut b = original.document().candidate();
    b.metadata.name = "B".into();
    let first = owner
        .prepare(original.revision().expected(), a, original.assets().clone())
        .unwrap();
    let second = owner
        .prepare(original.revision().expected(), b, original.assets().clone())
        .unwrap();
    assert_eq!(owner.snapshot().revision(), original.revision());
    let committed = owner.commit(first).unwrap().snapshot().clone();
    assert_eq!(committed.revision().ordinal().as_u64(), 1);
    assert!(matches!(
        owner.commit(second),
        Err(RevisionError::StaleRevision { .. })
    ));
    assert_eq!(owner.snapshot().revision(), committed.revision());
    let restore = owner
        .prepare(
            committed.revision().expected(),
            original.document().candidate(),
            original.assets().clone(),
        )
        .unwrap();
    let restored = owner.commit(restore).unwrap().snapshot().clone();
    assert_eq!(restored.document(), original.document());
    assert_eq!(restored.revision().ordinal().as_u64(), 2);
    assert!(matches!(
        owner.check_expected(original.revision().expected()),
        Err(RevisionError::StaleRevision { .. })
    ));
    assert!(!owner.is_current(&original));
    assert!(owner.is_current(&restored));
}
#[test]
fn normalized_noop_keeps_revision_and_ignores_unreferenced_incoming_payloads() {
    let mut registry = registry();
    let mut owner = open(&mut registry, 4);
    let original = owner.snapshot();
    let mut value = serde_json::to_value(original.document()).unwrap();
    value["allocation"]["high_water"] = "0".into();
    let candidate = serde_json::from_value::<ProjectCandidate>(value).unwrap();
    let mut assets = original.assets().clone();
    let unreferenced = assets
        .insert(
            CanonicalAsset::from_bytes(
                perty_project::assets::AssetEncoding::SourceBytesV1,
                b"not referenced".to_vec().into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    let prepared = owner
        .prepare(original.revision().expected(), candidate, assets)
        .unwrap();
    assert_eq!(prepared.candidate(), original.document());
    let result = owner.commit(prepared).unwrap();
    assert_eq!(result.effect(), SnapshotEffect::Unchanged);
    assert_eq!(result.snapshot().revision(), original.revision());
    assert!(
        result
            .snapshot()
            .assets()
            .get(
                unreferenced,
                perty_project::assets::AssetEncoding::SourceBytesV1
            )
            .is_err()
    );
    assert_eq!(
        result.snapshot().assets().iter().count(),
        original.assets().iter().count()
    );
}
#[test]
fn failed_validation_foreign_namespace_and_entropy_leave_the_owner_unchanged() {
    let mut registry = registry();
    let owner = open(&mut registry, 5);
    let original = owner.snapshot();
    let mut invalid = original.document().candidate();
    invalid.master.id = invalid.returns[0].id;
    assert!(matches!(
        owner.prepare(
            original.revision().expected(),
            invalid,
            original.assets().clone()
        ),
        Err(RevisionError::Document(_))
    ));
    assert!(
        owner
            .prepare(
                original.revision().expected(),
                original.document().candidate(),
                CanonicalAssets::default()
            )
            .is_err()
    );
    let mut foreign = original.document().candidate();
    foreign.allocation = AllocationState::new(ProjectNamespace::from_bytes([9; 16]));
    assert!(matches!(
        owner.prepare(
            original.revision().expected(),
            foreign,
            original.assets().clone()
        ),
        Err(RevisionError::ForeignNamespace)
    ));
    let (candidate, assets) = fixture();
    assert!(matches!(
        registry.open_with(candidate, assets, |_| Err(getrandom::Error::UNSUPPORTED)),
        Err(RevisionError::Mint(InstanceMintError::Entropy(_)))
    ));
    assert_eq!(registry.registered_count().get(), 1);
    assert_eq!(owner.snapshot().revision(), original.revision());
    let mut invalid = original.document().candidate();
    invalid.master.id = invalid.returns[0].id;
    let mut entropy_called = false;
    assert!(
        registry
            .open_with(invalid, original.assets().clone(), |_| {
                entropy_called = true;
                Ok(())
            })
            .is_err()
    );
    assert!(!entropy_called);
    assert_eq!(registry.registered_count().get(), 1);
}
#[test]
fn internal_owner_capability_rejects_foreign_drafts_even_across_application_scopes() {
    let mut a = registry();
    let mut b = registry();
    let mut first = open(&mut a, 6);
    let second = open(&mut b, 6);
    let original = first.snapshot();
    let foreign = second.snapshot();
    // Raw tokens are scoped to one registry, never globally unique promises.
    assert_eq!(original.revision(), foreign.revision());
    assert!(!first.is_current(&foreign));
    let mut candidate = foreign.document().candidate();
    candidate.metadata.name = "foreign".into();
    let prepared = second
        .prepare(
            foreign.revision().expected(),
            candidate,
            foreign.assets().clone(),
        )
        .unwrap();
    assert!(matches!(
        first.commit(prepared),
        Err(RevisionError::ForeignPreparation)
    ));
    assert!(first.is_current(&original));
}
#[test]
fn signed_zero_is_authored_change_and_retained_snapshot_fields_are_immutable() {
    let mut registry = registry();
    let mut owner = open(&mut registry, 7);
    let original = owner.snapshot();
    let mut plus = serde_json::to_value(original.document()).unwrap();
    plus["sampling"]["maps"][0]["zones"][0]["settings"]["gain"] = json!(0.0);
    let plus = serde_json::from_value::<ProjectCandidate>(plus).unwrap();
    let prepared = owner
        .prepare(
            original.revision().expected(),
            plus,
            original.assets().clone(),
        )
        .unwrap();
    let positive = owner.commit(prepared).unwrap().snapshot().clone();
    let mut minus = serde_json::to_value(positive.document()).unwrap();
    minus["sampling"]["maps"][0]["zones"][0]["settings"]["gain"] = json!(-0.0);
    let minus = serde_json::from_value::<ProjectCandidate>(minus).unwrap();
    let prepared = owner
        .prepare(
            positive.revision().expected(),
            minus,
            positive.assets().clone(),
        )
        .unwrap();
    let negative = owner.commit(prepared).unwrap();
    assert_eq!(negative.effect(), SnapshotEffect::Published);
    assert_eq!(
        negative.snapshot().revision().ordinal().as_u64(),
        positive.revision().ordinal().as_u64() + 1
    );
    let before = serde_json::to_vec(positive.document()).unwrap();
    let newer = publish_name(&mut owner, "later");
    assert_ne!(newer.revision(), positive.revision());
    assert_eq!(serde_json::to_vec(positive.document()).unwrap(), before);
    let gain = negative.snapshot().document().data().sampling.maps()[0].zones()[0]
        .settings()
        .gain();
    assert_eq!(gain.as_gain().as_f32().to_bits(), (-0.0_f32).to_bits());
}
#[test]
fn asset_closure_tracks_document_references_and_old_leases_survive_removal() {
    use perty_project::assets::AssetEncoding;
    let (mut candidate, mut assets) = fixture();
    let original_bytes = assets
        .insert(
            CanonicalAsset::from_bytes(
                AssetEncoding::SourceBytesV1,
                b"original source bytes".to_vec().into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    let unused = assets
        .insert(
            CanonicalAsset::from_bytes(
                AssetEncoding::SourceBytesV1,
                b"unreferenced".to_vec().into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    let mut value = serde_json::to_value(&candidate).unwrap();
    value["sampling"]["samples"][0]["source"]["original_bytes"] =
        serde_json::to_value(original_bytes).unwrap();
    candidate = serde_json::from_value(value).unwrap();
    let mut registry = registry();
    let mut owner = registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(8);
            Ok(())
        })
        .unwrap();
    let original = owner.snapshot();
    assert_eq!(original.assets().iter().count(), 2);
    assert!(
        original
            .assets()
            .get(unused, AssetEncoding::SourceBytesV1)
            .is_err()
    );
    let mut removed = original.document().candidate();
    let maps = removed
        .sampling
        .maps()
        .iter()
        .map(|map| {
            SampleMap::new(map.id(), map.name().to_owned(), map.selection(), vec![]).unwrap()
        })
        .collect();
    removed.sampling = SamplingData::new(vec![], maps).unwrap();
    let prepared = owner
        .prepare(
            original.revision().expected(),
            removed,
            CanonicalAssets::default(),
        )
        .unwrap();
    let empty = owner.commit(prepared).unwrap().snapshot().clone();
    assert_eq!(empty.assets().iter().count(), 0);
    assert_eq!(
        original
            .assets()
            .get(original_bytes, AssetEncoding::SourceBytesV1)
            .unwrap()
            .bytes(),
        b"original source bytes"
    );
    let restored = owner
        .prepare(
            empty.revision().expected(),
            original.document().candidate(),
            original.assets().clone(),
        )
        .unwrap();
    let restored = owner.commit(restored).unwrap().snapshot().clone();
    assert_eq!(restored.assets().iter().count(), 2);
    drop(owner);
    assert_eq!(
        original
            .assets()
            .get(original_bytes, AssetEncoding::SourceBytesV1)
            .unwrap()
            .bytes(),
        b"original source bytes"
    );
}
#[test]
fn absent_script_floors_survive_restore_and_conflicting_histories_refuse() {
    use perty_project::scripts::{ScriptDefinition, ScriptParameterHistory};
    let (candidate, assets, node) = saved_script_fixture();
    let mut registry = registry();
    let mut owner = registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(9);
            Ok(())
        })
        .unwrap();
    let original = owner.snapshot();
    let mut removed = original.document().candidate();
    removed.instruments[0]
        .patch
        .graph
        .nodes
        .retain(|n| n.id != node);
    let prepared = owner
        .prepare(
            original.revision().expected(),
            removed,
            original.assets().clone(),
        )
        .unwrap();
    let empty = owner.commit(prepared).unwrap().snapshot().clone();
    let definition = script_definition(original.document().data(), node);
    let conflict = ScriptParameterHistory::empty()
        .reserve([
            ParameterKey::try_from("b".to_owned()).unwrap(),
            ParameterKey::try_from("a".to_owned()).unwrap(),
        ])
        .unwrap();
    let mut bad = original.document().candidate();
    replace_script(
        &mut bad,
        node,
        ScriptDefinition::new(
            definition.domain(),
            definition.source().clone(),
            definition.state(),
            perty_project::script_parameters::ScriptParameterState::new(conflict, Vec::new())
                .unwrap(),
            perty_project::script_bindings::ScriptBindingTable::empty(),
        ),
    );
    assert!(matches!(
        owner.prepare(empty.revision().expected(), bad, original.assets().clone()),
        Err(RevisionError::Script(
            perty_project::script_parameters::ScriptParameterStateError::History(
                perty_project::scripts::ScriptDataError::HistoryConflict
            )
        ))
    ));
    assert_eq!(owner.snapshot().revision(), empty.revision());
    let mut historical = original.document().candidate();
    replace_script(
        &mut historical,
        node,
        ScriptDefinition::new(
            definition.domain(),
            definition.source().clone(),
            definition.state(),
            perty_project::script_parameters::ScriptParameterState::new(
                ScriptParameterHistory::empty(),
                Vec::new(),
            )
            .unwrap(),
            perty_project::script_bindings::ScriptBindingTable::empty(),
        ),
    );
    let restored = owner
        .prepare(
            empty.revision().expected(),
            historical,
            original.assets().clone(),
        )
        .unwrap();
    let restored = owner.commit(restored).unwrap();
    assert_eq!(
        script_definition(restored.snapshot().document().data(), node).parameters(),
        definition.parameters()
    );
}
#[test]
fn stale_noop_cannot_report_success_after_an_intervening_publication() {
    let mut registry = registry();
    let mut owner = open(&mut registry, 10);
    let original = owner.snapshot();
    let noop = owner
        .prepare(
            original.revision().expected(),
            original.document().candidate(),
            original.assets().clone(),
        )
        .unwrap();
    let changed = publish_name(&mut owner, "intervening");
    assert!(matches!(
        owner.commit(noop),
        Err(RevisionError::StaleRevision { .. })
    ));
    assert_eq!(owner.snapshot().revision(), changed.revision());
}
#[test]
fn published_state_replacement_retains_the_nodes_parameter_history() {
    use perty_project::scripts::{ScriptDefinition, ScriptParameterHistory};
    let (candidate, assets, node) = saved_script_fixture();
    let mut registry = registry();
    let mut owner = registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(11);
            Ok(())
        })
        .unwrap();
    let original = owner.snapshot();
    let mut candidate = original.document().candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let state = mint(&mut batch);
    let definition = script_definition(&candidate, node);
    let replacement = ScriptDefinition::new(
        definition.domain(),
        definition.source().clone(),
        state,
        perty_project::script_parameters::ScriptParameterState::new(
            ScriptParameterHistory::empty(),
            Vec::new(),
        )
        .unwrap(),
        perty_project::script_bindings::ScriptBindingTable::empty(),
    );
    replace_script(&mut candidate, node, replacement);
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let prepared = owner
        .prepare(
            original.revision().expected(),
            candidate,
            original.assets().clone(),
        )
        .unwrap();
    let result = owner.commit(prepared).unwrap();
    let updated = script_definition(result.snapshot().document().data(), node);
    assert_eq!(updated.state(), state);
    assert_eq!(
        updated.parameters(),
        script_definition(original.document().data(), node).parameters()
    );
    assert!(
        result.snapshot().document().data().allocation.high_water()
            > original.document().data().allocation.high_water()
    );
}
#[test]
fn captured_script_and_tempo_keep_their_own_revision_through_later_compilation() {
    let (mut candidate, assets, node) = saved_script_fixture();
    // Isolate baseline tempo from the general fixture's tick-zero override.
    candidate.transport.tempo_changes.clear();
    candidate.transport.default_tempo = TempoBpm::try_from(120.0).unwrap();
    let mut registry = registry();
    let mut owner = registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(12);
            Ok(())
        })
        .unwrap();
    let old = owner.snapshot();
    let (_, before) =
        compile_saved_script_probe(old.document(), node, perty_engine::ir::NodeId::new(10))
            .unwrap();
    let old_source = before.source().to_owned();
    let old_clock = old
        .document()
        .prepare_project_note_clock(NoteClockSegmentCount::new(32))
        .unwrap();
    let mut candidate = old.document().candidate();
    let definition = script_definition(&candidate, node);
    let edited = definition
        .stage_source(
            "param a = 0.2\nparam b = 0.3\nout = a * b"
                .to_owned()
                .into(),
            [],
        )
        .unwrap();
    replace_script(&mut candidate, node, edited);
    candidate.transport.default_tempo = TempoBpm::try_from(180.0).unwrap();
    let prepared = owner
        .prepare(old.revision().expected(), candidate, old.assets().clone())
        .unwrap();
    let new = owner.commit(prepared).unwrap().snapshot().clone();
    let (_, after) =
        compile_saved_script_probe(new.document(), node, perty_engine::ir::NodeId::new(10))
            .unwrap();
    let (_, old_again) =
        compile_saved_script_probe(old.document(), node, perty_engine::ir::NodeId::new(10))
            .unwrap();
    assert_eq!(old_again.source(), old_source);
    assert_ne!(after.source(), old_source);
    assert_eq!(before.canonical_identity(), after.canonical_identity());
    let new_clock = new
        .document()
        .prepare_project_note_clock(NoteClockSegmentCount::new(32))
        .unwrap();
    let point = ProjectClockPoint::at_tick(SignedSongTick::new(960)).unwrap();
    let old_clock_again = old
        .document()
        .prepare_project_note_clock(NoteClockSegmentCount::new(32))
        .unwrap();
    assert_eq!(
        old_clock_again.seconds_at(point).unwrap(),
        old_clock.seconds_at(point).unwrap()
    );
    assert_ne!(
        old_clock_again.seconds_at(point).unwrap(),
        new_clock.seconds_at(point).unwrap()
    );
    assert!(!owner.is_current(&old));
    assert!(owner.is_current(&new));
    assert!(matches!(
        owner.check_expected(old.revision().expected()),
        Err(RevisionError::StaleRevision { .. })
    ));
}
#[test]
fn all_current_dsp_graph_locations_share_floor_retention_and_canonicalization() {
    use perty_project::scripts::{ScriptDefinition, ScriptParameterHistory};
    let mut registry = registry();
    for slot in 0..4 {
        let (mut candidate, assets, node) = saved_script_fixture();
        let index = candidate.instruments[0]
            .patch
            .graph
            .nodes
            .iter()
            .position(|n| n.id == node)
            .unwrap();
        let script = candidate.instruments[0].patch.graph.nodes.remove(index);
        match slot {
            0 => candidate.instruments[0].patch.graph.nodes.push(script),
            1 => candidate.instruments[0]
                .channel
                .inserts
                .effects
                .push(Effect {
                    node: script,
                    bypassed: false,
                }),
            2 => candidate.master.effects.effects.push(Effect {
                node: script,
                bypassed: false,
            }),
            3 => candidate.returns[0].effects.effects.push(Effect {
                node: script,
                bypassed: false,
            }),
            _ => unreachable!(),
        }
        let mut owner = registry
            .open_with(candidate, assets, |bytes| {
                bytes.fill(u8::try_from(slot + 20).unwrap());
                Ok(())
            })
            .unwrap();
        let original = owner.snapshot();
        let mut candidate = original.document().candidate();
        let scripted = match slot {
            0 => {
                candidate.instruments[0].patch.graph.nodes.reverse();
                candidate.instruments[0]
                    .patch
                    .graph
                    .nodes
                    .iter_mut()
                    .find(|n| n.id == node)
                    .unwrap()
            }
            1 => {
                &mut candidate.instruments[0]
                    .channel
                    .inserts
                    .effects
                    .iter_mut()
                    .find(|e| e.node.id == node)
                    .unwrap()
                    .node
            }
            2 => {
                &mut candidate
                    .master
                    .effects
                    .effects
                    .iter_mut()
                    .find(|e| e.node.id == node)
                    .unwrap()
                    .node
            }
            3 => {
                &mut candidate.returns[0]
                    .effects
                    .effects
                    .iter_mut()
                    .find(|e| e.node.id == node)
                    .unwrap()
                    .node
            }
            _ => unreachable!(),
        };
        let NodeDefinition::Script(definition) = &scripted.definition else {
            panic!("Script fixture")
        };
        scripted.definition = NodeDefinition::Script(ScriptDefinition::new(
            definition.domain(),
            definition.source().clone(),
            definition.state(),
            perty_project::script_parameters::ScriptParameterState::new(
                ScriptParameterHistory::empty(),
                Vec::new(),
            )
            .unwrap(),
            perty_project::script_bindings::ScriptBindingTable::empty(),
        ));
        let prepared = owner
            .prepare(
                original.revision().expected(),
                candidate,
                original.assets().clone(),
            )
            .unwrap();
        let result = owner.commit(prepared).unwrap();
        assert_eq!(
            result.effect(),
            SnapshotEffect::Unchanged,
            "graph location {slot}"
        );
        assert_eq!(result.snapshot().revision(), original.revision());
    }
}
#[test]
fn revision_errors_keep_untrusted_claims_separate_from_authoritative_revisions() {
    let mut registry = registry();
    let mut owner = open(&mut registry, 40);
    let current = publish_name(&mut owner, "current");
    let foreign = "ffffffffffffffffffffffffffffffff:37"
        .parse::<ExpectedRevision>()
        .unwrap();
    let stale = format!("{}:37", current.revision().instance())
        .parse::<ExpectedRevision>()
        .unwrap();
    for (claim, foreign_instance) in [(foreign, true), (stale, false)] {
        let error = owner.check_expected(claim).unwrap_err();
        let (expected, actual) = match error {
            RevisionError::ForeignInstance { expected, actual } if foreign_instance => {
                (expected, actual)
            }
            RevisionError::StaleRevision { expected, actual } if !foreign_instance => {
                (expected, actual)
            }
            other => panic!("unexpected precondition error: {other}"),
        };
        // This annotation fails to compile if errors expose ProjectRevision.
        let expected: ExpectedRevision = expected;
        assert_eq!(expected, claim);
        assert_eq!(actual, current.revision());
    }
    assert!(owner.is_current(&current));
}
