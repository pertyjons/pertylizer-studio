//! Actual source/custody/map/transaction witnesses under the managed owner.
use super::running::{activate, render_owner};
use super::*;
#[path = "native_recorded_audio_fixture.rs"]
mod material;
use perty_engine::time::FrameCount;
use perty_project::{assets::SourceSampleRate, automation::SongTick};

fn recording_limits() -> RecordingLimits {
    RecordingLimits {
        rows: CaptureRowCount::new(2),
        total_bytes: RecordingBytes::new(20_000_000),
        projection_notes: RecordedNoteCount::new(64),
        projection_bytes: RecordingBytes::new(1_000_000),
        receipt_bytes: RecordingBytes::new(128_000),
        pinned_bytes: RecordingBytes::new(1_000_000),
        preparation_bytes: RecordingBytes::new(6_000_000),
    }
}
fn pcm_owner(
    storage: &RuntimeStorage,
    policy: MixPolicy,
) -> RecordingOwner<ManagedNativeProgram, NativeBackend> {
    pcm_owner_with_limits(storage, policy, recording_limits())
}
fn pcm_owner_with_limits(
    storage: &RuntimeStorage,
    policy: MixPolicy,
    limits: RecordingLimits,
) -> RecordingOwner<ManagedNativeProgram, NativeBackend> {
    pcm_owner_with_service(storage, policy, limits, service())
}
fn pcm_owner_with_service(
    storage: &RuntimeStorage,
    policy: MixPolicy,
    limits: RecordingLimits,
    service: ApplicationService<ManagedNativeProgram>,
) -> RecordingOwner<ManagedNativeProgram, NativeBackend> {
    pcm_owner_with_service_and_control(
        storage,
        policy,
        limits,
        service,
        NativeFailureControl::Disabled,
    )
}
fn pcm_owner_with_service_and_control(
    storage: &RuntimeStorage,
    policy: MixPolicy,
    limits: RecordingLimits,
    mut service: ApplicationService<ManagedNativeProgram>,
    control: NativeFailureControl,
) -> RecordingOwner<ManagedNativeProgram, NativeBackend> {
    let snapshot = service.read().snapshot().clone();
    let perty_project::document::Track::Instrument(track) = &snapshot.document().data().tracks[0]
    else {
        panic!("instrument source track")
    };
    let result = service
        .execute(
            snapshot.revision().expected(),
            AtomicEdit::single(ProjectOperation::CreateTrack(CreateTrack::Instrument {
                metadata: track.metadata.clone(),
                instrument: None,
                mix: track.mix.clone(),
                sends: vec![],
            })),
        )
        .unwrap();
    assert_eq!(result.operation().effect(), OperationEffect::Complete);
    let mut backend = NativeBackend::new(storage.clone(), configuration(policy)).unwrap();
    backend.failure_control = control;
    RecordingOwner::new(service, backend, limits).unwrap()
}
fn audio_context(
    owner: &RecordingOwner<ManagedNativeProgram, NativeBackend>,
    start: u64,
    end: u64,
) -> RecordingIntent<NativePcmEvidence> {
    let source = owner.read().snapshot().clone();
    let mut draft = material::draft(&source);
    draft.trigger.start = SongTick::new(120);
    draft.track = source
        .document()
        .data()
        .tracks
        .iter()
        .find_map(|track| match track {
            perty_project::document::Track::Instrument(track) if track.instrument.is_none() => {
                Some(track.id)
            }
            _ => None,
        })
        .unwrap();
    RecordingIntent::audio(
        AudioArmContext::new(
            source,
            SourceInterval::new(SongTick::new(start), SongTick::new(end)).unwrap(),
            RecordingQuantization::Off,
            draft,
        )
        .unwrap(),
    )
}
fn pcm_input(frames: usize, trim: bool, layout: ChannelLayout) -> NativeArmInput {
    NativeArmInput::Pcm(NativePcmInput {
        samples: samples(frames * layout.channels()),
        rate: SourceSampleRate::try_from(perty_core::DeviceSampleRate::CD_QUALITY).unwrap(),
        layout,
        trim_start: FrameCount::new(u64::from(trim)),
        trim_end: FrameCount::new(u64::from(trim)),
    })
}
fn samples(count: usize) -> Vec<f32> {
    (0..count)
        .map(|index| match index % 4 {
            0 => -0.0,
            1 => 0.25,
            2 => -0.5,
            _ => 0.75,
        })
        .collect()
}
fn render_to_complete(
    owner: &mut RecordingOwner<ManagedNativeProgram, NativeBackend>,
    take: &AttemptCapability,
    partition: usize,
) {
    for _ in 0..1024 {
        if owner
            .enumerate()
            .unwrap()
            .iter()
            .find(|row| row.capture == *take.capture())
            .unwrap()
            .quality
            .observation
            .state
            != CaptureState::ArmedOrActive
        {
            return;
        }
        render_owner(owner, partition);
    }
    panic!("actual finite PCM source did not reach terminal status");
}

#[test]
fn actual_pcm_source_commits_exact_bits_original_signed_endpoints_and_one_atomic_revision() {
    for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
        for layout in [ChannelLayout::Mono, ChannelLayout::Stereo] {
            for partition in [1, 17, 64, 256] {
                let storage = ledger(u64::MAX);
                let mut owner = pcm_owner(&storage, policy);
                activate(&mut owner, 256);
                let base_charge = owner.charged_bytes();
                let context = audio_context(&owner, 16, 32);
                let draft = context
                    .first_draft(recording_limits().pinned_bytes)
                    .unwrap();
                let expected = samples(400 * layout.channels());
                let before = owner.read().snapshot().revision();
                let history = owner.history().len();
                let input = pcm_input(400, true, layout);
                let mut armed = None;
                let allocations = allocation_counter::measure(|| {
                    armed = Some(owner.arm(context, input).unwrap())
                });
                let take = armed.unwrap();
                let limits = recording_limits();
                let raw_grant = owner.charged_bytes().as_u64()
                    - base_charge.as_u64()
                    - limits.projection_bytes.as_u64()
                    - limits.receipt_bytes.as_u64()
                    - limits.pinned_bytes.as_u64()
                    - limits.preparation_bytes.as_u64();
                assert!(allocations.bytes_total <= raw_grant);
                assert!(allocations.bytes_max <= raw_grant);
                assert_eq!(owner.enumerate().unwrap().len(), 1);
                render_to_complete(&mut owner, &take, partition);
                owner.prepare_commit(&take, draft).unwrap();
                let allocations = allocation_counter::measure(|| {
                    assert_eq!(
                        owner.publish_commit(&take).unwrap().historical.effect(),
                        OperationEffect::Complete
                    );
                });
                assert_eq!(allocations.count_total, 0);
                let reply = owner.publish_commit(&take).unwrap();
                assert_eq!(
                    reply.historical.effect(),
                    OperationEffect::Complete,
                    "{:?}",
                    reply.historical.diagnostics()
                );
                assert_ne!(reply.historical.result_revision(), before);
                assert_eq!(reply.historical.created().len(), 12);
                let Some(RecordingProjection::Audio(projection)) = reply.projection else {
                    panic!("actual audio evidence missing")
                };
                assert_eq!(projection.source_snapshot().revision(), before);
                assert_eq!(projection.confirmation().revision(), before);
                assert_eq!(projection.mapping().first().as_u64(), 369);
                assert_eq!(projection.mapping().last().as_u64(), 734);
                assert_eq!(projection.mapping().onset_error().as_i64(), -1);
                assert_eq!(projection.mapping().end_error().as_i64(), 1);
                let actual = projection.pcm().asset().bytes();
                let expected_pcm = perty_project::assets::CanonicalAsset::from_pcm(
                    projection.format(),
                    &expected[layout.channels()..366 * layout.channels()],
                )
                .unwrap();
                assert_eq!(actual, expected_pcm.bytes());
                let binding = reply.binding.clone();
                let quality = reply.quality.version;
                assert_eq!(owner.history().len(), history + 1);
                owner.acknowledge_result(&binding).unwrap();
                owner.acknowledge_quality(take.capture(), quality).unwrap();
                owner.dispose(&take.capture().disposal_identity()).unwrap();
                assert_eq!(owner.charged_bytes(), base_charge);
                owner.request_runtime_end().unwrap();
                assert!(matches!(
                    owner.collect_runtime().unwrap().end,
                    RuntimeEndProgress::Ended
                ));
                owner.can_close().unwrap();
                drop(owner);
                assert!(storage.snapshot().is_empty());
            }
        }
    }
}

#[test]
fn managed_replacement_refuses_actual_active_capture_without_ending_or_discarding_its_owner() {
    for control in [
        NativeFailureControl::Disabled,
        NativeFailureControl::ProjectRowFenceOnly,
    ] {
        use super::replacement;
        use perty_project::authoring::save::{DirtyState, ManagedReplacementError};
        let storage = ledger(u64::MAX);
        let mut incumbent = pcm_owner_with_service_and_control(
            &storage,
            MixPolicy::FloatHeadroom,
            recording_limits(),
            service(),
            control,
        );
        activate(&mut incumbent, 256);
        let take = incumbent
            .arm(
                audio_context(&incumbent, 16, 32),
                pcm_input(400, false, ChannelLayout::Stereo),
            )
            .unwrap();
        let before = incumbent.read().snapshot().revision();
        let backend =
            NativeBackend::new(ledger(600_000_000), configuration(MixPolicy::FloatHeadroom))
                .unwrap();
        let limits = RecordingLimits {
            rows: CaptureRowCount::new(2),
            total_bytes: RecordingBytes::new(18_000_000),
            projection_notes: RecordedNoteCount::new(64),
            projection_bytes: RecordingBytes::new(16384),
            receipt_bytes: RecordingBytes::new(32768),
            pinned_bytes: RecordingBytes::new(1_000_000),
            preparation_bytes: RecordingBytes::new(4_000_000),
        };
        let refusal = incumbent
            .build_project_successor(
                service(),
                backend,
                limits,
                ProjectOverlapBytes::new(u64::MAX),
            )
            .err()
            .unwrap();
        let ProjectRecordingRefusal::Unbuilt {
            backend, reason, ..
        } = *refusal
        else {
            panic!("active capture must refuse before binding")
        };
        assert!(matches!(reason, RecordingError::Unresolved));
        assert!(backend.status.binding.is_none());
        assert_eq!(incumbent.read().runtime().audible(), Some(before));
        let intent = replacement::intent(&incumbent);
        let successor = replacement::prepare_owner(ledger(u64::MAX), false);
        let mut files = replacement::file_host(false);
        let session = files.register_new(incumbent.application()).unwrap();
        let refusal = files
            .prepare_managed_replacement(&session, incumbent, successor, intent)
            .err()
            .unwrap();
        assert!(matches!(
            refusal.reason,
            ManagedReplacementError::Recording(RecordingError::Unresolved)
        ));
        let mut owners = refusal.owners;
        assert_eq!(owners.incumbent.read().runtime().audible(), Some(before));
        assert!(!owners.incumbent.runtime_backend_status().ending);
        let rows = owners.incumbent.enumerate().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].capture, *take.capture());
        assert_eq!(
            rows[0].quality.observation.state,
            CaptureState::ArmedOrActive
        );
        drop(rows);
        assert_eq!(
            files
                .observe(&session, owners.incumbent.application())
                .unwrap()
                .dirty,
            DirtyState::Unsaved
        );
        // Disposal is explicit only after the refused transition returns custody.
        render_owner(&mut owners.incumbent, 256);
        owners
            .incumbent
            .input(take.capture(), NativeCaptureInput::Stop)
            .unwrap();
        let quality = owners.incumbent.enumerate().unwrap()[0].quality.version;
        assert_eq!(
            owners
                .incumbent
                .acknowledge_quality(take.capture(), quality)
                .unwrap(),
            AcknowledgementStatus::Acknowledged
        );
        assert_eq!(
            owners
                .incumbent
                .dispose(&take.capture().disposal_identity())
                .unwrap(),
            RetainedStatus::Resolved
        );
        replacement::close_owner(owners.successor);
        replacement::close_owner(owners.incumbent);
    }
}

#[test]
fn actual_capture_stop_retains_interrupted_raw_until_explicit_quality_disposal() {
    let storage = ledger(u64::MAX);
    let mut owner = pcm_owner(&storage, MixPolicy::FloatHeadroom);
    activate(&mut owner, 256);
    let baseline = owner.charged_bytes();
    let take = owner
        .arm(
            audio_context(&owner, 16, 32),
            pcm_input(400, false, ChannelLayout::Stereo),
        )
        .unwrap();
    render_owner(&mut owner, 256);
    owner
        .input(take.capture(), NativeCaptureInput::Stop)
        .unwrap();
    let row = &owner.enumerate().unwrap()[0];
    assert_eq!(row.quality.observation.state, CaptureState::Interrupted);
    let version = row.quality.version;
    owner.request_runtime_end().unwrap();
    assert!(matches!(
        owner.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    assert!(owner.can_close().is_err());
    owner.acknowledge_quality(take.capture(), version).unwrap();
    owner.dispose(&take.capture().disposal_identity()).unwrap();
    assert_eq!(owner.charged_bytes(), baseline);
    owner.can_close().unwrap();
    drop(owner);
    assert!(storage.snapshot().is_empty());
}

#[test]
fn complete_original_take_survives_same_revision_replacement_end_commit_and_lost_ack_replay() {
    let storage = ledger(u64::MAX);
    let mut owner = pcm_owner(&storage, MixPolicy::FloatHeadroom);
    activate(&mut owner, 256);
    let original = owner
        .runtime_backend_status()
        .confirmed
        .as_ref()
        .unwrap()
        .view()
        .clone();
    let context = audio_context(&owner, 16, 32);
    let draft = context
        .first_draft(recording_limits().pinned_bytes)
        .unwrap();
    let take = owner
        .arm(context, pcm_input(400, true, ChannelLayout::Stereo))
        .unwrap();
    render_to_complete(&mut owner, &take, 17);
    let old_quality = owner.enumerate().unwrap()[0].quality.observation.quality;
    owner.request_runtime_plan().unwrap();
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(owner.prepare_runtime_activation().unwrap());
    render_owner(&mut owner, 128);
    assert!(matches!(
        owner.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
    ));
    let current = owner
        .runtime_backend_status()
        .confirmed
        .as_ref()
        .unwrap()
        .view();
    assert_eq!(current.revision(), original.revision());
    assert_ne!(current.sequence(), original.sequence());
    assert!(!current.same_observation(&original));
    assert_eq!(
        owner.enumerate().unwrap()[0].quality.observation.quality,
        old_quality
    );
    owner.request_runtime_end().unwrap();
    assert!(matches!(
        owner.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    assert!(storage.snapshot().programs_released());
    assert!(owner.begin_session().is_err());
    let before = owner.history().len();
    let reply = owner.commit(&take, draft).unwrap();
    assert_eq!(
        reply.historical.effect(),
        OperationEffect::Complete,
        "{:?}",
        reply.historical.diagnostics()
    );
    let Some(RecordingProjection::Audio(projection)) = reply.projection else {
        panic!("original take missing")
    };
    assert!(projection.confirmation().same_observation(&original));
    let canonical = projection.pcm().asset().id();
    let binding = reply.binding.clone();
    let revision = reply.historical.result_revision();
    let quality = reply.quality.version;
    let replay = owner.enumerate().unwrap()[0]
        .arm
        .first_draft(recording_limits().pinned_bytes)
        .unwrap();
    let reply = owner.commit(&take, replay).unwrap();
    assert_eq!(reply.binding, binding);
    assert_eq!(reply.historical.result_revision(), revision);
    let Some(RecordingProjection::Audio(projection)) = reply.projection else {
        panic!("replay lost original PCM")
    };
    assert_eq!(projection.pcm().asset().id(), canonical);
    assert_eq!(owner.history().len(), before + 1);
    owner.acknowledge_result(&binding).unwrap();
    owner.acknowledge_quality(take.capture(), quality).unwrap();
    owner.dispose(&take.capture().disposal_identity()).unwrap();
    owner.can_close().unwrap();
    drop(owner);
    assert_eq!(storage.snapshot().confirmation_loans.get(), 1);
    drop(original);
    assert!(storage.snapshot().is_empty());
}

#[test]
fn interrupted_real_source_retains_its_original_quality_across_reset_fault_and_end() {
    for fault in [false, true] {
        let storage = ledger(u64::MAX);
        let mut owner = pcm_owner(&storage, MixPolicy::FloatHeadroom);
        activate(&mut owner, 256);
        let context = audio_context(&owner, 16, 32);
        let draft = context
            .first_draft(recording_limits().pinned_bytes)
            .unwrap();
        let take = owner
            .arm(context, pcm_input(400, false, ChannelLayout::Stereo))
            .unwrap();
        render_owner(&mut owner, 256);
        if fault {
            let mut output = [9.0; 514];
            assert!(
                owner
                    .render_runtime(
                        AudioBlockMut::new(&mut output, 257, ChannelLayout::Stereo).unwrap()
                    )
                    .is_err()
            );
            assert!(matches!(
                owner.collect_runtime().unwrap().activation,
                RuntimeCollectionStatus::Unavailable(_)
            ));
        } else {
            owner.request_runtime_plan().unwrap();
            assert!(matches!(
                owner.compile_runtime().unwrap(),
                Some(CompilationCompletion::Prepared)
            ));
            assert!(owner.prepare_runtime_activation().unwrap());
            render_owner(&mut owner, 128);
            assert!(matches!(
                owner.collect_runtime().unwrap().activation,
                RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
            ));
        }
        let row = &owner.enumerate().unwrap()[0];
        assert_eq!(row.quality.observation.state, CaptureState::Interrupted);
        let original = row.quality.observation.quality.unwrap();
        assert!(original.frames.as_u64() > 0);
        let history = owner.history().len();
        let reply = owner.commit(&take, draft).unwrap();
        assert_eq!(reply.historical.effect(), OperationEffect::None);
        let refusal = reply.binding.clone();
        drop(reply);
        owner.acknowledge_result(&refusal).unwrap();
        assert_eq!(owner.history().len(), history);
        owner.request_runtime_end().unwrap();
        assert!(matches!(
            owner.collect_runtime().unwrap().end,
            RuntimeEndProgress::Ended
        ));
        let row = &owner.enumerate().unwrap()[0];
        assert_eq!(row.quality.observation.quality, Some(original));
        let version = row.quality.version;
        assert!(owner.begin_session().is_err());
        owner.acknowledge_quality(take.capture(), version).unwrap();
        owner.dispose(&take.capture().disposal_identity()).unwrap();
        owner.can_close().unwrap();
        drop(owner);
        assert!(storage.snapshot().is_empty());
    }
}

#[test]
fn invalid_original_values_geometry_rate_window_and_length_register_nothing() {
    for case in 0..6 {
        let storage = ledger(u64::MAX);
        let mut owner = pcm_owner(&storage, MixPolicy::FloatHeadroom);
        activate(&mut owner, 256);
        let context = if case == 4 {
            audio_context(&owner, 0, 1)
        } else {
            audio_context(&owner, 16, 32)
        };
        let NativeArmInput::Pcm(mut input) = pcm_input(400, false, ChannelLayout::Stereo) else {
            panic!("PCM fixture")
        };
        match case {
            0 => input.samples[0] = f32::NAN,
            1 => input.samples[799] = f32::INFINITY,
            2 => {
                input.samples.pop();
            }
            3 => {
                input.rate =
                    SourceSampleRate::try_from(perty_core::DeviceSampleRate::new(48_000).unwrap())
                        .unwrap()
            }
            4 => {}
            _ => input.samples.truncate(2),
        }
        let ledger = storage.snapshot();
        let charge = owner.charged_bytes();
        let audible = owner.read().runtime().audible();
        let measured = allocation_counter::measure(|| {
            assert!(owner.arm(context, NativeArmInput::Pcm(input)).is_err())
        });
        assert_eq!(measured.count_total, 0);
        assert_eq!(storage.snapshot(), ledger);
        assert_eq!(owner.charged_bytes(), charge);
        assert_eq!(owner.read().runtime().audible(), audible);
        assert!(owner.enumerate().unwrap().is_empty());
        let take = owner
            .arm(
                audio_context(&owner, 16, 32),
                pcm_input(400, false, ChannelLayout::Stereo),
            )
            .unwrap();
        assert_eq!(owner.enumerate().unwrap()[0].capture, *take.capture());
        drop(owner);
        assert!(storage.snapshot().is_empty());
    }
}

#[test]
fn two_registered_terminal_sources_block_close_and_new_session_until_both_are_disposed() {
    let storage = ledger(u64::MAX);
    let mut owner = pcm_owner(&storage, MixPolicy::FloatHeadroom);
    activate(&mut owner, 256);
    let baseline = owner.charged_bytes();
    let first = owner
        .arm(
            audio_context(&owner, 16, 32),
            pcm_input(400, false, ChannelLayout::Stereo),
        )
        .unwrap();
    render_to_complete(&mut owner, &first, 64);
    assert!(matches!(
        owner.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Pending
    ));
    let second = owner
        .arm(
            audio_context(&owner, 48, 64),
            pcm_input(400, false, ChannelLayout::Mono),
        )
        .unwrap();
    render_to_complete(&mut owner, &second, 64);
    let current = owner.charged_bytes();
    let pool = storage.snapshot();
    assert!(matches!(
        owner.arm(
            audio_context(&owner, 80, 96),
            pcm_input(400, false, ChannelLayout::Stereo)
        ),
        Err(RecordingError::Capacity("retained capture rows"))
    ));
    assert_eq!(owner.charged_bytes(), current);
    assert_eq!(storage.snapshot(), pool);
    owner.request_runtime_end().unwrap();
    assert!(matches!(
        owner.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    assert!(storage.snapshot().programs_released());
    let mut owner = match owner.close() {
        RecordingClose::Retained(owner) => owner,
        _ => panic!("retained raw sources escaped close"),
    };
    for take in [&first, &second] {
        assert!(owner.begin_session().is_err());
        let quality = owner
            .enumerate()
            .unwrap()
            .iter()
            .find(|row| row.capture == *take.capture())
            .unwrap()
            .quality;
        assert_eq!(quality.observation.state, CaptureState::Complete);
        owner
            .acknowledge_quality(take.capture(), quality.version)
            .unwrap();
        owner.dispose(&take.capture().disposal_identity()).unwrap();
        assert!(
            owner
                .input(take.capture(), NativeCaptureInput::Stop)
                .is_err()
        );
    }
    assert_eq!(owner.charged_bytes(), baseline);
    owner.can_close().unwrap();
    let _new_session = owner.begin_session().unwrap();
    drop(owner);
    assert!(storage.snapshot().is_empty());
}

#[test]
fn one_byte_short_aggregate_row_budget_refuses_before_any_native_source_copy() {
    let pool = ledger(u64::MAX);
    let mut probe = pcm_owner(&pool, MixPolicy::FloatHeadroom);
    activate(&mut probe, 256);
    let first = probe
        .arm(
            audio_context(&probe, 16, 32),
            pcm_input(400, false, ChannelLayout::Stereo),
        )
        .unwrap();
    let exact = probe.charged_bytes();
    assert_eq!(probe.enumerate().unwrap()[0].capture, *first.capture());
    drop(probe);
    assert!(pool.snapshot().is_empty());
    for missing in [true, false] {
        let mut limits = recording_limits();
        limits.total_bytes = RecordingBytes::new(exact.as_u64() - u64::from(missing));
        let mut owner = pcm_owner_with_limits(&pool, MixPolicy::FloatHeadroom, limits);
        activate(&mut owner, 256);
        let context = audio_context(&owner, 16, 32);
        let input = pcm_input(400, false, ChannelLayout::Stereo);
        let ledger = pool.snapshot();
        let charged = owner.charged_bytes();
        if missing {
            let allocation = allocation_counter::measure(|| {
                assert!(matches!(
                    owner.arm(context, input),
                    Err(RecordingError::Capacity("aggregate capture bytes"))
                ));
            });
            assert_eq!(allocation.count_total, 0);
            assert_eq!(pool.snapshot(), ledger);
            assert_eq!(owner.charged_bytes(), charged);
            assert!(owner.enumerate().unwrap().is_empty());
        } else {
            let _take = owner.arm(context, input).unwrap();
            assert_eq!(owner.charged_bytes(), exact);
        }
        drop(owner);
        assert!(pool.snapshot().is_empty());
    }
}

#[test]
fn whole_owner_drop_releases_real_sources_from_every_retention_stage() {
    for stage in 0..5 {
        let storage = ledger(u64::MAX);
        let mut owner = pcm_owner(&storage, MixPolicy::FloatHeadroom);
        activate(&mut owner, 256);
        let context = audio_context(&owner, 16, 32);
        let draft = context
            .first_draft(recording_limits().pinned_bytes)
            .unwrap();
        let take = owner
            .arm(context, pcm_input(400, false, ChannelLayout::Stereo))
            .unwrap();
        if stage == 1 {
            render_owner(&mut owner, 256);
        }
        if stage >= 2 {
            render_to_complete(&mut owner, &take, 64);
        }
        if stage >= 3 {
            owner.prepare_commit(&take, draft).unwrap();
        }
        if stage >= 4 {
            assert_eq!(
                owner.publish_commit(&take).unwrap().historical.effect(),
                OperationEffect::Complete
            );
        }
        drop(owner);
        assert!(storage.snapshot().is_empty());
    }
}

#[test]
fn actual_pcm_arm_refuses_every_unconfirmed_transition_and_then_uses_only_a2() {
    for frames in [0, 1, 64] {
        let storage = ledger(u64::MAX);
        let mut owner = pcm_owner(&storage, MixPolicy::FloatHeadroom);
        activate(&mut owner, 256);
        let a1 = owner
            .runtime_backend_status()
            .confirmed
            .as_ref()
            .unwrap()
            .view()
            .clone();
        owner.request_runtime_plan().unwrap();
        assert!(matches!(
            owner.compile_runtime().unwrap(),
            Some(CompilationCompletion::Prepared)
        ));
        assert!(owner.prepare_runtime_activation().unwrap());
        if frames != 0 {
            render_owner(&mut owner, frames);
        }
        let context = audio_context(&owner, 64, 80);
        let input = pcm_input(400, false, ChannelLayout::Stereo);
        let ledger = storage.snapshot();
        let charge = owner.charged_bytes();
        let measured = allocation_counter::measure(|| {
            assert!(matches!(
                owner.arm(context, input),
                Err(RecordingError::Backend(BackendError::State(
                    "native source does not match the qualified original plan and epoch"
                )))
            ));
        });
        assert_eq!(measured.count_total, 0);
        assert_eq!(storage.snapshot(), ledger);
        assert_eq!(owner.charged_bytes(), charge);
        assert!(owner.enumerate().unwrap().is_empty());
        if frames < 64 {
            render_owner(&mut owner, 64 - frames);
        }
        assert!(matches!(
            owner.collect_runtime().unwrap().activation,
            RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
        ));
        let a2 = owner
            .runtime_backend_status()
            .confirmed
            .as_ref()
            .unwrap()
            .view()
            .clone();
        assert!(!a1.same_observation(&a2));
        let context = audio_context(&owner, 64, 80);
        let draft = context
            .first_draft(recording_limits().pinned_bytes)
            .unwrap();
        let take = owner
            .arm(context, pcm_input(400, false, ChannelLayout::Stereo))
            .unwrap();
        render_to_complete(&mut owner, &take, 256);
        let reply = owner.commit(&take, draft).unwrap();
        assert_eq!(reply.historical.effect(), OperationEffect::Complete);
        let Some(RecordingProjection::Audio(projection)) = reply.projection else {
            panic!("A2 source evidence missing")
        };
        assert!(projection.confirmation().same_observation(&a2));
        assert!(!projection.confirmation().same_observation(&a1));
        drop(owner);
        assert_eq!(storage.snapshot().confirmation_loans.get(), 2);
        drop(a1);
        drop(a2);
        assert!(storage.snapshot().is_empty());
    }
}

fn committed_pcm_window(input: NativeArmInput) -> Vec<f32> {
    let storage = ledger(u64::MAX);
    let (mut data, assets) = fixture();
    data.patterns[0].notes[0].duration = Some(TickSpan::new(960));
    let authority = perty_project::authoring::AllocationAuthority::open(data.allocation.clone());
    let mut allocation = authority.begin();
    let mut probe = data.patterns[0].notes[0].clone();
    probe.id = allocation.allocate().unwrap();
    probe.start = perty_project::notes::ClipTick::new(400);
    probe.duration = Some(TickSpan::new(32));
    data.patterns[0].note_order.push(probe.id);
    data.patterns[0].notes.push(probe);
    data.allocation = allocation.candidate_snapshot(&authority).unwrap();
    let mut owner = pcm_owner_with_service(
        &storage,
        MixPolicy::FloatHeadroom,
        recording_limits(),
        service_from_candidate(data, assets),
    );
    activate(&mut owner, 256);
    let original = owner.read().snapshot().document().data().instruments[0].id;
    let context = audio_context(&owner, 16, 32);
    let draft = context
        .first_draft(recording_limits().pinned_bytes)
        .unwrap();
    let take = owner.arm(context, input).unwrap();
    render_to_complete(&mut owner, &take, 64);
    let reply = owner.commit(&take, draft).unwrap();
    assert_eq!(reply.historical.effect(), OperationEffect::Complete);
    let revision = reply.historical.result_revision();
    let binding = reply.binding.clone();
    let quality = reply.quality.version;
    let committed = owner.read().snapshot().clone();
    assert_eq!(committed.document().data().instruments.len(), 2);
    assert!(
        committed
            .document()
            .data()
            .instruments
            .iter()
            .any(|held| held.id == original)
    );
    owner.acknowledge_result(&binding).unwrap();
    owner.acknowledge_quality(take.capture(), quality).unwrap();
    owner.dispose(&take.capture().disposal_identity()).unwrap();
    assert!(
        matches!(
            owner.compile_runtime().unwrap(),
            Some(CompilationCompletion::Prepared)
        ),
        "{:?}",
        owner.read().runtime().last_failure()
    );
    assert!(owner.prepare_runtime_activation().unwrap());
    render_owner(&mut owner, 128);
    assert!(matches!(
        owner.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
    ));
    assert_eq!(owner.read().runtime().audible(), Some(revision));
    let mut output = Vec::new();
    for _ in 0..20 {
        output.extend(render_owner(&mut owner, 256));
    }
    // The old instrument has a later onset at tick400, after the recorded-only
    // window. It must still sound in the zero-PCM run as well: retaining it only
    // in the document, filtering its requests or muting its channel cannot pass.
    let mut original_heard = false;
    for _ in 0..40 {
        original_heard |= render_owner(&mut owner, 256)
            .iter()
            .any(|sample| sample.abs() > 0.000_001);
    }
    assert!(
        original_heard,
        "original instrument missing or muted in the new actual program"
    );
    owner.request_runtime_end().unwrap();
    assert!(matches!(
        owner.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    owner.can_close().unwrap();
    drop(owner);
    assert!(storage.snapshot().is_empty());
    output
}

#[test]
fn first_recording_in_an_empty_project_activates_silence_then_the_real_recorded_instrument() {
    let storage = ledger(u64::MAX);
    let (mut data, _) = fixture();
    data.instruments.clear();
    data.placements.clear();
    data.patterns.clear();
    data.editor.layouts.clear();
    data.editor.focused_instrument = None;
    data.sampling = perty_project::sampling::SamplingData::new(vec![], vec![]).unwrap();
    for track in &mut data.tracks {
        let perty_project::document::Track::Instrument(track) = track else {
            panic!("instrument input track")
        };
        track.instrument = None;
    }
    let service = service_from_candidate(data, perty_project::assets::CanonicalAssets::default());
    let mono = HostProfile::harness(
        profile().capabilities().sample_rate(),
        FrameCount::new(256),
        ChannelLayout::Mono,
    )
    .unwrap();
    assert!(matches!(
        compile(
            service.read().snapshot(),
            &[],
            mono,
            limits(),
            MixPolicy::FloatHeadroom
        ),
        Err(Fault::Project {
            field: "stereo program layout",
            ..
        })
    ));
    let mut owner = RecordingOwner::new(
        service,
        NativeBackend::new(storage.clone(), configuration(MixPolicy::FloatHeadroom)).unwrap(),
        recording_limits(),
    )
    .unwrap();
    activate(&mut owner, 256);
    assert!(
        owner
            .read()
            .snapshot()
            .document()
            .data()
            .instruments
            .is_empty()
    );
    assert!(
        render_owner(&mut owner, 256)
            .iter()
            .all(|sample| *sample == 0.0)
    );
    let context = audio_context(&owner, 32, 48);
    let draft = context
        .first_draft(recording_limits().pinned_bytes)
        .unwrap();
    let take = owner
        .arm(context, pcm_input(400, true, ChannelLayout::Stereo))
        .unwrap();
    render_to_complete(&mut owner, &take, 64);
    let reply = owner.commit(&take, draft).unwrap();
    assert_eq!(reply.historical.effect(), OperationEffect::Complete);
    let revision = reply.historical.result_revision();
    let binding = reply.binding.clone();
    let quality = reply.quality.version;
    let committed = owner.read().snapshot().clone();
    assert_eq!(committed.document().data().instruments.len(), 1);
    assert_eq!(committed.document().data().patterns.len(), 1);
    assert_eq!(committed.document().data().placements.len(), 1);
    owner.acknowledge_result(&binding).unwrap();
    owner.acknowledge_quality(take.capture(), quality).unwrap();
    owner.dispose(&take.capture().disposal_identity()).unwrap();
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(owner.prepare_runtime_activation().unwrap());
    let mut heard = render_owner(&mut owner, 128)
        .iter()
        .any(|sample| *sample != 0.0);
    assert!(matches!(
        owner.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
    ));
    assert_eq!(owner.read().runtime().audible(), Some(revision));
    for _ in 0..24 {
        heard |= render_owner(&mut owner, 256)
            .iter()
            .any(|sample| *sample != 0.0);
    }
    assert!(heard, "the first committed PCM instrument never sounded");
    owner.request_runtime_end().unwrap();
    assert!(matches!(
        owner.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    owner.can_close().unwrap();
    drop(owner);
    assert!(storage.snapshot().is_empty());
}

#[test]
fn committed_actual_pcm_asset_recompiles_and_sounds_through_the_real_managed_plan() {
    let audible = committed_pcm_window(pcm_input(400, true, ChannelLayout::Stereo));
    let NativeArmInput::Pcm(mut silent) = pcm_input(400, true, ChannelLayout::Stereo) else {
        panic!("PCM input fixture");
    };
    silent.samples.fill(0.0);
    let control = committed_pcm_window(NativeArmInput::Pcm(silent));
    assert_eq!(audible.len(), control.len());
    // Both full projects retain the original instrument, crossing note, real
    // reset and recorded sampler. Only captured PCM differs. An onset or tail
    // from the original, or a sampler accidentally using its old map/target,
    // would make the silence control fail rather than fake recorded audibility.
    assert!(
        control.iter().all(|sample| sample.abs() <= 0.000_001),
        "another instrument or wrong PCM mapping contaminated the recorded-only window"
    );
    assert!(
        audible
            .iter()
            .zip(&control)
            .any(|(recorded, silent)| (recorded - silent).abs() > 0.000_001),
        "the inserted canonical PCM never reached actual managed output"
    );
}
