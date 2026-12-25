use super::*;
use perty_project::authoring::{
    copy::{
        CopyIdentityError, CopyIdentityPlan, CopyModelBindings, CopyModelError, CopyReferenceError,
        DefaultTuningCopy,
    },
    revision::{DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry, SnapshotEffect},
};
fn registry() -> OpenInstanceRegistry {
    OpenInstanceRegistry::new(OpenInstanceCount::new(16))
}
fn open(
    registry: &mut OpenInstanceRegistry,
    token: u8,
    candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> DocumentRevisionOwner {
    registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(token);
            Ok(())
        })
        .unwrap()
}
fn mapped<I: PersistentId>(plan: &CopyIdentityPlan, id: I) -> I {
    plan.remap_owned(&plan.qualify_owned(id).unwrap()).unwrap()
}
fn authored(
    default: bool,
    provenance: Option<TuningProvenance>,
) -> (ProjectCandidate, CanonicalAssets) {
    let (mut candidate, assets) = fixture();
    let tuning = candidate.tunings[0].id();
    let mapping = candidate.tunings[0].mapping().id();
    let cents = |value| ScaleInterval::Cents {
        value: ScaleCents::try_from(Cents::new(value).unwrap()).unwrap(),
    };
    let scale = ScaleDefinition::new(
        ScaleInterval::Ratio {
            numerator: 6.try_into().unwrap(),
            denominator: 3.try_into().unwrap(),
        },
        vec![
            cents(-0.0),
            ScaleInterval::Ratio {
                numerator: 16.try_into().unwrap(),
                denominator: 15.try_into().unwrap(),
            },
            cents(350.25),
            cents(550.5),
            ScaleInterval::Ratio {
                numerator: 3.try_into().unwrap(),
                denominator: 2.try_into().unwrap(),
            },
            cents(900.0),
            cents(1050.0),
        ],
    )
    .unwrap();
    let mapping = KeyboardMapping::new(
        mapping,
        std::array::from_fn(|key| {
            ScaleDegree::new(i32::try_from(key).unwrap() - 60 + if key % 13 == 0 { 2 } else { 0 })
        }),
    );
    candidate.tunings[0] = TuningDefinition::new(
        tuning,
        "Authored irregular scale".into(),
        scale,
        mapping,
        MidiNote::C4,
        ReferenceFrequency::try_from(Hertz::new(442.125).unwrap()).unwrap(),
        provenance,
    )
    .unwrap();
    candidate.instruments[0].performance.tuning = if default {
        TuningSelection::ProjectDefault {}
    } else {
        TuningSelection::Definition { tuning }
    };
    let ScaleInterval::Cents { value } = candidate.tunings[0].scale().degrees()[0] else {
        panic!("the signed-zero fixture must use authored cents");
    };
    assert_eq!(value.as_cents().as_f32().to_bits(), (-0.0_f32).to_bits());
    (candidate, assets)
}
fn selected(source: &ProjectCandidate, tuning: bool) -> Vec<EntityIdentity> {
    std::iter::once(EntityIdentity::of(source.instruments[0].id))
        .chain(
            source
                .editor
                .layouts
                .iter()
                .map(|layout| EntityIdentity::of(layout.id)),
        )
        .chain(tuning.then(|| EntityIdentity::of(source.default_tuning)))
        .collect()
}
fn external(
    bindings: &mut CopyModelBindings<'_>,
    source: &ProjectCandidate,
    destination: &ProjectCandidate,
) {
    bindings
        .bind(
            source.sampling.maps()[0].id(),
            destination.sampling.maps()[0].id(),
        )
        .unwrap();
    bindings.omit_sidechain(source.instruments[0].id).unwrap();
}
fn exact_interval(old: ScaleInterval, new: ScaleInterval) {
    match (old, new) {
        (ScaleInterval::Cents { value: a }, ScaleInterval::Cents { value: b }) => assert_eq!(
            a.as_cents().as_f32().to_bits(),
            b.as_cents().as_f32().to_bits()
        ),
        (
            ScaleInterval::Ratio {
                numerator: a,
                denominator: b,
            },
            ScaleInterval::Ratio {
                numerator: c,
                denominator: d,
            },
        ) => {
            assert_eq!(a, c);
            assert_eq!(b, d);
        }
        _ => panic!("authored interval representation changed"),
    }
}
fn preserved(old: &TuningDefinition, new: &TuningDefinition, plan: &CopyIdentityPlan) {
    let ScaleInterval::Cents { value } = old.scale().degrees()[0] else {
        panic!("the captured source must retain authored signed-zero cents");
    };
    assert_eq!(value.as_cents().as_f32().to_bits(), (-0.0_f32).to_bits());
    assert_eq!(new.id(), mapped(plan, old.id()));
    assert_ne!(new.id(), old.id());
    assert_eq!(new.mapping().id(), mapped(plan, old.mapping().id()));
    assert_ne!(new.mapping().id(), old.mapping().id());
    assert_eq!(new.name(), old.name());
    assert_eq!(new.reference_key(), old.reference_key());
    assert_eq!(
        new.reference_frequency().as_hertz().as_f32().to_bits(),
        old.reference_frequency().as_hertz().as_f32().to_bits()
    );
    assert_eq!(new.provenance(), old.provenance());
    exact_interval(old.scale().period(), new.scale().period());
    assert_eq!(old.scale().degrees().len(), new.scale().degrees().len());
    for (a, b) in old.scale().degrees().iter().zip(new.scale().degrees()) {
        exact_interval(*a, *b);
    }
    let old_table = old.derive_frequencies().unwrap();
    let new_table = new.derive_frequencies().unwrap();
    for key in 0..=127_u8 {
        let key = MidiNote::new(key).unwrap();
        assert_eq!(new.mapping().degree_at(key), old.mapping().degree_at(key));
        assert_eq!(
            new_table.frequency_at(key).as_f32().to_bits(),
            old_table.frequency_at(key).as_f32().to_bits()
        );
    }
    assert!(
        serde_json::to_value(new)
            .unwrap()
            .get("frequencies")
            .is_none()
    );
}

#[test]
fn copied_authored_tuning_and_instrument_publish_for_definition_and_explicit_copied_default() {
    for default in [false, true] {
        for provenance in [
            None,
            Some(TuningProvenance::new(Some(String::new()), None).unwrap()),
            Some(TuningProvenance::new(None, Some(String::new())).unwrap()),
            Some(
                TuningProvenance::new(
                    Some("! scala source\nexact text".into()),
                    Some("kbm original\n".into()),
                )
                .unwrap(),
            ),
        ] {
            let (candidate, assets) = authored(default, provenance);
            let mut sources = registry();
            let source_owner = open(&mut sources, 1, candidate, assets);
            let source = source_owner.snapshot();
            let data = source.document().data();
            let (candidate, assets) = fixture();
            let mut destinations = registry();
            let mut destination = open(&mut destinations, 2, candidate, assets);
            let before = destination.snapshot();
            let plan = destination
                .plan_copy_identities(source.clone(), selected(data, true))
                .unwrap();
            let mut bindings = plan.model_bindings().unwrap();
            external(&mut bindings, data, before.document().data());
            let id = data.instruments[0].id;
            if default {
                assert!(matches!(
                    plan.copy_instrument(id, &bindings),
                    Err(CopyModelError::MissingDefaultTuning(_))
                ));
                bindings.bind_default_to_copied_tuning(id).unwrap();
            }
            let copied = plan.copy_tunings(&bindings).unwrap();
            let target = mapped(&plan, data.default_tuning);
            let definition = copied
                .definitions()
                .iter()
                .find(|tuning| tuning.id() == target)
                .unwrap();
            preserved(&data.tunings[0], definition, &plan);
            let instrument = plan.copy_instrument(id, &bindings).unwrap();
            assert_eq!(
                instrument.instrument().performance.tuning,
                TuningSelection::Definition { tuning: target }
            );
            let new_id = instrument.instrument().id;
            let (instance, layouts) = instrument.into_parts();
            let mut candidate = before.document().candidate();
            candidate.allocation = plan.candidate_allocation().clone();
            candidate.tunings = copied.into_definitions();
            candidate.instruments.push(instance);
            candidate.editor.layouts.extend(layouts);
            plan.check_destination(&destination).unwrap();
            let prepared = destination
                .prepare(
                    before.revision().expected(),
                    candidate,
                    before.assets().clone(),
                )
                .unwrap();
            let publication = destination.commit(prepared).unwrap();
            assert_eq!(publication.effect(), SnapshotEffect::Published);
            let current = publication.snapshot().document();
            assert_eq!(
                current.data().default_tuning,
                before.document().data().default_tuning
            );
            assert_eq!(current.data().tunings.len(), 2);
            assert!(
                current
                    .data()
                    .tunings
                    .windows(2)
                    .all(|pair| pair[0].id() < pair[1].id())
            );
            let copied = current
                .data()
                .tunings
                .iter()
                .find(|tuning| tuning.id() == target)
                .unwrap();
            preserved(&data.tunings[0], copied, &plan);
            current
                .identity_table()
                .unwrap()
                .require_owner(
                    copied.mapping().id(),
                    EntityOwner::Entity(EntityIdentity::of(target)),
                )
                .unwrap();
            assert_eq!(
                current
                    .data()
                    .instruments
                    .iter()
                    .find(|instance| instance.id == new_id)
                    .unwrap()
                    .performance
                    .tuning,
                TuningSelection::Definition { tuning: target }
            );
        }
    }
}

#[test]
fn foreign_namespace_import_publishes_two_instruments_with_independent_default_policies() {
    for destination_definition in [false, true] {
        let (candidate, assets) = authored(true, None);
        let mut sources = registry();
        let mut source_owner = open(&mut sources, 12, candidate, assets);
        let original = source_owner.snapshot();
        let first = original.document().data().instruments[0].id;
        let duplication = source_owner
            .plan_instrument_copy(original.clone(), first)
            .unwrap();
        let copy = duplication
            .copy_instrument(first, &duplication.model_bindings().unwrap())
            .unwrap();
        let second = copy.instrument().id;
        let (instance, layouts) = copy.into_parts();
        let mut candidate = original.document().candidate();
        candidate.allocation = duplication.candidate_allocation().clone();
        candidate.instruments.push(instance);
        candidate.editor.layouts.extend(layouts);
        duplication.check_destination(&source_owner).unwrap();
        let prepared = source_owner
            .prepare(
                original.revision().expected(),
                candidate,
                original.assets().clone(),
            )
            .unwrap();
        let publication = source_owner.commit(prepared).unwrap();
        assert_eq!(publication.effect(), SnapshotEffect::Published);
        let source = publication.snapshot();
        let data = source.document().data();
        let (mut candidate, assets) = fixture();
        candidate.allocation = serde_json::from_value(json!({
            "namespace": ProjectNamespace::from_bytes([9; 16]).to_string(),
            "high_water": candidate.allocation.high_water().to_string()
        }))
        .unwrap();
        let mut destinations = registry();
        let mut destination = open(&mut destinations, 13, candidate, assets);
        let before = destination.snapshot();
        assert_ne!(
            data.allocation.namespace(),
            before.document().data().allocation.namespace()
        );
        let roots = selected(data, true)
            .into_iter()
            .chain([EntityIdentity::of(second)]);
        let plan = destination
            .plan_copy_identities(source.clone(), roots)
            .unwrap();
        let mut bindings = plan.model_bindings().unwrap();
        external(&mut bindings, data, before.document().data());
        bindings.omit_sidechain(second).unwrap();
        let target = before.document().data().default_tuning;
        let policy = if destination_definition {
            DefaultTuningCopy::Definition(target)
        } else {
            DefaultTuningCopy::FollowDestinationDefault
        };
        if destination_definition {
            bindings.bind_default_tuning(second, policy).unwrap();
            bindings.bind_default_to_copied_tuning(first).unwrap();
        } else {
            bindings.bind_default_to_copied_tuning(first).unwrap();
            bindings.bind_default_tuning(second, policy).unwrap();
        }
        let tunings = plan.copy_tunings(&bindings).unwrap();
        let copied_tuning = mapped(&plan, data.default_tuning);
        let expected = [
            TuningSelection::Definition {
                tuning: copied_tuning,
            },
            if destination_definition {
                TuningSelection::Definition { tuning: target }
            } else {
                TuningSelection::ProjectDefault {}
            },
        ];
        let mut candidate = before.document().candidate();
        candidate.allocation = plan.candidate_allocation().clone();
        candidate.tunings = tunings.into_definitions();
        for (id, expected) in [first, second].into_iter().zip(expected) {
            let copy = plan.copy_instrument(id, &bindings).unwrap();
            assert_eq!(copy.instrument().performance.tuning, expected);
            let (instance, layouts) = copy.into_parts();
            candidate.instruments.push(instance);
            candidate.editor.layouts.extend(layouts);
        }
        plan.check_destination(&destination).unwrap();
        let prepared = destination
            .prepare(
                before.revision().expected(),
                candidate,
                before.assets().clone(),
            )
            .unwrap();
        let publication = destination.commit(prepared).unwrap();
        assert_eq!(publication.effect(), SnapshotEffect::Published);
        let published = publication.snapshot().document();
        assert_eq!(published.data().default_tuning, target);
        assert_eq!(published.data().instruments.len(), 3);
        assert_eq!(published.data().tunings.len(), 2);
        for (id, expected) in [first, second].into_iter().zip(expected) {
            let instance = published
                .data()
                .instruments
                .iter()
                .find(|instance| instance.id == mapped(&plan, id))
                .unwrap();
            assert_eq!(instance.performance.tuning, expected);
        }
        let tuning = published
            .data()
            .tunings
            .iter()
            .find(|tuning| tuning.id() == copied_tuning)
            .unwrap();
        preserved(&data.tunings[0], tuning, &plan);
        published
            .identity_table()
            .unwrap()
            .require_owner(
                tuning.mapping().id(),
                EntityOwner::Entity(EntityIdentity::of(copied_tuning)),
            )
            .unwrap();
    }
}

#[test]
fn in_document_tuning_copy_remaps_explicit_selection_and_preserves_symbolic_default() {
    for default in [false, true] {
        let (candidate, assets) = authored(default, None);
        let mut registry = registry();
        let mut owner = open(&mut registry, 4, candidate, assets);
        let source = owner.snapshot();
        let data = source.document().data();
        let id = data.instruments[0].id;
        let plan = owner
            .plan_copy_identities(source.clone(), selected(data, true))
            .unwrap();
        let mut bindings = plan.model_bindings().unwrap();
        assert!(matches!(
            bindings.bind_default_to_copied_tuning(id),
            Err(CopyModelError::InDocumentPolicy(_))
        ));
        let tunings = plan.copy_tunings(&bindings).unwrap();
        let copy = plan.copy_instrument(id, &bindings).unwrap();
        let expected = if default {
            TuningSelection::ProjectDefault {}
        } else {
            TuningSelection::Definition {
                tuning: mapped(&plan, data.default_tuning),
            }
        };
        assert_eq!(copy.instrument().performance.tuning, expected);
        let new_id = copy.instrument().id;
        let (instance, layouts) = copy.into_parts();
        let mut candidate = source.document().candidate();
        candidate.allocation = plan.candidate_allocation().clone();
        candidate.tunings = tunings.into_definitions();
        candidate.instruments.push(instance);
        candidate.editor.layouts.extend(layouts);
        plan.check_destination(&owner).unwrap();
        let prepared = owner
            .prepare(
                source.revision().expected(),
                candidate,
                source.assets().clone(),
            )
            .unwrap();
        let publication = owner.commit(prepared).unwrap();
        assert_eq!(publication.effect(), SnapshotEffect::Published);
        assert_eq!(
            publication.snapshot().document().data().default_tuning,
            data.default_tuning
        );
        assert_eq!(
            publication
                .snapshot()
                .document()
                .data()
                .instruments
                .iter()
                .find(|instance| instance.id == new_id)
                .unwrap()
                .performance
                .tuning,
            expected
        );
        assert_eq!(
            serde_json::to_string(&publication.snapshot().document().data().tunings[0]).unwrap(),
            serde_json::to_string(&data.tunings[0]).unwrap()
        );
    }
}

#[test]
fn copied_default_and_destination_policies_reject_duplicates_in_both_orders() {
    let (candidate, assets) = authored(true, None);
    let mut sources = registry();
    let source_owner = open(&mut sources, 6, candidate, assets);
    let source = source_owner.snapshot();
    let data = source.document().data();
    let id = data.instruments[0].id;
    let (candidate, assets) = fixture();
    let mut destinations = registry();
    let destination = open(&mut destinations, 7, candidate, assets);
    let before = destination.snapshot();
    let plan = destination
        .plan_copy_identities(source.clone(), selected(data, true))
        .unwrap();
    let mut destination_first = plan.model_bindings().unwrap();
    external(&mut destination_first, data, before.document().data());
    destination_first
        .bind_default_tuning(id, DefaultTuningCopy::FollowDestinationDefault)
        .unwrap();
    assert!(matches!(
        destination_first.bind_default_to_copied_tuning(id),
        Err(CopyModelError::DuplicateDefaultTuning(_))
    ));
    assert_eq!(
        plan.copy_instrument(id, &destination_first)
            .unwrap()
            .instrument()
            .performance
            .tuning,
        TuningSelection::ProjectDefault {}
    );
    let mut copied_first = plan.model_bindings().unwrap();
    external(&mut copied_first, data, before.document().data());
    copied_first.bind_default_to_copied_tuning(id).unwrap();
    assert!(matches!(
        copied_first.bind_default_tuning(
            id,
            DefaultTuningCopy::Definition(before.document().data().default_tuning)
        ),
        Err(CopyModelError::DuplicateDefaultTuning(_))
    ));
    assert_eq!(
        plan.copy_instrument(id, &copied_first)
            .unwrap()
            .instrument()
            .performance
            .tuning,
        TuningSelection::Definition {
            tuning: mapped(&plan, data.default_tuning)
        }
    );
    let unselected = destination
        .plan_copy_identities(source.clone(), selected(data, false))
        .unwrap();
    let mut bindings = unselected.model_bindings().unwrap();
    external(&mut bindings, data, before.document().data());
    bindings
        .bind_default_tuning(id, DefaultTuningCopy::FollowDestinationDefault)
        .unwrap();
    assert!(
        matches!(bindings.bind_default_to_copied_tuning(id),Err(CopyModelError::Plan(CopyIdentityError::External(found))) if found==EntityIdentity::of(data.default_tuning))
    );
    assert_eq!(
        unselected
            .copy_instrument(id, &bindings)
            .unwrap()
            .instrument()
            .performance
            .tuning,
        TuningSelection::ProjectDefault {}
    );
    let (candidate, assets) = authored(false, None);
    let definition_owner = open(&mut sources, 8, candidate, assets);
    let definition = definition_owner.snapshot();
    let plan = destination
        .plan_copy_identities(
            definition.clone(),
            selected(definition.document().data(), true),
        )
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    external(
        &mut bindings,
        definition.document().data(),
        before.document().data(),
    );
    assert!(matches!(
        bindings.bind_default_to_copied_tuning(id),
        Err(CopyModelError::NotProjectDefault(_))
    ));
    assert_eq!(
        plan.copy_instrument(id, &bindings)
            .unwrap()
            .instrument()
            .performance
            .tuning,
        TuningSelection::Definition {
            tuning: mapped(&plan, definition.document().data().default_tuning)
        }
    );
    assert!(destination.is_current(&before));
}

#[test]
fn mapping_only_selection_refuses_and_empty_and_foreign_contexts_are_explicit() {
    let (candidate, assets) = authored(true, None);
    let mut sources = registry();
    let source_owner = open(&mut sources, 10, candidate, assets);
    let source = source_owner.snapshot();
    let mapping = source.document().data().tunings[0].mapping().id();
    let (candidate, assets) = fixture();
    let mut destinations = registry();
    let destination = open(&mut destinations, 11, candidate, assets);
    let before = destination.snapshot();
    let partial = destination
        .plan_copy_identities(source.clone(), [EntityIdentity::of(mapping)])
        .unwrap();
    assert!(
        matches!(partial.copy_tunings(&partial.model_bindings().unwrap()),Err(CopyModelError::TuningCoverage(found)) if found==EntityIdentity::of(mapped(&partial,mapping)))
    );
    let empty = destination
        .plan_copy_identities(source.clone(), [])
        .unwrap();
    assert_eq!(
        empty
            .copy_tunings(&empty.model_bindings().unwrap())
            .unwrap()
            .definitions(),
        before.document().data().tunings
    );
    assert_eq!(
        empty.candidate_allocation(),
        &before.document().data().allocation
    );
    let other = destination.plan_copy_identities(source, []).unwrap();
    assert!(matches!(
        empty.copy_tunings(&other.model_bindings().unwrap()),
        Err(CopyModelError::Reference(
            CopyReferenceError::ForeignBindings
        ))
    ));
    assert!(destination.is_current(&before));
}
