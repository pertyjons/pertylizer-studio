//! Public storage/lookup witnesses for reusable sources and explicit context.
use perty_project::{
    assets::CanonicalAssets,
    authoring::{
        AllocationAuthority, AllocationBatch,
        revision::{OpenInstanceCount, OpenInstanceRegistry, SnapshotEffect},
    },
    automation::{AutomationCurve, SongTick, TargetOwner},
    document::{AutomationTrack, DocumentError, ProjectCandidate, ProjectDocument, Track},
    identity::{NodeId, PersistentId},
    identity_table::{EntityIdentity, EntityOwner, IdentityTableError},
    notes::ClipTick,
    patterns::{ClipLength, Pattern},
    sampling::UnitValue,
    timeline::{
        AutomationClip, AutomationPlacement, BindingUnavailable, ClipLane, ClipPoint,
        ClipTargetResolution, MixParameter, NodeBinding, NodeBindingSlot, Placement,
        RelativeTarget, ResolvedClipTarget,
    },
    values::ParameterKey,
};
use serde_json::{Value, json};

fn mint<I: PersistentId>(batch: &mut AllocationBatch) -> I {
    batch.allocate().unwrap()
}
fn key() -> ParameterKey {
    ParameterKey::try_from("volume".to_owned()).unwrap()
}
fn targets(slots: &[NodeBindingSlot]) -> Vec<RelativeTarget> {
    let mut targets = vec![];
    for parameter in [MixParameter::Volume, MixParameter::Pan, MixParameter::Mute] {
        targets.push(RelativeTarget::ThisTrackPerformanceMix(parameter));
        targets.push(RelativeTarget::ThisSourceChannelMix(parameter));
    }
    targets.extend([
        RelativeTarget::ThisTrackPitch,
        RelativeTarget::ThisSourceInstanceTrim,
        RelativeTarget::ThisSourcePatchTrim,
        RelativeTarget::Node {
            slot: slots[0].id,
            parameter: key().into(),
        },
        RelativeTarget::Node {
            slot: slots[1].id,
            parameter: ParameterKey::try_from("pan".to_owned()).unwrap().into(),
        },
    ]);
    targets
}
fn lanes(batch: &mut AllocationBatch, targets: Vec<RelativeTarget>) -> Vec<ClipLane> {
    targets
        .into_iter()
        .map(|target| ClipLane {
            id: mint(batch),
            target,
            // Hidden points remain authored content, not current playback output.
            points: vec![
                ClipPoint {
                    at: ClipTick::new(0),
                    value: UnitValue::try_from(0.25).unwrap(),
                    curve: AutomationCurve::Step,
                },
                ClipPoint {
                    at: ClipTick::new(1920),
                    value: UnitValue::try_from(0.75).unwrap(),
                    curve: AutomationCurve::SCurve,
                },
            ],
        })
        .collect()
}
fn fixture() -> (ProjectDocument, CanonicalAssets) {
    let (document, assets) = super::asset_boundaries::fixture();
    let mut data = document.candidate();
    assert_eq!(data.instruments.len(), 2);
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let first = data.tracks[0].clone();
    let Track::Instrument(mut second) = first else {
        panic!()
    };
    second.id = mint(&mut batch);
    data.tracks.push(Track::Instrument(second));
    for (track, instrument) in data.tracks.iter_mut().zip(&data.instruments) {
        let Track::Instrument(track) = track else {
            panic!()
        };
        track.instrument = Some(instrument.id);
        track.metadata.name = "Same track name".into();
    }
    let pattern = &mut data.patterns[0];
    pattern.notes[0].start = ClipTick::new(1920);
    // Both the pattern and note deliberately reference one neutral pooled grid.
    assert!(pattern.note_graph.is_some());
    pattern.notes[0].note_graph = pattern.note_graph;
    pattern.node_slots = (0..2)
        .map(|_| NodeBindingSlot {
            id: mint(&mut batch),
            name: "Same slot name".into(),
        })
        .collect();
    pattern.automation = lanes(&mut batch, targets(&pattern.node_slots));
    let clip_slots: Vec<_> = (0..2)
        .map(|_| NodeBindingSlot {
            id: mint(&mut batch),
            name: "Same slot name".into(),
        })
        .collect();
    let mut clip_targets = targets(&clip_slots);
    clip_targets.push(RelativeTarget::ThisTarget(key().into()));
    data.automation_clips = vec![AutomationClip {
        id: mint(&mut batch),
        name: pattern.name.clone(),
        description: "Relative authoring survives every placement context".into(),
        length: ClipLength::try_from(960).unwrap(),
        node_slots: clip_slots,
        lanes: lanes(&mut batch, clip_targets),
    }];
    let Placement::Pattern(template) = data.placements[0].clone() else {
        panic!()
    };
    data.placements.clear();
    for (track, instrument) in data.tracks.iter().zip(&data.instruments) {
        let mut placement = template.clone();
        placement.id = mint(&mut batch);
        placement.track = track.id();
        let node = instrument.patch.graph.nodes[0].id;
        placement.node_bindings = bindings(&data.patterns[0].node_slots, Some(node));
        data.placements.push(Placement::Pattern(placement));
        data.placements
            .push(Placement::Automation(AutomationPlacement {
                id: mint(&mut batch),
                clip: data.automation_clips[0].id,
                track: track.id(),
                start: SongTick::new(960),
                length_override: None,
                loop_mode: template.loop_mode,
                node_bindings: bindings(&data.automation_clips[0].node_slots, Some(node)),
            }));
    }
    for instrument in &data.instruments {
        let metadata = match &data.tracks[0] {
            Track::Instrument(track) => track.metadata.clone(),
            Track::Automation(_) => panic!(),
        };
        let track = AutomationTrack {
            id: mint(&mut batch),
            metadata,
            enabled: true,
            target: Some(TargetOwner::Channel(instrument.channel.id)),
            automation: vec![],
        };
        data.placements
            .push(Placement::Automation(AutomationPlacement {
                id: mint(&mut batch),
                clip: data.automation_clips[0].id,
                track: track.id,
                start: SongTick::new(0),
                length_override: None,
                loop_mode: template.loop_mode,
                node_bindings: bindings(&data.automation_clips[0].node_slots, None),
            }));
        data.tracks.push(Track::Automation(track));
    }
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let patterns = data.patterns.clone();
    let clips = data.automation_clips.clone();
    let document = data.validate(&assets).unwrap();
    assert_eq!(document.data().patterns, patterns);
    assert_eq!(document.data().automation_clips, clips);
    (document, assets)
}
fn bindings(slots: &[NodeBindingSlot], node: Option<NodeId>) -> Vec<NodeBinding> {
    slots
        .iter()
        .enumerate()
        .map(|(index, slot)| NodeBinding {
            slot: slot.id,
            node: if index == 0 { node } else { None },
        })
        .collect()
}
fn sources(document: &ProjectDocument) -> Vec<u8> {
    serde_json::to_vec(&(
        &document.data().patterns,
        &document.data().automation_clips,
        &document.data().note_graphs,
    ))
    .unwrap()
}
fn source_lanes<'a>(document: &'a ProjectDocument, placement: &Placement) -> &'a [ClipLane] {
    match placement {
        Placement::Pattern(p) => {
            &document
                .data()
                .patterns
                .iter()
                .find(|source| source.id == p.pattern)
                .unwrap()
                .automation
        }
        Placement::Automation(p) => {
            &document
                .data()
                .automation_clips
                .iter()
                .find(|source| source.id == p.clip)
                .unwrap()
                .lanes
        }
    }
}
fn assert_contexts(document: &ProjectDocument) {
    let data = document.data();
    for placement in &data.placements {
        let track = data
            .tracks
            .iter()
            .find(|t| t.id() == placement.track())
            .unwrap();
        for lane in source_lanes(document, placement) {
            let expected = match track {
                Track::Instrument(track) => {
                    let instrument = data
                        .instruments
                        .iter()
                        .find(|i| Some(i.id) == track.instrument)
                        .unwrap();
                    let target = match &lane.target {
                        RelativeTarget::ThisTrackPerformanceMix(parameter) => {
                            ResolvedClipTarget::TrackMix {
                                track: track.id,
                                parameter: *parameter,
                            }
                        }
                        RelativeTarget::ThisTrackPitch => ResolvedClipTarget::TrackPitch(track.id),
                        RelativeTarget::ThisSourceChannelMix(parameter) => {
                            ResolvedClipTarget::ChannelMix {
                                channel: instrument.channel.id,
                                parameter: *parameter,
                            }
                        }
                        RelativeTarget::ThisSourceInstanceTrim => {
                            ResolvedClipTarget::InstanceTrim(instrument.id)
                        }
                        RelativeTarget::ThisSourcePatchTrim => {
                            ResolvedClipTarget::PatchTrim(instrument.patch.id)
                        }
                        RelativeTarget::Node { slot, parameter } => {
                            if matches!(parameter, perty_project::parameter_reference::ParameterSelector::Native(key) if key.as_str() == "pan")
                            {
                                assert_eq!(
                                    document
                                        .resolve_clip_target(placement.id(), lane.id)
                                        .unwrap(),
                                    ClipTargetResolution::Unavailable(
                                        BindingUnavailable::UnassignedNodeSlot(*slot)
                                    )
                                );
                                continue;
                            }
                            ResolvedClipTarget::Node {
                                node: instrument.patch.graph.nodes[0].id,
                                parameter: parameter.clone(),
                            }
                        }
                        RelativeTarget::ThisTarget(_) => {
                            assert_eq!(
                                document
                                    .resolve_clip_target(placement.id(), lane.id)
                                    .unwrap(),
                                ClipTargetResolution::Unavailable(
                                    BindingUnavailable::NoTrackTarget
                                )
                            );
                            continue;
                        }
                    };
                    ClipTargetResolution::Resolved(target)
                }
                Track::Automation(track) => match &lane.target {
                    RelativeTarget::ThisTarget(parameter) => {
                        ClipTargetResolution::Resolved(ResolvedClipTarget::BoundTarget {
                            owner: track.target.clone().unwrap(),
                            parameter: parameter.clone(),
                        })
                    }
                    _ => ClipTargetResolution::Unavailable(BindingUnavailable::NotInstrumentTrack),
                },
            };
            assert_eq!(
                document
                    .resolve_clip_target(placement.id(), lane.id)
                    .unwrap(),
                expected
            );
        }
    }
}
fn reopened(document: &ProjectDocument, assets: CanonicalAssets) -> ProjectDocument {
    let encoded = serde_json::to_vec(document).unwrap();
    let candidate: ProjectCandidate = serde_json::from_slice(&encoded).unwrap();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let owner = registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(91);
            Ok(())
        })
        .unwrap();
    let restored = owner.snapshot().document().clone();
    assert_eq!(serde_json::to_vec(&restored).unwrap(), encoded);
    restored
}

#[test]
fn reusable_sources_share_explicit_contexts_and_survive_context_removal() {
    let (document, assets) = fixture();
    assert_eq!(document.data().placements.len(), 6);
    assert_contexts(&document);
    let restored = reopened(&document, assets.clone());
    assert_contexts(&restored);
    assert_eq!(sources(&restored), sources(&document));
    let table = document.identity_table().unwrap();
    for source in [
        EntityIdentity::of(document.data().patterns[0].id),
        EntityIdentity::of(document.data().automation_clips[0].id),
    ] {
        let closure = table.owned_closure([source]).unwrap();
        for instrument in &document.data().instruments {
            for forbidden in [
                EntityIdentity::of(instrument.id),
                EntityIdentity::of(instrument.patch.id),
                EntityIdentity::of(instrument.channel.id),
                EntityIdentity::of(instrument.patch.graph.nodes[0].id),
            ] {
                assert!(!closure.entities().any(|id| id == forbidden));
            }
        }
        for track in &document.data().tracks {
            assert!(
                !closure
                    .entities()
                    .any(|id| id == EntityIdentity::of(track.id()))
            );
        }
    }
    let mut detached = document.candidate();
    detached.instruments.clear();
    detached.tracks.clear();
    detached.placements.clear();
    detached.editor.layouts.clear();
    detached.editor.focused_instrument = None;
    let detached = detached.validate(&assets).unwrap();
    assert_eq!(sources(&detached), sources(&document));
    let detached = reopened(&detached, assets);
    assert!(detached.data().instruments.is_empty());
    assert!(detached.data().tracks.is_empty());
    assert_eq!(sources(&detached), sources(&document));
}

#[test]
fn track_rebinding_never_guesses_a_replacement_node_for_reusable_sources() {
    let (document, assets) = fixture();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let mut owner = registry
        .open_with(document.candidate(), assets.clone(), |bytes| {
            bytes.fill(92);
            Ok(())
        })
        .unwrap();
    let before = owner.snapshot();
    let frozen = sources(before.document());
    let mut candidate = before.document().candidate();
    let replacement = candidate.instruments[1].id;
    let old_node = candidate.instruments[0].patch.graph.nodes[0].id;
    let new_node = candidate.instruments[1].patch.graph.nodes[0].id;
    assert_ne!(old_node, new_node);
    assert_eq!(
        candidate.instruments[0].patch.graph.nodes[0].description,
        candidate.instruments[1].patch.graph.nodes[0].description
    );
    let Track::Instrument(track) = &mut candidate.tracks[0] else {
        panic!()
    };
    track.instrument = Some(replacement);
    let changed_track = track.id;
    let staged = owner
        .prepare(before.revision().expected(), candidate, assets.clone())
        .unwrap();
    let publication = owner.commit(staged).unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    let after = publication.snapshot().document();
    assert_eq!(sources(after), frozen);
    assert_eq!(sources(before.document()), frozen);
    for placement in after
        .data()
        .placements
        .iter()
        .filter(|p| p.track() == changed_track)
    {
        for lane in source_lanes(after, placement) {
            if matches!(&lane.target, RelativeTarget::Node { parameter, .. } if matches!(parameter, perty_project::parameter_reference::ParameterSelector::Native(key) if key.as_str() == "volume"))
            {
                assert_eq!(
                    after.resolve_clip_target(placement.id(), lane.id).unwrap(),
                    ClipTargetResolution::Unavailable(BindingUnavailable::DifferentSourceOwner {
                        node: old_node,
                        instrument: replacement
                    })
                );
            }
        }
    }
    let snapshot = owner.snapshot();
    let mut candidate = snapshot.document().candidate();
    for placement in candidate
        .placements
        .iter_mut()
        .filter(|p| p.track() == changed_track)
    {
        let bindings = match placement {
            Placement::Pattern(p) => &mut p.node_bindings,
            Placement::Automation(p) => &mut p.node_bindings,
        };
        for binding in bindings {
            if binding.node == Some(old_node) {
                binding.node = Some(new_node);
            }
        }
    }
    let staged = owner
        .prepare(snapshot.revision().expected(), candidate, assets.clone())
        .unwrap();
    let publication = owner.commit(staged).unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    let rebound = publication.snapshot().document();
    assert_contexts(rebound);
    assert_eq!(sources(rebound), frozen);
    assert_contexts(&reopened(rebound, assets));
}

#[test]
fn reusable_source_schemas_refuse_concrete_owner_fields_and_foreign_slots() {
    let (document, assets) = fixture();
    let pattern = serde_json::to_value(&document.data().patterns[0]).unwrap();
    let clip = serde_json::to_value(&document.data().automation_clips[0]).unwrap();
    for field in ["track", "instrument", "channel", "node_bindings", "target"] {
        let mut invalid = pattern.clone();
        invalid[field] = Value::Null;
        assert!(
            serde_json::from_value::<Pattern>(invalid)
                .unwrap_err()
                .to_string()
                .contains("unknown field"),
            "pattern {field}"
        );
        let mut invalid = clip.clone();
        invalid[field] = Value::Null;
        assert!(
            serde_json::from_value::<AutomationClip>(invalid)
                .unwrap_err()
                .to_string()
                .contains("unknown field"),
            "clip {field}"
        );
    }
    let node = document.data().instruments[0].patch.graph.nodes[0].id;
    assert!(
        serde_json::from_value::<RelativeTarget>(
            json!({"node":{"node":node,"parameter":"volume"}})
        )
        .is_err()
    );
    assert!(
        serde_json::from_value::<RelativeTarget>(
            json!({"absolute":{"owner":{"node":node},"parameter":"volume"}})
        )
        .is_err()
    );
    let mut invalid = document.candidate();
    let foreign_slot = invalid.automation_clips[0].node_slots[0].id;
    let lane = invalid.patterns[0]
        .automation
        .iter_mut()
        .find(|lane| matches!(lane.target, RelativeTarget::Node { .. }))
        .unwrap();
    lane.target = RelativeTarget::Node {
        slot: foreign_slot,
        parameter: key().into(),
    };
    let pattern_id = invalid.patterns[0].id;
    let clip_id = invalid.automation_clips[0].id;
    assert!(
        matches!(invalid.validate(&assets), Err(DocumentError::Reference { field, error: IdentityTableError::OwnerMismatch { entity, expected, actual } })
        if field == "clip_lane.slot" && entity == EntityIdentity::of(foreign_slot)
        && expected == EntityOwner::Entity(EntityIdentity::of(pattern_id))
        && actual == EntityOwner::Entity(EntityIdentity::of(clip_id)))
    );
}
