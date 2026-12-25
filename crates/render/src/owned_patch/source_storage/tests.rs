use super::*;
use crate::tests::owned_patch_cases::{capture, fixture, limits, profile, render, requests};
use perty_engine::{
    quantities::{MidiNote, Velocity},
    schedule::exact::notes::ProjectedNoteIntent,
};
use perty_engine::{
    schedule::exact::ExactCompiledPayload, tempo::projection::IntervalProjectionDisposition,
};
use perty_project::{
    automation::SongTick,
    transport::{TempoBpm, TempoShape},
};
fn with_tempo() -> ProjectSnapshot {
    let (mut data, assets) = fixture();
    data.transport
        .tempo_changes
        .push(perty_project::transport::TempoChange {
            at: SongTick::new(960),
            bpm: TempoBpm::try_from(90.0).unwrap(),
            shape: TempoShape::LinearPeriod,
        });
    capture(data, assets)
}
type NoteEventRecord = (
    perty_engine::time::PlanPosition,
    usize,
    bool,
    usize,
    MidiNote,
    Option<Velocity>,
);
fn events(program: &NativeProgram) -> Vec<NoteEventRecord> {
    program
        .notes()
        .stream()
        .events()
        .iter()
        .map(|event| match event.payload() {
            ExactCompiledPayload::NoteOn {
                slot,
                key,
                velocity,
                note,
                ..
            } => (
                event.position(),
                program
                    .notes()
                    .references()
                    .iter()
                    .position(|r| *r == Some(note))
                    .unwrap(),
                true,
                slot.index(),
                key,
                Some(velocity),
            ),
            ExactCompiledPayload::NoteOff { slot, key, note } => (
                event.position(),
                program
                    .notes()
                    .references()
                    .iter()
                    .position(|r| *r == Some(note))
                    .unwrap(),
                false,
                slot.index(),
                key,
                None,
            ),
            _ => panic!("source compiler emitted a non-note edge"),
        })
        .collect()
}
fn compare_payload(new: &NativeIntent, old: &NativeIntent) {
    assert_eq!(new.source(), old.source());
    assert_eq!(new.voice_filter(), old.voice_filter());
    let target = |intent: &NativeIntent| {
        intent
            .target()
            .map(|t| (t.slot().index(), t.key(), t.velocity()))
    };
    assert_eq!(target(new), target(old));
}
pub(in super::super) fn compare(new: &NativeProgram, old: &NativeProgram) {
    let new_projection = new.notes().projection();
    let old_projection = old.notes().projection();
    assert_eq!(new_projection.work(), old_projection.work());
    assert_eq!(new_projection.sample_rate(), old_projection.sample_rate());
    assert_eq!(
        new_projection.dispositions().len(),
        old_projection.dispositions().len()
    );
    assert_eq!(
        new.notes().references().len(),
        old.notes().references().len()
    );
    for (a, b) in new
        .notes()
        .references()
        .iter()
        .zip(old.notes().references())
    {
        assert_eq!(a.is_some(), b.is_some());
    }
    for (a, b) in new_projection
        .dispositions()
        .iter()
        .zip(old_projection.dispositions())
    {
        match (a, b) {
            (
                IntervalProjectionDisposition::Interval(a),
                IntervalProjectionDisposition::Interval(b),
            ) => {
                assert_eq!(a.musical_interval(), b.musical_interval());
                assert_eq!(a.start(), b.start());
                assert_eq!(a.end(), b.end());
                compare_payload(a.payload(), b.payload());
            }
            (
                IntervalProjectionDisposition::Collapsed(a),
                IntervalProjectionDisposition::Collapsed(b),
            ) => {
                assert_eq!(a.musical_interval(), b.musical_interval());
                assert_eq!(a.position(), b.position());
                compare_payload(a.payload(), b.payload());
            }
            (
                IntervalProjectionDisposition::Omitted(a),
                IntervalProjectionDisposition::Omitted(b),
            ) => compare_payload(a, b),
            _ => panic!("projection disposition changed"),
        }
    }
    assert_eq!(new.authored(), old.authored());
    assert_eq!(new.derived(), old.derived());
    assert_eq!(new.lowered_nodes(), old.lowered_nodes());
    assert_eq!(new.lowered_edges(), old.lowered_edges());
    assert_eq!(new.modulations(), old.modulations());
    assert_eq!(new.dispositions(), old.dispositions());
    assert_eq!(new.notes().event_inputs(), old.notes().event_inputs());
    assert_eq!(new.notes().work(), old.notes().work());
    assert_eq!(events(new), events(old));
    assert_eq!(new.contexts().len(), old.contexts().len());
    for (a, b) in new.contexts().iter().zip(old.contexts()) {
        assert_eq!(a.request(), b.request());
        assert_eq!(a.revision(), b.revision());
        assert_eq!(a.source(), b.source());
        assert_eq!(a.source().work(), b.source().work());
        assert_eq!(
            a.source().source_intent().raw(),
            b.source().source_intent().raw()
        );
        assert_eq!(
            a.source().source_intent().ornamented(),
            b.source().source_intent().ornamented()
        );
        assert_eq!(
            a.source().stream_rejections(),
            b.source().stream_rejections()
        );
        assert_eq!(a.source().diagnostics(), b.source().diagnostics());
        assert_eq!(
            a.source().probability_rejections(),
            b.source().probability_rejections()
        );
        assert_eq!(
            a.source().script_rejections(),
            b.source().script_rejections()
        );
    }
    assert_eq!(render(new, 512), render(old, 512));
}
#[test]
fn native_source_quote_is_readonly_and_matches_actual_retained_arrays_and_metadata() {
    let snapshot = with_tempo();
    let requests = requests(&snapshot);
    let mut quote = None;
    let info = allocation_counter::measure(|| {
        quote = Some(NativeProgram::source_storage_quote(&snapshot, &requests, limits()).unwrap());
    });
    assert_eq!(info.count_total, 0);
    let quote = quote.unwrap();
    assert_eq!(quote.context_entries().get(), requests.len());
    assert_eq!(quote.input_entries().get(), limits().source.material.get());
    assert_eq!(quote.tempo_change_entries().get(), 1);
    assert!(
        quote.construction_backing_bound().as_u64() >= quote.own_array_backing_bound().as_u64()
    );
    for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
        let program = sources::compile(
            &snapshot,
            &requests,
            profile(),
            limits(),
            policy,
            VoiceOwnership::Exclusive,
        )
        .unwrap();
        quote.validate_plan(program.plan()).unwrap();
        assert_eq!(program.contexts.capacity(), quote.context_entries().get());
        assert_eq!(
            program.dispositions.capacity(),
            quote.disposition_entries().get()
        );
        assert!(
            program.source_retained_backing_bytes().unwrap().as_u64()
                <= quote.retained_backing_bound().as_u64()
        );
        let old = sources::original::compile_original(
            &snapshot,
            &requests,
            profile(),
            limits(),
            policy,
            VoiceOwnership::Exclusive,
        )
        .unwrap();
        compare(&program, &old);
        assert!(render(&program, 512).iter().any(|v| *v != 0.0));
        let notes = program.notes().projection().dispositions();
        // Actual NativeIntent callbacks and its logical-key comparison do not allocate.
        let info = allocation_counter::measure(|| {
            for disposition in notes {
                let payload = match disposition {
                    IntervalProjectionDisposition::Interval(n) => n.payload(),
                    IntervalProjectionDisposition::Collapsed(n) => n.payload(),
                    IntervalProjectionDisposition::Omitted(n) => n,
                };
                let _target = ProjectedNoteIntent::target(payload);
                let key = ProjectedNoteIntent::logical_key(payload);
                assert_eq!(
                    key.cmp(std::hint::black_box(key)),
                    std::cmp::Ordering::Equal
                );
            }
        });
        assert_eq!(info.count_total, 0);
    }
}
#[test]
fn all_four_assembly_arrays_have_exact_measured_backing_and_clean_up_each_fault() {
    let snapshot = with_tempo();
    let requests = requests(&snapshot);
    let quote = NativeProgram::source_storage_quote(&snapshot, &requests, limits()).unwrap();
    let build = || -> Result<_> {
        Ok((
            reserve::<perty_engine::tempo::TempoChange>(
                quote.tempo_change_entries(),
                "test tempo",
            )?,
            reserve::<PlacementSourceContext>(quote.context_entries(), "test contexts")?,
            reserve::<IntervalProjectionInput<NativeIntent>>(quote.input_entries(), "test inputs")?,
            reserve::<Disposition>(quote.disposition_entries(), "test dispositions")?,
        ))
    };
    let mut arrays = None;
    let info = allocation_counter::measure(|| {
        arrays = Some(build().unwrap());
    });
    assert_eq!(info.bytes_max, quote.own_array_backing_bound().as_u64());
    assert_eq!(
        u64::try_from(info.bytes_current).unwrap(),
        quote.own_array_backing_bound().as_u64()
    );
    drop(arrays);
    for after in 0..4 {
        let info = allocation_counter::measure(|| {
            assert!(matches!(
                faults::after(after, build),
                Err(Fault::SourceStorage(SourceStorageError::Allocation { .. }))
            ));
        });
        assert_eq!(info.bytes_current, 0);
    }
    // The real compiler uses these same reservation paths; every failed program releases all new owners.
    drop(
        sources::compile(
            &snapshot,
            &requests,
            profile(),
            limits(),
            MixPolicy::FloatHeadroom,
            VoiceOwnership::Exclusive,
        )
        .unwrap(),
    );
    // Five graph-array reservations precede this fixture's four source/tempo arrays.
    for after in 0..9 {
        let info = allocation_counter::measure(|| {
            assert!(matches!(
                faults::after(after, || sources::compile(
                    &snapshot,
                    &requests,
                    profile(),
                    limits(),
                    MixPolicy::FloatHeadroom,
                    VoiceOwnership::Exclusive
                )),
                Err(Fault::SourceStorage(SourceStorageError::Allocation { .. }))
            ));
        });
        assert_eq!(info.bytes_current, 0);
    }
}
#[test]
fn native_tempo_adapter_actual_peak_fits_its_separate_input_and_map_quotes() {
    let snapshot = with_tempo();
    let changes = &snapshot.document().data().transport.tempo_changes;
    let map_quote = TempoMapStorageQuote::for_change_ticks(
        changes.iter().map(|c| MusicalTick::new(c.at.as_u64())),
    )
    .unwrap();
    let own = bytes::<TempoChange>(SourceStorageEntries::new(changes.len()), "tempo")
        .unwrap()
        .as_u64();
    let mut map = None;
    let info = allocation_counter::measure(|| {
        map = Some(sources::tempo(&snapshot, profile(), limits().clock).unwrap());
    });
    let map = map.unwrap();
    assert!(info.bytes_max <= own + map_quote.construction_backing_bound().get());
    assert_eq!(
        u64::try_from(info.bytes_current).unwrap(),
        map_quote.retained_backing_bound().get()
    );
    assert_eq!(
        map.storage_backing_bytes().unwrap(),
        map_quote.retained_backing_bound()
    );
}
#[test]
fn source_boundaries_empty_material_and_first_semantic_refusals_match_parent() {
    for empty in [false, true] {
        let (mut data, assets) = fixture();
        if empty {
            data.patterns[0].notes.clear();
            data.patterns[0].note_order.clear();
        }
        let snapshot = capture(data, assets);
        let base = requests(&snapshot);
        for repetitions in [1, 2, 4] {
            let selected: Vec<_> = base.iter().copied().cycle().take(repetitions).collect();
            let mut cap = limits();
            if empty {
                cap.source.sources = NoteSourceCount::new(0);
                cap.source.material = NoteMaterialCount::new(0);
            }
            for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
                let new = sources::compile(
                    &snapshot,
                    &selected,
                    profile(),
                    cap,
                    policy,
                    VoiceOwnership::Exclusive,
                );
                let old = sources::original::compile_original(
                    &snapshot,
                    &selected,
                    profile(),
                    cap,
                    policy,
                    VoiceOwnership::Exclusive,
                );
                match (new, old) {
                    (Ok(new), Ok(old)) => compare(&new, &old),
                    (Err(new), Err(old)) => assert_eq!(new.to_string(), old.to_string()),
                    _ => panic!("assembly changed acceptance"),
                }
            }
        }
        for count in [0, 1, 2] {
            let mut cap = limits();
            cap.source.material = NoteMaterialCount::new(count);
            let new = sources::compile(
                &snapshot,
                &base,
                profile(),
                cap,
                MixPolicy::FloatHeadroom,
                VoiceOwnership::Exclusive,
            );
            let old = sources::original::compile_original(
                &snapshot,
                &base,
                profile(),
                cap,
                MixPolicy::FloatHeadroom,
                VoiceOwnership::Exclusive,
            );
            match (new, old) {
                (Ok(new), Ok(old)) => compare(&new, &old),
                (Err(new), Err(old)) => assert_eq!(new.to_string(), old.to_string()),
                _ => panic!("material refusal changed"),
            }
        }
    }
}
#[test]
fn real_layout_allocator_grant_full_and_readonly_overflow_refusals_are_typed() {
    assert!(matches!(
        bytes::<Disposition>(SourceStorageEntries::new(usize::MAX), "overflow"),
        Err(Fault::SourceStorage(SourceStorageError::Layout("overflow")))
    ));
    let failure = Vec::<u8>::new().try_reserve_exact(usize::MAX).unwrap_err();
    assert!(matches!(
        reserve_with::<u64>(SourceStorageEntries::new(1), "allocator", |_, _| Err(
            failure
        )),
        Err(Fault::SourceStorage(SourceStorageError::Allocation { .. }))
    ));
    let info = allocation_counter::measure(|| {
        assert!(matches!(
            reserve_with::<u64>(SourceStorageEntries::new(1), "grant", |out, n| out
                .try_reserve_exact(n + 1)),
            Err(Fault::SourceStorage(SourceStorageError::Granted { .. }))
        ));
    });
    assert_eq!(info.bytes_current, 0);
    let mut array = reserve(SourceStorageEntries::new(1), "fill").unwrap();
    push(&mut array, 1u64, "fill").unwrap();
    assert!(matches!(
        push(&mut array, 2, "full"),
        Err(Fault::SourceStorage(SourceStorageError::Capacity { .. }))
    ));
    assert_eq!(array, [1]);
    let snapshot = with_tempo();
    let requests = requests(&snapshot);
    let mut cap = limits();
    cap.source.material = NoteMaterialCount::new(usize::MAX);
    let info = allocation_counter::measure(|| {
        assert!(matches!(
            NativeProgram::source_storage_quote(&snapshot, &requests, cap),
            Err(Fault::SourceStorage(SourceStorageError::Layout(_)))
        ));
    });
    assert_eq!(info.count_total, 0);
}
#[cfg(feature = "mixed-source-rehearsal")]
#[test]
fn mixed_preplan_quote_uses_compiled_span_preserves_total_validation_and_rejects_wrong_shape() {
    let snapshot = with_tempo();
    let requests = requests(&snapshot);
    let split =
        MixedVoiceSplit::new(HeldNoteCount::measured(1), HeldNoteCount::measured(1)).unwrap();
    let mut quote = None;
    let info = allocation_counter::measure(|| {
        quote = Some(
            NativeProgram::mixed_source_storage_quote(&snapshot, &requests, limits(), split)
                .unwrap(),
        );
    });
    assert_eq!(info.count_total, 0);
    let quote = quote.unwrap();
    assert_eq!(quote.shape.compiled().get(), 1);
    for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
        let new = sources::compile(
            &snapshot,
            &requests,
            profile(),
            limits(),
            policy,
            VoiceOwnership::Mixed(split),
        )
        .unwrap();
        let old = sources::original::compile_original(
            &snapshot,
            &requests,
            profile(),
            limits(),
            policy,
            VoiceOwnership::Mixed(split),
        )
        .unwrap();
        compare(&new, &old);
        quote.validate_plan(new.plan()).unwrap();
        assert!(
            new.source_retained_backing_bytes().unwrap().as_u64()
                <= quote.retained_backing_bound().as_u64()
        );
        let exclusive = sources::compile(
            &snapshot,
            &requests,
            profile(),
            limits(),
            policy,
            VoiceOwnership::Exclusive,
        )
        .unwrap();
        assert!(matches!(
            quote.validate_plan(exclusive.plan()),
            Err(Fault::SourceStorage(SourceStorageError::ProducerMetadata))
        ));
    }
    let invalid =
        MixedVoiceSplit::new(HeldNoteCount::measured(2), HeldNoteCount::measured(1)).unwrap();
    // Quotation must not move the existing semantic validation ahead of graph lowering.
    let unvalidated =
        NativeProgram::mixed_source_storage_quote(&snapshot, &requests, limits(), invalid).unwrap();
    assert_eq!(
        unvalidated.shape.ranges(),
        &[HeldNoteCount::measured(2), HeldNoteCount::measured(1)]
    );
    let new = sources::compile(
        &snapshot,
        &requests,
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
        VoiceOwnership::Mixed(invalid),
    )
    .unwrap_err();
    let old = sources::original::compile_original(
        &snapshot,
        &requests,
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
        VoiceOwnership::Mixed(invalid),
    )
    .unwrap_err();
    assert_eq!(new.to_string(), old.to_string());
}

#[test]
fn omitted_collapsed_and_effect_metadata_match_frozen_source_assembly() {
    use perty_core::MidiNote;
    use perty_project::{
        authoring::AllocationAuthority, graph::GraphNode, identity::NodeId, notes::TickSpan,
        sampling::KeyRange,
    };
    for case in 0..5 {
        let (mut data, assets) = fixture();
        match case {
            0 => {
                data.instruments[0].performance.key_range =
                    KeyRange::new(MidiNote::new(0).unwrap(), MidiNote::new(60).unwrap()).unwrap()
            }
            1 => {
                data.patterns[0].notes[0].pitch = MidiNote::new(127).unwrap();
                data.instruments[0].performance.transpose =
                    serde_json::from_value(serde_json::json!(1.0)).unwrap();
            }
            2 => data.patterns[0].notes[0].duration = Some(TickSpan::new(0)),
            3 => data.transport.default_tempo = TempoBpm::try_from(1_000_000_000.0).unwrap(),
            4 => {
                let authority = AllocationAuthority::open(data.allocation.clone());
                let mut batch = authority.begin();
                for master in [false, true] {
                    let id: NodeId = batch.allocate().unwrap();
                    let node = GraphNode {
                        id,
                        description: "Dormant effect metadata witness".into(),
                        definition: serde_json::from_str(
                            r#"{"distortion":{"mode":"SoftClip","drive":0.9,"tone":0.6,"mix":1.0,"bit_depth":16.0}}"#,
                        ).unwrap(),
                    };
                    let (graph, order) = if master {
                        (&mut data.master.effects, &mut data.master.effect_order)
                    } else {
                        let channel = &mut data.instruments[0].channel;
                        (&mut channel.inserts, &mut channel.insert_order)
                    };
                    graph.nodes.push(node);
                    order.push(id);
                }
                let mut inert = data.instruments[0].patch.graph.nodes[1].clone();
                inert.id = batch.allocate().unwrap();
                data.instruments[0].patch.graph.nodes.push(inert);
                data.allocation = batch.candidate_snapshot(&authority).unwrap();
            }
            _ => unreachable!(),
        }
        let snapshot = capture(data, assets);
        let selected = requests(&snapshot);
        let quote = NativeProgram::source_storage_quote(&snapshot, &selected, limits()).unwrap();
        for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
            let new = sources::compile(
                &snapshot,
                &selected,
                profile(),
                limits(),
                policy,
                VoiceOwnership::Exclusive,
            )
            .unwrap();
            let old = sources::original::compile_original(
                &snapshot,
                &selected,
                profile(),
                limits(),
                policy,
                VoiceOwnership::Exclusive,
            )
            .unwrap();
            compare(&new, &old);
            assert!(
                new.source_retained_backing_bytes().unwrap().as_u64()
                    <= quote.retained_backing_bound().as_u64()
            );
            let dispositions = new.notes().projection().dispositions();
            match case {
                0 => assert!(dispositions.iter().any(|d| matches!(d, IntervalProjectionDisposition::Omitted(n) if n.voice_filter() == Some(VoiceFilter::KeyRange)))),
                1 => assert!(dispositions.iter().any(|d| matches!(d, IntervalProjectionDisposition::Omitted(n) if n.voice_filter() == Some(VoiceFilter::InstanceTranspose)))),
                2 => assert!(dispositions.iter().any(|d| matches!(d, IntervalProjectionDisposition::Omitted(n) if matches!(n.source(), perty_project::note_intervals::NoteIntervalDisposition::Suppressed(_))))),
                3 => assert!(dispositions.iter().any(|d| matches!(d, IntervalProjectionDisposition::Collapsed(_)))),
                4 => {
                    assert_eq!(new.dispositions().iter().filter(|d| matches!(d, Disposition::DormantEffectField { .. })).count(), 2);
                    assert!(new.dispositions().iter().any(|d| matches!(d, Disposition::InertNode(_))));
                }
                _ => unreachable!(),
            }
        }
    }
}

#[test]
fn actual_native_sampler_graph_audio_matches_frozen_bank_under_both_ownership_modes() {
    use crate::owned_patch::{self, MixPolicy};
    use crate::tests::owned_patch_cases::{
        capture, fixture as native_fixture, limits, profile, requests,
    };
    let (data, assets) = native_fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
        let new = owned_patch::sources::compile(
            &snapshot,
            &selected,
            profile(),
            limits(),
            policy,
            owned_patch::VoiceOwnership::Exclusive,
        )
        .unwrap();
        let old = owned_patch::sources::sampler_original::compile_original_sampler(
            &snapshot,
            &selected,
            profile(),
            limits(),
            policy,
            owned_patch::VoiceOwnership::Exclusive,
        )
        .unwrap();
        owned_patch::source_storage::tests::compare(&new, &old);
        #[cfg(feature = "mixed-source-rehearsal")]
        {
            let split = owned_patch::MixedVoiceSplit::new(
                HeldNoteCount::measured(1),
                HeldNoteCount::measured(1),
            )
            .unwrap();
            let new = owned_patch::sources::compile(
                &snapshot,
                &selected,
                profile(),
                limits(),
                policy,
                owned_patch::VoiceOwnership::Mixed(split),
            )
            .unwrap();
            let old = owned_patch::sources::sampler_original::compile_original_sampler(
                &snapshot,
                &selected,
                profile(),
                limits(),
                policy,
                owned_patch::VoiceOwnership::Mixed(split),
            )
            .unwrap();
            owned_patch::source_storage::tests::compare(&new, &old);
        }
    }
}

#[test]
fn complete_pipeline_price_is_consumed_before_native_buffers_and_preserves_errors() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let quote = NativeProgram::source_storage_quote(&snapshot, &selected, limits()).unwrap();
    let old_quote = source_storage::pipeline_reference::with_parent(|| {
        NativeProgram::source_storage_quote(&snapshot, &selected, limits()).unwrap()
    });
    assert_eq!(
        quote.own_array_backing_bound(),
        old_quote.own_array_backing_bound()
    );
    assert!(
        quote.construction_backing_bound().as_u64()
            > old_quote.construction_backing_bound().as_u64()
    );
    for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
        let current = sources::compile(
            &snapshot,
            &selected,
            profile(),
            limits(),
            policy,
            VoiceOwnership::Exclusive,
        )
        .unwrap();
        let parent = source_storage::pipeline_reference::with_parent(|| {
            sources::compile(
                &snapshot,
                &selected,
                profile(),
                limits(),
                policy,
                VoiceOwnership::Exclusive,
            )
            .unwrap()
        });
        let a = render(&current, 512);
        let b = render(&parent, 512);
        assert!(a.iter().all(|v| v.is_finite()));
        assert!(a.iter().any(|v| v.abs() > 1.0e-5));
        assert_eq!(
            a.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            b.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        );
    }
    for graph_failure in [false, true] {
        let (mut data, assets) = fixture();
        data.seed = None;
        // A probability gate needs a seed. Straight notes have no random operand.
        data.patterns[0].notes[0].expression = Some(perty_project::notes::NoteExpression {
            vibrato: None,
            accent: None,
            gate: None,
            ghost: false,
            probability: Some(perty_project::sampling::UnitValue::try_from(0.5).unwrap()),
        });
        if graph_failure {
            data.instruments[0].performance.max_voices = 1024_u32.try_into().unwrap();
        }
        let snapshot = capture(data, assets);
        let selected = requests(&snapshot);
        let current = sources::compile(
            &snapshot,
            &selected,
            profile(),
            limits(),
            MixPolicy::FloatHeadroom,
            VoiceOwnership::Exclusive,
        )
        .unwrap_err();
        let parent = source_storage::pipeline_reference::with_parent(|| {
            sources::compile(
                &snapshot,
                &selected,
                profile(),
                limits(),
                MixPolicy::FloatHeadroom,
                VoiceOwnership::Exclusive,
            )
        })
        .unwrap_err();
        assert_eq!(format!("{current:?}"), format!("{parent:?}"));
    }
}

#[test]
fn upfront_pipeline_quote_defers_tempo_and_multi_request_failures() {
    let (mut data, assets) = fixture();
    data.seed = None;
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let mut capacity = limits();
    capacity.clock = NoteClockSegmentCount::new(0);
    let current = sources::compile(
        &snapshot,
        &selected,
        profile(),
        capacity,
        MixPolicy::FloatHeadroom,
        VoiceOwnership::Exclusive,
    )
    .unwrap_err();
    let parent = source_storage::pipeline_reference::with_parent(|| {
        sources::compile(
            &snapshot,
            &selected,
            profile(),
            capacity,
            MixPolicy::FloatHeadroom,
            VoiceOwnership::Exclusive,
        )
    })
    .unwrap_err();
    assert_eq!(format!("{current:?}"), format!("{parent:?}"));
    let good = selected[0];
    let bad = PlacementSourceRequest::new(
        good.placement(),
        perty_project::occurrence::PlacementPass::new(u64::MAX),
        good.transport_pass(),
        good.stop(),
    );
    let mut failures = Vec::new();
    for selected in [[bad, good], [good, bad]] {
        let mut capacity = limits();
        capacity.source.sources = NoteSourceCount::new(0);
        let current = sources::compile(
            &snapshot,
            &selected,
            profile(),
            capacity,
            MixPolicy::FloatHeadroom,
            VoiceOwnership::Exclusive,
        )
        .unwrap_err();
        let parent = source_storage::pipeline_reference::with_parent(|| {
            sources::compile(
                &snapshot,
                &selected,
                profile(),
                capacity,
                MixPolicy::FloatHeadroom,
                VoiceOwnership::Exclusive,
            )
        })
        .unwrap_err();
        let current = format!("{current:?}");
        assert_eq!(current, format!("{parent:?}"));
        failures.push(current);
    }
    assert_ne!(failures[0], failures[1]);
}
