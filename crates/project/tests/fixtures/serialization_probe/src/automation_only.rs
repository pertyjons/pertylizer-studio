//! Constructive normal-consumer checks for the automation-only authoring track.
use perty_project::{
    assets::CanonicalAssets,
    authoring::{
        AllocationAuthority, AllocationBatch,
        revision::{OpenInstanceCount, OpenInstanceRegistry, SnapshotEffect},
    },
    automation::{
        AbsoluteTarget, AutomationCurve, AutomationPoint, SongTick, TargetOwner,
        TrackAutomationLane, TrackLaneTarget,
    },
    document::{
        AutomationTrack, DocumentError, ProjectCandidate, ProjectDocument, Track, TrackMetadata,
    },
    identity::{AutomationLaneId, BusId, ChannelId, EntityKind, PersistentId},
    identity_table::{EntityIdentity, IdentityTableError},
    notes::ClipTick,
    patterns::ClipLength,
    sampling::UnitValue,
    timeline::{
        AutomationClip, AutomationPlacement, BindingUnavailable, ClipLane, ClipPoint,
        ClipTargetResolution, LoopMode, MixParameter, Placement, RelativeTarget,
        ResolvedClipTarget,
    },
    values::ParameterKey,
};
use serde_json::{Value, json};
fn mint<I: PersistentId>(batch: &mut AllocationBatch) -> I {
    batch.allocate().unwrap()
}
fn key() -> perty_project::parameter_reference::ParameterSelector {
    ParameterKey::try_from("volume".to_owned()).unwrap().into()
}
fn points() -> Vec<AutomationPoint> {
    vec![
        AutomationPoint {
            at: SongTick::new(0),
            value: UnitValue::try_from(0.25).unwrap(),
            curve: AutomationCurve::Step,
        },
        AutomationPoint {
            at: SongTick::new(960),
            value: UnitValue::try_from(0.75).unwrap(),
            curve: AutomationCurve::SCurve,
        },
    ]
}
fn fixture() -> ProjectDocument {
    let (mut data, assets) = super::canonical_fixture::fixture();
    data.patterns.clear();
    data.placements.clear();
    data.tracks.clear();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let track = mint(&mut batch);
    data.tracks.push(Track::Automation(AutomationTrack {
        id: track,
        metadata: TrackMetadata {
            name: "Control only".into(),
            description: "Authored prose: instrument channel meter mix sends".into(),
            color: serde_json::from_value(json!([1, 2, 3, 255])).unwrap(),
        },
        enabled: true,
        target: Some(TargetOwner::Bus(data.master.id)),
        automation: vec![
            TrackAutomationLane {
                id: mint(&mut batch),
                target: TrackLaneTarget::ThisTarget(key()),
                points: points(),
            },
            TrackAutomationLane {
                id: mint(&mut batch),
                target: TrackLaneTarget::Absolute(AbsoluteTarget {
                    owner: TargetOwner::Bus(data.master.id),
                    parameter: key(),
                }),
                points: points(),
            },
        ],
    }));
    let clip = mint(&mut batch);
    let lanes = [
        RelativeTarget::ThisTarget(key()),
        RelativeTarget::ThisSourceChannelMix(MixParameter::Volume),
        RelativeTarget::ThisTrackPerformanceMix(MixParameter::Volume),
    ]
    .into_iter()
    .map(|target| ClipLane {
        id: mint(&mut batch),
        target,
        points: points()
            .into_iter()
            .map(|p| ClipPoint {
                at: ClipTick::new(p.at.as_u64()),
                value: p.value,
                curve: p.curve,
            })
            .collect(),
    })
    .collect();
    data.automation_clips.push(AutomationClip {
        id: clip,
        name: "Reusable control".into(),
        description: String::new(),
        length: ClipLength::try_from(1920).unwrap(),
        node_slots: vec![],
        lanes,
    });
    data.placements
        .push(Placement::Automation(AutomationPlacement {
            id: mint(&mut batch),
            clip,
            track,
            start: SongTick::new(240),
            length_override: None,
            loop_mode: LoopMode::Clip,
            node_bindings: vec![],
        }));
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    data.validate(&assets).unwrap()
}
fn track(document: &ProjectDocument) -> &AutomationTrack {
    assert_eq!(document.data().tracks.len(), 1);
    let Track::Automation(track) = &document.data().tracks[0] else {
        panic!("automation-only track kind changed")
    };
    track
}
fn assert_no_audio_objects(document: &ProjectDocument) {
    let data = document.data();
    assert!(data.instruments.is_empty());
    assert!(data.returns.is_empty());
    assert!(data.master.effects.nodes.is_empty());
    assert!(data.master.effect_order.is_empty());
    assert!(data.patterns.is_empty());
    assert!(data.note_graphs.is_empty());
    let control = track(document);
    let closure = document
        .identity_table()
        .unwrap()
        .owned_closure([EntityIdentity::of(control.id)])
        .unwrap();
    let kinds: Vec<_> = closure.entities().map(|id| id.kind()).collect();
    assert_eq!(kinds.len(), 3);
    assert_eq!(kinds.iter().filter(|k| **k == EntityKind::Track).count(), 1);
    assert_eq!(
        kinds
            .iter()
            .filter(|k| **k == EntityKind::AutomationLane)
            .count(),
        2
    );
    let value = serde_json::to_value(&data.tracks[0]).unwrap();
    let fields: std::collections::BTreeSet<_> = value["automation"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        fields,
        ["id", "metadata", "enabled", "target", "automation"]
            .into_iter()
            .collect()
    );
    assert_eq!(control.automation[0].points, points());
    assert_eq!(control.automation[1].points, points());
}
fn assert_resolution(document: &ProjectDocument, bound: bool) {
    let data = document.data();
    let placement = data.placements[0].id();
    let lanes = &data.automation_clips[0].lanes;
    let expected = if bound {
        ClipTargetResolution::Resolved(ResolvedClipTarget::BoundTarget {
            owner: TargetOwner::Bus(data.master.id),
            parameter: key(),
        })
    } else {
        ClipTargetResolution::Unavailable(BindingUnavailable::NoTrackTarget)
    };
    assert_eq!(
        document
            .resolve_clip_target(placement, lanes[0].id)
            .unwrap(),
        expected
    );
    for lane in &lanes[1..] {
        assert_eq!(
            document.resolve_clip_target(placement, lane.id).unwrap(),
            ClipTargetResolution::Unavailable(BindingUnavailable::NotInstrumentTrack)
        );
    }
}
#[test]
fn automation_only_track_round_trips_real_control_without_audio_objects() {
    let original = fixture();
    for enabled in [false, true] {
        for bound in [false, true] {
            let mut data = original.candidate();
            let Track::Automation(control) = &mut data.tracks[0] else {
                panic!()
            };
            control.enabled = enabled;
            control.target = bound.then_some(TargetOwner::Bus(data.master.id));
            let document = data.validate(&CanonicalAssets::default()).unwrap();
            assert_no_audio_objects(&document);
            assert_resolution(&document, bound);
            assert_eq!(track(&document).enabled, enabled);
            let encoded = serde_json::to_vec(&document).unwrap();
            let candidate: ProjectCandidate = serde_json::from_slice(&encoded).unwrap();
            let restored = candidate.validate(&CanonicalAssets::default()).unwrap();
            assert_eq!(serde_json::to_vec(&restored).unwrap(), encoded);
            assert_no_audio_objects(&restored);
            assert_resolution(&restored, bound);
        }
    }
}
#[test]
fn automation_only_track_rejects_audio_fields_and_missing_target_entities() {
    let document = fixture();
    let value = serde_json::to_value(&document.data().tracks[0]).unwrap();
    for field in [
        "instrument",
        "channel",
        "mix",
        "sends",
        "meter",
        "mute",
        "solo",
    ] {
        let mut invalid = value.clone();
        invalid["automation"][field] = Value::Null;
        assert!(
            serde_json::from_value::<Track>(invalid)
                .unwrap_err()
                .to_string()
                .contains("unknown field"),
            "{field}"
        );
    }
    let mut missing = value;
    assert!(
        missing["automation"]
            .as_object_mut()
            .unwrap()
            .remove("target")
            .is_some()
    );
    assert!(
        serde_json::from_value::<Track>(missing)
            .unwrap_err()
            .to_string()
            .contains("missing field")
    );
    let mut data = document.candidate();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let absent_bus: BusId = mint(&mut batch);
    let absent_channel: ChannelId = mint(&mut batch);
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    for (target, expected, expected_field) in [
        (
            TargetOwner::Bus(absent_bus),
            EntityIdentity::of(absent_bus),
            "target.bus",
        ),
        (
            TargetOwner::Channel(absent_channel),
            EntityIdentity::of(absent_channel),
            "target.channel",
        ),
    ] {
        let mut invalid = data.clone();
        let Track::Automation(control) = &mut invalid.tracks[0] else {
            panic!()
        };
        control.target = Some(target);
        assert!(matches!(invalid.validate(&CanonicalAssets::default()),
            Err(DocumentError::Reference{field,error:IdentityTableError::Missing(id)})
            if field == expected_field && id == expected));
    }
}
#[test]
fn automation_only_target_edits_publish_without_allocating_audio_objects() {
    let document = fixture();
    let allocation = document.data().allocation.clone();
    let original_ids: Vec<AutomationLaneId> = track(&document)
        .automation
        .iter()
        .map(|lane| lane.id)
        .collect();
    let original_placement = document.data().placements[0].id();
    let original_clips = document.data().automation_clips.clone();
    let original_placements = document.data().placements.clone();
    let original_track = track(&document).id;
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let mut owner = registry
        .open_with(document.candidate(), CanonicalAssets::default(), |bytes| {
            bytes.fill(51);
            Ok(())
        })
        .unwrap();
    for (bound, enabled) in [(false, true), (true, false), (false, false), (true, true)] {
        let before = owner.snapshot();
        let mut candidate = before.document().candidate();
        let Track::Automation(control) = &mut candidate.tracks[0] else {
            panic!()
        };
        control.target = bound.then_some(TargetOwner::Bus(candidate.master.id));
        control.enabled = enabled;
        let staged = owner
            .prepare(
                before.revision().expected(),
                candidate,
                CanonicalAssets::default(),
            )
            .unwrap();
        let publication = owner.commit(staged).unwrap();
        assert_eq!(publication.effect(), SnapshotEffect::Published);
        let after = publication.snapshot().document();
        assert_no_audio_objects(after);
        assert_resolution(after, bound);
        assert_eq!(after.data().allocation, allocation);
        assert_eq!(after.data().automation_clips, original_clips);
        assert_eq!(after.data().placements, original_placements);
        assert_eq!(track(after).id, original_track);
        assert_eq!(
            track(after)
                .automation
                .iter()
                .map(|lane| lane.id)
                .collect::<Vec<_>>(),
            original_ids
        );
        assert_eq!(after.data().placements[0].id(), original_placement);
        assert_eq!(track(after).enabled, enabled);
    }
}
