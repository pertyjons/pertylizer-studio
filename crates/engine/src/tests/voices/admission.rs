//! Voice counts, shares and identity ranges.
use super::*;

#[test]
fn the_preflight_arena_bound_covers_a_voiced_plans_exact_arena() {
    // A plan refused before lowering carries the report built on the arena's **upper
    // bound**, and a bound is only a bound if it is not below the exact figure lowering
    // finds. Four voices schedule every voice-scope node four times and each instance writes
    // its own region, so a bound that counted each authored node once — as an independent
    // read found it doing — understated a four-voice plan's arena. The refusal here is on
    // the voice count, which the field order decides before the arena row, so the refused
    // outcome's scratch row is the preflight's.
    let ir = voice(4);
    let scratch = |outcome: &crate::compile::CompileOutcome| match outcome
        .report()
        .row(ResourceField::BufferScratchBytes)
        .map(|row| row.requested())
    {
        Some(ResourceAmount::Bytes(bytes)) => bytes.get(),
        other => panic!("the scratch row carries bytes, not {other:?}"),
    };
    let exact = scratch(&compile(&ir, &RenderConfig::new(profile())));
    let refused = compile(&ir, &RenderConfig::new(profile_with_voices(2)));
    assert!(matches!(
        refused.plan(),
        Err(crate::diagnostics::CompileError::LimitExceeded {
            field: ResourceField::MaxActiveVoices,
            ..
        })
    ));
    let bound = scratch(&refused);
    assert!(
        bound >= exact,
        "the preflight bound is {bound} bytes where lowering the same plan takes {exact}"
    );
}

#[test]
fn a_plan_with_one_simultaneous_note_has_one_instance_and_no_voice_sum() {
    // Polyphony one is today's plan exactly: one state per node, no inserted sum, and the
    // same schedule shape — which is what keeps every existing render bit-identical.
    let plan = admit(&voice(1));
    let records = plan
        .ops()
        .iter()
        .filter(|op| matches!(op, PlanOp::Node(_)))
        .count();
    assert_eq!(
        records, 3,
        "oscillator, envelope, amplifier — nothing inserted"
    );
    assert_eq!(plan.prepared_nodes().len(), 3);
    assert_eq!(plan.voice_instances().get(), 1);
}

#[test]
fn prepared_data_is_shared_and_state_is_per_instance() {
    // Four voices: four times the states and the parameter rows, one set of prepared
    // records — plus the voice sum's inserted copy and three accumulates, each with its own
    // small prepared record. The report says the same, and preparation allocates it.
    let ir = voice(4);
    let outcome = compile(&ir, &RenderConfig::new(profile()));
    let plan = outcome.plan().expect("admissible").clone();
    let node_records = plan
        .ops()
        .iter()
        .filter(|op| matches!(op, PlanOp::Node(_)))
        .count();
    assert_eq!(
        node_records,
        3 * 4 + 4,
        "three nodes × four voices, plus the sum"
    );
    assert_eq!(
        plan.prepared_nodes().len(),
        3 + 4,
        "one prepared record per node and per inserted step, none per voice"
    );
    // Every instance's step names the same prepared record as instance 0's.
    let mut by_prepared = std::collections::HashMap::new();
    for op in plan.ops() {
        if let PlanOp::Node(step) = op {
            *by_prepared.entry(step.prepared().index()).or_insert(0) += 1;
        }
    }
    assert_eq!(
        by_prepared.values().filter(|n| **n == 4).count(),
        3,
        "each node's record is read by four steps"
    );
    // Parameter rows: frequency and amplitude on the sine; gate, velocity, velocity
    // sensitivity, attack, decay, sustain and release on the envelope (`P07-S002`) — nine
    // controls, four rows each, nine addresses.
    assert_eq!(plan.parameter_targets().len(), 9 * 4);
    assert_eq!(plan.parameter_addresses().len(), 9);
    assert!(
        plan.parameter_targets()
            .iter()
            .all(|t| t.instances.get() == 4)
    );
    // Prepared DSP data stays shared; each scheduled instance owns its immutable
    // input bindings and mutable state, and the report charges those separately.
    let one = compile(&voice(1), &RenderConfig::new(profile()));
    let requested = |outcome: &crate::compile::CompileOutcome, field| match outcome
        .report()
        .row(field)
        .map(|row| row.requested())
    {
        Some(ResourceAmount::Bytes(bytes)) => bytes.get(),
        other => panic!("{field:?} carries bytes, not {other:?}"),
    };
    let prepared_one = requested(&one, ResourceField::PreparedImmutableBytes);
    let prepared_four = requested(&outcome, ResourceField::PreparedImmutableBytes);
    let node_records_one = 3_u64;
    // Four sum steps add prepared records; every added instance adds its bindings.
    assert_eq!(
        prepared_four - prepared_one,
        4 * crate::node::prepared_bytes_per_node()
            + (node_records as u64 - node_records_one) * crate::plan::NodeStep::input_bytes(),
        "prepared memory differs from shared DSP records plus per-step input bindings"
    );
    let mutable_one = requested(&one, ResourceField::MutableStateBytes);
    let mutable_four = requested(&outcome, ResourceField::MutableStateBytes);
    assert!(
        mutable_four > 3 * mutable_one,
        "mutable memory does not scale with voices"
    );
    let (_, renderer) = StreamControl::open(plan.clone(), ORIGIN).expect("opens");
    assert_eq!(
        renderer.prepared_record_count().get() as usize,
        node_records
    );
    assert_eq!(
        renderer.slot_bytes_held() as u64
            + renderer.ramp_table_bytes_held() as u64
            + renderer.history_bytes_held() as u64
            + node_records as u64 * crate::node::state_bytes_per_node(),
        mutable_four,
        "preparation holds what the mutable row charges"
    );
}

#[test]
fn the_voice_count_is_admitted_as_derived_from_the_producers() {
    // `max_active_voices` refuses the derived count, naming both amounts; the same plan with
    // the count under the limit is admitted. A plan without a voice-scope node requests none.
    let host = profile_with_voices(2);
    let refused = compile(&voice(4), &RenderConfig::new(host));
    match refused.plan() {
        Err(crate::diagnostics::CompileError::LimitExceeded {
            field,
            requested,
            available,
            ..
        }) => {
            assert_eq!(*field, ResourceField::MaxActiveVoices);
            assert_eq!(
                *requested,
                ResourceAmount::Voices(crate::quantities::VoiceCount::measured(4))
            );
            assert_eq!(
                *available,
                ResourceAmount::Voices(crate::quantities::VoiceCount::limit(2).expect("positive"))
            );
        }
        other => panic!("expected a voice refusal, got {other:?}"),
    }
    assert!(compile(&voice(2), &RenderConfig::new(host)).plan().is_ok());
}

#[test]
fn compiled_and_live_ranges_mint_disjointly_from_one_split_table() {
    let plan = admit(&voice(4));
    let slot = plan.resolve_note(ENVELOPE).expect("playable envelope");
    let key = MidiNote::new(60).expect("keyboard key");
    let table = IdentityTable::from_admitted_ranges(&[
        HeldNoteCount::measured(4),
        HeldNoteCount::measured(4),
    ])
    .expect("disjoint ranges");
    let (first, second) = table.split_fresh_two().expect("fresh table");
    let mut compiled = CompiledRangeMinter::from_partition(first);
    let mut live = LiveRangeMinter::from_partition(second);
    let old_live = live.mint_keyed(slot, key).expect("live room");

    let first_note = compiled.mint_keyed(slot, key).expect("compiled room");
    assert_eq!(compiled.release(first_note), Resolution::Live);
    assert_eq!(live.release(old_live), Resolution::Live);
    let new_live = live
        .mint_keyed(slot, key)
        .expect("live index reuses safely");
    let second_note = compiled.mint_keyed(slot, key).expect("compiled reuse");

    assert!(first_note.index() < 4 && second_note.index() < 4);
    assert!(old_live.index() >= 4 && new_live.index() >= 4);
    assert_eq!(first_note.index(), second_note.index());
    assert_ne!(first_note, second_note);
    assert_eq!(compiled.live_identities(), vec![second_note]);
    assert_eq!(
        compiled.resolve(first_note),
        Resolution::Orphan(OrphanCause::SupersededGeneration)
    );
    assert_eq!(compiled.resolve(second_note), Resolution::Live);
    assert_eq!(
        compiled.resolve(new_live),
        Resolution::Orphan(OrphanCause::FreeIndex)
    );
    assert_eq!(live.resolve(new_live), Resolution::Live);
    assert_eq!(
        live.resolve(old_live),
        Resolution::Orphan(OrphanCause::SupersededGeneration)
    );
}

#[cfg(feature = "simulated-ingress")]
#[test]
fn exclusive_live_identity_cannot_bypass_articulated_occurrence_tracking() {
    let ir = voice_composed_for(
        2,
        StealingPolicy::None,
        Seconds::ZERO,
        NormalizedValue::FULL,
        None,
        NoteProducerDeclaration {
            compiled: false,
            simultaneous_notes: HeldNoteCount::measured(2),
            simultaneous_holds: EventCount::measured(2),
        },
        crate::ir::VoiceAllocation::Mono,
    );
    let plan = admit(&ir);
    let slot = plan.resolve_note(ENVELOPE).unwrap();
    let (mut control, renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
    let mut store =
        PerformanceIngress::prepare(&profile(), &plan, ProducerId::new(0), &renderer).unwrap();
    assert_eq!(
        control.offer_note_on(
            &mut store,
            SampleTime::ZERO,
            slot,
            MidiNote::new(60).unwrap(),
            Velocity::FULL
        ),
        Err(IngressRefused::OccurrenceOwnerRequired { slot })
    );
}

#[test]
fn identity_copy_storage_failure_leaves_schedule_and_activation_control_unchanged() {
    use crate::identity::{IdentityStorageError, fail_storage_after};
    use crate::schedule::SchedulePrepareError;
    use crate::stream::ActivationBuildError;
    use crate::stream::ActivationRequest;

    let plan = admit(&voice(4));
    let events = note(&plan, 60, 0, 30 * Q);
    let stream = AdmittedCompiledStream::admit(&plan, &events[..1]).unwrap();
    let (mut control, _renderer) = StreamControl::open(plan, ORIGIN).unwrap();
    let before = format!("{control:?}");
    for after in 0..2 {
        assert!(matches!(
            fail_storage_after(after, || CompiledEventScheduler::prepare(
                &mut control,
                &stream
            )),
            Err(SchedulePrepareError::IdentityStorage(
                IdentityStorageError::Allocation(_)
            ))
        ));
        assert_eq!(format!("{control:?}"), before);
    }
    let _scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
    let before = format!("{control:?}");
    let request = ActivationRequest {
        at: SampleTime::ZERO,
        position: PlanPosition::ZERO,
        loop_interval: None,
    };
    for after in 0..2 {
        assert!(matches!(
            fail_storage_after(after, || control.plan_activation(&stream, request)),
            Err(ActivationBuildError::IdentityStorage(
                IdentityStorageError::Allocation(_)
            ))
        ));
        assert_eq!(format!("{control:?}"), before);
    }
    let candidate = control.plan_activation(&stream, request).unwrap();
    control.withdraw(candidate).unwrap();
    assert_eq!(control.outstanding_candidates(), 0);
    assert_eq!(control.minter_mut().live(), 1);
}
