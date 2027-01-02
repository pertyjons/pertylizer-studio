//! Exact scalars, references and target ownership.
use super::*;

pub(super) fn object_paths(value: &Value, path: &str, result: &mut Vec<String>) {
    match value {
        Value::Object(object) => {
            result.push(path.into());
            for (key, child) in object {
                object_paths(child, &format!("{path}/{key}"), result);
            }
        }
        Value::Array(array) => {
            for (index, child) in array.iter().enumerate() {
                object_paths(child, &format!("{path}/{index}"), result);
            }
        }
        _ => {}
    }
}

#[test]
fn every_populated_root_object_rejects_unknown_and_missing_fields() {
    let (candidate, _) = fixture();
    let complete = serde_json::to_value(candidate).unwrap();
    let mut paths = vec![];
    object_paths(&complete, "", &mut paths);
    assert!(paths.len() > 70);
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
            "unknown field {path}"
        );
    }
}

#[test]
fn exact_json_scalars_reach_nested_enums_without_lossy_buffering() {
    let (candidate, assets) = fixture();
    let encoded = serde_json::to_string(&candidate).unwrap();
    for (needle, replacement) in [
        (r#""volume":0.25"#, r#""volume":1.0000000000000001"#),
        (
            r#""start_offset":0.125"#,
            r#""start_offset":1.0000000000000001"#,
        ),
        (r#""pulse_width":0.3"#, r#""pulse_width":-1e-400"#),
        (r#""pan":-0.3"#, r#""pan":-1.0000000000000001"#),
        (r#""default_glide":0.2"#, r#""default_glide":-1e-400"#),
    ] {
        assert!(encoded.contains(needle), "{needle}");
        let invalid = encoded.replacen(needle, replacement, 1);
        assert!(
            serde_json::from_str::<ProjectCandidate>(&invalid).is_err(),
            "{replacement}"
        );
    }
    let restored: ProjectCandidate = serde_json::from_str(&encoded).unwrap();
    let _document = restored.validate(&assets).unwrap();
}

#[test]
fn strict_values_preserve_case_bits_and_physical_units_without_host_clamping() {
    for name in ["cutoff", "_local", "UpperCase2"] {
        assert_eq!(key(name).as_str(), name);
        assert_eq!(port(name).as_str(), name);
    }
    for name in ["", "1key", "two words", "node.key", "bad-key", "å"] {
        assert!(ParameterKey::try_from(name.to_owned()).is_err());
    }
    for invalid in ["0", r#""01""#, r#""+1""#, r#""18446744073709551616""#] {
        assert!(serde_json::from_str::<ProjectSeed>(invalid).is_err());
    }
    assert_eq!(
        serde_json::from_str::<ProjectSeed>(r#""0""#).unwrap(),
        ProjectSeed::new(0)
    );
    assert!(serde_json::from_str::<VoiceLimit>("0").is_err());
    assert_eq!(VoiceLimit::try_from(u32::MAX).unwrap().as_u32(), u32::MAX);
    assert!(serde_json::from_str::<GlideTime>("-0.1").is_err());
    assert!(serde_json::from_str::<Frequency>("0").is_err());
    assert!(serde_json::from_str::<CurveStrength>("-128").is_err());
    assert_eq!(
        serde_json::from_str::<CurveStrength>("127")
            .unwrap()
            .as_i8(),
        127
    );
    let negative = gain(-0.0);
    assert_eq!(negative, gain(0.0));
    assert_eq!(
        serde_json::from_str::<LinearGain>(&serde_json::to_string(&negative).unwrap()).unwrap(),
        negative
    );
    assert!(Gain::new(f32::NAN).is_err());
    assert!(Pan::try_from(f32::INFINITY).is_err());
    assert_eq!(
        serde_json::from_str::<Pan>("-0")
            .unwrap()
            .as_f32()
            .to_bits(),
        0.0_f32.to_bits()
    );
    assert_eq!(
        serde_json::from_str::<LinearGain>("-0e999999999999999999999").unwrap(),
        negative
    );
}

#[test]
fn target_ownership_points_and_candidate_identity_bounds_are_checked() {
    let (candidate, assets) = fixture();
    let document = candidate.validate(&assets).unwrap();
    let mut invalid = document.candidate();
    let Track::Instrument(track) = &mut invalid.tracks[0] else {
        panic!()
    };
    track.automation.push(TrackAutomationLane {
        id: document.data().automation[0].id,
        target: TrackLaneTarget::ThisTarget(key("volume").into()),
        points: points(),
    });
    invalid.automation.remove(0);
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Automation(_))
    ));
    let mut invalid = document.candidate();
    invalid.automation[0].points[1].at = SongTick::new(0);
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Automation(_))
    ));
    let mut invalid = document.candidate();
    let duplicate = invalid.editor.layouts[0].nodes[0].clone();
    invalid.editor.layouts[0].nodes.push(duplicate);
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::DuplicateNodeLayout)
    ));
    let mut invalid = document.candidate();
    invalid.editor.layouts[0].groups[0].id = GroupId::try_from(u64::MAX).unwrap();
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Identity(
            IdentityTableError::BeyondHighWater(_)
        ))
    ));
}

pub(super) fn numeric_string_paths(value: &Value, path: &str, result: &mut Vec<String>) {
    match value {
        Value::String(value) if value.parse::<EntityOrdinal>().is_ok() => {
            if !path.ends_with("/id") && path != "/seed" && path != "/allocation/high_water" {
                result.push(path.into());
            }
        }
        Value::Object(object) => {
            for (key, child) in object {
                numeric_string_paths(child, &format!("{path}/{key}"), result);
            }
        }
        Value::Array(array) => {
            for (index, child) in array.iter().enumerate() {
                numeric_string_paths(child, &format!("{path}/{index}"), result);
            }
        }
        _ => {}
    }
}

#[test]
fn every_populated_reference_field_participates_in_complete_root_validation() {
    let (mut candidate, assets) = fixture();
    // Populate branches absent from the basic fixture: absolute track-owned
    // targets, channel sidechain taps, and return sends. Musical topology
    // qualification (including cycles) is compiler work, not an entity census.
    let id = candidate.automation.remove(0).id;
    let node_id = candidate.instruments[0].patch.graph.nodes[0].id;
    let Track::Instrument(track) = &mut candidate.tracks[0] else {
        panic!()
    };
    track.automation.push(TrackAutomationLane {
        id,
        target: TrackLaneTarget::Absolute(AbsoluteTarget {
            owner: TargetOwner::Node(node_id),
            parameter: key("frequency").into(),
        }),
        points: points(),
    });
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let channel_id = candidate.instruments[0].channel.id;
    let return_id = candidate.returns[0].id;
    let mut channel_comp: perty_project::native::CompressorDefinition =
        serde_json::from_value(json!({"threshold":-18.0,"ratio":4.0,"knee":0.0,"detector":"Peak","attack":5.0,"release":80.0,"makeup":0.0,"mix":1.0,"detector_source":{"external":{"owner":{"channel":channel_id},"position":"post_effects"}},"sidechain_filter":120.0})).unwrap();
    channel_comp.detector_source = DetectorSource::External(AudioTap {
        owner: AudioTapOwner::Channel(channel_id),
        position: TapPosition::PostEffects,
    });
    let return_comp: perty_project::native::CompressorDefinition =
        serde_json::from_value(json!({"threshold":-18.0,"ratio":4.0,"knee":0.0,"detector":"Peak","attack":5.0,"release":80.0,"makeup":0.0,"mix":1.0,"detector_source":{"external":{"owner":{"bus":return_id},"position":"post_fader"}},"sidechain_filter":120.0})).unwrap();
    candidate.instruments[0]
        .channel
        .inserts
        .effects
        .push(Effect {
            node: GraphNode {
                id: mint(&mut batch),
                description: "Channel detector".into(),
                definition: NodeDefinition::Compressor(channel_comp),
            },
            bypassed: false,
        });
    candidate.master.effects.effects.push(Effect {
        node: GraphNode {
            id: mint(&mut batch),
            description: "Bus detector".into(),
            definition: NodeDefinition::Compressor(return_comp),
        },
        bypassed: false,
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    candidate.returns[0].sends.push(ReturnSend {
        target: return_id,
        level: unit(0.25),
        enabled: false,
    });
    let document = candidate.validate(&assets).unwrap();
    let value = serde_json::to_value(&document).unwrap();
    let mut paths = vec![];
    // The controlled fixture has no numeric free-text strings: all canonical
    // positive decimal strings outside declared IDs/allocation/seed are refs.
    // This is a fixture coverage oracle, never a production reference parser.
    numeric_string_paths(&value, "", &mut paths);
    assert!(paths.len() >= 30, "{paths:?}");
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
            "unvisited reference: {path}"
        );
    }
}

/// A part can go exactly when nothing else uses it.
#[test]
fn a_part_is_in_use_as_long_as_the_document_needs_it() {
    let (mut candidate, assets) = fixture();
    candidate.editor.layouts.clear();
    candidate.editor.note_lanes.clear();
    candidate.editor.focused_instrument = None;
    let mut seen = [0, 0];
    macro_rules! agree {
        ($list:ident, $id:expr) => {
            for index in 0..candidate.$list.len() {
                let id = $id(&candidate.$list[index]);
                let uses = candidate.uses(id).unwrap();
                assert!(uses.iter().all(|found| found.by != EntityIdentity::of(id)));
                let mut without = candidate.clone();
                drop(without.$list.remove(index));
                let missing = matches!(
                    without.validate(&assets),
                    Err(DocumentError::Reference {
                        error: IdentityTableError::Missing(_),
                        ..
                    })
                );
                assert_eq!(missing, !uses.is_empty(), "{id:?}: {uses:?}");
                seen[usize::from(missing)] += 1;
            }
        };
    }
    agree!(instruments, |entry: &InstrumentInstance| entry.id);
    agree!(tracks, |entry: &Track| entry.id());
    agree!(returns, |entry: &ReturnBus| entry.id);
    agree!(patterns, |entry: &Pattern| entry.id);
    agree!(placements, |entry: &perty_project::timeline::Placement| {
        entry.id()
    });
    agree!(
        mod_grids,
        |entry: &perty_project::mod_grid::ModGridDefinition| entry.data().id
    );
    agree!(note_graphs, |entry: &perty_project::note_grid::NoteGrid| {
        entry.id
    });
    assert!(seen.iter().all(|count| *count > 0), "{seen:?}");
}

#[test]
fn explicit_reference_absence_is_retained_without_inventing_an_owner() {
    let (mut candidate, assets) = fixture();
    candidate.editor.focused_instrument = None;
    candidate.instruments[0].performance.glide_override = None;
    candidate.instruments[0].performance.tuning = TuningSelection::ProjectDefault {};
    let Track::Instrument(track) = &mut candidate.tracks[0] else {
        panic!()
    };
    track.instrument = None;
    let Track::Automation(track) = &mut candidate.tracks[2] else {
        panic!()
    };
    track.target = None;
    let document = candidate.validate(&assets).unwrap();
    let encoded = serde_json::to_string(&document).unwrap();
    let restored = serde_json::from_str::<ProjectCandidate>(&encoded)
        .unwrap()
        .validate(&assets)
        .unwrap();
    assert_eq!(serde_json::to_string(&restored).unwrap(), encoded);
    assert_eq!(restored.data().editor.focused_instrument, None);
    assert!(matches!(
        restored.data().instruments[0].performance.tuning,
        TuningSelection::ProjectDefault {}
    ));
}

#[test]
fn sends_and_editor_intent_have_unambiguous_reference_keys() {
    let (candidate, assets) = fixture();
    let document = candidate.validate(&assets).unwrap();
    let mut invalid = document.candidate();
    let Track::Instrument(track) = &mut invalid.tracks[0] else {
        panic!()
    };
    let mut duplicate = track.sends[0].clone();
    duplicate.enabled = true;
    duplicate.pre_fader = !duplicate.pre_fader;
    track.sends.push(duplicate);
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::DuplicateSend { .. })
    ));
    let mut invalid = document.candidate();
    let target = invalid.returns[0].id;
    invalid.returns[0].sends = vec![
        ReturnSend {
            target,
            level: unit(0.25),
            enabled: false,
        },
        ReturnSend {
            target,
            level: unit(0.5),
            enabled: true,
        },
    ];
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::DuplicateSend { .. })
    ));
    let mut invalid = document.candidate();
    let authority = AllocationAuthority::open(invalid.allocation.clone());
    let mut batch = authority.begin();
    let mut duplicate = invalid.editor.layouts[0].clone();
    duplicate.id = mint(&mut batch);
    duplicate.groups.clear();
    duplicate.nodes[0].position = position(1234.0);
    invalid.editor.layouts.push(duplicate);
    invalid.allocation = batch.candidate_snapshot(&authority).unwrap();
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::DuplicateGraphLayout(_))
    ));
    for field in ["members", "inputs", "outputs"] {
        let mut invalid = document.candidate();
        let group = &mut invalid.editor.layouts[0].groups[0];
        match field {
            "members" => group.members.push(group.members[0]),
            "inputs" => {
                let mut port = group.inputs[0].clone();
                port.label = "Other display label".into();
                group.inputs.push(port);
            }
            "outputs" => {
                let mut port = group.outputs[0].clone();
                port.label = "Other display label".into();
                group.outputs.push(port);
            }
            _ => unreachable!(),
        }
        assert!(
            matches!(
                invalid.validate(&assets),
                Err(DocumentError::DuplicateGroupReference)
            ),
            "{field}"
        );
    }
}

#[test]
fn volumes_and_durations_are_unipolar_with_canonical_zero() {
    assert!(Gain::new(f32::NEG_INFINITY).is_err());
    for raw in [-3.0, -0.01] {
        assert!(LinearGain::try_from(Gain::new(raw).unwrap()).is_err());
    }
    for text in ["-3", "-0.1", "-1e-400"] {
        assert!(serde_json::from_str::<LinearGain>(text).is_err());
    }
    for text in ["-0", "-0.0", "-0e999999999999999999999"] {
        let gain: LinearGain = serde_json::from_str(text).unwrap();
        let time: GlideTime = serde_json::from_str(text).unwrap();
        assert_eq!(gain.as_gain().as_f32().to_bits(), 0.0_f32.to_bits());
        assert_eq!(time.as_seconds().as_f32().to_bits(), 0.0_f32.to_bits());
    }
    let time = GlideTime::try_from(Seconds::new(-0.0).unwrap()).unwrap();
    assert_eq!(time.as_seconds().as_f32().to_bits(), 0.0_f32.to_bits());
    let (candidate, _) = fixture();
    let encoded = serde_json::to_string(&candidate).unwrap();
    let needle = r#""volume":0.9"#;
    assert!(encoded.contains(needle));
    let invalid = encoded.replacen(needle, r#""volume":1.0000000000000001"#, 1);
    assert!(serde_json::from_str::<ProjectCandidate>(&invalid).is_err());
    let fm = BipolarAmount::try_from(-0.75).unwrap();
    assert_eq!(fm.as_bipolar().as_f32(), -0.75);
    assert!(serde_json::from_str::<BipolarAmount>("-1.0000000000000001").is_err());
    assert!(serde_json::from_str::<UnisonVoiceCount>("0").is_err());
}

#[test]
fn group_presentation_is_exclusive_and_exposes_only_its_own_members() {
    let (candidate, assets) = fixture();
    let document = candidate.validate(&assets).unwrap();
    let mut invalid = document.candidate();
    let authority = AllocationAuthority::open(invalid.allocation.clone());
    let mut batch = authority.begin();
    let mut second = invalid.editor.layouts[0].groups[0].clone();
    second.id = mint(&mut batch);
    second.position = position(999.0);
    second.collapsed = !second.collapsed;
    second.members.truncate(1);
    second.inputs.clear();
    second.outputs.clear();
    invalid.editor.layouts[0].groups.push(second);
    invalid.allocation = batch.candidate_snapshot(&authority).unwrap();
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::GroupMembershipConflict(_))
    ));
    let outside = document.data().instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|node| {
            !document.data().editor.layouts[0].groups[0]
                .members
                .contains(&node.id)
        })
        .unwrap()
        .id;
    for input in [true, false] {
        let mut invalid = document.candidate();
        let group = &mut invalid.editor.layouts[0].groups[0];
        if input {
            group.inputs[0].node = outside;
        } else {
            group.outputs[0].node = outside;
        }
        assert!(
            matches!(invalid.validate(&assets), Err(DocumentError::ExposedPortNotMember { node, .. }) if node == outside)
        );
    }
}

#[test]
fn neutral_pattern_storage_order_is_independent_from_authored_tie_order() {
    let (candidate, assets) = fixture();
    let mut reordered = candidate.clone();
    reordered.patterns[0].notes.reverse();
    let original = candidate.validate(&assets).unwrap();
    let reordered = reordered.validate(&assets).unwrap();
    assert_eq!(original, reordered);
    let pattern = &original.data().patterns[0];
    assert_eq!(pattern.length.as_u64(), 960);
    assert!(pattern.notes.iter().all(|note| note.start.as_u64() == 1920));
    assert_eq!(pattern.notes[0].duration, Some(TickSpan::new(0)));
    assert_eq!(pattern.notes[1].duration, None);
    assert_eq!(pattern.note_order[0], pattern.notes[1].id);
    let mut changed_order = original.candidate();
    changed_order.patterns[0].note_order.reverse();
    assert_ne!(changed_order.validate(&assets).unwrap(), original);
    for order in [vec![], vec![pattern.notes[0].id; 2]] {
        let mut invalid = original.candidate();
        invalid.patterns[0].note_order = order;
        assert!(matches!(
            invalid.validate(&assets),
            Err(DocumentError::Pattern(PatternError::NoteOrder))
        ));
    }
    let mut invalid = original.candidate();
    invalid.patterns[0].notes[0].start = ClipTick::new(u64::MAX);
    invalid.patterns[0].notes[0].duration = Some(TickSpan::new(1));
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Pattern(PatternError::Note(
            NoteError::EndOverflow
        )))
    ));
}

#[test]
fn asset_backed_nodes_protect_referenced_samples_and_validate_regions() {
    use perty_project::sampling::{SampleFrame, SampleRegion, SamplingError};
    let (mut candidate, assets) = fixture();
    let sample_id = candidate.sampling.samples()[0].id();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();

    let granular: perty_project::native::GranularOscDefinition = serde_json::from_value(json!({
        "grain_size": 50.0,
        "density": 0.5,
        "position": 0.0,
        "pos_spread": 0.1,
        "pitch_spread": 0.0,
        "pan_spread": 0.0,
        "freeze": false,
        "window": "Hann",
        "source": {"sample": {"sample": sample_id, "region": null, "root_key": 60}},
        "level": 1.0,
        "glide_time": 0.0,
        "pitch_tracking": true,
        "direction": "Forward",
        "scan_rate": 1.0
    }))
    .unwrap();
    let wavetable: perty_project::native::WavetableOscillatorDefinition =
        serde_json::from_value(json!({
            "source": {"sample": {"sample": sample_id, "frame_size": 64}},
            "position": 0.0,
            "warp_mode": "None",
            "warp_amount": 0.0,
            "detune": 0.0,
            "octave": 0,
            "level": 0.8,
            "glide_time": 0.0
        }))
        .unwrap();
    let convolver: perty_project::native::ConvolverDefinition = serde_json::from_value(json!({
        "source": {"sample": {"sample": sample_id, "region": null, "normalize": true}},
        "mix": 0.5,
        "pre_delay": 0.0,
        "decay": 1.0,
        "brightness": 0.8,
        "dynamic": 0.0
    }))
    .unwrap();

    let g_id = mint(&mut batch);
    let w_id = mint(&mut batch);
    let c_id = mint(&mut batch);
    candidate.instruments[0].patch.graph.nodes.push(GraphNode {
        id: g_id,
        description: "Sample granular".into(),
        definition: NodeDefinition::GranularOsc(granular),
    });
    candidate.instruments[0].patch.graph.nodes.push(GraphNode {
        id: w_id,
        description: "Sample wavetable".into(),
        definition: NodeDefinition::WavetableOscillator(wavetable),
    });
    candidate.master.effects.effects.push(Effect {
        node: GraphNode {
            id: c_id,
            description: "Sample convolver".into(),
            definition: NodeDefinition::Convolver(convolver),
        },
        bypassed: false,
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();

    let document = candidate.clone().validate(&assets).unwrap();
    let uses = document.candidate().uses(sample_id).unwrap();
    let node_sample_uses: Vec<_> = uses.iter().filter(|u| u.field == "node.sample").collect();
    assert_eq!(
        node_sample_uses.len(),
        3,
        "all 3 asset-backed nodes must report node.sample references: {uses:?}"
    );
    assert!(
        node_sample_uses
            .iter()
            .any(|u| u.by == EntityIdentity::of(document.data().instruments[0].id))
    );
    assert!(
        node_sample_uses
            .iter()
            .any(|u| u.by == EntityIdentity::of(document.data().master.id))
    );

    // Deleting the referenced sample (when only an asset-backed node references it) must fail
    // with Missing on `node.sample` for each of GranularOsc, WavetableOscillator, and Convolver.
    let mut without_sample = document.candidate();
    without_sample.sampling = perty_project::sampling::SamplingData::new(vec![], vec![]).unwrap();
    without_sample.instruments.retain(|_| true);
    for inst in &mut without_sample.instruments {
        inst.patch
            .graph
            .nodes
            .retain(|n| !matches!(n.definition, NodeDefinition::Sampler(_)));
    }
    assert!(matches!(
        without_sample.validate(&assets),
        Err(DocumentError::Reference {
            field: "node.sample",
            error: IdentityTableError::Missing(_),
        })
    ));

    // Out-of-bounds SampleRegion on Convolver must be refused cleanly during validation.
    let mut bad_region = document.candidate();
    if let NodeDefinition::Convolver(conv) = &mut bad_region
        .master
        .effects
        .effects
        .last_mut()
        .unwrap()
        .node
        .definition
    {
        conv.source = perty_project::native::IrSource::Sample {
            sample: sample_id,
            region: Some(
                SampleRegion::new(SampleFrame::new(0), SampleFrame::new(999_999)).unwrap(),
            ),
            normalize: true,
        };
    }
    assert!(matches!(
        bad_region.validate(&assets),
        Err(DocumentError::Sampling(SamplingError::RegionOutsideSource))
    ));

    // Duration limits on Convolver (> 4 s) and Granular (> 120 s) are refused cleanly.
    let rate_1khz = SourceSampleRate::try_from(DeviceSampleRate::new(1_000).unwrap()).unwrap();
    let mut long_ir = document.candidate();
    let mut long_assets = assets.clone();
    let five_sec_frames = 5_000_u64;
    let long_pcm = long_assets
        .insert(
            CanonicalAsset::from_pcm(
                PcmShape::new(
                    rate_1khz,
                    SourceChannelCount::try_from(1).unwrap(),
                    SourceFrameCount::try_from(five_sec_frames).unwrap(),
                ),
                &vec![0.0; five_sec_frames as usize],
            )
            .unwrap(),
        )
        .unwrap();
    let long_sample_id = long_ir.sampling.samples()[0].id();
    let long_sample = SampleAsset::new(
        long_sample_id,
        "Five second IR".into(),
        String::new(),
        long_pcm,
        SampleDefaults::new(None, None, None).unwrap(),
        SampleSource::new(SampleOrigin::Recorded {}, None),
    );
    long_ir.sampling =
        SamplingData::new(vec![long_sample], long_ir.sampling.maps().to_vec()).unwrap();
    assert!(matches!(
        long_ir.validate(&long_assets),
        Err(DocumentError::SampleLengthLimit {
            kind: "convolver impulse response",
            ..
        })
    ));

    let mut long_granular = document.candidate();
    // Point convolver back at a Generated IR so only GranularOsc uses the 61-second sample.
    if let NodeDefinition::Convolver(conv) = &mut long_granular
        .master
        .effects
        .effects
        .last_mut()
        .unwrap()
        .node
        .definition
    {
        conv.source =
            perty_project::native::IrSource::Generated(perty_core::effects::ImpulseResponse::Room);
    }
    let mut long_gran_assets = assets.clone();
    let too_long_gran_frames = 121_000_u64;
    let long_gran_pcm = long_gran_assets
        .insert(
            CanonicalAsset::from_pcm(
                PcmShape::new(
                    rate_1khz,
                    SourceChannelCount::try_from(1).unwrap(),
                    SourceFrameCount::try_from(too_long_gran_frames).unwrap(),
                ),
                &vec![0.0; too_long_gran_frames as usize],
            )
            .unwrap(),
        )
        .unwrap();
    let long_gran_sample = SampleAsset::new(
        long_sample_id,
        "Over-limit granular".into(),
        String::new(),
        long_gran_pcm,
        SampleDefaults::new(None, None, None).unwrap(),
        SampleSource::new(SampleOrigin::Recorded {}, None),
    );
    long_granular.sampling = SamplingData::new(
        vec![long_gran_sample],
        long_granular.sampling.maps().to_vec(),
    )
    .unwrap();
    assert!(matches!(
        long_granular.validate(&long_gran_assets),
        Err(DocumentError::SampleLengthLimit {
            kind: "granular sample",
            ..
        })
    ));

    // Strict serde refusals for the three tagged source enums and WavetableFrameSize.
    use perty_project::native::{GranularSource, IrSource, WavetableFrameSize, WavetableSource};
    // Missing required `region` field (must not default to None):
    assert!(
        serde_json::from_value::<GranularSource>(json!({
            "sample": {"sample": sample_id, "root_key": 60}
        }))
        .is_err()
    );
    assert!(
        serde_json::from_value::<IrSource>(json!({
            "sample": {"sample": sample_id, "normalize": true}
        }))
        .is_err()
    );
    // Unknown field rejected on all three:
    assert!(
        serde_json::from_value::<GranularSource>(json!({
            "sample": {"sample": sample_id, "region": null, "root_key": 60, "extra": 1}
        }))
        .is_err()
    );
    assert!(
        serde_json::from_value::<IrSource>(json!({
            "sample": {"sample": sample_id, "region": null, "normalize": true, "extra": 1}
        }))
        .is_err()
    );
    assert!(
        serde_json::from_value::<WavetableSource>(json!({
            "sample": {"sample": sample_id, "frame_size": 256, "extra": 1}
        }))
        .is_err()
    );
    // Invalid WavetableFrameSize values (non-pow2 or out of 64..=2048):
    for bad in [0_u16, 32, 63, 100, 300, 4096] {
        assert!(WavetableFrameSize::try_from(bad).is_err(), "{bad}");
        assert!(
            serde_json::from_value::<WavetableSource>(json!({
                "sample": {"sample": sample_id, "frame_size": bad}
            }))
            .is_err(),
            "{bad}"
        );
    }
}
