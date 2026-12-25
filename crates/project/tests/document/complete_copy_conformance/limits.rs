//! Copy budgets, final sizes and shared payloads.
use super::*;

fn captured_bytes(plan: &CopyIdentityPlan) -> u64 {
    u64::try_from(
        serde_json::to_vec(plan.source().document()).unwrap().len()
            + serde_json::to_vec(plan.destination().document())
                .unwrap()
                .len(),
    )
    .unwrap()
}
fn referenced_bytes(plan: &CopyIdentityPlan, candidate: &ProjectDocument) -> u64 {
    let mut refs = std::collections::BTreeMap::new();
    for (id, encoding) in candidate.data().sampling.asset_references() {
        if let Some(previous) = refs.insert(id, encoding) {
            assert_eq!(previous, encoding);
        }
    }
    refs.into_iter()
        .map(|(id, encoding)| {
            let asset = match plan.source().assets().get(id, encoding) {
                Ok(asset) => asset,
                Err(perty_project::assets::AssetError::Missing(_)) => {
                    plan.destination().assets().get(id, encoding).unwrap()
                }
                Err(error) => panic!("unexpected validated asset error: {error}"),
            };
            u64::try_from(asset.bytes().len()).unwrap()
        })
        .sum()
}
#[test]
fn every_measured_limit_passes_exactly_and_refuses_one_over_without_publication() {
    let (mut candidate, assets) = fixture();
    candidate.instruments[0].performance.tuning = TuningSelection::ProjectDefault {};
    let mut registry = registry();
    let source_owner = open(&mut registry, 5, candidate, assets);
    let source = source_owner.snapshot();
    let (candidate, assets) = destination_fixture();
    let destination = open(&mut registry, 6, candidate, assets);
    let before = destination.snapshot();
    let plan = destination
        .plan_copy_identities(source.clone(), instance_roots(source.document().data()))
        .unwrap();
    let bindings = partial_bindings(&plan);
    let measured = destination
        .prepare_copy(&plan, &bindings, policies(), limits())
        .unwrap();
    let exact = CopyLimits {
        selected_entities: CopyEntityCount::new(plan.mappings().count()),
        binding_choices: CopyChoiceCount::new(3),
        captured_document_bytes: CopyByteCount::new(captured_bytes(&plan)),
        prepared_document_bytes: CopyByteCount::new(
            u64::try_from(serde_json::to_vec(measured.candidate()).unwrap().len()).unwrap(),
        ),
        referenced_asset_bytes: CopyByteCount::new(referenced_bytes(&plan, measured.candidate())),
    };
    drop(measured);
    let admitted = destination
        .prepare_copy(&plan, &bindings, policies(), exact)
        .unwrap();
    drop(admitted);
    unchanged(&destination, &before);
    for quantity in 0..5 {
        let mut limited = exact;
        match quantity {
            0 => {
                limited.selected_entities =
                    CopyEntityCount::new(exact.selected_entities.as_usize() - 1)
            }
            1 => limited.binding_choices = CopyChoiceCount::new(2),
            2 => {
                limited.captured_document_bytes =
                    CopyByteCount::new(exact.captured_document_bytes.as_u64() - 1)
            }
            3 => {
                limited.prepared_document_bytes =
                    CopyByteCount::new(exact.prepared_document_bytes.as_u64() - 1)
            }
            4 => {
                limited.referenced_asset_bytes =
                    CopyByteCount::new(exact.referenced_asset_bytes.as_u64() - 1)
            }
            _ => panic!(),
        };
        let CopyModelError::Admission(error) = destination
            .prepare_copy(&plan, &bindings, policies(), limited)
            .unwrap_err()
        else {
            panic!()
        };
        assert!(matches!(
            (quantity, error),
            (0, CopyAdmissionError::SelectedEntities { .. })
                | (1, CopyAdmissionError::BindingChoices { .. })
                | (2, CopyAdmissionError::CapturedDocumentBytes { .. })
                | (3, CopyAdmissionError::PreparedDocumentBytes { .. })
                | (4, CopyAdmissionError::ReferencedAssetBytes { .. })
        ));
        unchanged(&destination, &before);
    }
}
#[test]
fn huge_single_script_content_is_bounded_before_resolution_not_by_entity_count() {
    let (candidate, assets) = note_grid_fixture();
    let mut huge = candidate.clone();
    let script = huge.note_graphs[0]
        .nodes
        .iter_mut()
        .find_map(|node| match &mut node.config {
            perty_project::note_grid::NoteGridConfig::Script { source } => Some(source),
            _ => None,
        })
        .unwrap();
    *script = "x".repeat(100_000);
    let mut registry = registry();
    let small_owner = open(&mut registry, 10, candidate, assets.clone());
    let huge_owner = open(&mut registry, 11, huge, assets);
    let small = small_owner.snapshot();
    let huge = huge_owner.snapshot();
    let (candidate, assets) = destination_fixture();
    let destination = open(&mut registry, 12, candidate, assets);
    let before = destination.snapshot();
    let roots = |data: &ProjectCandidate| {
        let graph = data.note_graphs[0].id;
        std::iter::once(EntityIdentity::of(graph))
            .chain(
                data.editor
                    .layouts
                    .iter()
                    .filter(|l| l.scope.graph() == Some(graph))
                    .map(|l| EntityIdentity::of(l.id)),
            )
            .collect::<Vec<_>>()
    };
    let small_plan = destination
        .plan_copy_identities(small.clone(), roots(small.document().data()))
        .unwrap();
    let huge_plan = destination
        .plan_copy_identities(huge.clone(), roots(huge.document().data()))
        .unwrap();
    assert_eq!(small_plan.mappings().count(), huge_plan.mappings().count());
    let mut constrained = limits();
    constrained.selected_entities = CopyEntityCount::new(small_plan.mappings().count());
    constrained.captured_document_bytes = CopyByteCount::new(captured_bytes(&small_plan));
    drop(
        destination
            .prepare_copy(
                &small_plan,
                &small_plan.model_bindings().unwrap(),
                policies(),
                constrained,
            )
            .unwrap(),
    );
    assert!(matches!(
        destination.prepare_copy(
            &huge_plan,
            &huge_plan.model_bindings().unwrap(),
            policies(),
            constrained
        ),
        Err(CopyModelError::Admission(
            CopyAdmissionError::CapturedDocumentBytes { .. }
        ))
    ));
    let missing = destination
        .plan_copy_identities(huge.clone(), instance_roots(huge.document().data()))
        .unwrap();
    assert!(
        matches!(destination.prepare_copy(&missing,&missing.model_bindings().unwrap(),policies(),limits()),Err(CopyModelError::Reference(perty_project::authoring::copy::CopyReferenceError::MissingBinding(id)))if id==EntityIdentity::of(huge.document().data().default_tuning))
    );
    constrained.selected_entities = limits().selected_entities;
    assert!(matches!(
        destination.prepare_copy(
            &missing,
            &missing.model_bindings().unwrap(),
            policies(),
            constrained
        ),
        Err(CopyModelError::Admission(
            CopyAdmissionError::CapturedDocumentBytes { .. }
        ))
    ));
    unchanged(&destination, &before);
}
#[test]
fn decimal_width_growth_can_pass_captured_input_and_fail_final_document_budget() {
    let (candidate, assets) = all_fixture();
    let mut registry = registry();
    let source_owner = open(&mut registry, 13, candidate, assets);
    let source = source_owner.snapshot();
    let (mut candidate, assets) = destination_fixture();
    candidate.allocation=serde_json::from_value(json!({"namespace":candidate.allocation.namespace().to_string(),"high_water":"10000000000000000000"})).unwrap();
    let destination = open(&mut registry, 14, candidate, assets);
    let before = destination.snapshot();
    let plan = destination
        .plan_copy_identities(source.clone(), all_roots(source.document().data()))
        .unwrap();
    let bindings = plan.model_bindings().unwrap();
    let mut policy = policies();
    policy.master = MasterBusCopy::ReplaceSelectedSource;
    let prepared = destination
        .prepare_copy(&plan, &bindings, policy, limits())
        .unwrap();
    let input = captured_bytes(&plan);
    let output = u64::try_from(serde_json::to_vec(prepared.candidate()).unwrap().len()).unwrap();
    assert!(
        output > input,
        "decimal ID widening must exceed captured JSON volume in this fixture"
    );
    drop(prepared);
    let mut constrained = limits();
    constrained.captured_document_bytes = CopyByteCount::new(input);
    constrained.prepared_document_bytes = CopyByteCount::new(input);
    assert!(
        matches!(destination.prepare_copy(&plan,&bindings,policy,constrained),Err(CopyModelError::Admission(CopyAdmissionError::PreparedDocumentBytes{actual,..}))if actual.as_u64()==output)
    );
    unchanged(&destination, &before);
}
#[test]
fn final_asset_budget_deduplicates_shared_payloads_and_excludes_unselected_source_assets() {
    let (mut candidate, mut assets, samples, excluded) =
        copy_sampling_conformance::rich(b"original");
    let big = assets
        .insert(
            CanonicalAsset::from_bytes(
                perty_project::assets::AssetEncoding::SourceBytesV1,
                vec![42; 100_000].into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    let old = candidate
        .sampling
        .samples()
        .iter()
        .find(|s| s.id() == excluded)
        .unwrap();
    let replacement = SampleAsset::new(
        old.id(),
        old.name().into(),
        old.description().into(),
        old.pcm(),
        old.defaults(),
        SampleSource::new(SampleOrigin::Recorded {}, Some(big)),
    );
    let replacement_samples = candidate
        .sampling
        .samples()
        .iter()
        .map(|s| {
            if s.id() == excluded {
                replacement.clone()
            } else {
                s.clone()
            }
        })
        .collect();
    candidate.sampling =
        SamplingData::new(replacement_samples, candidate.sampling.maps().to_vec()).unwrap();
    let mut registry = registry();
    let source_owner = open(&mut registry, 15, candidate, assets);
    let source = source_owner.snapshot();
    let (candidate, assets) = destination_fixture();
    let mut destination = open(&mut registry, 16, candidate, assets);
    let before = destination.snapshot();
    let plan = destination
        .plan_copy_identities(source.clone(), samples.map(EntityIdentity::of))
        .unwrap();
    let bindings = plan.model_bindings().unwrap();
    let measured = destination
        .prepare_copy(&plan, &bindings, policies(), limits())
        .unwrap();
    let expected = referenced_bytes(&plan, measured.candidate());
    assert!(expected < 100_000);
    drop(measured);
    let mut cap = limits();
    cap.referenced_asset_bytes = CopyByteCount::new(expected - 1);
    assert!(
        matches!(destination.prepare_copy(&plan,&bindings,policies(),cap),Err(CopyModelError::Admission(CopyAdmissionError::ReferencedAssetBytes{actual,..}))if actual.as_u64()==expected)
    );
    unchanged(&destination, &before);
    cap.referenced_asset_bytes = CopyByteCount::new(expected);
    let prepared = destination
        .prepare_copy(&plan, &bindings, policies(), cap)
        .unwrap();
    let publication = destination.commit(prepared).unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    let current = publication.snapshot();
    assert_eq!(
        current
            .assets()
            .iter()
            .map(|a| u64::try_from(a.bytes().len()).unwrap())
            .sum::<u64>(),
        expected
    );
    assert_eq!(current.assets().iter().count(), 3);
    assert!(matches!(
        current
            .assets()
            .get(big, perty_project::assets::AssetEncoding::SourceBytesV1),
        Err(perty_project::assets::AssetError::Missing(_))
    ));
}
