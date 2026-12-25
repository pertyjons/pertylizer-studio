mod indexed;
use super::*;
use crate::{
    identity::{IdentityConstructionStorageQuote, IdentityTable, Resolution},
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations,
        PortId, SignalDomain, VoiceGroup, VoiceGroupGrant,
    },
    logical::ProjectNamespace,
    quantities::{
        Amplitude, ChannelLayout, EventCount, HeldNoteCount, Hertz, MidiNote, NormalizedValue,
        SampleRate, Seconds, VoiceCount,
    },
    time::FrameCount,
};
fn instrument(id: u64) -> LogicalInstrumentIdentity {
    LogicalInstrumentIdentity::new(ProjectNamespace::from_bytes([29; 16]), id).unwrap()
}
pub(crate) fn grouped_plan() -> CompiledPlan {
    source_plan(SourceFixture::CompiledAndLive)
}
pub(crate) fn grouped_live_plan() -> CompiledPlan {
    source_plan(SourceFixture::LiveOnly)
}
pub(crate) fn grouped_mixed_groups_plan() -> CompiledPlan {
    source_plan(SourceFixture::TwoGroupMixed)
}
enum SourceFixture {
    CompiledAndLive,
    LiveOnly,
    TwoGroupMixed,
}
fn source_plan(source: SourceFixture) -> CompiledPlan {
    let two_groups_live = matches!(source, SourceFixture::TwoGroupMixed);
    let compiled = !matches!(source, SourceFixture::LiveOnly);
    let mut declarations = PlanDeclarations {
        voice_groups: vec![
            VoiceGroup::new(
                instrument(2),
                VoiceCount::measured(if two_groups_live { 2 } else { 1 }),
            )
            .unwrap(),
            VoiceGroup::new(instrument(1), VoiceCount::measured(2)).unwrap(),
        ],
        voice_group_grants: vec![
            VoiceGroupGrant::new(
                instrument(1),
                ProducerId::new(1),
                HeldNoteCount::measured(1),
            )
            .unwrap(),
            VoiceGroupGrant::new(
                instrument(2),
                ProducerId::new(0),
                HeldNoteCount::measured(1),
            )
            .unwrap(),
            VoiceGroupGrant::new(
                instrument(1),
                ProducerId::new(0),
                HeldNoteCount::measured(1),
            )
            .unwrap(),
        ],
        note_producers: vec![
            NoteProducerDeclaration {
                compiled,
                simultaneous_notes: HeldNoteCount::measured(2),
                simultaneous_holds: if compiled {
                    EventCount::NONE
                } else {
                    EventCount::measured(2)
                },
            },
            NoteProducerDeclaration {
                compiled: false,
                simultaneous_notes: HeldNoteCount::measured(if two_groups_live { 2 } else { 1 }),
                simultaneous_holds: EventCount::measured(if two_groups_live { 2 } else { 1 }),
            },
        ],
        held_notes: HeldNoteCount::measured(if two_groups_live { 4 } else { 3 }),
        voices_per_instrument: VoiceCount::measured(2),
        ..PlanDeclarations::default()
    };
    if two_groups_live {
        declarations.voice_group_grants.push(
            VoiceGroupGrant::new(
                instrument(2),
                ProducerId::new(1),
                HeldNoteCount::measured(1),
            )
            .unwrap(),
        );
    }
    let mut graph = GraphIr::builder()
        .node(NodeId::new(90), IrNodeKind::Mix, ExecutionScope::Global)
        .node(NodeId::new(91), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(90), PortId::FIRST),
            (NodeId::new(91), PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(declarations);
    for (id, base) in [(1, 1), (2, 11), (1, 21)] {
        let scope = ExecutionScope::InstrumentVoice(instrument(id));
        graph = graph
            .node(
                NodeId::new(base),
                IrNodeKind::Sine {
                    frequency: Hertz::new(220.0).unwrap(),
                    amplitude: Amplitude::UNITY,
                },
                scope,
            )
            .node(
                NodeId::new(base + 1),
                IrNodeKind::Envelope {
                    attack: Seconds::ZERO,
                    decay: Seconds::ZERO,
                    sustain: NormalizedValue::FULL,
                    release: Seconds::ZERO,
                    velocity_sensitivity: NormalizedValue::FULL,
                    shaping: crate::voice::EnvelopeShaping::LINEAR,
                },
                scope,
            )
            .node(NodeId::new(base + 2), IrNodeKind::Amplifier, scope)
            .connect(
                (NodeId::new(base), PortId::FIRST),
                (NodeId::new(base + 2), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (NodeId::new(base + 1), PortId::FIRST),
                (NodeId::new(base + 2), crate::node::AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (NodeId::new(base + 2), PortId::FIRST),
                (NodeId::new(90), PortId::FIRST),
                SignalDomain::Audio,
            );
        if base != 21 {
            graph = graph.tuning(
                scope,
                crate::tuning::PreparedTuning::equal_temperament().unwrap(),
            );
        }
    }
    let graph = graph.build().unwrap();
    let profile = crate::profile::HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap();
    // The public compiler must remain fenced while the rest of source admission
    // and retained-copy accounting is unfinished. This tests actual lowerer
    // metadata and actual minter bodies, not a claimed application activation.
    assert!(matches!(
        crate::compile::compile(&graph, &crate::compile::RenderConfig::new(profile)).into_plan(),
        Err(crate::diagnostics::CompileError::VoiceGroupExecutionUnavailable)
    ));
    crate::compile::lower_group_source_fixture(&graph, &profile).unwrap()
}
#[test]
fn actual_compiler_targets_and_grants_enforce_group_shares_before_mint() {
    let plan = grouped_plan();
    let a = plan.resolve_note(NodeId::new(2)).unwrap();
    let b = plan.resolve_note(NodeId::new(12)).unwrap();
    assert_eq!(plan.note_voice_group(a), Some(instrument(1)));
    assert_eq!(plan.note_voice_group(b), Some(instrument(2)));
    let mut table = IdentityTable::from_admitted_plan(&plan).unwrap();
    let key = MidiNote::new(60).unwrap();
    let first = table.mint_keyed(ProducerId::new(0), a, key).unwrap();
    let before = format!("{table:?}");
    let mut refused = None;
    let measured = crate::tests::render_allocation::measure_allocations(|| {
        refused = Some(table.mint_keyed(ProducerId::new(0), a, key))
    });
    assert_eq!(measured.count_total, 0);
    assert_eq!(measured.count_current, 0);
    assert!(
        matches!(refused.unwrap(),Err(IdentityError::GroupCapacity {instrument:actual,admitted,..}) if actual==instrument(1) && admitted==HeldNoteCount::measured(1))
    );
    assert_eq!(format!("{table:?}"), before);
    assert!(matches!(
        table.mint_keyed(
            ProducerId::new(0),
            plan.resolve_note(NodeId::new(22)).unwrap(),
            key
        ),
        Err(IdentityError::GroupCapacity { .. })
    ));
    assert_eq!(
        format!("{table:?}"),
        before,
        "another target in A must share A's same grant"
    );
    let second = table.mint_keyed(ProducerId::new(0), b, key).unwrap();
    let live = table.mint_keyed(ProducerId::new(1), a, key).unwrap();
    assert_ne!(first.index(), second.index());
    assert_ne!(first.index(), live.index());
    assert_ne!(second.index(), live.index());
    let before = format!("{table:?}");
    assert!(matches!(
        table.mint_keyed(ProducerId::new(1), b, key),
        Err(IdentityError::GroupNotGranted { .. })
    ));
    assert_eq!(format!("{table:?}"), before);
    assert_eq!(table.release(first), Resolution::Live);
    let next = table.mint_keyed(ProducerId::new(0), a, key).unwrap();
    assert_ne!(next, first);
    assert_ne!(table.release(first), Resolution::Live);
    assert_eq!(table.resolve(next), Resolution::Live);
    assert_eq!(table.resolve(second), Resolution::Live);
}
#[test]
fn split_sources_keep_original_policy_and_cannot_spend_each_others_groups() {
    let plan = grouped_plan();
    let a = plan.resolve_note(NodeId::new(2)).unwrap();
    let b = plan.resolve_note(NodeId::new(12)).unwrap();
    let (compiled, live) = IdentityTable::from_admitted_plan(&plan)
        .unwrap()
        .split_fresh_two()
        .unwrap();
    let mut compiled = crate::identity::CompiledRangeMinter::from_partition(compiled);
    let mut live = crate::identity::LiveRangeMinter::from_partition(live);
    let key = MidiNote::new(60).unwrap();
    let (mut a0, mut a1) = (None, None);
    let measured = crate::tests::render_allocation::measure_allocations(|| {
        a0 = Some(compiled.mint_keyed(a, key).unwrap());
        a1 = Some(live.mint_keyed(a, key).unwrap());
    });
    assert_eq!(measured.count_total, 0);
    assert_eq!(measured.count_current, 0);
    let (a0, a1) = (a0.unwrap(), a1.unwrap());
    assert_ne!(a0.index(), a1.index());
    let before = format!("{compiled:?}");
    assert!(matches!(
        compiled.mint_keyed(a, key),
        Err(IdentityError::GroupCapacity { .. })
    ));
    assert_eq!(format!("{compiled:?}"), before);
    let before = format!("{live:?}");
    assert!(matches!(
        live.mint_keyed(b, key),
        Err(IdentityError::GroupNotGranted { .. })
    ));
    assert_eq!(format!("{live:?}"), before);
    assert!(compiled.mint_keyed(b, key).is_ok());
}
#[test]
fn construction_quote_covers_actual_policy_allocation_and_working_view() {
    let plan = grouped_plan();
    let quote = IdentityConstructionStorageQuote::for_plan(&plan).unwrap();
    let mut table = None;
    let measured = crate::tests::render_allocation::measure_allocations(|| {
        table = Some(IdentityTable::from_admitted_plan(&plan).unwrap())
    });
    assert!(measured.bytes_max <= quote.table_construction_backing_bound().get());
    let table = table.unwrap();
    assert_eq!(
        table.retained_backing_bytes().unwrap(),
        quote.table_retained_backing_bound()
    );
    let bound = table.working_copy_backing_bound().unwrap();
    let copy = table.working_copy().unwrap();
    assert_eq!(copy.retained_backing_bytes().unwrap(), bound);
}
#[test]
fn foreign_targets_and_eroded_group_ranges_do_not_change_the_book_or_borrow_idle_indices() {
    let plan = grouped_plan();
    let other = grouped_plan();
    let a = plan.resolve_note(NodeId::new(2)).unwrap();
    let foreign = other.resolve_note(NodeId::new(2)).unwrap();
    let key = MidiNote::new(60).unwrap();
    let mut table = IdentityTable::from_admitted_plan(&plan).unwrap();
    let before = format!("{table:?}");
    assert!(matches!(
        table.mint_keyed(ProducerId::new(0), foreign, key),
        Err(IdentityError::GroupTarget { .. })
    ));
    assert_eq!(format!("{table:?}"), before);
    table.generation_ceiling = 0;
    let note = table.mint_keyed(ProducerId::new(0), a, key).unwrap();
    assert_eq!(table.release(note), Resolution::Live);
    let before = format!("{table:?}");
    assert!(matches!(
        table.mint_keyed(ProducerId::new(0), a, key),
        Err(IdentityError::GroupRangeEroded { .. })
    ));
    assert_eq!(format!("{table:?}"), before);
    assert!(
        table
            .mint_keyed(
                ProducerId::new(0),
                plan.resolve_note(NodeId::new(12)).unwrap(),
                key
            )
            .is_ok()
    );
}

#[test]
fn group_preparation_and_split_failures_release_new_backing_and_return_original_owners() {
    let plan = grouped_plan();
    let before = plan.clone();
    let quote = IdentityConstructionStorageQuote::for_plan(&plan).unwrap();
    for after in 0..5 {
        let mut refusal = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            refusal = Some(crate::identity::storage::faults::after(after, || {
                IdentityTable::from_admitted_plan(&plan)
            }))
        });
        assert!(matches!(refusal.unwrap(), Err(IdentityError::Storage(_))));
        assert_eq!(measured.count_current, 0);
        assert_eq!(measured.bytes_current, 0);
        assert!(measured.bytes_max <= quote.table_construction_backing_bound().get());
        assert_eq!(plan, before);
    }
    // There are exactly five positive-sized local reservations, not merely at
    // least five: adding a sixth without extending coverage fails this control.
    let table =
        crate::identity::storage::faults::after(5, || IdentityTable::from_admitted_plan(&plan))
            .unwrap();
    let before = format!("{table:?}");
    let (error, returned) =
        crate::identity::storage::faults::after(0, || table.split_fresh_two()).unwrap_err();
    assert!(matches!(
        error,
        crate::identity::IdentitySplitError::Storage(_)
    ));
    assert_eq!(format!("{returned:?}"), before);
    assert!(returned.split_fresh_two().is_ok());
}
#[test]
fn group_rebuild_requires_a_plan_and_preserves_the_original_owner() {
    let plan = grouped_plan();
    let table = IdentityTable::from_admitted_plan(&plan).unwrap();
    let before = format!("{table:?}");
    assert!(matches!(
        table.rebuild(HeldNoteCount::measured(3), plan.note_producer_ranges()),
        Err(IdentityError::GroupRebuildRequiresPlan)
    ));
    assert_eq!(format!("{table:?}"), before);
}
#[cfg(feature = "simulated-ingress")]
#[test]
fn grouped_continuation_refusals_keep_the_original_identity_owner() {
    let plan = grouped_plan();
    let table = IdentityTable::from_admitted_plan(&plan).unwrap();
    let before = format!("{table:?}");
    let other = grouped_plan();
    let allowance = PreparedBytes::limit(1_000_000).unwrap();
    assert!(matches!(
        plan.prepare_exact_continuation(&other, allowance),
        Err(crate::plan::ContinuationError::VoiceGroupPolicy)
    ));
    assert!(matches!(
        plan.prepare_structural_continuation(
            &other,
            allowance,
            crate::quantities::RecordCount::measured(1000)
        ),
        Err(crate::plan::ContinuationError::VoiceGroupPolicy)
    ));
    assert_eq!(format!("{table:?}"), before);
}
#[test]
fn mass_release_keeps_other_producers_live_and_preserves_group_partitions() {
    let plan = grouped_plan();
    let mut table = IdentityTable::from_admitted_plan(&plan).unwrap();
    let key = MidiNote::new(60).unwrap();
    let a = plan.resolve_note(NodeId::new(2)).unwrap();
    let b = plan.resolve_note(NodeId::new(12)).unwrap();
    let compiled = table.mint_keyed(ProducerId::new(0), a, key).unwrap();
    let live = table.mint_keyed(ProducerId::new(1), a, key).unwrap();
    assert_eq!(
        table.release_all(crate::identity::ReleaseScope::Producer(ProducerId::new(0))),
        HeldNoteCount::measured(1)
    );
    assert_ne!(table.resolve(compiled), Resolution::Live);
    assert_eq!(table.resolve(live), Resolution::Live);
    assert!(table.mint_keyed(ProducerId::new(0), b, key).is_ok());
    assert!(matches!(
        table.mint_keyed(ProducerId::new(1), a, key),
        Err(IdentityError::GroupCapacity { .. })
    ));
    assert_eq!(
        table.release_all(crate::identity::ReleaseScope::Everything),
        HeldNoteCount::measured(2)
    );
    assert!(table.mint_keyed(ProducerId::new(1), a, key).is_ok());
}

#[test]
fn source_fixture_variants_build_and_price_the_actual_plan_bound_table() {
    for plan in [grouped_live_plan(), grouped_mixed_groups_plan()] {
        let quote = IdentityConstructionStorageQuote::for_plan(&plan).unwrap();
        let mut table = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            table = Some(IdentityTable::from_admitted_plan(&plan).unwrap());
        });
        assert!(measured.bytes_max <= quote.table_construction_backing_bound().get());
        assert!(
            table.unwrap().retained_backing_bytes().unwrap()
                <= quote.table_retained_backing_bound()
        );
    }
}

#[test]
fn split_quote_counts_full_capacity_and_every_policy_alias_without_allocating() {
    for plan in [grouped_plan(), grouped_mixed_groups_plan()] {
        let mut quote = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                quote = Some(super::super::IdentitySplitStorageQuote::for_plan(&plan).unwrap());
            }),
            0
        );
        let quote = quote.unwrap();
        let mut parts = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            parts = Some(
                IdentityTable::from_admitted_plan(&plan)
                    .unwrap()
                    .split_fresh_two()
                    .unwrap(),
            );
        });
        assert!(measured.bytes_max <= quote.construction_backing_bound().get());
        let (first, second) = parts.unwrap();
        quote.check_retained(&first, &second).unwrap();
        assert_eq!(
            first.retained_backing_bytes().unwrap(),
            quote.first_minter_backing_bound()
        );
        assert_eq!(
            second.retained_backing_bytes().unwrap(),
            quote.second_minter_backing_bound()
        );
        let charged = first.retained_backing_bytes().unwrap().get()
            + second.retained_backing_bytes().unwrap().get();
        assert_eq!(charged, quote.retained_backing_bound().get());
        let policy = IdentityGroupStorageQuote::for_plan(&plan)
            .unwrap()
            .retained_view_backing_bound()
            .get();
        assert_eq!(
            u64::try_from(measured.bytes_current).unwrap() + policy,
            charged,
            "the second alias pays the entire shared policy"
        );
        let legacy =
            super::super::IdentitySplitStorageQuote::for_ranges(plan.note_producer_ranges())
                .unwrap();
        assert_eq!(
            quote.retained_backing_bound().get() - legacy.retained_backing_bound().get(),
            2 * policy
        );
        assert_eq!(
            quote.construction_backing_bound().get() - legacy.construction_backing_bound().get(),
            2 * policy
                + IdentityGroupStorageQuote::for_plan(&plan)
                    .unwrap()
                    .construction_backing_bound()
                    .get()
        );
    }
}
#[test]
fn legacy_split_quote_matches_actual_backing_and_bad_shapes_refuse_before_allocating() {
    let ranges = [HeldNoteCount::measured(2), HeldNoteCount::measured(3)];
    let quote = super::super::IdentitySplitStorageQuote::for_ranges(&ranges).unwrap();
    let mut parts = None;
    let measured = crate::tests::render_allocation::measure_allocations(|| {
        parts = Some(
            IdentityTable::from_admitted_ranges(&ranges)
                .unwrap()
                .split_fresh_two()
                .unwrap(),
        );
    });
    assert!(measured.bytes_max <= quote.construction_backing_bound().get());
    assert_eq!(
        u64::try_from(measured.bytes_current).unwrap(),
        quote.retained_backing_bound().get()
    );
    let (first, second) = parts.unwrap();
    assert!(first.slots.capacity() > first.slots.len());
    quote.check_retained(&first, &second).unwrap();
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            for ranges in [
                &[][..],
                &[HeldNoteCount::measured(2)][..],
                &[HeldNoteCount::measured(0), HeldNoteCount::measured(1)][..],
                &[HeldNoteCount::measured(1), HeldNoteCount::measured(0)][..],
                &[
                    HeldNoteCount::measured(1),
                    HeldNoteCount::measured(1),
                    HeldNoteCount::measured(1),
                ][..],
            ] {
                assert!(matches!(
                    super::super::IdentitySplitStorageQuote::for_ranges(ranges),
                    Err(crate::identity::IdentitySplitError::Partition)
                ));
            }
        }),
        0
    );
}
