//! Recorded PCM insertion uses the ordinary atomic candidate and asset bank.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;
#[path = "support/sample_map_fixture.rs"]
mod sampling_fixture;
use perty_core::{Cents, DeviceSampleRate, Gain, MidiNote};
use perty_project::{
    assets::{CanonicalAsset, PcmShape, SourceChannelCount, SourceFrameCount, SourceSampleRate},
    authoring::{
        operations::*,
        revision::{OpenInstanceCount, OpenInstanceRegistry},
    },
    automation::SongTick,
    document::{InstrumentCategory, Track},
    graph::NodeDefinition,
    notes::{ClipTick, NoteVelocity},
    patterns::ClipLength,
    sampling::{
        SampleDefaults, SampleFrame, SampleOrigin, SampleRegion, SampleZoneSettings, UnitValue,
        ZoneFineTune, ZoneGain, ZoneSelection,
    },
    timeline::{LoopMode, Placement},
};
fn limits() -> ApplicationLimits {
    ApplicationLimits {
        operations: OperationCount::new(1),
        document_bytes: DocumentByteCount::new(1_000_000),
        history_units: HistoryUnitCount::new(16),
        history_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
        restoration_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
        retained_asset_bytes: RetainedAssetByteCount::new(1_000_000),
        preparation_bytes: PreparationByteCount::new(4_000_000),
        copy_entities: perty_project::authoring::copy::CopyEntityCount::new(4096),
        copy_choices: perty_project::authoring::copy::CopyChoiceCount::new(4096),
    }
}
fn open(limits: ApplicationLimits) -> ApplicationCore {
    let (candidate, assets) = canonical_fixture::fixture();
    ApplicationCore::new(
        OpenInstanceRegistry::new(OpenInstanceCount::new(1))
            .open(candidate, assets)
            .unwrap(),
        limits,
    )
    .unwrap()
}
fn samples() -> [f32; 16] {
    [
        0.1, -0.0, 0.2, -0.2, 0.3, -0.3, 0.0, -0.4, 0.5, -0.5, 0.6, -0.6, 0.7, -0.7, 0.8, -0.8,
    ]
}
fn pcm() -> CanonicalAsset {
    CanonicalAsset::from_pcm(
        PcmShape::new(
            SourceSampleRate::try_from(DeviceSampleRate::new(48_000).unwrap()).unwrap(),
            SourceChannelCount::try_from(2).unwrap(),
            SourceFrameCount::try_from(8).unwrap(),
        ),
        &samples(),
    )
    .unwrap()
}
fn draft(core: &ApplicationCore) -> RecordedAudioDraft {
    let (data, _) = sampling_fixture::fixture();
    let old = data.sampling.maps()[0].zones()[0].settings();
    RecordedAudioDraft {
        sample: RecordedSampleDraft {name: "Original take".into(), description: "Unmonitored stereo input".into(), defaults: SampleDefaults::new(Some(MidiNote::A4), Some(SampleRegion::new(SampleFrame::new(1), SampleFrame::new(7)).unwrap()), None).unwrap()},
        map: OneZoneMapDraft {name: "Exact explicit map".into(), selection: ZoneSelection::FirstMatch, settings: SampleZoneSettings::new(old.keys(), old.velocities(), MidiNote::A4, ZoneFineTune::try_from(Cents::new(12.0).unwrap()).unwrap(), SampleRegion::new(SampleFrame::new(1), SampleFrame::new(7)).unwrap(), None, ZoneGain::try_from(Gain::new(0.7).unwrap()).unwrap()).unwrap()},
        sampler: RecordedSamplerDraft {
            name: "Take instrument".into(), description: "Owned fresh sampler".into(), category: InstrumentCategory::Fx, color: None,
            performance: serde_json::from_value(serde_json::json!({"midi_channel":{"omni":{}},"key_range":{"low":0,"high":127},"transpose":0.0,"max_voices":2,"allocation_mode":"polyphonic","stealing_strategy":"none","oversampling":"one","unison_detune":0.0,"unison_spread":0.0,"velocity_amp_sensitivity":1.0,"velocity_filter_sensitivity":0.0,"tuning":{"kind":"project_default"},"preview_octave":0,"glide_override":null,"sidechain":null})).unwrap(),
            trim: perty_project::values::LinearGain::try_from(Gain::new(0.9).unwrap()).unwrap(),
            patch: serde_json::from_value(serde_json::json!({"name":"Take patch","version":"1","description":"Preserved","notes":null,"author":null,"color":null,"tags":["recorded"]})).unwrap(),
            patch_trim: perty_project::values::LinearGain::try_from(Gain::new(0.8).unwrap()).unwrap(), node_description: "Source sampler".into(),
            parameters: SamplerParameters {pitch_tracking: false, level: perty_project::values::LinearGain::try_from(Gain::new(0.75).unwrap()).unwrap(), play_mode: perty_project::choices::SamplerPlayMode::Sustain, direction: perty_project::choices::PlayDirection::Reverse, velocity_sensitivity: UnitValue::try_from(0.6).unwrap(), fine_tune: perty_project::values::AuthoredCents::try_from(Cents::new(-3.0).unwrap()).unwrap(), start_offset: UnitValue::try_from(0.25).unwrap()},
            channel: serde_json::from_value(serde_json::json!({"volume":0.7,"pan":0.2,"mute":false})).unwrap(),
        },
        trigger: RecordedAudioTrigger {name: "Take trigger".into(), description: "Neutral root note".into(), start: SongTick::new(120), length: ClipLength::try_from(240).unwrap(), velocity: NoteVelocity::new(UnitValue::MAX)},
        track: core.snapshot().document().data().tracks[0].id(), mode: NoteCommitMode::Overdub,
    }
}
fn edit(draft: RecordedAudioDraft) -> AtomicEdit {
    AtomicEdit::single(ProjectOperation::InsertRecordedSampler(Box::new(
        InsertRecordedSampler::new(pcm(), draft).unwrap(),
    )))
}
fn execute(core: &mut ApplicationCore, edit: AtomicEdit) -> OperationResult {
    core.execute(core.snapshot().revision().expected(), edit)
        .unwrap()
}
#[test]
fn all_records_and_exact_original_pcm_publish_in_one_revision_with_complete_settings() {
    let mut core = open(limits());
    let before = core.snapshot();
    let draft = draft(&core);
    let result = execute(&mut core, edit(draft.clone()));
    assert_eq!(
        result.effect(),
        OperationEffect::Complete,
        "{:?}",
        result.diagnostics()
    );
    assert_eq!(result.compile_impact(), CompileImpact::Plan);
    assert_eq!(core.history().len(), 1);
    assert_eq!(result.created().len(), 12);
    let snapshot = core.snapshot();
    let data = snapshot.document().data();
    assert_eq!(
        data.patterns.len(),
        before.document().data().patterns.len() + 1
    );
    assert_eq!(
        data.placements.len(),
        before.document().data().placements.len() + 1
    );
    assert!(
        before
            .document()
            .data()
            .placements
            .iter()
            .all(|old| data.placements.contains(old))
    );
    let sample = &data.sampling.samples()[0];
    assert_eq!(sample.name(), draft.sample.name);
    assert_eq!(sample.description(), draft.sample.description);
    assert_eq!(sample.defaults(), draft.sample.defaults);
    assert_eq!(sample.source().origin(), &SampleOrigin::Recorded {});
    assert_eq!(sample.source().original_bytes(), None);
    let asset = snapshot.assets().iter().next().unwrap();
    assert_eq!(asset.bytes(), pcm().bytes());
    let bits: Vec<_> = asset.bytes()[24..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect();
    assert_eq!(bits, samples().map(f32::to_bits));
    let map = &data.sampling.maps()[0];
    assert_eq!(map.name(), draft.map.name);
    assert_eq!(map.selection(), draft.map.selection);
    assert_eq!(map.zones()[0].settings(), draft.map.settings);
    assert_eq!(map.zones()[0].sample(), sample.id());
    let instrument = &data.instruments[0];
    let requested = &draft.sampler;
    assert_eq!(instrument.name, requested.name);
    assert_eq!(instrument.description, requested.description);
    assert_eq!(instrument.category, requested.category);
    assert_eq!(instrument.color, requested.color);
    assert_eq!(instrument.performance, requested.performance);
    assert_eq!(instrument.trim, requested.trim);
    assert_eq!(instrument.patch.metadata, requested.patch);
    assert_eq!(instrument.patch.output_trim, requested.patch_trim);
    assert_eq!(instrument.channel.mix, requested.channel);
    assert!(instrument.channel.inserts.nodes.is_empty());
    assert!(instrument.channel.insert_order.is_empty());
    let node = &instrument.patch.graph.nodes[0];
    assert_eq!(node.description, requested.node_description);
    let NodeDefinition::Sampler(node) = &node.definition else {
        panic!()
    };
    assert_eq!(node.map, map.id());
    let parameters = &requested.parameters;
    assert_eq!(
        (
            node.pitch_tracking,
            node.level,
            node.play_mode,
            node.direction,
            node.velocity_sensitivity,
            node.fine_tune,
            node.start_offset
        ),
        (
            parameters.pitch_tracking,
            parameters.level,
            parameters.play_mode,
            parameters.direction,
            parameters.velocity_sensitivity,
            parameters.fine_tune,
            parameters.start_offset
        )
    );
    let Track::Instrument(track) = &data.tracks[0] else {
        panic!()
    };
    let Track::Instrument(old) = &before.document().data().tracks[0] else {
        panic!()
    };
    assert_eq!(track.instrument, Some(instrument.id));
    assert_eq!(
        (&track.metadata, &track.mix, &track.sends, &track.automation),
        (&old.metadata, &old.mix, &old.sends, &old.automation)
    );
    let pattern = data
        .patterns
        .iter()
        .find(|p| p.name == draft.trigger.name)
        .unwrap();
    assert_eq!(pattern.description, draft.trigger.description);
    assert_eq!(pattern.length, draft.trigger.length);
    assert!(
        pattern.note_graph.is_none()
            && pattern.node_slots.is_empty()
            && pattern.automation.is_empty()
    );
    let note = &pattern.notes[0];
    assert_eq!(note.start, ClipTick::new(0));
    assert_eq!(note.pitch, draft.map.settings.root_key());
    assert_eq!(
        note.duration.unwrap().as_u64(),
        draft.trigger.length.as_u64()
    );
    assert_eq!(note.velocity, draft.trigger.velocity);
    assert!(
        !note.legato
            && note.glide.is_none()
            && note.expression.is_none()
            && note.ornament.is_none()
            && note.note_graph.is_none()
    );
    let placement = data
        .placements
        .iter()
        .find_map(|p| match p {
            Placement::Pattern(p) if p.pattern == pattern.id => Some(p),
            _ => None,
        })
        .unwrap();
    assert_eq!(placement.track, draft.track);
    assert_eq!(placement.start, draft.trigger.start);
    assert_eq!(placement.loop_mode, LoopMode::Clip);
    assert!(placement.length_override.is_none() && placement.node_bindings.is_empty());
    assert_eq!(
        serde_json::to_value(placement.transpose).unwrap(),
        serde_json::json!(0.0)
    );
    assert_eq!(
        serde_json::to_value(placement.gain).unwrap(),
        serde_json::json!(1.0)
    );
}

fn assert_unchanged(
    core: &ApplicationCore,
    before: &perty_project::authoring::revision::ProjectSnapshot,
) {
    assert_eq!(core.snapshot().revision(), before.revision());
    assert_eq!(core.snapshot().document().data(), before.document().data());
    assert_eq!(
        core.snapshot().assets().iter().count(),
        before.assets().iter().count()
    );
}
#[test]
fn overflow_invalid_region_and_capacity_refusals_publish_nothing() {
    for fault in 1..6 {
        let mut bound = limits();
        if fault == 3 {
            bound.retained_asset_bytes = RetainedAssetByteCount::new(1);
        }
        if fault == 4 {
            bound.history_units = HistoryUnitCount::new(0);
        }
        if fault == 5 {
            bound.preparation_bytes = PreparationByteCount::new(1);
        }
        let mut core = open(bound);
        let before = core.snapshot();
        let mut draft = draft(&core);
        if fault == 1 {
            draft.trigger.start = SongTick::new(u64::MAX);
        }
        if fault == 2 {
            let old = draft.map.settings;
            draft.map.settings = SampleZoneSettings::new(
                old.keys(),
                old.velocities(),
                old.root_key(),
                old.fine_tune(),
                SampleRegion::new(SampleFrame::new(1), SampleFrame::new(9)).unwrap(),
                old.loop_region(),
                old.gain(),
            )
            .unwrap();
        }
        let result = execute(&mut core, edit(draft));
        assert_eq!(result.effect(), OperationEffect::None, "fault {fault}");
        assert!(result.created().is_empty());
        assert!(!result.diagnostics().is_empty());
        assert_unchanged(&core, &before);
        assert!(core.history().is_empty());
    }
}
#[test]
fn bound_track_refuses_without_rebinding_or_asset_admission() {
    let mut core = open(limits());
    let draft = draft(&core);
    assert_eq!(
        execute(&mut core, edit(draft.clone())).effect(),
        OperationEffect::Complete
    );
    let before = core.snapshot();
    let result = execute(&mut core, edit(draft.clone()));
    assert_eq!(result.effect(), OperationEffect::None);
    assert!(result.diagnostics()[0].message.contains("unbound"));
    assert_unchanged(&core, &before);
    let result = execute(
        &mut core,
        AtomicEdit::single(ProjectOperation::Delete(DeleteEntity::Track(draft.track))),
    );
    // The existing placements protect the track from dangling references.
    assert_eq!(result.effect(), OperationEffect::None);
    assert_unchanged(&core, &before);
}
#[test]
fn prepared_import_cannot_publish_after_an_intervening_edit_and_clone_is_no_retry_key() {
    let mut core = open(limits());
    let original = core.snapshot();
    let request = edit(draft(&core));
    let prepared = core
        .prepare(original.revision().expected(), request.clone())
        .unwrap();
    assert_unchanged(&core, &original);
    let pattern = &original.document().data().patterns[0];
    assert_eq!(
        execute(
            &mut core,
            AtomicEdit::single(ProjectOperation::SetNotePitch {
                pattern: pattern.id,
                note: pattern.notes[0].id,
                pitch: MidiNote::A4
            })
        )
        .effect(),
        OperationEffect::Complete
    );
    let edited = core.snapshot();
    let OperationReservation::Refused(result) = core.reserve(prepared) else {
        panic!()
    };
    assert_eq!(result.effect(), OperationEffect::None);
    assert_eq!(result.diagnostics()[0].code, DiagnosticCode::StaleRevision);
    assert_unchanged(&core, &edited);
    assert_eq!(
        execute(&mut core, request.clone()).effect(),
        OperationEffect::Complete
    );
    let committed = core.snapshot();
    assert_eq!(execute(&mut core, request).effect(), OperationEffect::None);
    assert_unchanged(&core, &committed);
    assert_eq!(core.history().len(), 2);
}
#[test]
fn compound_request_refuses_instead_of_leaking_private_dependency_positions() {
    let mut bound = limits();
    bound.operations = OperationCount::new(2);
    let mut core = open(bound);
    let before = core.snapshot();
    let request = ProjectOperation::InsertRecordedSampler(Box::new(
        InsertRecordedSampler::new(pcm(), draft(&core)).unwrap(),
    ));
    let result = execute(&mut core, AtomicEdit::new(vec![request.clone(), request]));
    assert_eq!(result.effect(), OperationEffect::None);
    assert!(
        result.diagnostics()[0]
            .message
            .contains("sole atomic operation")
    );
    assert_unchanged(&core, &before);
}

#[test]
fn missing_and_automation_tracks_are_not_inferred_or_retyped() {
    let original = open(limits());
    let draft = draft(&original);
    for wrong_role in [false, true] {
        let mut data = original.snapshot().document().candidate();
        let Track::Instrument(track) = data.tracks.remove(0) else {
            panic!()
        };
        data.placements.clear();
        if wrong_role {
            data.tracks.push(Track::Automation(
                perty_project::document::AutomationTrack {
                    id: track.id,
                    metadata: track.metadata,
                    enabled: true,
                    target: None,
                    automation: vec![],
                },
            ));
        }
        let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
            .open(data, perty_project::assets::CanonicalAssets::default())
            .unwrap();
        let mut core = ApplicationCore::new(owner, limits()).unwrap();
        let before = core.snapshot();
        let result = execute(&mut core, edit(draft.clone()));
        assert_eq!(result.effect(), OperationEffect::None);
        assert!(result.created().is_empty());
        assert_unchanged(&core, &before);
        assert!(core.history().is_empty());
    }
}

#[test]
fn replace_and_nonselecting_root_triggers_refuse_before_application_preparation() {
    let core = open(limits());
    let before = core.snapshot();
    for fault in 0..5 {
        let mut draft = draft(&core);
        let old = draft.map.settings;
        if fault == 0 {
            draft.mode = NoteCommitMode::Replace;
        }
        if fault == 1 {
            draft.map.settings = SampleZoneSettings::new(
                perty_project::sampling::KeyRange::new(
                    MidiNote::MIN,
                    MidiNote::new(60_u8).unwrap(),
                )
                .unwrap(),
                old.velocities(),
                old.root_key(),
                old.fine_tune(),
                old.region(),
                old.loop_region(),
                old.gain(),
            )
            .unwrap();
        }
        if fault == 2 {
            let velocities = perty_project::sampling::VelocityRange::new(
                perty_project::sampling::SampleVelocity::new(UnitValue::MIN),
                perty_project::sampling::SampleVelocity::new(UnitValue::try_from(0.5).unwrap()),
            )
            .unwrap();
            draft.map.settings = SampleZoneSettings::new(
                old.keys(),
                velocities,
                old.root_key(),
                old.fine_tune(),
                old.region(),
                old.loop_region(),
                old.gain(),
            )
            .unwrap();
        }
        if fault == 3 {
            draft.sampler.performance.transpose = perty_project::values::Transpose::try_from(
                perty_core::Semitones::new(12.0).unwrap(),
            )
            .unwrap();
        }
        if fault == 4 {
            draft.sampler.performance.key_range = perty_project::sampling::KeyRange::new(
                MidiNote::MIN,
                MidiNote::new(60_u8).unwrap(),
            )
            .unwrap();
        }
        let error = InsertRecordedSampler::new(pcm(), draft).unwrap_err();
        if fault == 0 {
            assert!(matches!(error, RecordedSamplerInsertionError::Replace));
        } else {
            assert!(matches!(
                error,
                RecordedSamplerInsertionError::TriggerSelection
            ));
        }
        assert_unchanged(&core, &before);
        assert!(core.history().is_empty());
    }
}

#[test]
fn verified_lease_is_shared_through_request_retry_and_canonical_publication() {
    let mut core = open(limits());
    let lease = pcm().into_lease();
    let pointer = lease.asset().bytes().as_ptr();
    let id = lease.asset().id();
    let mut copy = None;
    let measured = allocation_counter::measure(|| {
        copy = Some(lease.clone());
    });
    assert_eq!(measured.count_total, 0);
    let request = InsertRecordedSampler::from_lease(copy.unwrap(), draft(&core)).unwrap();
    let retry = request.clone();
    assert_eq!(retry.pcm().asset().bytes().as_ptr(), pointer);
    let result = execute(
        &mut core,
        AtomicEdit::single(ProjectOperation::InsertRecordedSampler(Box::new(request))),
    );
    assert_eq!(
        result.effect(),
        OperationEffect::Complete,
        "{:?}",
        result.diagnostics()
    );
    assert_eq!(result.created().len(), 12);
    assert_eq!(result.affected().len(), 13);
    let captured = core.snapshot();
    assert_eq!(
        captured
            .assets()
            .get(id, perty_project::assets::AssetEncoding::PcmF32LeV1)
            .unwrap()
            .bytes()
            .as_ptr(),
        pointer
    );
    drop(core);
    assert_eq!(lease.asset().bytes(), retry.pcm().asset().bytes());
    assert_eq!(
        captured
            .assets()
            .get(id, perty_project::assets::AssetEncoding::PcmF32LeV1)
            .unwrap()
            .bytes(),
        lease.asset().bytes()
    );
}

#[test]
fn material_quote_counts_capacity_and_refuses_before_any_temporary_copy() {
    let core = open(limits());
    let mut input = draft(&core);
    input.sample.name.reserve_exact(100_000);
    input.sampler.patch.tags.reserve_exact(200);
    input.sampler.patch.tags[0].reserve_exact(20_000);
    input.sampler.patch.author = Some(perty_project::document::Author {
        name: "Writer".into(),
        email: "writer@example.invalid".into(),
        website: "https://example.invalid/".into(),
        license: "Original".into(),
    });
    input
        .sampler
        .patch
        .author
        .as_mut()
        .unwrap()
        .website
        .reserve_exact(10_000);
    let metadata = input.metadata_bytes().unwrap();
    assert!(metadata.as_u64() > 130_000);
    let request = InsertRecordedSampler::new(pcm(), input).unwrap();
    let mut bytes = None;
    let measured = allocation_counter::measure(|| {
        bytes = Some(request.material_preparation_bytes().unwrap());
    });
    assert_eq!(measured.count_total, 0);
    let bytes = bytes.unwrap();
    let insertion_bytes = request.insertion_preparation_bytes().unwrap();
    assert!(bytes.as_u64() >= insertion_bytes.as_u64());
    assert!(insertion_bytes.as_u64() >= metadata.as_u64());
    assert!(bytes.as_u64() - insertion_bytes.as_u64() < metadata.as_u64());
    let before = core.snapshot();
    let measured = allocation_counter::measure(|| {
        assert!(matches!(
            request.candidate_growth_bound(PreparationByteCount::new(bytes.as_u64() - 1)),
            Err(RecordedAudioMaterialError::Capacity { .. })
        ));
    });
    assert_eq!(measured.count_total, 0);
    let counting_bytes = request.counting_allocation_bytes().unwrap();
    let measured = allocation_counter::measure(|| {
        assert!(request.candidate_growth_bound(bytes).is_ok());
    });
    assert_eq!(measured.bytes_total, counting_bytes.as_u64());
    assert_unchanged(&core, &before);
    assert!(core.history().is_empty());
}

#[test]
fn maximum_width_native_count_bounds_real_growth_with_nested_and_escaped_metadata() {
    for high_water in [99_u64, 999_999, u64::MAX - 12] {
        let (mut data, assets) = canonical_fixture::fixture();
        data.allocation = serde_json::from_value(serde_json::json!({
            "namespace": data.allocation.namespace(), "high_water": high_water.to_string()
        }))
        .unwrap();
        let mut core = ApplicationCore::new(
            OpenInstanceRegistry::new(OpenInstanceCount::new(1))
                .open(data, assets)
                .unwrap(),
            limits(),
        )
        .unwrap();
        let mut input = draft(&core);
        input.sampler.patch.author = Some(perty_project::document::Author {
            name: "\"Author\"\n\t\\".repeat(50),
            email: "mail@example.invalid".into(),
            website: "https://example.invalid/音".into(),
            license: "User-owned".into(),
        });
        input.sampler.patch.notes = Some("\u{0}\u{1f}音🎹".repeat(100));
        input.sampler.patch.tags = vec!["\"quoted\"".into(), "".into(), "🎹".into()];
        input.sample.description = "Original\n\t\\\"PCM".repeat(200);
        let request = InsertRecordedSampler::new(pcm(), input).unwrap();
        let before = core.snapshot();
        let bound = request
            .candidate_growth_bound(request.material_preparation_bytes().unwrap())
            .unwrap();
        assert_unchanged(&core, &before);
        let result = execute(
            &mut core,
            AtomicEdit::single(ProjectOperation::InsertRecordedSampler(Box::new(request))),
        );
        assert_eq!(
            result.effect(),
            OperationEffect::Complete,
            "{:?}",
            result.diagnostics()
        );
        let after = core.snapshot();
        let after_bytes = serde_json::to_vec(after.document()).unwrap().len();
        let before_bytes = serde_json::to_vec(before.document()).unwrap().len();
        assert!(after_bytes - before_bytes <= bound.get());
        assert_eq!(result.created().len(), 12);
        assert_eq!(result.affected().len(), 13);
    }
}

#[test]
fn ordinary_preparation_charges_one_pcm_owner_and_no_counting_copy() {
    let mut probe = open(limits());
    let before_bytes = serde_json::to_vec(probe.snapshot().document())
        .unwrap()
        .len();
    let probe_draft = draft(&probe);
    assert_eq!(
        execute(&mut probe, edit(probe_draft)).effect(),
        OperationEffect::Complete
    );
    let after_bytes = serde_json::to_vec(probe.snapshot().document())
        .unwrap()
        .len();
    for one_byte_short in [false, true] {
        let reference = open(limits());
        let request = InsertRecordedSampler::new(pcm(), draft(&reference)).unwrap();
        let material = request.insertion_preparation_bytes().unwrap().as_u64();
        assert!(request.material_preparation_bytes().unwrap().as_u64() > material);
        let required = u64::try_from(before_bytes + after_bytes).unwrap() + material;
        let mut bound = limits();
        bound.preparation_bytes = PreparationByteCount::new(required - u64::from(one_byte_short));
        let mut core = open(bound);
        let before = core.snapshot();
        assert_eq!(
            serde_json::to_vec(before.document()).unwrap().len(),
            before_bytes
        );
        let result = execute(
            &mut core,
            AtomicEdit::single(ProjectOperation::InsertRecordedSampler(Box::new(request))),
        );
        if one_byte_short {
            assert_eq!(result.effect(), OperationEffect::None);
            assert_eq!(result.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
            assert_unchanged(&core, &before);
        } else {
            assert_eq!(
                result.effect(),
                OperationEffect::Complete,
                "{:?}",
                result.diagnostics()
            );
        }
    }
}
