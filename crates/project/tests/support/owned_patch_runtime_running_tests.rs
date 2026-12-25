//! Managed owner witnesses against the existing actual Core reset behavior.
use super::*;
use perty_engine::host::session::transfer::replacement::{
    PlanReplacementOutcome, RunningEditMode, RunningReplacementRequest,
};

pub(super) fn render_owner(
    owner: &mut RecordingOwner<ManagedNativeProgram, NativeBackend>,
    frames: usize,
) -> Vec<f32> {
    let mut output = vec![9.0; frames * 2];
    let allocation = allocation_counter::measure(|| {
        owner
            .render_runtime(AudioBlockMut::new(&mut output, frames, ChannelLayout::Stereo).unwrap())
            .unwrap()
    });
    assert_eq!(allocation.count_total, 0);
    assert_eq!(allocation.count_current, 0);
    assert_eq!(allocation.bytes_current, 0);
    output
}
pub(super) fn activate(
    owner: &mut RecordingOwner<ManagedNativeProgram, NativeBackend>,
    frames: usize,
) {
    assert!(
        matches!(
            owner.compile_runtime().unwrap(),
            Some(CompilationCompletion::Prepared)
        ),
        "native compiler diagnostics: {:?}",
        owner.read().runtime().last_failure()
    );
    assert!(owner.prepare_runtime_activation().unwrap());
    render_owner(owner, frames);
    assert!(matches!(
        owner.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
    ));
}
fn assert_source_arm_refusal(
    owner: &mut RecordingOwner<ManagedNativeProgram, NativeBackend>,
    storage: &RuntimeStorage,
    reason: &'static str,
) {
    let snapshot = owner.read().snapshot().clone();
    let context = ArmContext {
        pattern: snapshot.document().data().patterns[0].id,
        base: snapshot,
        source: SourceInterval::new(
            perty_project::automation::SongTick::new(0),
            perty_project::automation::SongTick::new(1),
        )
        .unwrap(),
        destination: NoteDestination {
            origin: perty_project::notes::ClipTick::new(0),
            evidence: MappingEvidence::ExplicitPatternOrigin,
        },
        mode: NoteCommitMode::Overdub,
        quantization: RecordingQuantization::Off,
    };
    let before = storage.snapshot();
    assert!(
        matches!(owner.arm(RecordingIntent::Notes(context), NativeArmInput::NotesUnavailable), Err(RecordingError::Backend(BackendError::State(actual))) if actual == reason)
    );
    assert_eq!(storage.snapshot(), before);
    assert_eq!(owner.enumerate().unwrap().len(), 0);
}

#[test]
fn source_preconditions_refuse_every_unconfirmed_reset_stage_and_keep_original_read_facts() {
    for frames in [0, 1, 64] {
        let storage = ledger(u64::MAX);
        let mut owner = owner(service(), storage.clone(), MixPolicy::FloatHeadroom);
        activate(&mut owner, 256);
        let original = owner
            .runtime_backend_status()
            .confirmed
            .as_ref()
            .unwrap()
            .view()
            .clone();
        assert_source_arm_refusal(
            &mut owner,
            &storage,
            "native note source integration is incomplete",
        );
        owner.request_runtime_plan().unwrap();
        assert!(matches!(
            owner.compile_runtime().unwrap(),
            Some(CompilationCompletion::Prepared)
        ));
        assert!(owner.prepare_runtime_activation().unwrap());
        if frames != 0 {
            render_owner(&mut owner, frames);
        }
        assert!(original.matches(owner.read().runtime()));
        assert_source_arm_refusal(
            &mut owner,
            &storage,
            "native source does not match the qualified original plan and epoch",
        );
        if frames < 64 {
            render_owner(&mut owner, 64 - frames);
        }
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
        assert_eq!(original.revision(), current.revision());
        assert_ne!(original.sequence(), current.sequence());
        assert!(!original.same_observation(current));
        assert!(!original.matches(owner.read().runtime()));
        assert_source_arm_refusal(
            &mut owner,
            &storage,
            "native note source integration is incomplete",
        );
        assert_eq!(storage.snapshot().confirmation_loans.get(), 2);
        owner.request_runtime_end().unwrap();
        assert!(matches!(
            owner.collect_runtime().unwrap().end,
            RuntimeEndProgress::Ended
        ));
        assert!(storage.snapshot().programs_released());
        owner.can_close().unwrap();
        drop(owner);
        assert_eq!(storage.snapshot().confirmation_loans.get(), 1);
        assert_eq!(storage.snapshot().charged, storage.snapshot().confirmations);
        drop(original);
        assert!(storage.snapshot().is_empty());
    }
}

#[test]
fn actual_native_fault_reports_once_while_its_original_read_view_outlives_the_owner() {
    let storage = ledger(u64::MAX);
    let mut owner = owner(service(), storage.clone(), MixPolicy::FloatHeadroom);
    activate(&mut owner, 256);
    let original = owner
        .runtime_backend_status()
        .confirmed
        .as_ref()
        .unwrap()
        .view()
        .clone();
    let mut output = [9.0; 514];
    let measured = allocation_counter::measure(|| {
        assert!(
            owner
                .render_runtime(
                    AudioBlockMut::new(&mut output, 257, ChannelLayout::Stereo).unwrap()
                )
                .is_err()
        );
    });
    assert_eq!(measured.count_total, 0);
    assert_eq!(measured.count_current, 0);
    assert!(matches!(
        owner.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Unavailable(
            perty_project::authoring::compilation::RuntimeUnavailabilityDisposition::Observed
        )
    ));
    assert!(owner.runtime_backend_status().confirmed.is_none());
    assert!(owner.read().runtime().audible().is_none());
    assert!(!original.matches(owner.read().runtime()));
    assert!(matches!(
        owner.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Pending
    ));
    owner.request_runtime_end().unwrap();
    assert!(matches!(
        owner.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    let read = owner.read();
    owner.can_close().unwrap();
    drop(owner);
    assert_eq!(storage.snapshot().confirmation_loans.get(), 1);
    assert_eq!(storage.snapshot().diagnostic_loans.get(), 1);
    drop(read);
    assert_eq!(storage.snapshot().charged, storage.snapshot().confirmations);
    assert!(storage.snapshot().programs_released());
    drop(original);
    assert!(storage.snapshot().is_empty());
}
fn add_future_note(
    owner: &mut RecordingOwner<ManagedNativeProgram, NativeBackend>,
) -> ProjectSnapshot {
    add_note_at(owner, perty_project::notes::ClipTick::new(16))
}
fn add_note_at(
    owner: &mut RecordingOwner<ManagedNativeProgram, NativeBackend>,
    start: perty_project::notes::ClipTick,
) -> ProjectSnapshot {
    let current = owner.read();
    let pattern = &current.snapshot().document().data().patterns[0];
    let edit = owner
        .edit(
            current.snapshot().revision().expected(),
            AtomicEdit::single(ProjectOperation::AddNote {
                pattern: PatternTarget::Existing(pattern.id),
                draft: NoteDraft {
                    start,
                    duration: Some(TickSpan::new(64)),
                    pitch: perty_core::MidiNote::A4,
                    velocity: pattern.notes[0].velocity,
                    legato: false,
                    glide: None,
                    expression: None,
                    ornament: None,
                    note_graph: None,
                },
            }),
        )
        .unwrap();
    assert_eq!(edit.operation().effect(), OperationEffect::Complete);
    owner.read().snapshot().clone()
}
fn reset_reference(
    control: &mut SessionControl,
    audio: &mut SessionAudio,
    snapshot: &ProjectSnapshot,
    policy: MixPolicy,
    frames: usize,
    expected_prefix: perty_engine::time::FrameCount,
) -> Vec<f32> {
    let program = compile(snapshot, &requests(snapshot), profile(), limits(), policy).unwrap();
    let boundary = audio.clock();
    let mut packet = control
        .prepare_running_exact_replacement(
            std::sync::Arc::clone(program.shared_plan()),
            program.notes().stream().try_copy().unwrap(),
            RunningReplacementRequest {
                profile: profile(),
                transfer: transfers(),
                song_end: None,
                maximum_timeline_events: EventCount::limit(16_384).unwrap(),
                mode: RunningEditMode::Reset,
            },
            |_| Some(boundary),
        )
        .unwrap();
    let prefix = usize::try_from(
        audio
            .frames_until_running_boundary(&packet)
            .unwrap()
            .as_u64(),
    )
    .unwrap();
    assert_eq!(u64::try_from(prefix).unwrap(), expected_prefix.as_u64());
    let mut expected = vec![9.0; frames * 2];
    if prefix != 0 {
        audio
            .render(
                AudioBlockMut::new(&mut expected[..prefix * 2], prefix, ChannelLayout::Stereo)
                    .unwrap(),
            )
            .unwrap();
    }
    packet = audio.begin_running_replacement(packet).unwrap();
    audio
        .render_running_replacement(
            &mut packet,
            AudioBlockMut::new(
                &mut expected[prefix * 2..(prefix + 64) * 2],
                64,
                ChannelLayout::Stereo,
            )
            .unwrap(),
        )
        .unwrap();
    assert!(matches!(
        control.collect_replacement(packet).unwrap().outcome,
        PlanReplacementOutcome::Installed(_)
    ));
    let mut offset = prefix + 64;
    while offset < frames {
        let count = (frames - offset).min(256);
        audio
            .render(
                AudioBlockMut::new(
                    &mut expected[offset * 2..(offset + count) * 2],
                    count,
                    ChannelLayout::Stereo,
                )
                .unwrap(),
            )
            .unwrap();
        offset += count;
    }
    expected
}

#[test]
fn managed_running_reset_matches_actual_core_with_carry_and_every_callback_partition() {
    for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
        for carry_prefix in [0, 7] {
            for partition in [1, 7, 17, 64, 256] {
                let service = service();
                let original = service.read().snapshot().clone();
                let (mut control, mut audio) = reference(&original, policy);
                let mut prefix = vec![0.0; 512];
                audio
                    .render(AudioBlockMut::new(&mut prefix, 256, ChannelLayout::Stereo).unwrap())
                    .unwrap();
                while let Some(packet) = audio.take_completed() {
                    let receipt = control.collect(packet).unwrap();
                    assert!(matches!(receipt.outcome, SessionOutcome::Applied { .. }));
                }
                let storage = ledger(u64::MAX);
                let mut owner = owner(service, storage.clone(), policy);
                activate(&mut owner, 256);
                if carry_prefix != 0 {
                    render_owner(&mut owner, carry_prefix);
                    let mut reference_carry = vec![0.0; carry_prefix * 2];
                    audio
                        .render(
                            AudioBlockMut::new(
                                &mut reference_carry,
                                carry_prefix,
                                ChannelLayout::Stereo,
                            )
                            .unwrap(),
                        )
                        .unwrap();
                }
                let old_sequence = owner.read().runtime().audible_sequence();
                let edited = add_future_note(&mut owner);
                assert!(matches!(
                    owner.compile_runtime().unwrap(),
                    Some(CompilationCompletion::Prepared)
                ));
                let before = storage.snapshot();
                let allocation = allocation_counter::measure(|| {
                    assert!(owner.prepare_runtime_activation().unwrap())
                });
                let reserved = storage.snapshot().charged.as_u64() - before.charged.as_u64();
                assert!(allocation.bytes_max <= reserved);
                assert!(u64::try_from(allocation.bytes_current).unwrap() <= reserved);
                assert_eq!(owner.read().runtime().audible(), Some(original.revision()));
                assert_eq!(owner.read().runtime().installing(), Some(edited.revision()));
                assert!(storage.snapshot().pending && storage.snapshot().live);
                let before_empty = storage.snapshot();
                for _ in 0..3 {
                    assert!(render_owner(&mut owner, 0).is_empty());
                }
                assert_eq!(storage.snapshot(), before_empty);
                assert!(owner.runtime_backend_status().qualified);
                assert!(matches!(
                    owner.collect_runtime().unwrap().activation,
                    RuntimeCollectionStatus::Pending
                ));
                let expected_prefix =
                    perty_engine::time::FrameCount::new(if carry_prefix == 0 { 0 } else { 57 });
                assert_eq!(
                    owner.runtime_backend_status().waiting_prefix,
                    Some(expected_prefix)
                );
                let expected = reset_reference(
                    &mut control,
                    &mut audio,
                    &edited,
                    policy,
                    768,
                    expected_prefix,
                );
                let mut actual = Vec::new();
                while actual.len() < expected.len() {
                    let count = partition.min((expected.len() - actual.len()) / 2);
                    actual.extend(render_owner(&mut owner, count));
                    if actual.len() < 128 {
                        assert_eq!(owner.read().runtime().audible(), Some(original.revision()));
                    }
                }
                assert_eq!(
                    actual.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                    expected.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
                );
                assert!(actual.iter().any(|sample| *sample != 0.0));
                assert!(
                    actual[actual.len() - 128..]
                        .iter()
                        .any(|sample| *sample != 0.0)
                );
                assert!(!owner.runtime_backend_status().qualified);
                assert_eq!(owner.read().runtime().audible(), Some(original.revision()));
                assert!(matches!(
                    owner.collect_runtime().unwrap().activation,
                    RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
                ));
                assert_eq!(owner.read().runtime().audible(), Some(edited.revision()));
                assert_ne!(owner.read().runtime().audible_sequence(), old_sequence);
                assert!(!storage.snapshot().pending);
                assert!(storage.snapshot().live);
                assert!(!storage.snapshot().retiring);
                owner.request_runtime_end().unwrap();
                assert!(matches!(
                    owner.collect_runtime().unwrap().end,
                    RuntimeEndProgress::Ended
                ));
                assert!(storage.snapshot().is_empty());
            }
        }
    }
}

#[test]
fn ending_a_ready_or_partial_reset_uses_actual_cancellation_or_fenced_collection() {
    for prefix in [0, 1, 17, 63, 64] {
        let storage = ledger(u64::MAX);
        let mut owner = owner(service(), storage.clone(), MixPolicy::FloatHeadroom);
        activate(&mut owner, 256);
        owner.request_runtime_plan().unwrap();
        assert!(matches!(
            owner.compile_runtime().unwrap(),
            Some(CompilationCompletion::Prepared)
        ));
        assert!(owner.prepare_runtime_activation().unwrap());
        if prefix != 0 {
            render_owner(&mut owner, prefix);
        }
        owner.request_runtime_end().unwrap();
        let reply = owner.collect_runtime().unwrap();
        assert!(matches!(reply.activation, RuntimeCollectionStatus::Refused));
        let outcome = owner
            .runtime_backend_status()
            .last_replacement
            .unwrap()
            .outcome;
        if prefix == 0 {
            assert_eq!(outcome, PlanReplacementOutcome::Cancelled);
        } else if prefix < 64 {
            assert!(matches!(outcome, PlanReplacementOutcome::Interrupted(_)));
        } else {
            assert!(matches!(outcome, PlanReplacementOutcome::Installed(_)));
        }
        assert!(owner.read().runtime().installing().is_none());
        assert!(!owner.runtime_backend_status().qualified);
        assert!(owner.runtime_backend_status().fault.is_none());
        if !matches!(reply.end, RuntimeEndProgress::Ended) {
            assert!(matches!(
                owner.collect_runtime().unwrap().end,
                RuntimeEndProgress::Ended
            ));
        }
        assert!(storage.snapshot().programs_released());
        drop(owner);
        assert!(storage.snapshot().is_empty());
    }
}

#[test]
fn ready_reset_with_unconsumed_carry_ignores_empty_callbacks_and_cancels_only_the_incoming_owner() {
    let storage = ledger(u64::MAX);
    let mut owner = owner(service(), storage.clone(), MixPolicy::FloatHeadroom);
    activate(&mut owner, 256);
    render_owner(&mut owner, 7);
    let old = owner.read().runtime().audible();
    owner.request_runtime_plan().unwrap();
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(owner.prepare_runtime_activation().unwrap());
    assert_eq!(
        owner
            .runtime_backend_status()
            .waiting_prefix
            .unwrap()
            .as_u64(),
        57
    );
    let before = storage.snapshot();
    assert!(render_owner(&mut owner, 0).is_empty());
    assert!(render_owner(&mut owner, 0).is_empty());
    assert_eq!(storage.snapshot(), before);
    assert!(owner.runtime_backend_status().qualified);
    assert_eq!(owner.read().runtime().audible(), old);
    owner.request_runtime_end().unwrap();
    // Actual cancellation freed only the unpublished incoming generation.
    assert!(!storage.snapshot().pending);
    assert!(storage.snapshot().live);
    let reply = owner.collect_runtime().unwrap();
    assert!(matches!(reply.activation, RuntimeCollectionStatus::Refused));
    assert_eq!(
        owner
            .runtime_backend_status()
            .last_replacement
            .unwrap()
            .outcome,
        PlanReplacementOutcome::Cancelled
    );
    assert_eq!(owner.read().runtime().audible(), old);
    assert!(matches!(reply.end, RuntimeEndProgress::Pending));
    assert!(storage.snapshot().live);
    assert!(matches!(
        owner.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    assert!(storage.snapshot().programs_released());
    drop(owner);
    assert!(storage.snapshot().is_empty());
}

fn profile_with_one_compiled_event() -> HostProfile {
    use perty_engine::profile::{EventLimits, ProducerShares, RenderLimits};
    let base = profile();
    let limits = base.limits();
    let events = limits.events();
    let shares = events.shares();
    let shares = ProducerShares::new(
        EventCount::limit(1).unwrap(),
        shares.authored_runtime_event_share(),
        shares.live_event_share(),
        shares.session_event_share(),
        shares.internal_event_share(),
        shares.release_event_share(),
        shares.release_hold_capacity(),
    )
    .unwrap();
    let events = EventLimits::new(
        events.max_events_per_quantum(),
        events.max_note_expansion_per_tick(),
        events.max_scheduled_events_in_flight(),
        events.forward_event_horizon(),
        events.queues(),
        shares,
    )
    .unwrap();
    let limits = RenderLimits::new(
        limits.stream(),
        limits.graph(),
        limits.voices(),
        events,
        limits.observation(),
        limits.mixing(),
        limits.memory(),
        limits.script(),
        limits.recording(),
        limits.cost(),
    )
    .unwrap();
    HostProfile::new(base.capabilities(), limits)
        .unwrap()
        .with_sampler_selection(base.limits().sampler_selection().unwrap())
}

#[test]
fn actual_position_dependent_core_preparation_refusal_returns_the_original_installation_work() {
    let storage = ledger(u64::MAX);
    let mut config = configuration(MixPolicy::FloatHeadroom);
    config.host = profile_with_one_compiled_event();
    let mut owner = configured_owner(service(), storage.clone(), config);
    activate(&mut owner, 256);
    let original = owner.read().runtime().audible();
    let edited = add_note_at(&mut owner, perty_project::notes::ClipTick::new(12));
    let native = compile(
        &edited,
        &requests(&edited),
        config.host,
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let onset = native.notes().stream().events()[1].position().as_u64();
    assert!((256..320).contains(&onset));
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(!owner.prepare_runtime_activation().unwrap());
    let read = owner.read();
    assert!(read.runtime().prepared().is_none());
    assert!(read.runtime().installing().is_none());
    assert_eq!(
        read.runtime().last_failure().unwrap().revision(),
        edited.revision()
    );
    assert!(
        read.runtime().last_failure().unwrap().diagnostics()[0]
            .message
            .contains("compiled event share")
    );
    assert_eq!(read.runtime().audible(), original);
    assert!(owner.runtime_backend_status().qualified);
    assert!(owner.runtime_backend_status().fault.is_none());
    assert!(!storage.snapshot().pending);
    assert!(storage.snapshot().live);
    assert!(
        render_owner(&mut owner, 256)
            .iter()
            .any(|sample| *sample != 0.0)
    );
    owner.request_runtime_end().unwrap();
    assert!(matches!(
        owner.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    drop(owner);
    drop(read);
    assert!(storage.snapshot().is_empty());
}

#[test]
fn running_byte_denial_is_pure_before_the_token_and_keeps_the_old_actual_pcm() {
    // This deliberately occupies the finite test ledger. It is a denial-only
    // pressure fixture, never a substitute for pricing real program storage.
    let storage = ledger(u64::MAX / 2);
    let mut owner = owner(service(), storage.clone(), MixPolicy::FloatHeadroom);
    activate(&mut owner, 256);
    let edited = add_future_note(&mut owner);
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    let remaining = storage.limits().bytes.as_u64() - storage.snapshot().charged.as_u64();
    let header = u64::try_from(size_of::<RuntimeDiagnosticReservation>()).unwrap();
    let pressure = storage
        .reserve_diagnostic(RuntimeBytes::new(remaining - header))
        .unwrap();
    let before = storage.snapshot();
    assert_eq!(
        allocation_counter::measure(|| assert!(matches!(
            owner.prepare_runtime_activation(),
            Err(RecordingError::Backend(BackendError::DiagnosticStorage(
                perty_project::authoring::compilation::RuntimeDiagnosticStorageError::Storage(
                    RuntimeStorageError::Bytes { .. }
                )
            )))
        )))
        .count_total,
        0
    );
    assert_eq!(storage.snapshot(), before);
    assert_eq!(owner.read().runtime().prepared(), Some(edited.revision()));
    assert!(owner.read().runtime().installing().is_none());
    assert!(owner.runtime_backend_status().qualified);
    assert!(
        render_owner(&mut owner, 256)
            .iter()
            .any(|sample| *sample != 0.0)
    );
    drop(pressure);
    assert!(owner.prepare_runtime_activation().unwrap());
    render_owner(&mut owner, 64);
    assert!(matches!(
        owner.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
    ));
    owner.request_runtime_end().unwrap();
    assert!(matches!(
        owner.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    assert!(storage.snapshot().is_empty());
}

#[test]
fn running_quote_refusal_records_current_failure_keeps_old_pcm_and_retries_explicitly() {
    let storage = ledger(u64::MAX / 2);
    let mut owner = owner(service(), storage.clone(), MixPolicy::FloatHeadroom);
    activate(&mut owner, 256);
    let audible = owner.read().runtime().audible().unwrap();
    let edited = add_future_note(&mut owner);
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    // Leave exactly the actual diagnostic/confirmation quote available. This
    // pressure loan tests denial only; it is not a native preparation witness.
    let before = storage.snapshot().charged.as_u64();
    let diagnostics =
        NativeConfirmationGrant::reserve(&storage, configuration(MixPolicy::FloatHeadroom).text)
            .unwrap();
    let diagnostic_bytes = storage.snapshot().charged.as_u64() - before;
    drop(diagnostics);
    let remaining = storage.limits().bytes.as_u64() - storage.snapshot().charged.as_u64();
    let header = u64::try_from(size_of::<RuntimeDiagnosticReservation>()).unwrap();
    let pressure = storage
        .reserve_diagnostic(RuntimeBytes::new(remaining - diagnostic_bytes - header))
        .unwrap();
    assert!(!owner.prepare_runtime_activation().unwrap());
    let read = owner.read();
    let failure = read.runtime().last_failure().unwrap();
    assert_eq!(failure.revision(), edited.revision());
    assert_eq!(failure.session(), read.runtime().session());
    assert!(failure.diagnostics().iter().any(|row| {
        row.code == RuntimeDiagnosticCode::AdmissionRefused
            && row.message.contains("exceeds available")
    }));
    assert_eq!(read.runtime().audible(), Some(audible));
    assert!(read.runtime().prepared().is_none());
    assert!(read.runtime().installing().is_none());
    assert!(owner.runtime_backend_status().qualified);
    assert!(
        render_owner(&mut owner, 256)
            .iter()
            .any(|sample| *sample != 0.0)
    );
    drop(read);
    drop(pressure);
    owner.request_runtime_plan().unwrap();
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(owner.prepare_runtime_activation().unwrap());
    render_owner(&mut owner, 64);
    assert!(matches!(
        owner.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
    ));
    assert_eq!(owner.read().runtime().audible(), Some(edited.revision()));
    replacement::close_owner(owner);
    assert!(storage.snapshot().is_empty());
}

#[test]
fn actual_partial_or_later_installed_render_fault_is_attributed_to_the_incoming_work() {
    for prefix in [1, 17, 64] {
        for close_before_collect in [false, true] {
            let storage = ledger(u64::MAX);
            let mut owner = owner(service(), storage.clone(), MixPolicy::FloatHeadroom);
            activate(&mut owner, 256);
            let edited = add_future_note(&mut owner);
            assert!(matches!(
                owner.compile_runtime().unwrap(),
                Some(CompilationCompletion::Prepared)
            ));
            assert!(owner.prepare_runtime_activation().unwrap());
            render_owner(&mut owner, prefix);
            let mut output = [9.0; 514];
            let allocation = allocation_counter::measure(|| {
                assert!(matches!(
                    owner.render_runtime(
                        AudioBlockMut::new(&mut output, 257, ChannelLayout::Stereo).unwrap()
                    ),
                    Err(NativeRenderError::Render(_))
                ))
            });
            assert_eq!(allocation.count_total, 0);
            assert_eq!(allocation.count_current, 0);
            assert!(output.iter().all(|sample| *sample == 0.0));
            if close_before_collect {
                owner.request_runtime_end().unwrap();
            }
            assert!(matches!(
                owner.collect_runtime().unwrap().activation,
                RuntimeCollectionStatus::Refused
            ));
            let read = owner.read();
            assert!(read.runtime().audible().is_none());
            assert_eq!(
                read.runtime().last_failure().unwrap().revision(),
                edited.revision()
            );
            assert!(!owner.runtime_backend_status().qualified);
            assert!(owner.runtime_backend_status().fault_reported);
            assert!(storage.snapshot().live);
            assert!(!storage.snapshot().pending);
            assert!(!storage.snapshot().retiring);
            if !close_before_collect {
                owner.request_runtime_end().unwrap();
            }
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
    }
}

#[test]
fn whole_owner_drop_releases_both_generations_from_every_reset_stage() {
    for prefix in [0, 1, 17, 64] {
        let storage = ledger(u64::MAX);
        let mut owner = owner(service(), storage.clone(), MixPolicy::FloatHeadroom);
        activate(&mut owner, 256);
        owner.request_runtime_plan().unwrap();
        assert!(matches!(
            owner.compile_runtime().unwrap(),
            Some(CompilationCompletion::Prepared)
        ));
        assert!(owner.prepare_runtime_activation().unwrap());
        if prefix != 0 {
            render_owner(&mut owner, prefix);
        }
        assert!(storage.snapshot().pending && storage.snapshot().live);
        drop(owner);
        assert!(storage.snapshot().is_empty());
    }
}

#[test]
fn actual_role_promotion_failure_retains_both_programs_and_leases_until_whole_owner_drop() {
    let storage = ledger(u64::MAX);
    let mut backend =
        NativeBackend::new(storage.clone(), configuration(MixPolicy::FloatHeadroom)).unwrap();
    backend.failure_control = NativeFailureControl::PrematurePromotion;
    let mut owner = owner_from_backend(service(), backend);
    activate(&mut owner, 256);
    let edited = add_future_note(&mut owner);
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(owner.prepare_runtime_activation().unwrap());
    render_owner(&mut owner, 64);
    let before = storage.snapshot();
    assert!(matches!(
        owner.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Refused
    ));
    let after = storage.snapshot();
    assert!(after.live && after.retiring);
    assert!(!after.pending);
    assert_eq!(
        before.charged.as_u64() - before.diagnostics.as_u64() - before.confirmations.as_u64(),
        after.charged.as_u64() - after.diagnostics.as_u64() - after.confirmations.as_u64()
    );
    assert!(matches!(
        owner
            .runtime_backend_status()
            .last_replacement
            .unwrap()
            .outcome,
        PlanReplacementOutcome::Installed(_)
    ));
    let read = owner.read();
    assert!(read.runtime().audible().is_none());
    assert_eq!(
        read.runtime().last_failure().unwrap().revision(),
        edited.revision()
    );
    assert!(
        read.runtime().last_failure().unwrap().diagnostics()[0]
            .message
            .contains("pending")
    );
    assert!(!owner.runtime_backend_status().qualified);
    assert!(matches!(
        owner.render_runtime(
            AudioBlockMut::new(&mut [9.0; 128], 64, ChannelLayout::Stereo).unwrap()
        ),
        Err(NativeRenderError::Faulted)
    ));
    owner.request_runtime_end().unwrap();
    assert!(matches!(
        owner.collect_runtime().unwrap().end,
        RuntimeEndProgress::Pending
    ));
    assert!(owner.can_close().is_err());
    assert!(!storage.snapshot().programs_released());
    drop(owner);
    assert!(storage.snapshot().programs_released());
    assert_eq!(storage.snapshot().diagnostic_loans.get(), 1);
    drop(read);
    assert!(storage.snapshot().is_empty());
}
