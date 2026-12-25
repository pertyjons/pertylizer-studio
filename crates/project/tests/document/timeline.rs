//! Relative targets, placements and bindings.
use super::*;

pub(super) fn timeline_fixture() -> (ProjectCandidate, CanonicalAssets) {
    timeline_fixture_with_allocation(AllocationState::new(ProjectNamespace::from_bytes([7; 16])))
}
pub(super) fn timeline_fixture_with_allocation(
    allocation: AllocationState,
) -> (ProjectCandidate, CanonicalAssets) {
    let (candidate, assets) = fixture_with_allocation(allocation);
    add_timeline_fixture(candidate, assets)
}
pub(super) fn add_timeline_fixture(
    mut candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> (ProjectCandidate, CanonicalAssets) {
    use perty_project::timeline::*;
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let slot = mint(&mut batch);
    candidate.patterns[0].node_slots = vec![NodeBindingSlot {
        id: slot,
        name: "Tone".into(),
    }];
    candidate.patterns[0].automation = vec![ClipLane {
        id: mint(&mut batch),
        target: RelativeTarget::Node {
            slot,
            parameter: key("frequency").into(),
        },
        points: vec![ClipPoint {
            at: ClipTick::new(2000),
            value: unit(0.5),
            curve: AutomationCurve::Step,
        }],
    }];
    let clip_slot = mint(&mut batch);
    let clip = AutomationClip {
        id: mint(&mut batch),
        name: "Reusable automation".into(),
        description: "Relative paths".into(),
        length: ClipLength::try_from(960).unwrap(),
        node_slots: vec![NodeBindingSlot {
            id: clip_slot,
            name: "Tone".into(),
        }],
        lanes: [
            RelativeTarget::ThisTrackPerformanceMix(MixParameter::Volume),
            RelativeTarget::ThisSourceChannelMix(MixParameter::Pan),
            RelativeTarget::ThisSourceInstanceTrim,
            RelativeTarget::ThisSourcePatchTrim,
            RelativeTarget::ThisTarget(key("start_offset").into()),
            RelativeTarget::Node {
                slot: clip_slot,
                parameter: key("level").into(),
            },
        ]
        .into_iter()
        .map(|target| ClipLane {
            id: mint(&mut batch),
            target,
            points: vec![],
        })
        .collect(),
    };
    let node = candidate.instruments[0].patch.graph.nodes[0].id;
    candidate.placements = vec![
        Placement::Pattern(PatternPlacement {
            id: mint(&mut batch),
            pattern: candidate.patterns[0].id,
            track: candidate.tracks[0].id(),
            start: SongTick::new(0),
            length_override: None,
            loop_mode: LoopMode::Repeat,
            transpose: Transpose::try_from(Semitones::new(2.0).unwrap()).unwrap(),
            gain: gain(0.5),
            node_bindings: vec![NodeBinding {
                slot,
                node: Some(node),
            }],
        }),
        Placement::Automation(AutomationPlacement {
            id: mint(&mut batch),
            clip: clip.id,
            track: candidate.tracks[0].id(),
            start: SongTick::new(960),
            length_override: Some(TickSpan::new(0)),
            loop_mode: LoopMode::Clip,
            node_bindings: vec![NodeBinding {
                slot: clip_slot,
                node: Some(node),
            }],
        }),
        Placement::Automation(AutomationPlacement {
            id: mint(&mut batch),
            clip: clip.id,
            track: candidate.tracks[2].id(),
            start: SongTick::new(0),
            length_override: None,
            loop_mode: LoopMode::Repeat,
            node_bindings: vec![NodeBinding {
                slot: clip_slot,
                node: None,
            }],
        }),
    ];
    candidate.automation_clips = vec![clip];
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets)
}

#[test]
fn relative_targets_resolve_only_their_explicit_placement_context() {
    use perty_project::timeline::*;
    let (candidate, assets) = timeline_fixture();
    let document = candidate.validate(&assets).unwrap();
    let data = document.data();
    let placement = data.placements[1].id();
    let lanes = &data.automation_clips[0].lanes;
    let instrument = &data.instruments[0];
    let expected = [
        ResolvedClipTarget::TrackMix {
            track: data.tracks[0].id(),
            parameter: MixParameter::Volume,
        },
        ResolvedClipTarget::ChannelMix {
            channel: instrument.channel.id,
            parameter: MixParameter::Pan,
        },
        ResolvedClipTarget::InstanceTrim(instrument.id),
        ResolvedClipTarget::PatchTrim(instrument.patch.id),
    ];
    for (lane, expected) in lanes.iter().zip(expected) {
        assert_eq!(
            document.resolve_clip_target(placement, lane.id).unwrap(),
            ClipTargetResolution::Resolved(expected)
        );
    }
    assert_eq!(
        document
            .resolve_clip_target(placement, lanes[4].id)
            .unwrap(),
        ClipTargetResolution::Unavailable(BindingUnavailable::NoTrackTarget)
    );
    let control_placement = data.placements[2].id();
    let Track::Automation(track) = &data.tracks[2] else {
        panic!()
    };
    assert_eq!(
        document
            .resolve_clip_target(control_placement, lanes[4].id)
            .unwrap(),
        ClipTargetResolution::Resolved(ResolvedClipTarget::BoundTarget {
            owner: track.target.clone().unwrap(),
            parameter: key("start_offset").into()
        })
    );
    assert_eq!(
        document
            .resolve_clip_target(control_placement, lanes[0].id)
            .unwrap(),
        ClipTargetResolution::Unavailable(BindingUnavailable::NotInstrumentTrack)
    );
    assert_eq!(
        document.resolve_clip_target(placement, data.patterns[0].automation[0].id),
        Err(BindingLookupError::Lane)
    );
    let mut unbound = document.candidate();
    let Track::Instrument(track) = &mut unbound.tracks[0] else {
        panic!()
    };
    track.instrument = None;
    let unbound = unbound.validate(&assets).unwrap();
    assert!(matches!(
        unbound.resolve_clip_target(placement, lanes[2].id).unwrap(),
        ClipTargetResolution::Unavailable(BindingUnavailable::NoInstrument)
    ));
    // Track mix remains available without an instrument; no dummy source is created.
    assert!(matches!(
        unbound.resolve_clip_target(placement, lanes[0].id).unwrap(),
        ClipTargetResolution::Resolved(ResolvedClipTarget::TrackMix { .. })
    ));
}

#[test]
fn placement_bindings_are_total_owned_maps_and_unavailable_nodes_are_never_guessed() {
    use perty_project::timeline::*;
    let (candidate, assets) = timeline_fixture();
    let document = candidate.validate(&assets).unwrap();
    let mut invalid = document.candidate();
    let Placement::Pattern(placement) = &mut invalid.placements[0] else {
        panic!()
    };
    placement.node_bindings.clear();
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Timeline(TimelineError::Bindings))
    ));
    let mut invalid = document.candidate();
    let Placement::Pattern(placement) = &mut invalid.placements[0] else {
        panic!()
    };
    placement
        .node_bindings
        .push(placement.node_bindings[0].clone());
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Timeline(TimelineError::Bindings))
    ));
    let mut invalid = document.candidate();
    let Placement::Pattern(placement) = &mut invalid.placements[0] else {
        panic!()
    };
    placement.node_bindings[0].slot = invalid.automation_clips[0].node_slots[0].id;
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Reference { .. })
    ));
    let mut unavailable = document.candidate();
    let bus_node = unavailable.master.effects.nodes[0].id;
    let Placement::Pattern(placement) = &mut unavailable.placements[0] else {
        panic!()
    };
    placement.node_bindings[0].node = Some(bus_node);
    let unavailable = unavailable.validate(&assets).unwrap();
    assert!(
        matches!(unavailable.resolve_clip_target(unavailable.data().placements[0].id(), unavailable.data().patterns[0].automation[0].id).unwrap(), ClipTargetResolution::Unavailable(BindingUnavailable::DifferentSourceOwner { node, .. }) if node == bus_node)
    );
    let mut unassigned = document.candidate();
    let Placement::Pattern(placement) = &mut unassigned.placements[0] else {
        panic!()
    };
    placement.node_bindings[0].node = None;
    let unassigned = unassigned.validate(&assets).unwrap();
    assert!(matches!(
        unassigned
            .resolve_clip_target(
                unassigned.data().placements[0].id(),
                unassigned.data().patterns[0].automation[0].id
            )
            .unwrap(),
        ClipTargetResolution::Unavailable(BindingUnavailable::UnassignedNodeSlot(_))
    ));
}

#[test]
fn every_timeline_reference_is_censused_and_time_extents_do_not_saturate() {
    use perty_project::timeline::*;
    let (candidate, assets) = timeline_fixture();
    let document = candidate.validate(&assets).unwrap();
    let value = serde_json::to_value(&document).unwrap();
    let mut paths = vec![];
    for section in ["patterns", "automation_clips", "placements"] {
        numeric_string_paths(&value[section], &format!("/{section}"), &mut paths);
    }
    assert!(paths.len() >= 10);
    for path in paths {
        let mut invalid = value.clone();
        *invalid.pointer_mut(&path).unwrap() = json!(u64::MAX.to_string());
        let invalid: ProjectCandidate = serde_json::from_value(invalid).unwrap();
        assert!(
            matches!(
                invalid.validate(&assets),
                Err(DocumentError::Reference {
                    error: IdentityTableError::Missing(_),
                    ..
                })
            ),
            "{path}"
        );
    }
    let mut invalid = document.candidate();
    let Placement::Pattern(placement) = &mut invalid.placements[0] else {
        panic!()
    };
    placement.start = SongTick::new(u64::MAX);
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Timeline(TimelineError::EndOverflow))
    ));
    let mut invalid = document.candidate();
    let Placement::Pattern(placement) = &mut invalid.placements[0] else {
        panic!()
    };
    placement.track = invalid.tracks[2].id();
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Timeline(TimelineError::TrackKind))
    ));
    let mut invalid = document.candidate();
    let duplicate = invalid.patterns[0].automation[0].points[0].clone();
    invalid.patterns[0].automation[0].points.push(duplicate);
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Pattern(PatternError::Automation(
            TimelineError::PointOrder
        )))
    ));
}

#[test]
fn one_pattern_can_bind_two_instruments_without_capture_or_retargeting() {
    use perty_project::timeline::*;
    let (mut candidate, assets) = timeline_fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let mut second = candidate.instruments[0].clone();
    second.id = mint(&mut batch);
    second.patch.id = mint(&mut batch);
    second.patch.graph = graph(&mut batch);
    second.channel.id = mint(&mut batch);
    second.channel.inserts = graph(&mut batch);
    second.channel.insert_order = second
        .channel
        .inserts
        .nodes
        .iter()
        .map(|node| node.id)
        .collect();
    let second_node = second.patch.graph.nodes[0].id;
    let second_id = second.id;
    candidate.instruments.push(second);
    let Track::Instrument(track) = &mut candidate.tracks[1] else {
        panic!()
    };
    track.instrument = Some(second_id);
    let Placement::Pattern(first) = &candidate.placements[0] else {
        panic!()
    };
    let mut second = first.clone();
    second.id = mint(&mut batch);
    second.track = candidate.tracks[1].id();
    second.node_bindings[0].node = Some(second_node);
    let second_placement_id = second.id;
    candidate.placements.push(Placement::Pattern(second));
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let document = candidate.validate(&assets).unwrap();
    let lane = document.data().patterns[0].automation[0].id;
    assert_eq!(
        document
            .resolve_clip_target(second_placement_id, lane)
            .unwrap(),
        ClipTargetResolution::Resolved(ResolvedClipTarget::Node {
            node: second_node,
            parameter: key("frequency").into()
        })
    );
    let mut rebound = document.candidate();
    let Track::Instrument(track) = &mut rebound.tracks[0] else {
        panic!()
    };
    track.instrument = Some(second_id);
    let rebound = rebound.validate(&assets).unwrap();
    assert!(
        matches!(rebound.resolve_clip_target(rebound.data().placements[0].id(), lane).unwrap(), ClipTargetResolution::Unavailable(BindingUnavailable::DifferentSourceOwner { instrument, .. }) if instrument == second_id)
    );
    assert_eq!(rebound.data().patterns, document.data().patterns);
    assert_ne!(
        document.resolve_clip_target(document.data().placements[0].id(), lane),
        rebound.resolve_clip_target(rebound.data().placements[0].id(), lane)
    );
    let mut reordered = document.candidate();
    reordered.instruments.reverse();
    reordered.patterns[0].notes.reverse();
    reordered.placements.reverse();
    let reordered = reordered.validate(&assets).unwrap();
    assert_eq!(
        reordered.resolve_clip_target(second_placement_id, lane),
        document.resolve_clip_target(second_placement_id, lane)
    );
}
