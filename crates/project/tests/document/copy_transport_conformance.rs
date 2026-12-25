use super::*;
use perty_project::authoring::{
    copy::{CopyIdentityPlan, CopyModelError, CopyReferenceError, TransportClockCopy},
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
fn source_fixture() -> (ProjectCandidate, CanonicalAssets) {
    let (mut candidate, assets) = fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let first = candidate.transport.sections[0].clone();
    for (name, start) in [
        ("First authored tie", 0),
        ("Unselected tie", 0),
        ("Later section", 960),
    ] {
        let mut section = first.clone();
        section.id = mint(&mut batch);
        section.name = name.into();
        section.start = SongTick::new(start);
        section.length = SectionLength::try_from(960).unwrap();
        section.kind = SectionKind::Custom;
        candidate.transport.sections.push(section);
    }
    candidate.transport.sections[1].color = ProjectColor::new([255, 9, 24, 201]);
    candidate.transport.sections.swap(0, 1);
    candidate.transport.default_tempo = TempoBpm::try_from(66.5).unwrap();
    candidate.transport.tempo_changes = vec![
        TempoChange {
            at: SongTick::new(0),
            bpm: TempoBpm::try_from(99.25).unwrap(),
            shape: TempoShape::LinearPeriod,
        },
        TempoChange {
            at: SongTick::new(960),
            bpm: TempoBpm::try_from(189.75).unwrap(),
            shape: TempoShape::Step,
        },
    ];
    candidate.transport.default_meter = Meter {
        numerator: 3.try_into().unwrap(),
        denominator: 4.try_into().unwrap(),
    };
    candidate.transport.meter_changes = vec![MeterChange {
        at: SongTick::new(480),
        meter: Meter {
            numerator: 7.try_into().unwrap(),
            denominator: 8.try_into().unwrap(),
        },
    }];
    candidate.transport.loop_region = Some(TransportLoop {
        start: SongTick::new(120),
        end: SongTick::new(1700),
        enabled: false,
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets)
}
fn destination_fixture() -> (ProjectCandidate, CanonicalAssets) {
    let authority =
        AllocationAuthority::open(AllocationState::new(ProjectNamespace::from_bytes([9; 16])));
    let mut batch = authority.begin();
    for _ in 0..512 {
        let _padding: NoteId = mint(&mut batch);
    }
    let (mut candidate, assets) =
        fixture_with_allocation(batch.candidate_snapshot(&authority).unwrap());
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let mut section = candidate.transport.sections[0].clone();
    section.id = mint(&mut batch);
    section.name = "Destination tie".into();
    candidate.transport.sections.push(section);
    candidate.transport.loop_region = None;
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets)
}
fn clock_equal(actual: &Transport, expected: &Transport) {
    assert_eq!(
        actual.default_tempo.as_f64().to_bits(),
        expected.default_tempo.as_f64().to_bits()
    );
    assert_eq!(actual.tempo_changes, expected.tempo_changes);
    assert_eq!(actual.default_meter, expected.default_meter);
    assert_eq!(actual.meter_changes, expected.meter_changes);
    assert_eq!(actual.loop_region, expected.loop_region);
}
#[test]
fn copied_sections_publish_with_stable_ties_and_explicit_clock_policy() {
    for imported in [false, true] {
        for policy in [
            TransportClockCopy::KeepDestination,
            TransportClockCopy::CopySource,
        ] {
            let (candidate, assets) = source_fixture();
            let mut registry = registry();
            let mut source_owner = open(&mut registry, 1, candidate, assets);
            let source = source_owner.snapshot();
            let data = source.document().data();
            let source_sections = &data.transport.sections;
            assert!(source_sections[0].id > source_sections[1].id);
            let mut other = if imported {
                let (candidate, assets) = destination_fixture();
                Some(open(&mut registry, 2, candidate, assets))
            } else {
                None
            };
            let destination = other.as_mut().unwrap_or(&mut source_owner);
            let before = destination.snapshot();
            let target = &before.document().data().transport;
            if imported {
                assert_ne!(source_sections[0].id, target.sections[0].id);
                assert_ne!(
                    data.allocation.namespace(),
                    before.document().data().allocation.namespace()
                );
            }
            let selected = [
                source_sections[1].id,
                source_sections[3].id,
                source_sections[0].id,
            ];
            let plan = destination
                .plan_copy_identities(source.clone(), selected.map(EntityIdentity::of))
                .unwrap();
            let transport = plan
                .copy_transport(&plan.model_bindings().unwrap(), policy)
                .unwrap();
            let mut candidate = before.document().candidate();
            candidate.allocation = plan.candidate_allocation().clone();
            candidate.transport = transport;
            plan.check_destination(destination).unwrap();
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
            let transport = &current.data().transport;
            assert_eq!(transport.sections.len(), target.sections.len() + 3);
            clock_equal(
                transport,
                match policy {
                    TransportClockCopy::KeepDestination => target,
                    TransportClockCopy::CopySource => &data.transport,
                },
            );
            for old in &target.sections {
                assert_eq!(
                    transport.sections.iter().find(|s| s.id == old.id).unwrap(),
                    old
                );
            }
            for old in source_sections.iter().filter(|s| selected.contains(&s.id)) {
                let new = transport
                    .sections
                    .iter()
                    .find(|s| s.id == mapped(&plan, old.id))
                    .unwrap();
                assert_ne!(new.id, old.id);
                assert_eq!(new.name, old.name);
                assert_eq!(new.kind, old.kind);
                assert_eq!(new.start, old.start);
                assert_eq!(new.length, old.length);
                assert_eq!(new.color, old.color);
            }
            for start in [0, 960] {
                let expected = target
                    .sections
                    .iter()
                    .filter(|s| s.start.as_u64() == start)
                    .map(|s| s.id)
                    .chain(
                        source_sections
                            .iter()
                            .filter(|s| selected.contains(&s.id) && s.start.as_u64() == start)
                            .map(|s| mapped(&plan, s.id)),
                    )
                    .collect::<Vec<_>>();
                assert_eq!(
                    transport
                        .sections
                        .iter()
                        .filter(|s| s.start.as_u64() == start)
                        .map(|s| s.id)
                        .collect::<Vec<_>>(),
                    expected
                );
            }
            assert!(
                transport.sections.iter().all(|s| s.name != "Unselected tie"
                    || target.sections.iter().any(|old| old.id == s.id))
            );
            for id in selected {
                current
                    .identity_table()
                    .unwrap()
                    .require(mapped(&plan, id))
                    .unwrap();
            }
            assert!(
                current
                    .data()
                    .transport
                    .sections
                    .windows(2)
                    .all(|pair| pair[0].start <= pair[1].start)
            );
            if imported {
                assert!(source_owner.is_current(&source));
            }
        }
    }
}
#[test]
fn empty_keep_destination_is_unchanged_and_foreign_bindings_refuse() {
    let (candidate, assets) = source_fixture();
    let mut registry = registry();
    let mut owner = open(&mut registry, 3, candidate, assets);
    let source = owner.snapshot();
    let plan = owner.plan_copy_identities(source.clone(), []).unwrap();
    let other = owner.plan_copy_identities(source.clone(), []).unwrap();
    assert!(matches!(
        plan.copy_transport(
            &other.model_bindings().unwrap(),
            TransportClockCopy::KeepDestination
        ),
        Err(CopyModelError::Reference(
            CopyReferenceError::ForeignBindings
        ))
    ));
    let transport = plan
        .copy_transport(
            &plan.model_bindings().unwrap(),
            TransportClockCopy::KeepDestination,
        )
        .unwrap();
    assert_eq!(transport, source.document().data().transport);
    assert_eq!(
        plan.candidate_allocation(),
        &source.document().data().allocation
    );
    let mut candidate = source.document().candidate();
    candidate.allocation = plan.candidate_allocation().clone();
    candidate.transport = transport;
    plan.check_destination(&owner).unwrap();
    let prepared = owner
        .prepare(
            source.revision().expected(),
            candidate,
            source.assets().clone(),
        )
        .unwrap();
    assert_eq!(
        owner.commit(prepared).unwrap().effect(),
        SnapshotEffect::Unchanged
    );
    // CopySource is a value replacement, not a forced revision change.
    let mut candidate = source.document().candidate();
    candidate.transport = plan
        .copy_transport(
            &plan.model_bindings().unwrap(),
            TransportClockCopy::CopySource,
        )
        .unwrap();
    candidate.allocation = plan.candidate_allocation().clone();
    plan.check_destination(&owner).unwrap();
    let prepared = owner
        .prepare(
            source.revision().expected(),
            candidate,
            source.assets().clone(),
        )
        .unwrap();
    assert_eq!(
        owner.commit(prepared).unwrap().effect(),
        SnapshotEffect::Unchanged
    );
}
#[test]
fn empty_copy_source_is_an_explicit_clock_edit_preserving_destination_sections() {
    for absent_loop in [false, true] {
        let (mut candidate, assets) = source_fixture();
        if absent_loop {
            candidate.transport.loop_region = None;
        }
        let mut registry = registry();
        let source_owner = open(&mut registry, 4, candidate, assets);
        let source = source_owner.snapshot();
        let (mut candidate, assets) = destination_fixture();
        if absent_loop {
            candidate.transport.loop_region = Some(TransportLoop {
                start: SongTick::new(0),
                end: SongTick::new(960),
                enabled: true,
            });
        }
        let mut destination = open(&mut registry, 5, candidate, assets);
        let before = destination.snapshot();
        let plan = destination
            .plan_copy_identities(source.clone(), [])
            .unwrap();
        let bindings = plan.model_bindings().unwrap();
        let retained = plan
            .copy_transport(&bindings, TransportClockCopy::KeepDestination)
            .unwrap();
        assert_eq!(retained, before.document().data().transport);
        let transport = plan
            .copy_transport(&bindings, TransportClockCopy::CopySource)
            .unwrap();
        clock_equal(&transport, &source.document().data().transport);
        assert_eq!(
            transport.sections,
            before.document().data().transport.sections
        );
        assert_ne!(transport, before.document().data().transport);
        assert_eq!(
            plan.candidate_allocation(),
            &before.document().data().allocation
        );
        let mut candidate = before.document().candidate();
        candidate.transport = transport;
        candidate.allocation = plan.candidate_allocation().clone();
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
        clock_equal(
            &publication.snapshot().document().data().transport,
            &source.document().data().transport,
        );
        assert_eq!(
            publication.snapshot().document().data().transport.sections,
            before.document().data().transport.sections
        );
        assert!(source_owner.is_current(&source));
    }
}
