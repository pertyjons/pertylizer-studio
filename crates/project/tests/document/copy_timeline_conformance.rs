use super::*;
use perty_project::{
    authoring::{
        copy::{CopiedTimeline, CopyIdentityPlan, CopyModelError, CopyReferenceError},
        revision::{
            DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry, SnapshotEffect,
        },
    },
    note_grid::{NoteGrid, NoteGridOutput},
    timeline::*,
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
fn destination_allocation() -> AllocationState {
    let authority =
        AllocationAuthority::open(AllocationState::new(ProjectNamespace::from_bytes([9; 16])));
    let mut batch = authority.begin();
    for _ in 0..256 {
        let _padding: NoteId = mint(&mut batch);
    }
    batch.candidate_snapshot(&authority).unwrap()
}
fn rich() -> (ProjectCandidate, CanonicalAssets) {
    rich_with_allocation(AllocationState::new(ProjectNamespace::from_bytes([7; 16])))
}
fn rich_with_allocation(allocation: AllocationState) -> (ProjectCandidate, CanonicalAssets) {
    let (mut candidate, assets) = timeline_fixture_with_allocation(allocation);
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let graph = NoteGrid {
        id: mint(&mut batch),
        name: "Shared note data".into(),
        description: "Reference, not pattern-owned".into(),
        color: Some(color()),
        nodes: vec![],
        edges: vec![],
        output: NoteGridOutput::Source,
    };
    candidate.patterns[0].note_graph = Some(graph.id);
    candidate.patterns[0].notes[0].note_graph = Some(graph.id);
    let note = &mut candidate.patterns[0].notes[0];
    note.glide = Some(NoteGlide {
        from: GlideFrom::Pitch(MidiNote::C4),
        time: NoteTime::try_from(perty_core::Milliseconds::new(30.0).unwrap()).unwrap(),
        interpolation: GlideInterpolation::Stepped,
    });
    note.expression = Some(NoteExpression {
        vibrato: Some(Vibrato {
            depth: PitchOffset::try_from(Semitones::new(0.25).unwrap()).unwrap(),
            rate: ModulationRate::try_from(Hertz::new(5.0).unwrap()).unwrap(),
            delay: NoteTime::try_from(perty_core::Milliseconds::new(20.0).unwrap()).unwrap(),
            shape: VibratoShape::Triangle,
        }),
        accent: Some(gain(1.25)),
        gate: Some(unit(0.0)),
        ghost: true,
        probability: Some(unit(0.4)),
    });
    note.ornament = Some(Ornament {
        count: OrnamentHitCount::new(3),
        spacing: TickSpan::new(0),
        spacing_curve: OrnamentSpacing::Accelerate,
        dynamics: OrnamentDynamics::Decrescendo,
        placement: OrnamentPlacement::LeadIn,
        pitch_offset: PitchOffset::try_from(Semitones::new(-2.0).unwrap()).unwrap(),
        grace_gate: unit(0.3),
    });
    candidate.note_graphs.push(graph);
    candidate.automation_clips[0].lanes.push(ClipLane {
        id: mint(&mut batch),
        target: RelativeTarget::ThisTrackPitch,
        points: vec![ClipPoint {
            at: ClipTick::new(0),
            value: unit(0.75),
            curve: AutomationCurve::SCurve,
        }],
    });
    let Track::Instrument(track) = &mut candidate.tracks[0] else {
        panic!()
    };
    track.automation.push(TrackAutomationLane {
        id: mint(&mut batch),
        target: TrackLaneTarget::Absolute(AbsoluteTarget {
            owner: TargetOwner::Node(candidate.instruments[0].patch.graph.nodes[0].id),
            parameter: key("frequency").into(),
        }),
        points: points(),
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets)
}
fn roots(data: &ProjectCandidate) -> Vec<EntityIdentity> {
    data.patterns
        .iter()
        .map(|p| EntityIdentity::of(p.id))
        .chain(
            data.automation_clips
                .iter()
                .map(|c| EntityIdentity::of(c.id)),
        )
        .chain(data.tracks.iter().map(|t| EntityIdentity::of(t.id())))
        .chain(data.placements.iter().map(|p| EntityIdentity::of(p.id())))
        .chain(data.automation.iter().map(|l| EntityIdentity::of(l.id)))
        .collect()
}
fn attach(candidate: &mut ProjectCandidate, copy: CopiedTimeline, plan: &CopyIdentityPlan) {
    let CopiedTimeline {
        patterns,
        automation_clips,
        tracks,
        placements,
        automation,
    } = copy;
    candidate.allocation = plan.candidate_allocation().clone();
    candidate.patterns = patterns;
    candidate.automation_clips = automation_clips;
    candidate.tracks = tracks;
    candidate.placements = placements;
    candidate.automation = automation;
}
fn mapped_owner(plan: &CopyIdentityPlan, owner: &TargetOwner, bus: BusId) -> TargetOwner {
    match owner {
        TargetOwner::Track(id) => TargetOwner::Track(mapped(plan, *id)),
        TargetOwner::Channel(id) => TargetOwner::Channel(mapped(plan, *id)),
        TargetOwner::Instance(id) => TargetOwner::Instance(mapped(plan, *id)),
        TargetOwner::Patch(id) => TargetOwner::Patch(mapped(plan, *id)),
        TargetOwner::Bus(_) => TargetOwner::Bus(bus),
        TargetOwner::Node(id) => TargetOwner::Node(mapped(plan, *id)),
    }
}
#[test]
fn timeline_and_independent_instrument_publish_with_owned_and_explicit_external_targets() {
    for in_document in [true, false] {
        let (candidate, assets) = rich();
        let mut registry = registry();
        let mut source_owner = open(&mut registry, 1, candidate, assets);
        let source = source_owner.snapshot();
        let data = source.document().data();
        let encoded = serde_json::to_vec(source.document()).unwrap();
        let mut other = if in_document {
            None
        } else {
            let (candidate, assets) = rich_with_allocation(destination_allocation());
            Some(open(&mut registry, 2, candidate, assets))
        };
        let destination = other.as_mut().unwrap_or(&mut source_owner);
        let before = destination.snapshot();
        let mut selected = roots(data);
        selected.push(EntityIdentity::of(data.instruments[0].id));
        selected.extend(data.editor.layouts.iter().map(|l| EntityIdentity::of(l.id)));
        let plan = destination
            .plan_copy_identities(source.clone(), selected)
            .unwrap();
        let mut bindings = plan.model_bindings().unwrap();
        let bus = before.document().data().returns[0].id;
        let note_graph = before.document().data().note_graphs[0].id;
        if !in_document {
            assert_ne!(data.returns[0].id, bus);
            assert_ne!(data.note_graphs[0].id, note_graph);
            assert_ne!(data.default_tuning, before.document().data().default_tuning);
            assert_ne!(
                data.sampling.maps()[0].id(),
                before.document().data().sampling.maps()[0].id()
            );
            bindings
                .bind(data.default_tuning, before.document().data().default_tuning)
                .unwrap();
            bindings.bind(data.returns[0].id, bus).unwrap();
            bindings.bind(data.note_graphs[0].id, note_graph).unwrap();
            bindings
                .bind(
                    data.sampling.maps()[0].id(),
                    before.document().data().sampling.maps()[0].id(),
                )
                .unwrap();
        }
        let copy = plan.copy_timeline(&bindings).unwrap();
        let instance = plan
            .copy_instrument(data.instruments[0].id, &bindings)
            .unwrap();
        let mut candidate = before.document().candidate();
        attach(&mut candidate, copy, &plan);
        let (instance, layouts) = instance.into_parts();
        candidate.instruments.push(instance);
        candidate.editor.layouts.extend(layouts);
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
        assert_eq!(current.data().instruments.len(), 2);
        assert_eq!(current.data().note_graphs.len(), 1);
        assert_eq!(current.data().tracks.len(), 6);
        assert_eq!(current.data().placements.len(), 6);
        assert_eq!(
            &current.data().tracks[..3],
            &before.document().data().tracks
        );
        assert_eq!(
            &current.data().placements[..3],
            &before.document().data().placements
        );
        let old = &data.patterns[0];
        let new = current
            .data()
            .patterns
            .iter()
            .find(|p| p.id == mapped(&plan, old.id))
            .unwrap();
        assert_eq!(
            new.note_order,
            old.note_order
                .iter()
                .map(|id| mapped(&plan, *id))
                .collect::<Vec<_>>()
        );
        assert_eq!(new.name, old.name);
        assert_eq!(new.description, old.description);
        assert_eq!(new.length, old.length);
        assert_eq!(new.note_graph, Some(note_graph));
        for old in &old.notes {
            let new = new
                .notes
                .iter()
                .find(|n| n.id == mapped(&plan, old.id))
                .unwrap();
            let mut expected = old.clone();
            expected.id = new.id;
            expected.note_graph = old.note_graph.map(|_| note_graph);
            assert_eq!(new, &expected);
            assert!(new.start.as_u64() > data.patterns[0].length.as_u64());
        }
        assert_ne!(new.note_order[0], new.notes[0].id);
        assert_eq!(new.node_slots.len(), old.node_slots.len());
        for (a, b) in old.node_slots.iter().zip(&new.node_slots) {
            assert_eq!(b.id, mapped(&plan, a.id));
            assert_eq!(b.name, a.name);
        }
        assert_eq!(new.automation.len(), old.automation.len());
        for (a, b) in old.automation.iter().zip(&new.automation) {
            assert_eq!(b.id, mapped(&plan, a.id));
            assert_eq!(b.points, a.points);
            let RelativeTarget::Node { slot, parameter } = &a.target else {
                panic!()
            };
            assert_eq!(
                b.target,
                RelativeTarget::Node {
                    slot: mapped(&plan, *slot),
                    parameter: parameter.clone()
                }
            );
        }
        for (old, new) in data.tracks.iter().zip(&current.data().tracks[3..]) {
            assert_eq!(new.id(), mapped(&plan, old.id()));
            match (old, new) {
                (Track::Instrument(a), Track::Instrument(b)) => {
                    assert_eq!(b.instrument, Some(mapped(&plan, data.instruments[0].id)));
                    assert_eq!(b.metadata, a.metadata);
                    assert_eq!(b.mix, a.mix);
                    let mut expected = a.sends.clone();
                    for send in &mut expected {
                        send.target = bus;
                    }
                    assert_eq!(b.sends, expected);
                    for (a, b) in a.automation.iter().zip(&b.automation) {
                        assert_eq!(b.id, mapped(&plan, a.id));
                        assert_eq!(b.points, a.points);
                        let TrackLaneTarget::Absolute(target) = &b.target else {
                            panic!()
                        };
                        let TrackLaneTarget::Absolute(original) = &a.target else {
                            panic!()
                        };
                        assert_eq!(target.owner, mapped_owner(&plan, &original.owner, bus));
                        assert_eq!(target.parameter, original.parameter);
                    }
                }
                (Track::Automation(a), Track::Automation(b)) => {
                    assert_eq!(b.enabled, a.enabled);
                    assert_eq!(b.metadata, a.metadata);
                    assert_eq!(
                        b.target,
                        Some(mapped_owner(&plan, a.target.as_ref().unwrap(), bus))
                    );
                    assert_eq!(b.automation[0].target, a.automation[0].target);
                    assert_eq!(b.automation[0].points, a.automation[0].points);
                }
                _ => panic!("track kind changed"),
            }
        }
        let a = &current.data().tracks[3];
        let b = &current.data().tracks[4];
        let (Track::Instrument(a), Track::Instrument(b)) = (a, b) else {
            panic!()
        };
        assert_eq!(a.instrument, b.instrument);
        assert_ne!(a.mix, b.mix);
        assert_ne!(a.sends, b.sends);
        for (old, new) in data
            .automation
            .iter()
            .zip(&current.data().automation[data.automation.len()..])
        {
            assert_eq!(new.id, mapped(&plan, old.id));
            assert_eq!(new.points, old.points);
            assert_eq!(
                new.target.owner,
                mapped_owner(&plan, &old.target.owner, bus)
            );
            assert_eq!(new.target.parameter, old.target.parameter);
        }
        for (old, new) in data.placements.iter().zip(&current.data().placements[3..]) {
            assert_eq!(new.id(), mapped(&plan, old.id()));
            assert_eq!(new.track(), mapped(&plan, old.track()));
            for (a, b) in old.bindings().iter().zip(new.bindings()) {
                assert_eq!(b.slot, mapped(&plan, a.slot));
                assert_eq!(b.node, a.node.map(|id| mapped(&plan, id)));
            }
            match (old, new) {
                (Placement::Pattern(a), Placement::Pattern(b)) => {
                    assert_eq!(b.pattern, mapped(&plan, a.pattern));
                    assert_eq!(b.start, a.start);
                    assert_eq!(b.length_override, a.length_override);
                    assert_eq!(b.loop_mode, a.loop_mode);
                    assert_eq!(b.transpose, a.transpose);
                    assert_eq!(b.gain, a.gain);
                }
                (Placement::Automation(a), Placement::Automation(b)) => {
                    assert_eq!(b.clip, mapped(&plan, a.clip));
                    assert_eq!(b.start, a.start);
                    assert_eq!(b.length_override, a.length_override);
                    assert_eq!(b.loop_mode, a.loop_mode);
                }
                _ => panic!("placement kind changed"),
            }
        }
        let clip = current
            .data()
            .automation_clips
            .iter()
            .find(|c| c.id == mapped(&plan, data.automation_clips[0].id))
            .unwrap();
        let original = &data.automation_clips[0];
        assert_eq!(clip.name, original.name);
        assert_eq!(clip.description, original.description);
        assert_eq!(clip.length, original.length);
        assert_eq!(clip.lanes.len(), original.lanes.len());
        assert_eq!(clip.node_slots.len(), original.node_slots.len());
        for (a, b) in original.node_slots.iter().zip(&clip.node_slots) {
            assert_eq!(b.id, mapped(&plan, a.id));
            assert_eq!(b.name, a.name);
        }
        for (a, b) in original.lanes.iter().zip(&clip.lanes) {
            assert_eq!(b.id, mapped(&plan, a.id));
            assert_eq!(b.points, a.points);
            let expected = match &a.target {
                RelativeTarget::Node { slot, parameter } => RelativeTarget::Node {
                    slot: mapped(&plan, *slot),
                    parameter: parameter.clone(),
                },
                other => other.clone(),
            };
            assert_eq!(b.target, expected);
        }
        assert!(
            matches!(current.resolve_clip_target(mapped(&plan,data.placements[0].id()),mapped(&plan,data.patterns[0].automation[0].id)).unwrap(), ClipTargetResolution::Resolved(ResolvedClipTarget::Node{node,..}) if node==mapped(&plan,data.placements[0].bindings()[0].node.unwrap()))
        );
        let census = current.identity_table().unwrap();
        for (_, id) in plan.mappings() {
            let closure = census.owned_closure([id]).unwrap();
            assert!(closure.entities().any(|found| found == id));
        }
        assert_eq!(serde_json::to_vec(source.document()).unwrap(), encoded);
    }
}
#[test]
fn empty_foreign_and_orphan_selections_are_explicit_and_do_not_publish() {
    let (candidate, assets) = rich();
    let mut registry = registry();
    let mut owner = open(&mut registry, 3, candidate, assets);
    let source = owner.snapshot();
    let data = source.document().data();
    for id in [
        EntityIdentity::of(data.patterns[0].notes[0].id),
        EntityIdentity::of(data.patterns[0].node_slots[0].id),
        EntityIdentity::of(data.patterns[0].automation[0].id),
    ] {
        let plan = owner.plan_copy_identities(source.clone(), [id]).unwrap();
        assert!(
            matches!(plan.copy_timeline(&plan.model_bindings().unwrap()),Err(CopyModelError::TimelineCoverage(found)) if plan.mappings().any(|(_,target)|target==found))
        );
    }
    let empty = owner.plan_copy_identities(source.clone(), []).unwrap();
    let foreign = owner.plan_copy_identities(source.clone(), []).unwrap();
    assert!(matches!(
        empty.copy_timeline(&foreign.model_bindings().unwrap()),
        Err(CopyModelError::Reference(
            CopyReferenceError::ForeignBindings
        ))
    ));
    let mut candidate = source.document().candidate();
    attach(
        &mut candidate,
        empty
            .copy_timeline(&empty.model_bindings().unwrap())
            .unwrap(),
        &empty,
    );
    assert_eq!(candidate, source.document().candidate());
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
fn placement_only_import_requires_all_bindings_and_rejects_wrong_slot_owner_atomically() {
    let (candidate, assets) = timeline_fixture();
    let mut registry = registry();
    let source_owner = open(&mut registry, 4, candidate, assets);
    let source = source_owner.snapshot();
    let data = source.document().data();
    let (candidate, assets) = timeline_fixture_with_allocation(destination_allocation());
    let mut destination = open(&mut registry, 5, candidate, assets);
    let before = destination.snapshot();
    let target = before.document().data();
    assert_ne!(data.patterns[0].id, target.patterns[0].id);
    assert_ne!(data.tracks[0].id(), target.tracks[0].id());
    assert_ne!(
        data.placements[0].bindings()[0].slot,
        target.placements[0].bindings()[0].slot
    );
    assert_ne!(
        data.placements[0].bindings()[0].node,
        target.placements[0].bindings()[0].node
    );
    let id = data.placements[0].id();
    let plan = destination
        .plan_copy_identities(source.clone(), [EntityIdentity::of(id)])
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    assert!(
        matches!(plan.copy_timeline(&bindings),Err(CopyModelError::Reference(CopyReferenceError::MissingBinding(found))) if found==EntityIdentity::of(data.patterns[0].id))
    );
    bindings
        .bind(data.patterns[0].id, target.patterns[0].id)
        .unwrap();
    assert!(
        matches!(plan.copy_timeline(&bindings),Err(CopyModelError::Reference(CopyReferenceError::MissingBinding(found))) if found==EntityIdentity::of(data.tracks[0].id()))
    );
    bindings
        .bind(data.tracks[0].id(), target.tracks[0].id())
        .unwrap();
    assert!(
        matches!(plan.copy_timeline(&bindings),Err(CopyModelError::Reference(CopyReferenceError::MissingBinding(found))) if found==EntityIdentity::of(data.patterns[0].node_slots[0].id))
    );
    bindings
        .bind(
            data.patterns[0].node_slots[0].id,
            target.automation_clips[0].node_slots[0].id,
        )
        .unwrap();
    assert!(
        matches!(plan.copy_timeline(&bindings),Err(CopyModelError::Reference(CopyReferenceError::MissingBinding(found))) if found==EntityIdentity::of(data.placements[0].bindings()[0].node.unwrap()))
    );
    bindings
        .bind(
            data.placements[0].bindings()[0].node.unwrap(),
            target.placements[0].bindings()[0].node.unwrap(),
        )
        .unwrap();
    let mut candidate = before.document().candidate();
    attach(
        &mut candidate,
        plan.copy_timeline(&bindings).unwrap(),
        &plan,
    );
    plan.check_destination(&destination).unwrap();
    let error = destination
        .prepare(
            before.revision().expected(),
            candidate,
            before.assets().clone(),
        )
        .unwrap_err();
    let perty_project::authoring::revision::RevisionError::Document(error) = error else {
        panic!("expected whole-root document validation to reject the slot owner")
    };
    assert!(matches!(
        *error,
        DocumentError::Reference {
            field: "placement.node_slot",
            error: IdentityTableError::OwnerMismatch { .. }
        }
    ));
    assert!(destination.is_current(&before));
    let mut bindings = plan.model_bindings().unwrap();
    bindings
        .bind(data.patterns[0].id, target.patterns[0].id)
        .unwrap();
    bindings
        .bind(data.tracks[0].id(), target.tracks[0].id())
        .unwrap();
    bindings
        .bind(
            data.patterns[0].node_slots[0].id,
            target.patterns[0].node_slots[0].id,
        )
        .unwrap();
    bindings
        .bind(
            data.placements[0].bindings()[0].node.unwrap(),
            target.placements[0].bindings()[0].node.unwrap(),
        )
        .unwrap();
    let mut candidate = before.document().candidate();
    attach(
        &mut candidate,
        plan.copy_timeline(&bindings).unwrap(),
        &plan,
    );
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
    let new = publication
        .snapshot()
        .document()
        .data()
        .placements
        .last()
        .unwrap();
    assert_eq!(new.id(), mapped(&plan, id));
    assert_eq!(new.bindings(), target.placements[0].bindings());
    let Placement::Pattern(new) = new else {
        panic!()
    };
    assert_eq!(new.pattern, target.patterns[0].id);
    assert_eq!(new.track, target.tracks[0].id());
}

#[test]
fn unbound_tracks_and_root_automation_copy_without_creating_audio_objects() {
    let (mut candidate, assets) = fixture();
    let Track::Instrument(track) = &mut candidate.tracks[0] else {
        panic!()
    };
    track.instrument = None;
    track.sends.clear();
    track.automation.clear();
    let Track::Automation(track) = &mut candidate.tracks[2] else {
        panic!()
    };
    track.target = None;
    track.enabled = false;
    let mut registry = registry();
    let mut owner = open(&mut registry, 6, candidate, assets);
    let source = owner.snapshot();
    let data = source.document().data();
    let selected = [
        EntityIdentity::of(data.tracks[0].id()),
        EntityIdentity::of(data.tracks[2].id()),
        EntityIdentity::of(data.automation[0].id),
    ];
    let plan = owner
        .plan_copy_identities(source.clone(), selected)
        .unwrap();
    let mut candidate = source.document().candidate();
    attach(
        &mut candidate,
        plan.copy_timeline(&plan.model_bindings().unwrap()).unwrap(),
        &plan,
    );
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
    let current = publication.snapshot().document().data();
    assert_eq!(current.instruments, data.instruments);
    assert_eq!(current.master, data.master);
    assert_eq!(current.returns, data.returns);
    let Track::Instrument(track) = &current.tracks[3] else {
        panic!()
    };
    assert_eq!(track.instrument, None);
    assert!(track.sends.is_empty());
    let Track::Automation(track) = &current.tracks[4] else {
        panic!()
    };
    assert_eq!(track.target, None);
    assert!(!track.enabled);
    assert_eq!(
        track.automation[0].id,
        mapped(
            &plan,
            match &data.tracks[2] {
                Track::Automation(t) => t.automation[0].id,
                _ => panic!(),
            }
        )
    );
    let lane = current.automation.last().unwrap();
    assert_eq!(lane.id, mapped(&plan, data.automation[0].id));
    assert_eq!(
        lane.target.owner,
        TargetOwner::Track(mapped(&plan, data.tracks[0].id()))
    );
    assert_eq!(lane.points, data.automation[0].points);
}

#[test]
fn missing_optional_reference_bindings_refuse_instead_of_becoming_null() {
    for case in 0..5 {
        let (mut candidate, assets) = rich();
        if case == 2 {
            for note in &mut candidate.patterns[0].notes {
                note.note_graph = None;
            }
        }
        if case == 3 {
            candidate.patterns[0].note_graph = None;
        }
        let mut registry = registry();
        let source_owner = open(&mut registry, 7, candidate, assets);
        let source = source_owner.snapshot();
        let data = source.document().data();
        let (candidate, assets) = rich_with_allocation(destination_allocation());
        let destination = open(&mut registry, 8, candidate, assets);
        let before = destination.snapshot();
        let target = before.document().data();
        let (selected, missing) = match case {
            0 => (
                EntityIdentity::of(data.tracks[0].id()),
                EntityIdentity::of(data.instruments[0].id),
            ),
            1 => {
                let Track::Automation(track) = &data.tracks[2] else {
                    panic!()
                };
                let Some(TargetOwner::Node(node)) = track.target else {
                    panic!()
                };
                (EntityIdentity::of(track.id), EntityIdentity::of(node))
            }
            2 | 3 => (
                EntityIdentity::of(data.patterns[0].id),
                EntityIdentity::of(data.note_graphs[0].id),
            ),
            4 => (
                EntityIdentity::of(data.placements[0].id()),
                EntityIdentity::of(data.placements[0].bindings()[0].node.unwrap()),
            ),
            _ => panic!(),
        };
        let plan = destination
            .plan_copy_identities(source.clone(), [selected])
            .unwrap();
        let mut bindings = plan.model_bindings().unwrap();
        if case == 4 {
            bindings
                .bind(data.patterns[0].id, target.patterns[0].id)
                .unwrap();
            bindings
                .bind(data.tracks[0].id(), target.tracks[0].id())
                .unwrap();
            bindings
                .bind(
                    data.patterns[0].node_slots[0].id,
                    target.patterns[0].node_slots[0].id,
                )
                .unwrap();
        }
        assert!(
            matches!(plan.copy_timeline(&bindings),Err(CopyModelError::Reference(CopyReferenceError::MissingBinding(found))) if found==missing),
            "optional reference case {case} must not disappear"
        );
        assert!(destination.is_current(&before));
        assert!(source_owner.is_current(&source));
    }
}
