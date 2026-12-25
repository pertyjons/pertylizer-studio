//! Transport, sections and authored time ranges.
use super::*;

#[test]
fn transport_and_editor_intent_are_checked_without_host_timing_or_grid_clamping() {
    let (candidate, assets) = fixture();
    let document = candidate.validate(&assets).unwrap();
    assert_eq!(document.data().transport.default_tempo.as_f64(), 120.0);
    assert_eq!(
        document.data().transport.tempo_changes[0].bpm.as_f64(),
        90.0
    );
    assert_eq!(
        document.data().transport.tempo_changes[0].shape,
        TempoShape::LinearPeriod
    );
    assert!(!document.data().transport.loop_region.unwrap().enabled);
    let lanes = &document.data().editor.note_lanes;
    assert_eq!(lanes[0].lane.as_u8(), 0);
    assert_eq!(lanes[1].lane.as_u8(), 255);
    for invalid in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::from_bits(1)] {
        assert!(TempoBpm::try_from(invalid).is_err());
    }
    assert!(TempoBpm::try_from(f64::MAX).is_ok());
    assert!(BeatDenominator::try_from(3).is_ok());
    assert!(BeatDenominator::try_from(0).is_err());
    let mut invalid = document.candidate();
    invalid.transport.tempo_changes[1].at = SongTick::new(0);
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Transport(TransportError::ChangeOrder))
    ));
    let mut invalid = document.candidate();
    invalid.transport.loop_region.as_mut().unwrap().end = SongTick::new(0);
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Transport(TransportError::LoopOrder))
    ));
    let mut invalid = document.candidate();
    invalid.transport.sections[0].start = SongTick::new(u64::MAX);
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Transport(TransportError::SectionOverflow))
    ));
    let mut invalid = document.candidate();
    invalid.editor.note_lanes.push(invalid.editor.note_lanes[0]);
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::DuplicateNoteLane)
    ));
    let mut invalid = document.candidate();
    invalid.editor.row_grid.ticks_per_row = u64::MAX.try_into().unwrap();
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::EditorGridOverflow)
    ));
    let mut changed = document.candidate();
    changed.editor.note_lanes.clear();
    changed.editor.row_grid.rows = 1.try_into().unwrap();
    assert_eq!(
        changed.validate(&assets).unwrap().data().patterns,
        document.data().patterns
    );
}

#[test]
fn all_timeline_objects_reject_unknown_and_missing_fields() {
    let (candidate, _) = timeline_fixture();
    let complete = serde_json::to_value(candidate).unwrap();
    let mut paths = vec![];
    for section in [
        "patterns",
        "automation_clips",
        "placements",
        "transport",
        "editor",
    ] {
        object_paths(&complete[section], &format!("/{section}"), &mut paths);
    }
    for path in paths {
        let object = complete.pointer(&path).unwrap().as_object().unwrap();
        for field in object.keys() {
            let mut missing = complete.clone();
            missing
                .pointer_mut(&path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert!(
                serde_json::from_value::<ProjectCandidate>(missing).is_err(),
                "missing {path}/{field}"
            );
        }
        let mut unknown = complete.clone();
        unknown
            .pointer_mut(&path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("unknown".into(), json!(1));
        assert!(
            serde_json::from_value::<ProjectCandidate>(unknown).is_err(),
            "unknown {path}"
        );
    }
}

#[test]
fn track_pitch_is_relative_performance_and_dead_pattern_targets_are_rejected() {
    use perty_project::timeline::*;
    let (mut candidate, assets) = timeline_fixture();
    candidate.patterns[0].automation[0].target = RelativeTarget::ThisTrackPitch;
    let document = candidate.validate(&assets).unwrap();
    let placement = document.data().placements[0].id();
    let lane = document.data().patterns[0].automation[0].id;
    assert_eq!(
        document.resolve_clip_target(placement, lane).unwrap(),
        ClipTargetResolution::Resolved(ResolvedClipTarget::TrackPitch(
            document.data().tracks[0].id()
        ))
    );
    let mut invalid = document.candidate();
    invalid.patterns[0].automation[0].target = RelativeTarget::ThisTarget(key("frequency").into());
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Pattern(PatternError::Automation(
            TimelineError::PatternTarget
        )))
    ));
    let mut invalid = document.candidate();
    invalid.automation_clips[0].lanes[1].target =
        invalid.automation_clips[0].lanes[0].target.clone();
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Timeline(TimelineError::DuplicateTarget))
    ));
    let mut invalid = document.candidate();
    let authority = AllocationAuthority::open(invalid.allocation.clone());
    let mut batch = authority.begin();
    let mut duplicate = invalid.patterns[0].automation[0].clone();
    duplicate.id = mint(&mut batch);
    invalid.patterns[0].automation.push(duplicate);
    invalid.allocation = batch.candidate_snapshot(&authority).unwrap();
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Pattern(PatternError::Automation(
            TimelineError::DuplicateTarget
        )))
    ));
    // Resolve an actual concrete node through the reusable automation clip too.
    let node_lane = document.data().automation_clips[0].lanes[5].id;
    let Placement::Automation(p) = &document.data().placements[1] else {
        panic!()
    };
    assert_eq!(
        document.resolve_clip_target(p.id, node_lane).unwrap(),
        ClipTargetResolution::Resolved(ResolvedClipTarget::Node {
            node: p.node_bindings[0].node.unwrap(),
            parameter: key("level").into()
        })
    );
}

#[test]
fn timeline_kind_and_owned_reference_controls_reject_existing_foreign_entities() {
    let (candidate, assets) = timeline_fixture();
    let value = serde_json::to_value(&candidate).unwrap();
    for path in [
        "/placements/0/pattern/pattern",
        "/placements/0/pattern/track",
        "/placements/0/pattern/node_bindings/0/node",
        "/placements/0/pattern/node_bindings/0/slot",
        "/placements/1/automation/clip",
        "/patterns/0/note_order/0",
        "/patterns/0/automation/0/target/node/slot",
        "/editor/note_lanes/0/note",
    ] {
        let mut invalid = value.clone();
        *invalid.pointer_mut(path).unwrap() =
            json!(candidate.instruments[0].id.as_u64().to_string());
        let invalid: ProjectCandidate = serde_json::from_value(invalid).unwrap();
        assert!(
            matches!(
                invalid.validate(&assets),
                Err(DocumentError::Reference {
                    error: IdentityTableError::KindMismatch { .. },
                    ..
                })
            ),
            "{path}"
        );
    }
    let mut invalid = candidate.clone();
    let authority = AllocationAuthority::open(invalid.allocation.clone());
    let mut batch = authority.begin();
    let note_id = mint(&mut batch);
    let mut note = invalid.patterns[0].notes[0].clone();
    note.id = note_id;
    invalid.patterns.push(Pattern {
        id: mint(&mut batch),
        name: "Other pattern".into(),
        description: String::new(),
        length: ClipLength::try_from(960).unwrap(),
        notes: vec![note],
        note_order: vec![note_id],
        automation: vec![],
        node_slots: vec![],
        note_graph: None,
    });
    invalid.patterns[0].note_order[0] = note_id;
    invalid.allocation = batch.candidate_snapshot(&authority).unwrap();
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Reference {
            error: IdentityTableError::OwnerMismatch { .. },
            ..
        })
    ));
    let mut invalid = candidate;
    let perty_project::timeline::RelativeTarget::Node { slot, .. } =
        &mut invalid.patterns[0].automation[0].target
    else {
        panic!()
    };
    *slot = invalid.automation_clips[0].node_slots[0].id;
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Reference {
            error: IdentityTableError::OwnerMismatch { .. },
            ..
        })
    ));
}

#[test]
fn outgoing_period_ramps_baseline_zero_override_and_trailing_hold_are_explicit() {
    let (candidate, assets) = fixture();
    let document = candidate.validate(&assets).unwrap();
    let outgoing = document.tempo_segment_at(SongTick::new(0));
    assert_eq!(outgoing.initial.as_f64(), 90.0);
    assert_eq!(outgoing.final_tempo.as_f64(), 180.0);
    assert_eq!(outgoing.end, Some(SongTick::new(1920)));
    assert_eq!(outgoing.shape, TempoShape::LinearPeriod);
    assert_eq!(document.tempo_segment_at(SongTick::new(1919)), outgoing);
    let mut changed = document.candidate();
    changed.transport.tempo_changes[1].shape = TempoShape::LinearPeriod;
    let changed = changed.validate(&assets).unwrap();
    let trailing = changed.tempo_segment_at(SongTick::new(1920));
    assert_eq!(trailing.shape, TempoShape::Step);
    assert_eq!(trailing.initial, trailing.final_tempo);
    assert_eq!(trailing.end, None);
    let mut changed = document.candidate();
    changed.transport.tempo_changes[0].at = SongTick::new(100);
    let changed = changed.validate(&assets).unwrap();
    let baseline = changed.tempo_segment_at(SongTick::new(0));
    assert_eq!(baseline.initial.as_f64(), 120.0);
    assert_eq!(baseline.final_tempo.as_f64(), 120.0);
    assert_eq!(baseline.end, Some(SongTick::new(100)));
    assert_eq!(baseline.shape, TempoShape::Step);
}

#[test]
fn section_lengths_are_positive_and_chronological_order_preserves_equal_start_occurrences() {
    let (mut candidate, assets) = fixture();
    assert!(SectionLength::try_from(0).is_err());
    assert!(serde_json::from_str::<SectionLength>("0").is_err());
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let original = candidate.transport.sections[0].clone();
    let mut first = original.clone();
    first.id = mint(&mut batch);
    first.start = SongTick::new(960);
    let mut second = first.clone();
    second.id = mint(&mut batch);
    candidate.transport.sections = vec![first.clone(), second.clone(), original.clone()];
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let document = candidate.validate(&assets).unwrap();
    assert_eq!(
        document.data().transport.sections,
        vec![original, first, second]
    );
}
