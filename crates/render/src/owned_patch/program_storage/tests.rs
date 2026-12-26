use super::*;
use crate::owned_patch::{ManagedNativeProgram, NativeProgramStorageQuote, ProgramStorageError};
use crate::tests::owned_patch_cases::{
    capture, effect_storage_fixture, fixture, limits, modulation_storage_fixture, profile, render,
    requests,
};
use perty_project::authoring::recording::{
    RuntimeProgramLimit, RuntimeProgramStage, RuntimeStorageLimits,
};
fn ledger(bytes: u64, programs: u8) -> RuntimeStorage {
    RuntimeStorage::new(RuntimeStorageLimits {
        bytes: RuntimeBytes::new(bytes),
        programs: RuntimeProgramLimit::try_new(programs).unwrap(),
    })
}
fn rate_profile(rate: u32) -> HostProfile {
    HostProfile::harness(
        perty_engine::quantities::SampleRate::new(
            perty_core::DeviceSampleRate::new(rate).unwrap().as_f32(),
        )
        .unwrap(),
        perty_engine::time::FrameCount::new(256),
        perty_engine::quantities::ChannelLayout::Stereo,
    )
    .unwrap()
    .with_sampler_selection(profile().limits().sampler_selection().unwrap())
}

#[test]
fn managed_native_compiler_prices_and_renders_one_unchanged_source_at_three_rates() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let digest = perty_project::format::SemanticProjectDigest::of(snapshot.document()).unwrap();
    let mut previous = 0;
    for rate in [44_100, 48_000, 96_000] {
        let host = rate_profile(rate);
        let mut limits = limits();
        limits.pcm = PreparedBytes::measured(128_000);
        limits.pcm_profile = sampler_core_bridge::preparation_profile(host).unwrap();
        let mut quote = None;
        let measured = allocation_counter::measure(|| {
            quote = Some(
                NativeProgramStorageQuote::for_input(
                    &snapshot,
                    &selected,
                    limits,
                    MixPolicy::FloatHeadroom,
                )
                .unwrap(),
            );
        });
        assert_eq!(measured.count_total, 0);
        let quote = quote.unwrap();
        assert!(quote.construction_backing_bound().as_u64() > previous);
        previous = quote.construction_backing_bound().as_u64();
        let required = quote.reservation_bytes().unwrap().as_u64();
        let short = ledger(required - 1, 3);
        let measured = allocation_counter::measure(|| {
            assert!(matches!(
                ManagedNativeProgram::compile(
                    &short,
                    &snapshot,
                    &selected,
                    host,
                    limits,
                    MixPolicy::FloatHeadroom
                ),
                Err(ProgramStorageError::Reservation(
                    RuntimeStorageError::Bytes { .. }
                ))
            ));
        });
        assert_eq!(measured.count_total, 0);
        assert!(short.snapshot().is_empty());
        let storage = ledger(required, 3);
        let mut managed = None;
        let measured = allocation_counter::measure(|| {
            managed = Some(
                ManagedNativeProgram::compile(
                    &storage,
                    &snapshot,
                    &selected,
                    host,
                    limits,
                    MixPolicy::FloatHeadroom,
                )
                .unwrap(),
            );
        });
        let managed = managed.unwrap();
        let program = managed.outcome().as_ref().unwrap();
        quote.check_views(program).unwrap();
        assert!(measured.bytes_max <= quote.construction_backing_bound().as_u64());
        assert!(
            u64::try_from(measured.bytes_current).unwrap()
                <= quote.retained_backing_bound().as_u64()
        );
        assert_eq!(
            program.plan().sample_rate(),
            host.capabilities().sample_rate()
        );
        assert!(
            program
                .plan()
                .prepared_samples()
                .iter()
                .all(|pcm| pcm.rate() == host.capabilities().sample_rate())
        );
        let audio = crate::tests::owned_patch_cases::render_at(program, 512, host);
        assert!(audio.iter().all(|sample| sample.is_finite()));
        assert!(audio.iter().any(|sample| *sample != 0.0));
        assert_eq!(
            perty_project::format::SemanticProjectDigest::of(snapshot.document()).unwrap(),
            digest
        );
        drop(managed);
        assert!(storage.snapshot().is_empty());
    }
}

#[test]
fn a_compiler_profile_different_from_the_actual_host_refuses_before_reservation_or_allocation() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let storage = ledger(u64::MAX, 3);
    let host = rate_profile(48_000);
    let measured = allocation_counter::measure(|| {
        assert!(matches!(
            ManagedNativeProgram::compile(
                &storage,
                &snapshot,
                &selected,
                host,
                limits(),
                MixPolicy::FloatHeadroom
            ),
            Err(ProgramStorageError::Sampler(
                sampler_core_bridge::BridgeError::Unsupported("compiler PCM profile mismatch")
            ))
        ));
    });
    assert_eq!(measured.count_total, 0);
    assert!(storage.snapshot().is_empty());
    let binding = binding(&snapshot, &selected, &limits()).unwrap();
    let measured = allocation_counter::measure(|| {
        assert!(matches!(
            super::super::compile(
                &snapshot,
                &selected,
                host,
                limits(),
                MixPolicy::FloatHeadroom
            ),
            Err(Fault::Tuning(
                sampler_core_bridge::BridgeError::Unsupported("compiler PCM profile mismatch")
            ))
        ));
        assert!(matches!(
            lower_graph_ir(
                &snapshot,
                &binding,
                host,
                &limits(),
                MixPolicy::FloatHeadroom,
                VoiceOwnership::Exclusive
            ),
            Err(Fault::Tuning(
                sampler_core_bridge::BridgeError::Unsupported("compiler PCM profile mismatch")
            ))
        ));
        assert!(matches!(
            project_graph::prepare(
                &snapshot,
                &selected,
                host,
                &limits(),
                MixPolicy::FloatHeadroom,
                true
            ),
            Err(Fault::Tuning(
                sampler_core_bridge::BridgeError::Unsupported("compiler PCM profile mismatch")
            ))
        ));
    });
    assert_eq!(measured.count_total, 0);
}

fn snapshots() -> Vec<ProjectSnapshot> {
    let (data, assets) = fixture();
    vec![
        capture(data, assets),
        expanded_sampler(),
        sampler_without_envelope(false),
        modulation_storage_fixture(),
        effect_storage_fixture(),
    ]
}

fn sampler_without_envelope(silent: bool) -> ProjectSnapshot {
    let (mut data, assets) = fixture();
    let graph = &mut data.instruments[0].patch.graph;
    graph
        .nodes
        .retain(|node| matches!(node.definition, NodeDefinition::Sampler(_)));
    graph.edges.clear();
    let sampler = &mut graph.nodes[0];
    let NodeDefinition::Sampler(settings) = &mut sampler.definition else {
        unreachable!()
    };
    settings.direction = perty_project::choices::PlayDirection::Reverse;
    settings.play_mode = perty_project::choices::SamplerPlayMode::Sustain;
    settings.pitch_tracking = false;
    settings.fine_tune =
        perty_project::values::AuthoredCents::try_from(perty_core::Cents::new(9.0).unwrap())
            .unwrap();
    settings.start_offset = perty_project::sampling::UnitValue::try_from(0.25).unwrap();
    if silent {
        settings.level =
            perty_project::values::LinearGain::try_from(perty_core::Gain::SILENT).unwrap();
    }
    graph.output = Some(perty_project::graph::GraphEndpoint {
        node: sampler.id,
        port: perty_project::values::PortKey::try_from("out".to_owned()).unwrap(),
    });
    capture(data, assets)
}

#[test]
fn managed_authored_sampler_without_envelope_is_a_real_note_target_and_sounds() {
    for silent in [false, true] {
        let snapshot = sampler_without_envelope(silent);
        let selected = requests(&snapshot);
        let quote = NativeProgramStorageQuote::for_input(
            &snapshot,
            &selected,
            limits(),
            MixPolicy::FloatHeadroom,
        )
        .unwrap();
        let storage = ledger(quote.reservation_bytes().unwrap().as_u64(), 3);
        let managed = ManagedNativeProgram::compile(
            &storage,
            &snapshot,
            &selected,
            profile(),
            limits(),
            MixPolicy::FloatHeadroom,
        )
        .unwrap();
        let program = managed.outcome().as_ref().unwrap();
        let sampler = snapshot.document().data().instruments[0].patch.graph.nodes[0].id;
        assert!(
            program
                .plan()
                .resolve_note(program.authored()[&sampler])
                .is_some()
        );
        assert_eq!(program.authored().len(), 1);
        assert_eq!(
            program
                .lowered_nodes()
                .iter()
                .filter(|node| matches!(
                    node.kind(),
                    perty_engine::ir::IrNodeKind::NoteSampler {
                        direction: perty_engine::sample::PlayDirection::Reverse,
                        ..
                    }
                ))
                .count(),
            1
        );
        assert!(
            !program
                .lowered_nodes()
                .iter()
                .any(|node| matches!(node.kind(), perty_engine::ir::IrNodeKind::Envelope { .. }))
        );
        quote.check_views(program).unwrap();
        let audio = render(program, 512);
        assert!(audio.iter().all(|sample| sample.is_finite()));
        assert_eq!(audio.iter().any(|sample| *sample != 0.0), !silent);
        drop(managed);
        assert!(storage.snapshot().is_empty());
    }
}
fn expanded_sampler() -> ProjectSnapshot {
    use perty_project::{
        authoring::AllocationAuthority,
        sampling::{SampleMap, SampleZone, SamplingData},
    };
    let (mut data, assets) = fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let map = &data.sampling.maps()[0];
    let first = map.zones()[0];
    let mut zones = vec![first];
    for _ in 1..16 {
        zones.push(SampleZone::new(
            batch.allocate().unwrap(),
            first.sample(),
            first.settings(),
        ));
    }
    data.sampling = SamplingData::new(
        data.sampling.samples().to_vec(),
        vec![SampleMap::new(map.id(), map.name().into(), map.selection(), zones).unwrap()],
    )
    .unwrap();
    // A separate authored sampler shares the whole map but remains inactive.
    // Quoting it must overcharge rather than decode or clone it during pricing.
    let mut inactive = data.instruments[0].patch.graph.nodes[0].clone();
    inactive.id = batch.allocate().unwrap();
    data.instruments[0].patch.graph.nodes.push(inactive);
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    capture(data, assets)
}

#[test]
fn managed_program_price_is_pure_and_dominates_actual_compiler_peak_and_retention() {
    for snapshot in snapshots() {
        let selected = requests(&snapshot);
        for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
            let mut quote = None;
            let info = allocation_counter::measure(|| {
                quote = Some(
                    NativeProgramStorageQuote::for_input(&snapshot, &selected, limits(), policy)
                        .unwrap(),
                );
            });
            assert_eq!(info.count_total, 0);
            let quote = quote.unwrap();
            assert!(
                quote.construction_backing_bound().as_u64()
                    >= quote.retained_backing_bound().as_u64()
            );
            let storage = ledger(quote.reservation_bytes().unwrap().as_u64(), 3);
            let mut managed = None;
            let info = allocation_counter::measure(|| {
                managed = Some(
                    ManagedNativeProgram::compile(
                        &storage,
                        &snapshot,
                        &selected,
                        profile(),
                        limits(),
                        policy,
                    )
                    .unwrap(),
                );
            });
            assert!(info.bytes_max <= quote.construction_backing_bound().as_u64());
            assert!(
                u64::try_from(info.bytes_current).unwrap()
                    <= quote.retained_backing_bound().as_u64()
            );
            let managed = managed.unwrap();
            assert!(managed.plan_view_backing_bound().as_u64() >= plan_header().unwrap().as_u64());
            assert_eq!(managed.charged_bytes(), quote.reservation_bytes().unwrap());
            assert_eq!(managed.requests(), selected);
            assert_eq!(managed.capture().revision(), snapshot.revision());
            let actual = managed.outcome().as_ref().unwrap();
            assert!(
                actual.plan().retained_view_backing_bytes().unwrap().get()
                    <= quote.plan_view.as_u64()
            );
            assert!(
                actual
                    .notes()
                    .stream()
                    .retained_backing_bytes()
                    .unwrap()
                    .get()
                    <= quote.input_view.as_u64()
            );
            assert_eq!(
                allocation_counter::measure(|| quote.check_views(actual).unwrap()).count_total,
                0
            );
            let parent = compile(&snapshot, &selected, profile(), limits(), policy).unwrap();
            source_storage::tests::compare(actual, &parent);
            let a = render(actual, 512);
            let b = render(&parent, 512);
            assert!(a.iter().all(|sample| sample.is_finite()));
            assert!(a.iter().any(|sample| *sample != 0.0));
            assert_eq!(
                a.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                b.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
            );
            drop(managed);
            assert!(storage.snapshot().is_empty());
        }
    }
}

#[test]
fn managed_program_byte_and_role_refusals_precede_native_compiler_entry() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let policy = MixPolicy::FloatHeadroom;
    let quote =
        NativeProgramStorageQuote::for_input(&snapshot, &selected, limits(), policy).unwrap();
    let requirement = quote.reservation_bytes().unwrap().as_u64();
    let storage = ledger(requirement - 1, 3);
    let mut attempt = None;
    let info = allocation_counter::measure(|| {
        attempt = Some(core_storage::hooks::with(None, false, || {
            ManagedNativeProgram::compile(
                &storage,
                &snapshot,
                &selected,
                profile(),
                limits(),
                policy,
            )
        }));
    });
    assert_eq!(info.count_total, 0);
    let (refusal, entries) = attempt.unwrap();
    assert_eq!(entries, 0);
    assert!(matches!(
        refusal,
        Err(ProgramStorageError::Reservation(
            RuntimeStorageError::Bytes { .. }
        ))
    ));
    assert!(storage.snapshot().is_empty());
    let storage = ledger(requirement * 3, 3);
    let mut first =
        ManagedNativeProgram::compile(&storage, &snapshot, &selected, profile(), limits(), policy)
            .unwrap();
    let before = storage.snapshot();
    let (refusal, entries) = core_storage::hooks::with(None, false, || {
        ManagedNativeProgram::compile(&storage, &snapshot, &selected, profile(), limits(), policy)
    });
    assert_eq!(entries, 0);
    assert!(matches!(
        refusal,
        Err(ProgramStorageError::Reservation(
            RuntimeStorageError::RoleBusy(RuntimeProgramStage::Pending)
        ))
    ));
    assert_eq!(storage.snapshot(), before);
    first.check_activation_slot().unwrap();
    first.promote_live().unwrap();
    let mut second =
        ManagedNativeProgram::compile(&storage, &snapshot, &selected, profile(), limits(), policy)
            .unwrap();
    second.promote_live().unwrap();
    let third =
        ManagedNativeProgram::compile(&storage, &snapshot, &selected, profile(), limits(), policy)
            .unwrap();
    let before = storage.snapshot();
    assert!(before.pending && before.live && before.retiring);
    assert!(third.check_activation_slot().is_err());
    assert_eq!(storage.snapshot(), before);
    drop(first);
    third.check_activation_slot().unwrap();
    drop(second);
    assert!(storage.snapshot().pending);
    drop(third);
    assert!(storage.snapshot().is_empty());
}

#[cfg(feature = "mixed-source-rehearsal")]
#[test]
fn managed_program_mixed_compiler_uses_the_same_ledger_and_actual_voice_split() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let split =
        MixedVoiceSplit::new(HeldNoteCount::measured(1), HeldNoteCount::measured(1)).unwrap();
    let ownership = VoiceOwnership::Mixed(split);
    let policy = MixPolicy::FloatHeadroom;
    let priced = price(&snapshot, &selected, limits(), policy, ownership).unwrap();
    let storage = ledger(priced.quote.reservation_bytes().unwrap().as_u64(), 3);
    let managed = ManagedNativeProgram::compile_with_ownership(
        &storage,
        &snapshot,
        &selected,
        profile(),
        limits(),
        policy,
        ownership,
    )
    .unwrap();
    let raw = compile_mixed(&snapshot, &selected, profile(), limits(), policy, split).unwrap();
    source_storage::tests::compare(managed.outcome().as_ref().unwrap(), &raw);
    assert_eq!(
        managed.charged_bytes(),
        priced.quote.reservation_bytes().unwrap()
    );
    drop(managed);
    assert!(storage.snapshot().is_empty());
}

#[test]
fn managed_program_retains_original_prefix_and_late_errors_until_cold_drop() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let policy = MixPolicy::FloatHeadroom;
    let mut early = limits();
    early.passes = SourcePassCount::new(0);
    let mut late = limits();
    late.clock = NoteClockSegmentCount::new(0);
    for limits in [early, late] {
        let expected = compile(&snapshot, &selected, profile(), limits, policy)
            .err()
            .unwrap();
        let quote =
            NativeProgramStorageQuote::for_input(&snapshot, &selected, limits, policy).unwrap();
        let native_bytes = u64::try_from(size_of::<RuntimeMemoryReservation>()).unwrap() + 1;
        let storage = ledger(
            quote.reservation_bytes().unwrap().as_u64() + native_bytes,
            3,
        );
        let managed = ManagedNativeProgram::compile(
            &storage,
            &snapshot,
            &selected,
            profile(),
            limits,
            policy,
        )
        .unwrap();
        assert_eq!(
            managed.outcome().as_ref().err().unwrap().to_string(),
            expected.to_string()
        );
        assert!(!storage.snapshot().is_empty());
        // The supplemental native owner keeps the same role alive even after P
        // is cold-dropped. This is ledger custody, not actual native adoption.
        let native = managed.reserve_native(RuntimeBytes::new(1)).unwrap();
        drop(managed);
        assert_eq!(storage.snapshot().charged, native.charged_bytes());
        assert_eq!(native.charged_bytes(), RuntimeBytes::new(native_bytes));
        assert!(storage.snapshot().pending);
        drop(native);
        assert!(storage.snapshot().is_empty());
    }
}

#[test]
fn managed_program_empty_duplicate_and_request_allocation_failures_keep_bounded_custody() {
    for empty in [false, true] {
        let (mut data, assets) = fixture();
        if empty {
            data.patterns[0].notes.clear();
            data.patterns[0].note_order.clear();
        }
        let snapshot = capture(data, assets);
        let base = requests(&snapshot);
        for count in [0, 1, 2, 4] {
            let selected: Vec<_> = base.iter().copied().cycle().take(count).collect();
            let policy = MixPolicy::FloatHeadroom;
            let mut quote = None;
            assert_eq!(
                allocation_counter::measure(|| {
                    quote = Some(
                        NativeProgramStorageQuote::for_input(
                            &snapshot,
                            &selected,
                            limits(),
                            policy,
                        )
                        .unwrap(),
                    );
                })
                .count_total,
                0
            );
            let quote = quote.unwrap();
            let storage = ledger(quote.reservation_bytes().unwrap().as_u64(), 3);
            let mut managed = None;
            let info = allocation_counter::measure(|| {
                managed = Some(
                    ManagedNativeProgram::compile(
                        &storage,
                        &snapshot,
                        &selected,
                        profile(),
                        limits(),
                        policy,
                    )
                    .unwrap(),
                );
            });
            assert!(info.bytes_max <= quote.construction_backing_bound().as_u64());
            assert!(
                u64::try_from(info.bytes_current).unwrap()
                    <= quote.retained_backing_bound().as_u64()
            );
            let managed = managed.unwrap();
            let parent = compile(&snapshot, &selected, profile(), limits(), policy);
            match (managed.outcome(), &parent) {
                (Ok(a), Ok(b)) => source_storage::tests::compare(a, b),
                (Err(a), Err(b)) => assert_eq!(a.to_string(), b.to_string()),
                _ => panic!("managed compiler changed ordinary success or refusal"),
            }
            drop(managed);
            assert!(storage.snapshot().is_empty());
        }
    }
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let quote = NativeProgramStorageQuote::for_input(
        &snapshot,
        &selected,
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let storage = ledger(quote.reservation_bytes().unwrap().as_u64(), 3);
    let managed = source_storage::faults::after(0, || {
        ManagedNativeProgram::compile(
            &storage,
            &snapshot,
            &selected,
            profile(),
            limits(),
            MixPolicy::FloatHeadroom,
        )
        .unwrap()
    });
    assert!(matches!(
        managed.outcome(),
        Err(Fault::SourceStorage(
            source_storage::SourceStorageError::Allocation {
                name: "managed requests",
                ..
            }
        ))
    ));
    assert_eq!(managed.charged_bytes(), quote.reservation_bytes().unwrap());
    assert!(managed.requests().is_empty());
    drop(managed);
    assert!(storage.snapshot().is_empty());
    let overflow = allocation_counter::measure(|| {
        assert!(
            bytes::<PlacementSourceRequest>(SourceStorageEntries::new(usize::MAX), "overflow")
                .is_err()
        );
        assert!(add(RuntimeBytes::new(u64::MAX), RuntimeBytes::new(1)).is_err());
    });
    assert_eq!(overflow.count_total, 0);
}

#[test]
fn managed_compiler_grant_owns_input_before_compilation_and_unused_drop_releases_pending() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let mut selected = requests(&snapshot);
    let expected = selected.clone();
    let policy = MixPolicy::FloatHeadroom;
    let quote =
        NativeProgramStorageQuote::for_input(&snapshot, &selected, limits(), policy).unwrap();
    let storage = ledger(quote.reservation_bytes().unwrap().as_u64(), 3);
    let (grant, entries) = core_storage::hooks::with(None, false, || {
        NativeCompilerGrant::reserve(
            &storage,
            &snapshot,
            &selected,
            profile(),
            limits(),
            policy,
            VoiceOwnership::Exclusive,
        )
        .unwrap()
    });
    assert_eq!(entries, 0);
    assert!(storage.snapshot().pending);
    assert_eq!(
        storage.snapshot().charged,
        quote.reservation_bytes().unwrap()
    );
    selected.clear();
    let (program, entries) = core_storage::hooks::with(None, false, || grant.compile());
    assert_eq!(entries, 1);
    assert_eq!(program.requests(), expected);
    assert!(
        render(program.outcome().as_ref().unwrap(), 512)
            .iter()
            .any(|s| *s != 0.0)
    );
    drop(program);
    assert!(storage.snapshot().is_empty());
    let info = allocation_counter::measure(|| {
        let (grant, entries) = core_storage::hooks::with(None, false, || {
            NativeCompilerGrant::reserve(
                &storage,
                &snapshot,
                &expected,
                profile(),
                limits(),
                policy,
                VoiceOwnership::Exclusive,
            )
            .unwrap()
        });
        assert_eq!(entries, 0);
        assert!(storage.snapshot().pending);
        drop(grant);
        assert!(storage.snapshot().is_empty());
    });
    assert_eq!(info.bytes_current, 0);
    assert_eq!(info.count_current, 0);
}

#[test]
fn managed_shared_plan_body_matches_the_supported_build_arc_layout() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let program = compile(
        &snapshot,
        &requests(&snapshot),
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let owned = program.plan().clone();
    let mut shared = None;
    let info = allocation_counter::measure(|| shared = Some(std::sync::Arc::new(owned)));
    assert_eq!(info.count_total, 1);
    assert_eq!(info.bytes_max, plan_header().unwrap().as_u64());
    assert_eq!(
        u64::try_from(info.bytes_current).unwrap(),
        plan_header().unwrap().as_u64()
    );
    assert_eq!(shared.as_deref(), Some(program.plan()));
}

#[test]
fn actual_native_compile_failure_returns_diagnostic_loan_and_frees_pending_for_retry() {
    use perty_project::authoring::compilation::{
        CompilationCompletion, CompilationCoordinator, RuntimeDiagnosticTextLimit,
    };
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let mut early = limits();
    early.passes = SourcePassCount::new(0);
    let mut late = limits();
    late.clock = NoteClockSegmentCount::new(0);
    for compiler_limits in [early, late] {
        let storage = ledger(u64::MAX, 1);
        let text_limit = RuntimeDiagnosticTextLimit::try_new(4096).unwrap();
        let mut coordinator = CompilationCoordinator::<ManagedNativeProgram>::new(snapshot.clone());
        let grant = NativeCompilerGrant::reserve(
            &storage,
            &snapshot,
            &selected,
            profile(),
            compiler_limits,
            MixPolicy::FloatHeadroom,
            VoiceOwnership::Exclusive,
        )
        .unwrap();
        let buffer = RuntimeDiagnosticBuffer::reserve(&storage, text_limit).unwrap();
        let ticket = coordinator.begin_compilation().unwrap().unwrap();
        let outcome = grant.compile_runtime(buffer);
        assert!(outcome.is_err());
        assert!(storage.snapshot().programs_released());
        assert_eq!(storage.snapshot().diagnostic_loans.get(), 1);
        assert!(matches!(
            coordinator.finish_compilation(ticket, outcome).unwrap(),
            CompilationCompletion::Failed
        ));
        let held = coordinator.observation();
        assert_eq!(held.prepared(), None);
        assert_eq!(held.audible(), None);
        let fault = compile(
            &snapshot,
            &selected,
            profile(),
            compiler_limits,
            MixPolicy::FloatHeadroom,
        )
        .err()
        .unwrap();
        let expected = fault.to_string();
        assert_eq!(
            held.last_failure().unwrap().diagnostics()[0].message,
            expected
        );
        let buffer = RuntimeDiagnosticBuffer::reserve(&storage, text_limit).unwrap();
        let mut formatted = None;
        assert_eq!(
            allocation_counter::measure(|| {
                formatted = Some(buffer.finish(RuntimeDiagnosticCode::CompilationFailed, &fault));
            })
            .count_total,
            0
        );
        assert_eq!(formatted.unwrap().as_slice()[0].message, expected);

        // The original diagnostic is still held, but its program role is free.
        // A real successful compiler retry must not retain an unused text loan.
        let grant = NativeCompilerGrant::reserve(
            &storage,
            &snapshot,
            &selected,
            profile(),
            limits(),
            MixPolicy::FloatHeadroom,
            VoiceOwnership::Exclusive,
        )
        .unwrap();
        let buffer = RuntimeDiagnosticBuffer::reserve(&storage, text_limit).unwrap();
        let program = grant
            .compile_runtime(buffer)
            .unwrap_or_else(|diagnostics| panic!("{:?}", diagnostics.as_slice()));
        assert!(program.outcome().is_ok());
        assert_eq!(storage.snapshot().diagnostic_loans.get(), 1);
        assert!(storage.snapshot().pending);
        drop(program);
        drop(coordinator);
        assert!(storage.snapshot().programs_released());
        assert!(!storage.snapshot().is_empty());
        drop(held);
        assert!(storage.snapshot().is_empty());
    }
}

#[cfg(feature = "mixed-source-rehearsal")]
#[test]
fn native_checked_compiler_rejects_unsealed_foreign_owner_and_same_revision_stale_sequence() {
    use perty_project::authoring::compilation::RuntimeDiagnosticTextLimit;
    use perty_project::authoring::{
        compilation::CompilationCoordinator, operations::CompileImpact,
    };
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let mut owner = CompilationCoordinator::<()>::new(snapshot.clone());
    let first = owner.begin_compilation().unwrap().unwrap();
    let previous_sequence = first.sequence();
    assert!(matches!(
        owner.finish_compilation(first, Ok(())).unwrap(),
        perty_project::authoring::compilation::CompilationCompletion::Prepared
    ));
    let ((), activation) = owner.take_activation().unwrap().unwrap().into_parts();
    owner.confirm_activation(activation).unwrap();
    owner
        .request(snapshot.clone(), CompileImpact::Plan)
        .unwrap();
    let current = owner.begin_compilation().unwrap().unwrap();
    assert_ne!(current.sequence(), previous_sequence);
    let mut foreign = CompilationCoordinator::<()>::new(snapshot.clone());
    let foreign_ticket = foreign.begin_compilation().unwrap().unwrap();
    assert_eq!(foreign_ticket.session(), current.session());
    assert_eq!(
        foreign_ticket.snapshot().revision(),
        current.snapshot().revision()
    );
    enum Case {
        Unsealed,
        ForeignOwner,
        StaleSequence,
    }
    for case in [Case::Unsealed, Case::ForeignOwner, Case::StaleSequence] {
        let storage = ledger(u64::MAX, 3);
        let mut grant = NativeCompilerGrant::reserve(
            &storage,
            &snapshot,
            &selected,
            profile(),
            limits(),
            MixPolicy::FloatHeadroom,
            VoiceOwnership::Exclusive,
        )
        .unwrap();
        // Private corruption controls only. No public constructor can attach a
        // seal, and the actual host receives its identity from queued input.
        match case {
            Case::Unsealed => {}
            Case::ForeignOwner | Case::StaleSequence => {
                grant
                    .reserve_wrapper(RuntimeOwnerIdentity::backing_bytes().unwrap())
                    .unwrap();
                grant.seal = Some(NativeCompilationSeal {
                    owner: match case {
                        Case::ForeignOwner => foreign_ticket.owner_identity(),
                        _ => current.owner_identity(),
                    },
                    session: current.session(),
                    sequence: match case {
                        Case::StaleSequence => previous_sequence,
                        _ => current.sequence(),
                    },
                });
            }
        }
        let buffer = RuntimeDiagnosticBuffer::reserve(
            &storage,
            RuntimeDiagnosticTextLimit::try_new(256).unwrap(),
        )
        .unwrap();
        let mut result = None;
        let allocation = allocation_counter::measure(|| {
            result = Some(grant.compile_checked(&current, buffer));
        });
        assert_eq!(
            allocation.count_total, 0,
            "refused seal must not enter the compiler"
        );
        let diagnostics = result.unwrap().err().unwrap();
        assert_eq!(
            diagnostics.as_slice()[0].code,
            RuntimeDiagnosticCode::AdmissionRefused
        );
        assert!(storage.snapshot().programs_released());
        assert_eq!(storage.snapshot().diagnostic_loans.get(), 1);
        drop(diagnostics);
        assert!(storage.snapshot().is_empty());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PricedView {
    Plan,
    Input,
}
impl PricedView {
    fn set(self, quote: &mut NativeProgramStorageQuote, bytes: RuntimeBytes) {
        match self {
            Self::Plan => quote.plan_view = bytes,
            Self::Input => quote.input_view = bytes,
        }
    }
    fn actual(self, program: &NativeProgram) -> RuntimeBytes {
        RuntimeBytes::new(match self {
            Self::Plan => program.plan().retained_view_backing_bytes().unwrap().get(),
            Self::Input => program
                .notes()
                .stream()
                .retained_backing_bytes()
                .unwrap()
                .get(),
        })
    }
    fn expected(self, required: RuntimeBytes, reserved: RuntimeBytes) -> Fault {
        match self {
            Self::Plan => Fault::PlanViewUnderquoted { required, reserved },
            Self::Input => Fault::InputViewUnderquoted { required, reserved },
        }
    }
}
#[test]
fn actual_native_view_thresholds_refuse_one_byte_short_and_accept_exact_without_allocation() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let program = compile(
        &snapshot,
        &selected,
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let quote = NativeProgramStorageQuote::for_input(
        &snapshot,
        &selected,
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    for view in [PricedView::Plan, PricedView::Input] {
        let required = view.actual(&program);
        assert!(required.as_u64() > 0);
        for reserved in [
            required.as_u64() - 1,
            required.as_u64(),
            required.as_u64() + 1,
        ] {
            let mut quoted = quote;
            let reserved = RuntimeBytes::new(reserved);
            view.set(&mut quoted, reserved);
            let mut result = None;
            let measured =
                allocation_counter::measure(|| result = Some(quoted.check_views(&program)));
            assert_eq!(measured.count_total, 0);
            let result = result.unwrap();
            if reserved.as_u64() < required.as_u64() {
                assert_eq!(
                    result.unwrap_err().to_string(),
                    view.expected(required, reserved).to_string()
                );
            } else {
                result.unwrap();
            }
        }
    }
}
#[test]
fn underquoted_native_compiler_never_extends_credit_and_drops_its_rejected_artifact() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let reference = compile(
        &snapshot,
        &selected,
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    for view in [PricedView::Plan, PricedView::Input] {
        let storage = ledger(u64::MAX, 1);
        let mut observed = None;
        let measured = allocation_counter::measure(|| {
            let mut grant = NativeCompilerGrant::reserve(
                &storage,
                &snapshot,
                &selected,
                profile(),
                limits(),
                MixPolicy::FloatHeadroom,
                VoiceOwnership::Exclusive,
            )
            .unwrap();
            let before = storage.snapshot();
            view.set(&mut grant.quote, RuntimeBytes::new(0));
            let (managed, entries) = core_storage::hooks::with(None, false, || grant.compile());
            let fault = match managed.outcome() {
                Err(Fault::PlanViewUnderquoted { required, reserved }) => {
                    Some((PricedView::Plan, *required, *reserved))
                }
                Err(Fault::InputViewUnderquoted { required, reserved }) => {
                    Some((PricedView::Input, *required, *reserved))
                }
                _ => None,
            };
            observed = Some((before, storage.snapshot(), entries, fault));
            drop(managed);
        });
        let (before, after, entries, fault) = observed.unwrap();
        assert_eq!(entries, 1);
        let (actual_view, required, reserved) = fault.unwrap();
        assert_eq!(actual_view, view);
        assert_eq!(required, view.actual(&reference));
        assert_eq!(reserved, RuntimeBytes::new(0));
        assert_eq!(before.charged, after.charged);
        assert!(before.pending && after.pending);
        assert_eq!(measured.bytes_current, 0);
        assert!(storage.snapshot().is_empty());
    }
}
#[test]
fn runtime_view_refusal_reports_actual_diagnostic_and_frees_pending_for_a_real_retry() {
    use perty_project::authoring::compilation::{
        CompilationCompletion, CompilationCoordinator, RuntimeDiagnosticTextLimit,
    };
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let reference = compile(
        &snapshot,
        &selected,
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    for view in [PricedView::Plan, PricedView::Input] {
        let storage = ledger(u64::MAX, 1);
        let text_limit = RuntimeDiagnosticTextLimit::try_new(512).unwrap();
        let mut coordinator = CompilationCoordinator::<ManagedNativeProgram>::new(snapshot.clone());
        let mut grant = NativeCompilerGrant::reserve(
            &storage,
            &snapshot,
            &selected,
            profile(),
            limits(),
            MixPolicy::FloatHeadroom,
            VoiceOwnership::Exclusive,
        )
        .unwrap();
        view.set(&mut grant.quote, RuntimeBytes::new(0));
        let diagnostics = RuntimeDiagnosticBuffer::reserve(&storage, text_limit).unwrap();
        let ticket = coordinator.begin_compilation().unwrap().unwrap();
        let result = grant.compile_runtime(diagnostics);
        assert!(result.is_err());
        assert!(storage.snapshot().programs_released());
        assert_eq!(storage.snapshot().diagnostic_loans.get(), 1);
        assert!(matches!(
            coordinator.finish_compilation(ticket, result).unwrap(),
            CompilationCompletion::Failed
        ));
        let observation = coordinator.observation();
        assert_eq!(observation.prepared(), None);
        assert_eq!(observation.audible(), None);
        let expected = view
            .expected(view.actual(&reference), RuntimeBytes::new(0))
            .to_string();
        let diagnostic = &observation.last_failure().unwrap().diagnostics()[0];
        assert_eq!(diagnostic.message, expected);
        assert_eq!(diagnostic.code, RuntimeDiagnosticCode::CompilationFailed);
        // The held failure remains charged, but its program slot is already free.
        let grant = NativeCompilerGrant::reserve(
            &storage,
            &snapshot,
            &selected,
            profile(),
            limits(),
            MixPolicy::FloatHeadroom,
            VoiceOwnership::Exclusive,
        )
        .unwrap();
        let diagnostics = RuntimeDiagnosticBuffer::reserve(&storage, text_limit).unwrap();
        let retry = grant.compile_runtime(diagnostics).unwrap();
        assert!(retry.outcome().is_ok());
        assert_eq!(storage.snapshot().diagnostic_loans.get(), 1);
        drop(retry);
        drop(coordinator);
        assert!(storage.snapshot().programs_released());
        assert!(!storage.snapshot().is_empty());
        drop(observation);
        assert!(storage.snapshot().is_empty());
    }
}

#[test]
fn exact_native_component_grants_still_compile_and_sound_without_late_credit() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let reference = compile(
        &snapshot,
        &selected,
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let expected = render(&reference, 512);
    assert!(expected.iter().any(|sample| *sample != 0.0));
    for view in [PricedView::Plan, PricedView::Input] {
        let storage = ledger(u64::MAX, 1);
        let mut grant = NativeCompilerGrant::reserve(
            &storage,
            &snapshot,
            &selected,
            profile(),
            limits(),
            MixPolicy::FloatHeadroom,
            VoiceOwnership::Exclusive,
        )
        .unwrap();
        view.set(&mut grant.quote, view.actual(&reference));
        let before = storage.snapshot().charged;
        let program = grant.compile();
        let native = program.outcome().as_ref().unwrap();
        assert_eq!(before, storage.snapshot().charged);
        assert_eq!(
            render(native, 512)
                .iter()
                .map(|sample| sample.to_bits())
                .collect::<Vec<_>>(),
            expected
                .iter()
                .map(|sample| sample.to_bits())
                .collect::<Vec<_>>()
        );
        drop(program);
        assert!(storage.snapshot().is_empty());
    }
}
