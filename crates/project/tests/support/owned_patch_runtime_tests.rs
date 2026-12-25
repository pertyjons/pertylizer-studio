pub(crate) use super::*;
#[path = "owned_patch_runtime_capture_tests.rs"]
mod captures;
#[path = "owned_patch_runtime_replacement_tests.rs"]
pub(crate) mod replacement;
#[path = "owned_patch_runtime_running_tests.rs"]
mod running;
use crate::owned_patch_cases::{fixture, limits, profile, requests};
pub(crate) use perty_engine::{
    host::session::{SessionCommandCapacity, SessionLimits},
    quantities::ChannelLayout,
};
pub(crate) use perty_project::{
    authoring::{
        application::ApplicationService,
        compilation::CompilationCompletion,
        operations::*,
        revision::{OpenInstanceCount, OpenInstanceRegistry},
    },
    notes::TickSpan,
};

pub(crate) fn transfers() -> SessionTransferLimits {
    SessionTransferLimits {
        session: SessionLimits {
            commands: SessionCommandCapacity::new(4).unwrap(),
            command_bytes: PreparedBytes::limit(64_000).unwrap(),
        },
        control_bytes: PreparedBytes::limit(1_000_000).unwrap(),
    }
}
pub(crate) fn ledger(bytes: u64) -> RuntimeStorage {
    RuntimeStorage::new(RuntimeStorageLimits {
        bytes: RuntimeBytes::new(bytes),
        programs: RuntimeProgramLimit::try_new(3).unwrap(),
    })
}
pub(crate) fn service() -> ApplicationService<ManagedNativeProgram> {
    service_with_loop_mode(perty_project::timeline::LoopMode::Clip)
}
fn service_with_loop_mode(
    mode: perty_project::timeline::LoopMode,
) -> ApplicationService<ManagedNativeProgram> {
    let (mut data, assets) = fixture();
    data.patterns[0].notes[0].duration = Some(TickSpan::new(960));
    let perty_project::timeline::Placement::Pattern(placed) = &mut data.placements[0] else {
        panic!("pattern fixture");
    };
    placed.loop_mode = mode;
    if mode == perty_project::timeline::LoopMode::Repeat {
        placed.length_override = Some(TickSpan::new(
            data.patterns[0].length.as_u64().checked_mul(2).unwrap(),
        ));
    }
    service_from_candidate(data, assets)
}
pub(crate) fn service_from_candidate(
    data: perty_project::document::ProjectCandidate,
    assets: perty_project::assets::CanonicalAssets,
) -> ApplicationService<ManagedNativeProgram> {
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(data, assets)
        .unwrap();
    ApplicationService::new(
        ApplicationCore::new(
            owner,
            ApplicationLimits {
                operations: OperationCount::new(16),
                document_bytes: DocumentByteCount::new(1_000_000),
                history_units: HistoryUnitCount::new(32),
                history_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
                restoration_bytes: perty_project::authoring::operations::HistoryByteCount::new(
                    1 << 30,
                ),
                retained_asset_bytes: RetainedAssetByteCount::new(1_000_000),
                preparation_bytes: PreparationByteCount::new(4_000_000),
                copy_entities: perty_project::authoring::copy::CopyEntityCount::new(4096),
                copy_choices: perty_project::authoring::copy::CopyChoiceCount::new(4096),
            },
        )
        .unwrap(),
    )
}
pub(crate) fn owner(
    service: ApplicationService<ManagedNativeProgram>,
    storage: RuntimeStorage,
    policy: MixPolicy,
) -> RecordingOwner<ManagedNativeProgram, NativeBackend> {
    configured_owner(service, storage, configuration(policy))
}
pub(crate) fn configured_owner(
    service: ApplicationService<ManagedNativeProgram>,
    storage: RuntimeStorage,
    configuration: NativeBackendConfiguration,
) -> RecordingOwner<ManagedNativeProgram, NativeBackend> {
    let backend = NativeBackend::new(storage, configuration).unwrap();
    owner_from_backend(service, backend)
}
pub(crate) fn owner_from_backend(
    service: ApplicationService<ManagedNativeProgram>,
    backend: NativeBackend,
) -> RecordingOwner<ManagedNativeProgram, NativeBackend> {
    RecordingOwner::new(
        service,
        backend,
        RecordingLimits {
            rows: CaptureRowCount::new(2),
            total_bytes: RecordingBytes::new(16_000_000),
            projection_notes: RecordedNoteCount::new(64),
            projection_bytes: RecordingBytes::new(16384),
            receipt_bytes: RecordingBytes::new(32768),
            pinned_bytes: RecordingBytes::new(1_000_000),
            preparation_bytes: RecordingBytes::new(4_000_000),
        },
    )
    .unwrap()
}

#[test]
fn native_unqualified_confirmation_clears_audible_in_the_same_call_and_keeps_its_real_diagnostic_loan()
 {
    let storage = ledger(u64::MAX);
    let mut backend =
        NativeBackend::new(storage.clone(), configuration(MixPolicy::FloatHeadroom)).unwrap();
    backend.failure_control = NativeFailureControl::Qualification;
    let mut owner = owner_from_backend(service(), backend);
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(owner.prepare_runtime_activation().unwrap());
    let mut output = [0.0; 512];
    owner
        .render_runtime(AudioBlockMut::new(&mut output, 256, ChannelLayout::Stereo).unwrap())
        .unwrap();
    assert!(matches!(
        owner.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(RuntimeQualification::Unqualified)
    ));
    let read = owner.read();
    assert!(read.runtime().audible().is_none());
    assert!(
        read.runtime().last_failure().unwrap().diagnostics()[0]
            .message
            .contains("negative-control probe")
    );
    assert_eq!(storage.snapshot().diagnostic_loans.get(), 1);
    assert!(owner.runtime_backend_status().confirmed.is_none());
    assert!(owner.runtime_backend_status().fault_reported);
    output.fill(9.0);
    let allocation = allocation_counter::measure(|| {
        assert!(matches!(
            owner.render_runtime(
                AudioBlockMut::new(&mut output, 256, ChannelLayout::Stereo).unwrap()
            ),
            Err(NativeRenderError::Faulted)
        ));
    });
    assert_eq!(allocation.count_total, 0);
    assert_eq!(allocation.count_current, 0);
    assert!(output.iter().all(|sample| *sample == 0.0));
    assert!(owner.compile_runtime().is_err());
    owner.request_runtime_end().unwrap();
    assert!(matches!(
        owner.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    assert!(storage.snapshot().programs_released());
    drop(owner);
    assert_eq!(storage.snapshot().diagnostic_loans.get(), 1);
    drop(read);
    assert!(storage.snapshot().is_empty());
}
fn pcm_limits() -> perty_engine::profile::RecordingLimits {
    use perty_engine::{
        profile::{CaptureLimits, CaptureLimitsInput},
        quantities::{
            CapturePassCount, CaptureResultCount, CaptureSourceCount, HeldNoteCount,
            ProjectionTickCount, TrackedInputNoteCount,
        },
        time::FrameCount,
    };
    perty_engine::profile::RecordingLimits::new(
        HeldNoteCount::limit(64).unwrap(),
        EventCount::limit(4096).unwrap(),
    )
    .unwrap()
    .with_capture(
        CaptureLimits::new(CaptureLimitsInput {
            max_tracked_input_notes: TrackedInputNoteCount::limit(64).unwrap(),
            max_capture_sources: CaptureSourceCount::limit(2).unwrap(),
            max_capture_passes: CapturePassCount::limit(2).unwrap(),
            max_pending_capture_results: CaptureResultCount::limit(2).unwrap(),
            max_capture_bytes: PreparedBytes::limit(2_000_000).unwrap(),
            max_audio_capture_frames: FrameCount::new(16384),
            max_projection_ticks: ProjectionTickCount::limit(4096).unwrap(),
            capture_lateness_allowance: FrameCount::ZERO,
        })
        .unwrap(),
    )
    .unwrap()
}
pub(crate) fn configuration(policy: MixPolicy) -> NativeBackendConfiguration {
    NativeBackendConfiguration {
        host: profile(),
        limits: limits(),
        policy,
        ownership: VoiceOwnership::Exclusive,
        transfers: transfers(),
        text: RuntimeDiagnosticTextLimit::try_new(1024).unwrap(),
        source_stop: perty_project::automation::SongTick::new(1000),
        request_capacity: SourcePassCount::new(8),
        capture_limits: pcm_limits(),
    }
}
fn reference(snapshot: &ProjectSnapshot, policy: MixPolicy) -> (SessionControl, SessionAudio) {
    let program = compile(snapshot, &requests(snapshot), profile(), limits(), policy).unwrap();
    let (mut control, mut audio) = SessionControl::prepare_exact(
        std::sync::Arc::clone(program.shared_plan()),
        program.notes().stream().try_copy().unwrap(),
        profile(),
        transfers(),
    )
    .unwrap();
    audio
        .enqueue(control.prepare_play(SampleTime::ZERO).unwrap())
        .unwrap();
    (control, audio)
}
fn compare_callback(
    owner: &mut RecordingOwner<ManagedNativeProgram, NativeBackend>,
    reference: &mut SessionAudio,
) {
    let mut actual = [0.0; 512];
    let mut expected = [0.0; 512];
    reference
        .render(AudioBlockMut::new(&mut expected, 256, ChannelLayout::Stereo).unwrap())
        .unwrap();
    let allocation = allocation_counter::measure(|| {
        owner
            .render_runtime(AudioBlockMut::new(&mut actual, 256, ChannelLayout::Stereo).unwrap())
            .unwrap()
    });
    assert_eq!(allocation.count_total, 0);
    assert_eq!(allocation.count_current, 0);
    assert_eq!(allocation.bytes_current, 0);
    assert!(actual.iter().any(|sample| *sample != 0.0));
    assert!(actual.iter().all(|sample| sample.is_finite()));
    assert_eq!(actual.map(f32::to_bits), expected.map(f32::to_bits));
}

#[test]
fn managed_owner_uses_real_native_ack_and_failed_compile_keeps_previous_pcm_and_diagnostics() {
    for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
        let service = service();
        let original = service.read().snapshot().clone();
        let (mut control, mut audio) = reference(&original, policy);
        let storage = ledger(u64::MAX);
        let mut owner = owner(service, storage.clone(), policy);
        assert!(matches!(
            owner.compile_runtime().unwrap(),
            Some(CompilationCompletion::Prepared)
        ));
        assert_eq!(owner.read().runtime().audible(), None);
        assert!(owner.prepare_runtime_activation().unwrap());
        assert!(matches!(
            owner.collect_runtime().unwrap().activation,
            RuntimeCollectionStatus::Pending
        ));
        assert_eq!(owner.read().runtime().audible(), None);
        compare_callback(&mut owner, &mut audio);
        assert!(matches!(
            owner.collect_runtime().unwrap().activation,
            RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
        ));
        assert_eq!(owner.read().runtime().audible(), Some(original.revision()));
        assert!(storage.snapshot().live);
        assert!(!storage.snapshot().pending);
        let audible_sequence = owner.read().runtime().audible_sequence();
        let current = owner.read();
        let graph = &current.snapshot().document().data().instruments[0]
            .patch
            .graph;
        let node = graph
            .nodes
            .iter()
            .find(|node| matches!(node.definition, NodeDefinition::Sampler(_)))
            .unwrap()
            .id;
        let edit = owner
            .edit(
                current.snapshot().revision().expected(),
                AtomicEdit::single(ProjectOperation::SetParameterField {
                    node,
                    change: perty_project::authoring::parameter_fields::FieldChange::new(
                        "/play_mode",
                        "\"Loop\"",
                    )
                    .unwrap(),
                }),
            )
            .unwrap();
        assert_eq!(edit.operation().effect(), OperationEffect::Complete);
        assert!(matches!(
            owner.compile_runtime().unwrap(),
            Some(CompilationCompletion::Failed)
        ));
        let failure_reader = owner.read();
        assert_ne!(failure_reader.runtime().editing(), original.revision());
        assert_eq!(
            failure_reader.runtime().audible(),
            Some(original.revision())
        );
        assert_eq!(
            failure_reader.runtime().audible_sequence(),
            audible_sequence
        );
        assert_eq!(failure_reader.runtime().prepared(), None);
        assert!(
            failure_reader
                .runtime()
                .last_failure()
                .unwrap()
                .diagnostics()[0]
                .message
                .contains("loop")
        );
        assert_eq!(storage.snapshot().diagnostic_loans.get(), 2);
        assert!(!storage.snapshot().pending);
        compare_callback(&mut owner, &mut audio);
        owner.request_runtime_plan().unwrap();
        assert!(matches!(
            owner.compile_runtime().unwrap(),
            Some(CompilationCompletion::Failed)
        ));
        assert_eq!(storage.snapshot().diagnostic_loans.get(), 3);
        compare_callback(&mut owner, &mut audio);
        owner.request_runtime_end().unwrap();
        let end = owner.collect_runtime().unwrap();
        assert!(matches!(end.end, RuntimeEndProgress::Ended));
        assert!(storage.snapshot().programs_released());
        assert!(!storage.snapshot().is_empty());
        drop(owner);
        assert_eq!(storage.snapshot().diagnostic_loans.get(), 1);
        drop(failure_reader);
        assert!(storage.snapshot().is_empty());
        // Release the reference's real command packet through its cold collector.
        while let Some(packet) = audio.take_completed() {
            let receipt = control.collect(packet).unwrap();
            assert!(matches!(receipt.outcome, SessionOutcome::Applied { .. }));
        }
    }
}

#[test]
fn managed_native_mandatory_diagnostic_denial_keeps_queued_ticket_and_state_untouched() {
    let storage = ledger(0);
    let mut owner = owner(service(), storage.clone(), MixPolicy::FloatHeadroom);
    let queued = owner.read().runtime().queued();
    let allocation = allocation_counter::measure(|| {
        assert!(matches!(
            owner.compile_runtime(),
            Err(RecordingError::Backend(BackendError::DiagnosticStorage(
                perty_project::authoring::compilation::RuntimeDiagnosticStorageError::Storage(
                    RuntimeStorageError::Bytes { .. }
                )
            )))
        ));
    });
    assert_eq!(allocation.count_total, 0);
    assert_eq!(owner.read().runtime().queued(), queued);
    assert_eq!(owner.read().runtime().compiling(), None);
    assert_eq!(owner.read().runtime().prepared(), None);
    assert_eq!(owner.read().runtime().audible(), None);
    assert!(storage.snapshot().is_empty());
}

#[test]
fn native_runtime_quote_classification_keeps_infrastructure_errors_fallible() {
    let storage = ledger(1_000_000);
    for error in [
        BackendError::Storage(RuntimeStorageError::ProgramLimit),
        BackendError::Storage(RuntimeStorageError::Overflow),
        BackendError::Storage(RuntimeStorageError::Poisoned),
        BackendError::Storage(RuntimeStorageError::Inconsistent),
        BackendError::Storage(RuntimeStorageError::NotPending),
        BackendError::State("invalid native quote or owner"),
    ] {
        let diagnostics = RuntimeDiagnosticBuffer::reserve(
            &storage,
            configuration(MixPolicy::FloatHeadroom).text,
        )
        .unwrap();
        assert!(NativeBackend::quote_refusal::<()>(error, diagnostics).is_err());
        assert!(storage.snapshot().is_empty());
    }
}

#[test]
fn compiler_quote_denial_keeps_charged_diagnostics_without_program_ownership() {
    let service = service();
    let read = service.read();
    let selected = requests(read.snapshot());
    let program = NativeProgramStorageQuote::for_input(
        read.snapshot(),
        &selected,
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let compiler_bytes = program.reservation_bytes().unwrap().as_u64()
        + RuntimeOwnerIdentity::backing_bytes().unwrap().as_u64()
        + bytes::<CompilationGrant>().unwrap().as_u64();
    let storage = ledger(compiler_bytes);
    let mut owner = owner(service, storage.clone(), MixPolicy::FloatHeadroom);
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Failed)
    ));
    assert!(storage.snapshot().programs_released());
    assert!(storage.snapshot().diagnostic_loans.get() > 0);
    let read = owner.read();
    let failure = read.runtime().last_failure().unwrap();
    assert_eq!(failure.revision(), read.snapshot().revision());
    assert_eq!(failure.session(), read.runtime().session());
    assert_eq!(owner.read().runtime().queued(), None);
    assert_eq!(owner.read().runtime().compiling(), None);
    assert_eq!(owner.read().runtime().prepared(), None);
    assert_eq!(owner.read().runtime().audible(), None);
    drop(read);
    drop(owner);
    assert!(storage.snapshot().is_empty());
}

#[test]
fn pending_role_denial_records_failure_and_explicit_retry_uses_new_native_grant() {
    let storage = ledger(u64::MAX);
    let mut owner = owner(service(), storage.clone(), MixPolicy::FloatHeadroom);
    let blocker = storage.reserve_program::<()>(RuntimeBytes::new(0)).unwrap();
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Failed)
    ));
    assert_eq!(owner.read().runtime().queued(), None);
    assert_eq!(owner.read().runtime().compiling(), None);
    assert!(owner.read().runtime().last_failure().is_some());
    assert!(storage.snapshot().charged.as_u64() > blocker.charged_bytes().as_u64());
    drop(blocker);
    owner.request_runtime_plan().unwrap();
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(storage.snapshot().pending);
    assert_eq!(owner.read().runtime().queued(), None);
}

#[test]
fn ending_before_first_callback_collects_actual_cancellation_and_never_claims_audible() {
    let storage = ledger(u64::MAX);
    let mut owner = owner(service(), storage.clone(), MixPolicy::FloatHeadroom);
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(owner.prepare_runtime_activation().unwrap());
    owner.request_runtime_end().unwrap();
    let reply = owner.collect_runtime().unwrap();
    assert!(matches!(reply.activation, RuntimeCollectionStatus::Refused));
    assert_eq!(owner.read().runtime().audible(), None);
    assert!(matches!(reply.end, RuntimeEndProgress::Ended));
    assert!(storage.snapshot().programs_released());
    assert!(owner.read().runtime().last_failure().is_some());
    drop(owner);
    assert!(storage.snapshot().is_empty());
}

#[test]
fn queued_revision_adds_all_new_placements_to_the_actual_native_program() {
    let service = service();
    let original = service.read().snapshot().clone();
    let (_, mut old_audio) = reference(&original, MixPolicy::FloatHeadroom);
    let mut owner = owner(service, ledger(u64::MAX), MixPolicy::FloatHeadroom);
    let perty_project::timeline::Placement::Pattern(placed) =
        &original.document().data().placements[0]
    else {
        panic!("pattern fixture");
    };
    let edit = owner
        .edit(
            original.revision().expected(),
            AtomicEdit::single(ProjectOperation::PlaceClip(PlaceClip {
                source: ClipSource::Pattern {
                    pattern: placed.pattern,
                    transpose: placed.transpose,
                    gain: placed.gain,
                },
                track: TrackTarget::Existing(placed.track),
                start: placed.start,
                length_override: placed.length_override,
                loop_mode: placed.loop_mode,
                node_bindings: placed.node_bindings.clone(),
            })),
        )
        .unwrap();
    assert_eq!(edit.operation().effect(), OperationEffect::Complete);
    let current = owner.read().snapshot().clone();
    assert_eq!(
        current.document().data().placements.len(),
        original.document().data().placements.len() + 1
    );
    let (_, mut expected_audio) = reference(&current, MixPolicy::FloatHeadroom);
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(owner.prepare_runtime_activation().unwrap());
    let mut actual = [0.0; 512];
    let mut expected = [0.0; 512];
    let mut previous = [0.0; 512];
    owner
        .render_runtime(AudioBlockMut::new(&mut actual, 256, ChannelLayout::Stereo).unwrap())
        .unwrap();
    expected_audio
        .render(AudioBlockMut::new(&mut expected, 256, ChannelLayout::Stereo).unwrap())
        .unwrap();
    old_audio
        .render(AudioBlockMut::new(&mut previous, 256, ChannelLayout::Stereo).unwrap())
        .unwrap();
    assert_eq!(actual.map(f32::to_bits), expected.map(f32::to_bits));
    assert_ne!(actual.map(f32::to_bits), previous.map(f32::to_bits));
    assert!(matches!(
        owner.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
    ));
    assert_eq!(owner.read().runtime().audible(), Some(current.revision()));
}

#[test]
fn native_play_refusal_outside_end_releases_unpublished_owners_and_allows_a_new_grant() {
    use perty_project::authoring::compilation::CompilationCoordinator;
    let service = service();
    let current = service.read();
    let storage = ledger(u64::MAX);
    let mut backend =
        NativeBackend::new(storage.clone(), configuration(MixPolicy::FloatHeadroom)).unwrap();
    backend.bind_runtime(&current);
    let mut coordinator = CompilationCoordinator::new(current.snapshot().clone());
    let ticket = coordinator.begin_compilation().unwrap().unwrap();
    let program = ManagedNativeProgram::compile(
        &storage,
        current.snapshot(),
        &requests(current.snapshot()),
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    assert!(matches!(
        coordinator.finish_compilation(ticket, Ok(program)).unwrap(),
        CompilationCompletion::Prepared
    ));
    let (program, token) = coordinator.take_activation().unwrap().unwrap().into_parts();
    let grant = NativeActivationGrant::reserve(&program, profile(), transfers()).unwrap();
    let (control, mut audio) = NativeSession::prepare_pair(&program, &grant).unwrap();
    // Actual native cancellation independent of the host's ending flag. This
    // seeds only the refusal path, never a successful source qualification.
    audio.close_after_quiescence().unwrap();
    backend.session = Some(NativeFamilyOwners::initial(
        NativeSession {
            control,
            audio,
            program,
            reservation: grant.reservation,
            uncollected: None,
            start_receipt: None,
        },
        NativeFailureControl::Disabled,
    ));
    backend.pending = Some(token);
    backend.activation_diagnostics =
        Some(NativeConfirmationGrant::reserve(&storage, backend.text).unwrap());
    let RuntimeCollection::RefusedBeforeAdoption(token, diagnostics) = backend.collect_runtime()
    else {
        panic!("actual cancellation must be collected");
    };
    coordinator.refuse_activation(token, diagnostics).unwrap();
    assert!(backend.session.is_none());
    assert!(!backend.status.ending);
    assert!(backend.runtime_admission_ready().is_ok());
    assert!(storage.snapshot().programs_released());
    let retry = storage.reserve_program::<()>(RuntimeBytes::new(0)).unwrap();
    drop(retry);
    drop(coordinator);
    assert!(storage.snapshot().is_empty());
}

#[test]
fn applied_play_collected_after_end_never_requalifies_the_closing_session() {
    let storage = ledger(u64::MAX);
    let mut owner = owner(service(), storage.clone(), MixPolicy::FloatHeadroom);
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(owner.prepare_runtime_activation().unwrap());
    let mut output = [0.0; 512];
    owner
        .render_runtime(AudioBlockMut::new(&mut output, 256, ChannelLayout::Stereo).unwrap())
        .unwrap();
    owner.request_runtime_end().unwrap();
    let reply = owner.collect_runtime().unwrap();
    assert!(matches!(reply.activation, RuntimeCollectionStatus::Refused));
    assert!(!owner.runtime_backend_status().qualified);
    assert!(owner.runtime_backend_status().fault.is_none());
    assert!(matches!(
        owner.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    assert!(storage.snapshot().programs_released());
    assert_eq!(storage.snapshot().diagnostic_loans.get(), 1);
    drop(owner);
    assert!(storage.snapshot().is_empty());
}

#[test]
fn repeated_placement_compiles_every_occupied_pass_and_the_later_pass_is_audible() {
    use perty_project::{
        automation::SongTick,
        occurrence::{PlacementPass, TransportPass},
    };
    let service = service_with_loop_mode(perty_project::timeline::LoopMode::Repeat);
    let snapshot = service.read().snapshot().clone();
    let placed = snapshot.document().data().placements[0].id();
    let mut config = configuration(MixPolicy::FloatHeadroom);
    config.source_stop = SongTick::new(
        snapshot.document().data().patterns[0]
            .length
            .as_u64()
            .checked_mul(2)
            .unwrap()
            .checked_add(1000)
            .unwrap(),
    );
    // Independent explicit expected pass list: do not use the fixture's pass-0
    // requests helper, which cannot be an oracle for Repeat coverage.
    let expected = [
        PlacementSourceRequest::new(
            placed,
            PlacementPass::new(0),
            TransportPass::new(0),
            config.source_stop,
        ),
        PlacementSourceRequest::new(
            placed,
            PlacementPass::new(1),
            TransportPass::new(0),
            config.source_stop,
        ),
    ];
    let program = compile(
        &snapshot,
        &expected,
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let second_on = program
        .notes()
        .stream()
        .events()
        .iter()
        .filter(|event| {
            matches!(
                event.payload(),
                perty_engine::schedule::exact::ExactCompiledPayload::NoteOn { .. }
            )
        })
        .nth(1)
        .unwrap()
        .position()
        .as_u64();
    assert!(second_on > 0);
    let (mut reference_control, mut reference_audio) = SessionControl::prepare_exact(
        std::sync::Arc::clone(program.shared_plan()),
        program.notes().stream().try_copy().unwrap(),
        profile(),
        transfers(),
    )
    .unwrap();
    reference_audio
        .enqueue(reference_control.prepare_play(SampleTime::ZERO).unwrap())
        .unwrap();
    let first_only = compile(
        &snapshot,
        &expected[..1],
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let (mut first_control, mut first_audio) = SessionControl::prepare_exact(
        std::sync::Arc::clone(first_only.shared_plan()),
        first_only.notes().stream().try_copy().unwrap(),
        profile(),
        transfers(),
    )
    .unwrap();
    first_audio
        .enqueue(first_control.prepare_play(SampleTime::ZERO).unwrap())
        .unwrap();
    let storage = ledger(u64::MAX);
    let mut owner = configured_owner(service, storage.clone(), config);
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(owner.prepare_runtime_activation().unwrap());
    let mut later_pass_audible = false;
    let blocks = second_on.checked_add(512).unwrap().div_ceil(256);
    for _ in 0..blocks {
        let mut actual = [0.0; 512];
        let mut reference = [0.0; 512];
        let mut first = [0.0; 512];
        let allocation = allocation_counter::measure(|| {
            owner
                .render_runtime(
                    AudioBlockMut::new(&mut actual, 256, ChannelLayout::Stereo).unwrap(),
                )
                .unwrap()
        });
        assert_eq!(allocation.count_total, 0);
        assert_eq!(allocation.count_current, 0);
        reference_audio
            .render(AudioBlockMut::new(&mut reference, 256, ChannelLayout::Stereo).unwrap())
            .unwrap();
        first_audio
            .render(AudioBlockMut::new(&mut first, 256, ChannelLayout::Stereo).unwrap())
            .unwrap();
        assert_eq!(actual.map(f32::to_bits), reference.map(f32::to_bits));
        later_pass_audible |= actual.iter().any(|sample| *sample != 0.0)
            && actual.map(f32::to_bits) != first.map(f32::to_bits);
    }
    assert!(
        later_pass_audible,
        "pass 1 must change actual output beyond pass-0-only playback"
    );
    assert!(matches!(
        owner.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
    ));
    assert_eq!(owner.read().runtime().audible(), Some(snapshot.revision()));
    owner.request_runtime_end().unwrap();
    assert!(matches!(
        owner.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    assert!(storage.snapshot().is_empty());

    let mut limited_config = config;
    limited_config.request_capacity = SourcePassCount::new(1);
    let mut limited = NativeBackend::new(ledger(u64::MAX), limited_config).unwrap();
    let allocation = allocation_counter::measure(|| {
        assert!(matches!(
            limited.refresh_requests(&snapshot),
            Err(BackendError::State(_))
        ));
    });
    assert_eq!(allocation.count_total, 0);
    assert_eq!(limited.selected.capacity(), 1);
}

fn assert_selection_refusal_preserves_queue(
    mut owner: RecordingOwner<ManagedNativeProgram, NativeBackend>,
    storage: &RuntimeStorage,
    message: &str,
) {
    let queued = owner.read().runtime().queued();
    assert!(queued.is_some());
    let allocation = allocation_counter::measure(|| {
        let Err(RecordingError::Backend(BackendError::State(reason))) = owner.compile_runtime()
        else {
            panic!("source selection must refuse before consuming compilation");
        };
        assert!(reason.contains(message));
    });
    assert_eq!(allocation.count_total, 0);
    assert_eq!(owner.read().runtime().queued(), queued);
    assert!(owner.read().runtime().compiling().is_none());
    assert!(owner.read().runtime().prepared().is_none());
    assert!(owner.read().runtime().audible().is_none());
    assert!(owner.read().runtime().last_failure().is_none());
    assert!(storage.snapshot().is_empty());
}

#[test]
fn every_selection_refusal_keeps_the_real_owner_queued_without_native_or_program_credit() {
    use perty_project::{
        authoring::AllocationAuthority,
        automation::SongTick,
        document::{AutomationTrack, Track, TrackMetadata},
        identity::{ClipId, PlacementId, TrackId},
        patterns::ClipLength,
        timeline::{AutomationClip, AutomationPlacement, Placement},
        values::ProjectColor,
    };
    let storage = ledger(u64::MAX);
    let mut config = configuration(MixPolicy::FloatHeadroom);
    config.request_capacity = SourcePassCount::new(1);
    let repeated = service_with_loop_mode(perty_project::timeline::LoopMode::Repeat);
    let limited = configured_owner(repeated, storage.clone(), config);
    assert_selection_refusal_preserves_queue(limited, &storage, "capacity");

    let (mut data, assets) = fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let clip: ClipId = batch.allocate().unwrap();
    let track: TrackId = batch.allocate().unwrap();
    let placement: PlacementId = batch.allocate().unwrap();
    data.automation_clips.push(AutomationClip {
        id: clip,
        name: "Unqualified source".into(),
        description: String::new(),
        length: ClipLength::try_from(960).unwrap(),
        node_slots: vec![],
        lanes: vec![],
    });
    data.tracks.push(Track::Automation(AutomationTrack {
        id: track,
        metadata: TrackMetadata {
            name: "Automation source".into(),
            description: String::new(),
            color: ProjectColor::new([0; 4]),
        },
        enabled: true,
        target: None,
        automation: vec![],
    }));
    data.placements
        .push(Placement::Automation(AutomationPlacement {
            id: placement,
            clip,
            track,
            start: SongTick::new(0),
            length_override: None,
            loop_mode: perty_project::timeline::LoopMode::Clip,
            node_bindings: vec![],
        }));
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let unsupported = owner(
        service_from_candidate(data, assets),
        storage.clone(),
        MixPolicy::FloatHeadroom,
    );
    assert_selection_refusal_preserves_queue(unsupported, &storage, "automation");

    // Invalid clock bindings cannot be injected through this owner: canonical
    // ClipLength rejects zero and timeline validation rejects end overflow.
    assert!(ClipLength::try_from(0).is_err());
    let (mut data, assets) = fixture();
    let Placement::Pattern(placed) = &mut data.placements[0] else {
        panic!("pattern fixture");
    };
    placed.start = SongTick::new(u64::MAX);
    assert!(
        OpenInstanceRegistry::new(OpenInstanceCount::new(1))
            .open(data, assets)
            .is_err()
    );
}

#[test]
fn enabled_transport_loop_refuses_before_ticket_but_disabled_region_remains_ordinary_playback() {
    for enabled in [true, false] {
        let (mut data, assets) = fixture();
        data.transport.loop_region = Some(perty_project::transport::TransportLoop {
            start: perty_project::automation::SongTick::new(0),
            end: perty_project::automation::SongTick::new(960),
            enabled,
        });
        let storage = ledger(u64::MAX);
        let mut owner = owner(
            service_from_candidate(data, assets),
            storage.clone(),
            MixPolicy::FloatHeadroom,
        );
        if enabled {
            assert_selection_refusal_preserves_queue(owner, &storage, "transport-loop");
        } else {
            assert!(matches!(
                owner.compile_runtime().unwrap(),
                Some(CompilationCompletion::Prepared)
            ));
            assert!(owner.read().runtime().prepared().is_some());
            assert!(owner.read().runtime().audible().is_none());
        }
    }
}

#[test]
fn actual_render_failure_invalidates_qualification_and_blocks_new_runtime_work() {
    let storage = ledger(u64::MAX);
    let mut owner = owner(service(), storage.clone(), MixPolicy::FloatHeadroom);
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(owner.prepare_runtime_activation().unwrap());
    let mut valid = [0.0; 512];
    owner
        .render_runtime(AudioBlockMut::new(&mut valid, 256, ChannelLayout::Stereo).unwrap())
        .unwrap();
    assert!(matches!(
        owner.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
    ));
    owner.request_runtime_plan().unwrap();
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    let prepared = owner.read().runtime().prepared();
    let before = storage.snapshot();
    // This is a real core terminal refusal: the admitted host maximum is 256.
    let mut oversized = [9.0; 514];
    let allocation = allocation_counter::measure(|| {
        assert!(matches!(
            owner.render_runtime(
                AudioBlockMut::new(&mut oversized, 257, ChannelLayout::Stereo).unwrap()
            ),
            Err(NativeRenderError::Render(_))
        ));
    });
    assert_eq!(allocation.count_total, 0);
    assert_eq!(allocation.count_current, 0);
    assert!(oversized.iter().all(|sample| *sample == 0.0));
    assert!(!owner.runtime_backend_status().qualified);
    assert!(owner.runtime_backend_status().fault.is_some());
    let first_fault = owner.runtime_backend_status().render_fault;
    assert!(
        matches!(owner.render_runtime(AudioBlockMut::new(&mut valid, 256, ChannelLayout::Stereo).unwrap()), Err(NativeRenderError::Render(error)) if Some(error) == first_fault)
    );
    assert_eq!(owner.runtime_backend_status().render_fault, first_fault);
    assert!(matches!(
        owner.compile_runtime(),
        Err(RecordingError::Backend(BackendError::State(_)))
    ));
    assert!(matches!(
        owner.prepare_runtime_activation(),
        Err(RecordingError::Backend(BackendError::State(_)))
    ));
    assert_eq!(owner.read().runtime().prepared(), prepared);
    assert_eq!(storage.snapshot(), before);
    assert!(matches!(
        owner.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Unavailable(
            perty_project::authoring::compilation::RuntimeUnavailabilityDisposition::Observed
        )
    ));
    let failure_reader = owner.read();
    assert!(failure_reader.runtime().audible().is_none());
    assert_eq!(failure_reader.runtime().prepared(), prepared);
    let failure = failure_reader.runtime().last_failure().unwrap();
    assert_eq!(
        failure.diagnostics()[0].message,
        owner
            .runtime_backend_status()
            .render_fault
            .unwrap()
            .to_string()
    );
    assert!(owner.runtime_backend_status().fault_reported);
    owner.request_runtime_end().unwrap();
    let mut ended = false;
    for _ in 0..3 {
        if matches!(
            owner.collect_runtime().unwrap().end,
            RuntimeEndProgress::Ended
        ) {
            ended = true;
            break;
        }
    }
    assert!(ended);
    assert!(owner.read().runtime().audible().is_none());
    assert!(storage.snapshot().programs_released());
    drop(owner);
    assert_eq!(storage.snapshot().diagnostic_loans.get(), 1);
    drop(failure_reader);
    assert!(storage.snapshot().is_empty());
}

#[test]
fn normal_inactive_callbacks_do_not_poison_the_next_real_native_activation() {
    let storage = ledger(u64::MAX);
    let mut owner = owner(service(), storage.clone(), MixPolicy::FloatHeadroom);
    let mut output = [9.0; 512];
    assert!(matches!(
        owner.render_runtime(AudioBlockMut::new(&mut output, 256, ChannelLayout::Stereo).unwrap()),
        Err(NativeRenderError::Inactive)
    ));
    assert!(output.iter().all(|sample| *sample == 0.0));
    assert!(owner.runtime_backend_status().fault.is_none());
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(owner.prepare_runtime_activation().unwrap());
    owner
        .render_runtime(AudioBlockMut::new(&mut output, 256, ChannelLayout::Stereo).unwrap())
        .unwrap();
    assert!(matches!(
        owner.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
    ));
    owner.request_runtime_end().unwrap();
    assert!(matches!(
        owner.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    assert!(owner.runtime_backend_status().fault.is_none());
    assert!(storage.snapshot().is_empty());
}

#[test]
fn actual_fault_before_initial_collection_never_confirms_an_audible_program() {
    for end_before_collect in [false, true] {
        let storage = ledger(u64::MAX);
        let mut owner = owner(service(), storage.clone(), MixPolicy::FloatHeadroom);
        assert!(matches!(
            owner.compile_runtime().unwrap(),
            Some(CompilationCompletion::Prepared)
        ));
        assert!(owner.prepare_runtime_activation().unwrap());
        let mut valid = [0.0; 512];
        owner
            .render_runtime(AudioBlockMut::new(&mut valid, 256, ChannelLayout::Stereo).unwrap())
            .unwrap();
        let mut oversized = [9.0; 514];
        assert!(matches!(
            owner.render_runtime(
                AudioBlockMut::new(&mut oversized, 257, ChannelLayout::Stereo).unwrap()
            ),
            Err(NativeRenderError::Render(_))
        ));
        if end_before_collect {
            owner.request_runtime_end().unwrap();
        }
        assert!(matches!(
            owner.collect_runtime().unwrap().activation,
            RuntimeCollectionStatus::Refused
        ));
        assert!(owner.read().runtime().audible().is_none());
        assert!(owner.read().runtime().last_failure().is_some());
        assert!(owner.runtime_backend_status().confirmed.is_none());
        assert!(owner.runtime_backend_status().fault_reported);
        if !end_before_collect {
            owner.request_runtime_end().unwrap();
        }
        assert!(matches!(
            owner.collect_runtime().unwrap().end,
            RuntimeEndProgress::Ended
        ));
        assert!(storage.snapshot().programs_released());
        drop(owner);
        assert!(storage.snapshot().is_empty());
    }
}

#[test]
fn active_fault_is_reported_before_an_immediate_requested_end_can_finish() {
    let storage = ledger(u64::MAX);
    let mut owner = owner(service(), storage.clone(), MixPolicy::FloatHeadroom);
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(owner.prepare_runtime_activation().unwrap());
    let mut valid = [0.0; 512];
    owner
        .render_runtime(AudioBlockMut::new(&mut valid, 256, ChannelLayout::Stereo).unwrap())
        .unwrap();
    assert!(matches!(
        owner.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
    ));
    let mut oversized = [9.0; 514];
    assert!(matches!(
        owner.render_runtime(
            AudioBlockMut::new(&mut oversized, 257, ChannelLayout::Stereo).unwrap()
        ),
        Err(NativeRenderError::Render(_))
    ));
    owner.request_runtime_end().unwrap();
    assert!(matches!(
        owner.observe_session_ended(),
        Err(RecordingError::Unresolved)
    ));
    let reply = owner.collect_runtime().unwrap();
    assert!(matches!(
        reply.activation,
        RuntimeCollectionStatus::Unavailable(
            perty_project::authoring::compilation::RuntimeUnavailabilityDisposition::Observed
        )
    ));
    assert!(matches!(reply.end, RuntimeEndProgress::Pending));
    assert!(owner.read().runtime().audible().is_none());
    assert!(owner.read().runtime().last_failure().is_some());
    assert!(owner.runtime_backend_status().fault_reported);
    assert!(matches!(
        owner.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    assert!(storage.snapshot().programs_released());
    drop(owner);
    assert!(storage.snapshot().is_empty());
}

#[test]
fn a_missing_fatal_report_pair_refuses_end_and_rebind_without_dropping_the_surviving_buffer() {
    let storage = ledger(u64::MAX);
    let mut backend =
        NativeBackend::new(storage.clone(), configuration(MixPolicy::FloatHeadroom)).unwrap();
    backend.active_diagnostics =
        Some(RuntimeDiagnosticBuffer::reserve(&storage, backend.text).unwrap());
    backend.status.fail("fatal report pair is inconsistent");
    backend.status.ending = true;
    backend.status.close_confirmed = true;
    let before = storage.snapshot();
    assert!(matches!(
        backend.collect_runtime(),
        RuntimeCollection::Pending
    ));
    assert!(!backend.runtime_end_ready().unwrap());
    assert!(!backend.released());
    assert!(backend.preflight_runtime_bind(&service().read()).is_err());
    assert!(backend.active_diagnostics.is_some());
    assert!(!backend.status.fault_reported);
    assert_eq!(storage.snapshot(), before);
    drop(backend);
    assert!(storage.snapshot().is_empty());
}

#[test]
fn refused_close_or_persistent_collection_failure_reports_fault_but_keeps_actual_native_owners() {
    for probe in [
        NativeFailureControl::Close,
        NativeFailureControl::CollectionAfterQualification,
    ] {
        let storage = ledger(u64::MAX);
        let mut backend =
            NativeBackend::new(storage.clone(), configuration(MixPolicy::FloatHeadroom)).unwrap();
        // This witness uses negative controls only after qualification. Initial
        // program, Play, render and confirmation all use their actual owners.
        backend.failure_control = probe;
        let mut owner = owner_from_backend(service(), backend);
        assert!(matches!(
            owner.compile_runtime().unwrap(),
            Some(CompilationCompletion::Prepared)
        ));
        assert!(owner.prepare_runtime_activation().unwrap());
        let mut output = [0.0; 512];
        owner
            .render_runtime(AudioBlockMut::new(&mut output, 256, ChannelLayout::Stereo).unwrap())
            .unwrap();
        assert!(matches!(
            owner.collect_runtime().unwrap().activation,
            RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
        ));
        if probe == NativeFailureControl::Close {
            assert!(owner.request_runtime_end().is_err());
            assert!(owner.request_runtime_end().is_err());
        } else {
            owner.request_runtime_end().unwrap();
        }
        assert!(matches!(
            owner.collect_runtime().unwrap().activation,
            RuntimeCollectionStatus::Unavailable(
                perty_project::authoring::compilation::RuntimeUnavailabilityDisposition::Observed
            )
        ));
        assert!(owner.read().runtime().audible().is_none());
        assert!(owner.read().runtime().last_failure().is_some());
        assert!(owner.runtime_backend_status().fault_reported);
        output.fill(9.0);
        assert!(matches!(
            owner.render_runtime(
                AudioBlockMut::new(&mut output, 256, ChannelLayout::Stereo).unwrap()
            ),
            Err(NativeRenderError::Faulted)
        ));
        assert!(output.iter().all(|sample| *sample == 0.0));
        for _ in 0..3 {
            let reply = owner.collect_runtime().unwrap();
            assert!(matches!(reply.activation, RuntimeCollectionStatus::Pending));
            assert!(matches!(reply.end, RuntimeEndProgress::Pending));
        }
        assert!(!owner.read().runtime().is_ended());
        assert!(!storage.snapshot().programs_released());
        assert!(owner.can_close().is_err());
        drop(owner);
        assert!(storage.snapshot().is_empty());
    }
}

#[test]
fn coordinator_rejection_of_an_emitted_fault_preserves_report_completion_and_blocks_release_explicitly()
 {
    let storage = ledger(u64::MAX);
    let mut backend =
        NativeBackend::new(storage.clone(), configuration(MixPolicy::FloatHeadroom)).unwrap();
    backend.status.fail("native fault already emitted");
    backend.status.fault_reported = true;
    backend.runtime_confirmation_failed(&CoordinatorError::ForeignTicket, None);
    assert!(backend.status.fault_reported);
    assert!(backend.status.confirmation_failed);
    assert!(!backend.released());
    assert!(backend.preflight_runtime_bind(&service().read()).is_err());
    assert!(backend.runtime_admission_ready().is_err());
    assert!(storage.snapshot().is_empty());
}
