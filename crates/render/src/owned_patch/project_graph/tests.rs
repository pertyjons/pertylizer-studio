use super::*;
use crate::tests::owned_patch_cases::{capture, fixture, limits, profile, requests};
use perty_project::{
    authoring::AllocationAuthority, document::ProjectCandidate, timeline::Placement,
};

fn remint_graph(
    graph: &mut GraphDefinition,
    batch: &mut perty_project::authoring::AllocationBatch,
) -> Vec<(NodeId, NodeId)> {
    use perty_project::mod_matrix::{ModMatrixDefinition, ModulationSource};
    let mut nodes = Vec::new();
    for node in &mut graph.nodes {
        let old = node.id;
        node.id = batch.allocate().unwrap();
        nodes.push((old, node.id));
    }
    let remap = |old| nodes.iter().find(|(id, _)| *id == old).unwrap().1;
    for node in &mut graph.nodes {
        if let NodeDefinition::ModMatrix(matrix) = &mut node.definition {
            let mut slots = matrix.slots().to_vec();
            for slot in &mut slots {
                match &mut slot.source {
                    Some(ModulationSource::Signal { node, .. }) => *node = remap(*node),
                    Some(ModulationSource::Parameter { address, .. }) => {
                        address.node = remap(address.node)
                    }
                    _ => {}
                }
                if let Some(destination) = &mut slot.destination {
                    destination.node = remap(destination.node);
                }
                assert!(
                    slot.script.is_none(),
                    "this fixture has no embedded scripts"
                );
            }
            **matrix = ModMatrixDefinition::new(matrix.grid_size(), slots).unwrap();
        }
    }
    for edge in &mut graph.edges {
        edge.id = batch.allocate().unwrap();
        edge.from.node = remap(edge.from.node);
        edge.to.node = remap(edge.to.node);
    }
    if let Some(output) = &mut graph.output {
        output.node = remap(output.node);
    }
    nodes
}

// Compare against the independently exercised single-instrument IR lowerer by
// logical identity. This does not depend on the merged physical address order.
fn assert_reference_graph(raw: &ProjectGraphIr, snapshot: &ProjectSnapshot, policy: MixPolicy) {
    let _validated =
        perty_engine::validate::validate(&raw.ir, perty_engine::quantities::ChannelLayout::Stereo)
            .unwrap();
    let selected = requests(snapshot);
    let input = ProjectBindings::prepare(snapshot, &selected, &limits()).unwrap();
    let sum = *raw
        .derived
        .iter()
        .find(|(id, _)| matches!(id.role(), DerivedNodeRole::MasterInputSum { .. }))
        .unwrap()
        .1;
    let mut channels = Vec::new();
    let mut expected_routes = 0;
    for binding in input.iter() {
        let binding = binding.unwrap();
        let part = lower_graph_ir(
            snapshot,
            &binding,
            profile(),
            &limits(),
            policy,
            VoiceOwnership::Exclusive,
        )
        .unwrap();
        let identity =
            LogicalInstrumentIdentity::new(namespace(snapshot), binding.instance.id.as_u64())
                .unwrap();
        assert_eq!(
            raw.ir.tuning_of(ExecutionScope::InstrumentVoice(identity)),
            part.ir.tuning_of(ExecutionScope::Voice)
        );
        let counterpart = |id| {
            let node = part.ir.node(id).unwrap();
            raw.ir
                .nodes()
                .iter()
                .find(|candidate| {
                    (node.logical_identity().is_some()
                        && candidate.logical_identity() == node.logical_identity())
                        || (node.derived_identity().is_some()
                            && candidate.derived_identity() == node.derived_identity())
                })
                .unwrap()
        };
        let strip = part
            .ir
            .nodes()
            .iter()
            .find(|node| matches!(node.kind(), IrNodeKind::Channel { .. }))
            .unwrap();
        let own_channel = counterpart(strip.id()).scope();
        assert!(matches!(own_channel, ExecutionScope::Channel(_)));
        assert!(!channels.contains(&own_channel));
        channels.push(own_channel);
        for original in part.ir.nodes() {
            let actual = counterpart(original.id());
            let mut kind = actual.kind();
            if let (
                IrNodeKind::Sampler {
                    map: actual_map, ..
                },
                IrNodeKind::Sampler {
                    map: expected_map, ..
                },
            ) = (&mut kind, original.kind())
            {
                let actual = &raw.ir.maps()[actual_map.index()];
                let expected = &part.ir.maps()[expected_map.index()];
                assert_eq!(actual.selection_policy(), expected.selection_policy());
                assert_eq!(actual.zones().len(), expected.zones().len());
                for (actual, expected) in actual.zones().iter().zip(expected.zones()) {
                    assert_eq!(actual.keys(), expected.keys());
                    assert_eq!(actual.velocities(), expected.velocities());
                    assert_eq!(actual.root(), expected.root());
                    assert_eq!(actual.fine_tune(), expected.fine_tune());
                    assert_eq!(actual.region(), expected.region());
                    assert_eq!(actual.loop_region(), expected.loop_region());
                    assert_eq!(actual.gain(), expected.gain());
                    let actual = &raw.ir.samples()[actual.sample().index()];
                    let expected = &part.ir.samples()[expected.sample().index()];
                    assert_eq!(actual.channels(), expected.channels());
                    assert_eq!(actual.rate(), expected.rate());
                    assert_eq!(actual.digest(), expected.digest());
                    assert_eq!(actual.frames().len(), expected.frames().len());
                    assert!(
                        actual
                            .frames()
                            .iter()
                            .zip(expected.frames())
                            .all(|(a, b)| a.to_bits() == b.to_bits())
                    );
                }
                *actual_map = expected_map;
            }
            assert_eq!(kind, original.kind());
            match original.scope() {
                ExecutionScope::Voice => {
                    assert_eq!(actual.scope(), ExecutionScope::InstrumentVoice(identity))
                }
                ExecutionScope::Channel(_) => {
                    assert_eq!(actual.scope(), own_channel);
                }
                other => assert_eq!(actual.scope(), other),
            }
        }
        for edge in part.ir.edges() {
            let from = counterpart(edge.from().0);
            let to = counterpart(edge.to().0);
            let crossing =
                from.scope() != ExecutionScope::Global && to.scope() == ExecutionScope::Global;
            let destination = if crossing { sum } else { to.id() };
            assert!(
                raw.ir
                    .edges()
                    .iter()
                    .any(|candidate| candidate.from() == (from.id(), edge.from().1)
                        && candidate.to() == (destination, edge.to().1)
                        && candidate.domain() == edge.domain())
            );
            if crossing {
                assert!(
                    raw.ir
                        .edges()
                        .iter()
                        .any(|candidate| candidate.from() == (sum, PortId::FIRST)
                            && candidate.to() == (to.id(), edge.to().1))
                );
            }
        }
        for route in &part.modulations {
            let actual = raw
                .modulations
                .iter()
                .find(|candidate| candidate.identity() == route.identity())
                .unwrap();
            assert_eq!(
                actual.ir().source_signal(),
                route
                    .ir()
                    .source_signal()
                    .map(|(node, port)| (counterpart(node).id(), port))
            );
            assert_eq!(
                actual.ir().target(),
                (
                    counterpart(route.ir().target().0).id(),
                    route.ir().target().1
                )
            );
            assert_eq!(actual.ir().depth(), route.ir().depth());
            expected_routes += 1;
        }
    }
    assert_eq!(channels.len(), raw.gates.len());
    assert_eq!(expected_routes, raw.modulations.len());
}

fn second_instrument(data: &mut ProjectCandidate) {
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let mut copy = data.instruments[0].clone();
    copy.id = batch.allocate().unwrap();
    copy.patch.id = batch.allocate().unwrap();
    copy.patch.graph.id = batch.allocate().unwrap();
    copy.channel.id = batch.allocate().unwrap();
    copy.channel.inserts.id = batch.allocate().unwrap();
    remint_graph(&mut copy.patch.graph, &mut batch);
    let inserts = remint_graph(&mut copy.channel.inserts, &mut batch);
    for node in &mut copy.channel.insert_order {
        *node = inserts.iter().find(|(old, _)| *old == *node).unwrap().1;
    }
    let tuning = batch.allocate().unwrap();
    let mut definition = serde_json::to_value(&data.tunings[0]).unwrap();
    definition["id"] = serde_json::json!(tuning);
    definition["mapping"]["id"] = serde_json::json!(
        batch
            .allocate::<perty_project::identity::KeyboardMappingId>()
            .unwrap()
    );
    definition["scale"]["period"]["numerator"] = serde_json::json!(3);
    data.tunings
        .push(serde_json::from_value(definition).unwrap());
    copy.performance.tuning = TuningSelection::Definition { tuning };
    copy.trim = serde_json::from_value(serde_json::json!(0.7)).unwrap();
    copy.patch.output_trim = serde_json::from_value(serde_json::json!(0.8)).unwrap();
    copy.channel.mix.volume = serde_json::from_value(serde_json::json!(0.6)).unwrap();
    copy.channel.mix.pan = serde_json::from_value(serde_json::json!(0.3)).unwrap();
    let Track::Instrument(mut track) = data.tracks[0].clone() else {
        panic!("instrument track")
    };
    track.id = batch.allocate().unwrap();
    track.instrument = Some(copy.id);
    track.mix.volume = serde_json::from_value(serde_json::json!(0.5)).unwrap();
    track.mix.pan = serde_json::from_value(serde_json::json!(-0.2)).unwrap();
    let Placement::Pattern(mut placement) = data.placements[0].clone() else {
        panic!("pattern placement")
    };
    placement.id = batch.allocate().unwrap();
    placement.track = track.id;
    data.instruments.push(copy);
    data.tracks.push(Track::Instrument(track));
    data.placements.push(Placement::Pattern(placement));
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
}

#[test]
fn differing_rate_material_upper_bound_refuses_before_any_allocation() {
    let snapshot = grouped();
    let selected = requests(&snapshot);
    let mut limits = limits();
    limits.pcm_profile = perty_project::assets::PcmPreparationProfile::linear_clamped_v1(
        perty_core::DeviceSampleRate::DVD_QUALITY,
    )
    .unwrap();
    let input = ProjectBindings::prepare(&snapshot, &selected, &limits).unwrap();
    // Two authored one-zone instruments, each with 4096 mono source frames:
    // ceil(4096 * 48000 / 44100) = 4459 output frames, four bytes per scalar.
    let required = 2 * 4459 * 4;
    let measured = allocation_counter::measure(|| {
        assert!(
            matches!(check_pcm_upper_bound(input, PreparedBytes::measured(required - 1), limits.pcm_profile), Err(Fault::ProjectPcmUpperBound { required: actual, limit }) if actual.get() == required && limit.get() == required - 1)
        );
        check_pcm_upper_bound(input, PreparedBytes::measured(required), limits.pcm_profile)
            .unwrap();
    });
    assert_eq!(measured.count_total, 0);
}

fn grouped() -> ProjectSnapshot {
    let (mut data, assets) = fixture();
    second_instrument(&mut data);
    capture(data, assets)
}

fn assert_whole_project(raw: &ProjectGraphIr, snapshot: &ProjectSnapshot) {
    assert_reference_graph(raw, snapshot, MixPolicy::FloatHeadroom);
    let declarations = raw.ir.declarations();
    assert_eq!(declarations.voice_groups.len(), 2);
    assert_eq!(declarations.voice_group_grants.len(), 2);
    assert_eq!(declarations.note_producers.len(), 1);
    assert_eq!(declarations.note_producers[0].simultaneous_notes.get(), 4);
    assert_eq!(declarations.held_notes.get(), 4);
    assert_eq!(declarations.voices_per_instrument.get(), 2);
    assert_eq!(raw.gates.len(), 2);
    for instance in &snapshot.document().data().instruments {
        let identity =
            LogicalInstrumentIdentity::new(namespace(snapshot), instance.id.as_u64()).unwrap();
        assert!(
            declarations
                .voice_groups
                .iter()
                .any(|g| g.instrument() == identity)
        );
        let gate = *raw.gates.get(&instance.id).unwrap();
        assert_eq!(
            raw.ir.node(gate).unwrap().scope(),
            ExecutionScope::InstrumentVoice(identity)
        );
        assert!(
            raw.ir
                .tuning_of(ExecutionScope::InstrumentVoice(identity))
                .is_some()
        );
        for node in &instance.patch.graph.nodes {
            assert!(raw.authored.contains_key(&node.id));
        }
    }
    assert_eq!(
        raw.ir.samples().len(),
        1,
        "shared canonical PCM remains one resource"
    );
    assert_eq!(
        raw.ir.maps().len(),
        2,
        "per-instrument prepared map copies remain distinct"
    );
    for map in raw.ir.maps() {
        assert_eq!(map.zones().len(), 1);
        assert_eq!(map.zones()[0].sample(), SampleRef::new(0));
    }
    let master_sums: Vec<_> = raw
        .derived
        .iter()
        .filter(|(id, _)| matches!(id.role(), DerivedNodeRole::MasterInputSum { .. }))
        .collect();
    assert_eq!(master_sums.len(), 1);
    let sum = *master_sums[0].1;
    assert_eq!(
        raw.ir
            .edges()
            .iter()
            .filter(|edge| edge.to().0 == sum)
            .count(),
        2
    );
    assert_eq!(
        raw.ir
            .edges()
            .iter()
            .filter(|edge| edge.from().0 == sum)
            .count(),
        1
    );
    assert_eq!(
        raw.derived
            .iter()
            .filter(|(id, _)| matches!(id.role(), DerivedNodeRole::MasterFader { .. }))
            .count(),
        1
    );
    assert_eq!(
        raw.derived
            .iter()
            .filter(|(id, _)| matches!(id.role(), DerivedNodeRole::GraphOutput { .. }))
            .count(),
        1
    );
    assert!(!raw.dispositions.is_empty());
    assert!(raw.modulations.is_empty());
}

#[test]
fn whole_project_raw_ir_keeps_both_instruments_and_one_master_after_the_sum() {
    let snapshot = grouped();
    let selected = requests(&snapshot);
    let raw = prepare(
        &snapshot,
        &selected,
        profile(),
        &limits(),
        MixPolicy::FloatHeadroom,
        true,
    )
    .unwrap();
    assert_whole_project(&raw, &snapshot);
}

#[test]
fn muted_source_changes_a_second_channels_detector_between_pre_and_post_fader() {
    use crate::tests::owned_patch_cases::{effect_storage_fixture, render};
    use perty_project::document::{AudioTap, AudioTapOwner, TapPosition};

    let fixture = effect_storage_fixture();
    let mut data = fixture.document().candidate();
    second_instrument(&mut data);
    let mut compressor = data.master.effects.nodes.pop().unwrap();
    data.master.effect_order.clear();
    let NodeDefinition::Compressor(settings) = &mut compressor.definition else {
        unreachable!()
    };
    settings.sidechain_enabled = true;
    data.instruments[0].channel.mix.mute = true;
    let source = AudioTapOwner::Channel(data.instruments[0].channel.id);
    let detector = compressor.id;
    data.instruments[1].channel.insert_order.push(detector);
    data.instruments[1].channel.inserts.nodes.push(compressor);

    let render_tap = |position| {
        let mut data = data.clone();
        data.instruments[1].performance.sidechain = Some(AudioTap {
            owner: source,
            position,
        });
        let capture = capture(data, fixture.assets().clone());
        let program = super::super::compile(
            &capture,
            &requests(&capture),
            profile(),
            limits(),
            MixPolicy::FloatHeadroom,
        )
        .unwrap();
        render(&program, 2048)
    };
    let before = render_tap(TapPosition::PreFader);
    assert_eq!(before, render_tap(TapPosition::PostEffects));
    let after = render_tap(TapPosition::PostFader);
    assert!(after.iter().any(|sample| *sample != 0.0));
    assert_ne!(before, after);
}

#[test]
fn grouped_instruments_keep_separate_stealing_policies() {
    let previous = grouped();
    let mut data = previous.document().candidate();
    data.instruments[0].performance.stealing_strategy = StealingStrategy::Oldest;
    data.instruments[0].performance.max_voices = 1.try_into().unwrap();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let mut second = data.patterns[0].notes[0].clone();
    second.id = batch.allocate().unwrap();
    second.start = perty_project::notes::ClipTick::new(1);
    second.pitch = perty_core::MidiNote::new(72).unwrap();
    data.patterns[0].note_order.push(second.id);
    data.patterns[0].notes.push(second);
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let snapshot = capture(data, previous.assets().clone());
    let program = super::super::compile(
        &snapshot,
        &requests(&snapshot),
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let audio = crate::tests::owned_patch_cases::render(&program, 2048);
    let selected = requests(&snapshot);
    let isolated = selected
        .iter()
        .map(|one| {
            let single = super::super::compile(
                &snapshot,
                std::slice::from_ref(one),
                profile(),
                limits(),
                MixPolicy::FloatHeadroom,
            )
            .unwrap();
            crate::tests::owned_patch_cases::render(&single, 2048)
        })
        .collect::<Vec<_>>();
    assert_eq!(isolated.len(), 2);
    assert!(
        isolated
            .iter()
            .all(|voice| voice.iter().any(|sample| *sample != 0.0))
    );
    for ((mixed, a), b) in audio.iter().zip(&isolated[0]).zip(&isolated[1]) {
        assert_eq!(*mixed, a + b);
    }
    let grants = program.plan().voice_group_grants();
    for instance in &snapshot.document().data().instruments {
        let owner =
            LogicalInstrumentIdentity::new(namespace(&snapshot), instance.id.as_u64()).unwrap();
        let grant = grants
            .iter()
            .find(|grant| grant.instrument() == owner)
            .unwrap();
        assert_eq!(
            grant.stealing(),
            stealing_policy(instance, VoiceOwnership::Exclusive).unwrap()
        );
    }
}

#[test]
fn whole_project_quote_is_pure_and_covers_raw_assembly_peak_and_retention() {
    let snapshot = grouped();
    let selected = requests(&snapshot);
    let input = ProjectBindings::prepare(&snapshot, &selected, &limits()).unwrap();
    let mut quote = None;
    let priced = allocation_counter::measure(|| {
        quote =
            Some(ProjectGraphQuote::prepare(input, &limits(), MixPolicy::FloatHeadroom).unwrap());
    });
    assert_eq!(priced.count_total, 0);
    let quote = quote.unwrap();
    let mut raw = None;
    let measured = allocation_counter::measure(|| {
        raw = Some(
            prepare(
                &snapshot,
                &selected,
                profile(),
                &limits(),
                MixPolicy::FloatHeadroom,
                true,
            )
            .unwrap(),
        );
    });
    let raw = raw.unwrap();
    assert_eq!(
        raw.retained_backing_bytes().unwrap().as_u64(),
        u64::try_from(measured.bytes_current).unwrap()
            + u64::try_from(size_of::<ProjectGraphIr>()).unwrap(),
        "every returned logical owner equals independently measured new backing plus its inline header",
    );
    assert_eq!(raw.construction_backing_bound(), quote.construction);
    assert_eq!(raw.retained_backing_bound(), quote.retained);
    assert!(
        measured.bytes_max <= quote.construction.as_u64(),
        "{measured:?}"
    );
    assert!(
        u64::try_from(measured.bytes_current).unwrap() <= quote.retained.as_u64(),
        "{measured:?}"
    );
    assert!(raw.ir.storage_backing_bytes().unwrap().get() <= quote.retained.as_u64());
    assert_whole_project(&raw, &snapshot);
}

#[test]
fn whole_project_request_and_instrument_order_do_not_rebind_targets_or_resources() {
    let snapshot = grouped();
    let selected = requests(&snapshot);
    let raw = prepare(
        &snapshot,
        &selected,
        profile(),
        &limits(),
        MixPolicy::FloatHeadroom,
        true,
    )
    .unwrap();
    let mut candidate = snapshot.document().candidate();
    candidate.instruments.reverse();
    candidate.tracks.reverse();
    candidate.placements.reverse();
    let reordered = capture(candidate, snapshot.assets().clone());
    let mut selected = requests(&reordered);
    selected.reverse();
    let second = prepare(
        &reordered,
        &selected,
        profile(),
        &limits(),
        MixPolicy::FloatHeadroom,
        true,
    )
    .unwrap();
    assert_eq!(raw.ir.nodes(), second.ir.nodes());
    assert_eq!(raw.ir.edges(), second.ir.edges());
    assert_eq!(raw.ir.maps(), second.ir.maps());
    assert_eq!(raw.ir.declarations(), second.ir.declarations());
    assert_eq!(
        raw.gates.iter().collect::<Vec<_>>(),
        second.gates.iter().collect::<Vec<_>>()
    );
    assert_whole_project(&second, &reordered);
}

#[test]
fn whole_project_pcm_material_limit_is_checked_without_allocating_and_deduplicates_assets() {
    let snapshot = grouped();
    let selected = requests(&snapshot);
    let mut limits = limits();
    let input = ProjectBindings::prepare(&snapshot, &selected, &limits).unwrap();
    limits.pcm = PreparedBytes::measured(16_383);
    let mut refusal = None;
    let measured = allocation_counter::measure(|| {
        refusal = Some(prepare(
            &snapshot,
            &selected,
            profile(),
            &limits,
            MixPolicy::FloatHeadroom,
            true,
        ));
    });
    assert_eq!(measured.count_total, 0);
    assert!(
        matches!(refusal.unwrap(), Err(Fault::ProjectPcmUpperBound { required, limit })
        if required.get() == 16_384 && limit.get() == 16_383)
    );
    limits.pcm = PreparedBytes::measured(16_384);
    let measured = allocation_counter::measure(|| {
        check_pcm_upper_bound(input, limits.pcm, limits.pcm_profile).unwrap();
    });
    assert_eq!(measured.count_total, 0);
    let raw = prepare(
        &snapshot,
        &selected,
        profile(),
        &limits,
        MixPolicy::FloatHeadroom,
        true,
    )
    .unwrap();
    assert_whole_project(&raw, &snapshot);
}

#[test]
fn whole_project_distinct_pcm_is_relocated_and_each_zone_keeps_its_resource() {
    use perty_project::{
        assets::{AssetEncoding, CanonicalAsset},
        sampling::{
            SampleAsset, SampleMap as AuthoredMap, SampleZone as AuthoredZone, SamplingData,
        },
    };
    let (mut data, mut assets) = fixture();
    second_instrument(&mut data);
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let old = &data.sampling.samples()[0];
    let shape = assets
        .get(old.pcm(), AssetEncoding::PcmF32LeV1)
        .unwrap()
        .pcm_shape()
        .unwrap();
    let asset = assets
        .insert(CanonicalAsset::from_pcm(shape, &vec![-0.125; 4096]).unwrap())
        .unwrap();
    let sample = SampleAsset::new(
        batch.allocate().unwrap(),
        old.name().into(),
        old.description().into(),
        asset,
        old.defaults(),
        old.source().clone(),
    );
    let old_map = &data.sampling.maps()[0];
    let map = AuthoredMap::new(
        batch.allocate().unwrap(),
        old_map.name().into(),
        old_map.selection(),
        vec![AuthoredZone::new(
            batch.allocate().unwrap(),
            sample.id(),
            old_map.zones()[0].settings(),
        )],
    )
    .unwrap();
    let sampler = data.instruments[1]
        .patch
        .graph
        .nodes
        .iter_mut()
        .find_map(|node| {
            if let NodeDefinition::Sampler(sampler) = &mut node.definition {
                Some(sampler)
            } else {
                None
            }
        })
        .unwrap();
    sampler.map = map.id();
    data.sampling =
        SamplingData::new(vec![old.clone(), sample], vec![old_map.clone(), map]).unwrap();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let raw = prepare(
        &snapshot,
        &selected,
        profile(),
        &limits(),
        MixPolicy::FloatHeadroom,
        true,
    )
    .unwrap();
    assert_reference_graph(&raw, &snapshot, MixPolicy::FloatHeadroom);
    assert_eq!(raw.ir.samples().len(), 2);
    assert_eq!(raw.ir.maps().len(), 2);
    for (index, expected) in [0.25_f32, -0.125_f32].into_iter().enumerate() {
        let map = &raw.ir.maps()[index];
        let sample = &raw.ir.samples()[map.zones()[0].sample().index()];
        assert!(
            sample
                .frames()
                .iter()
                .all(|value| value.to_bits() == expected.to_bits())
        );
        assert_eq!(map.zones()[0].region().end().as_u32(), 4096);
    }
    let mut limit = limits();
    limit.pcm = PreparedBytes::measured(32_767);
    let mut result = None;
    let measured = allocation_counter::measure(|| {
        result = Some(prepare(
            &snapshot,
            &selected,
            profile(),
            &limit,
            MixPolicy::FloatHeadroom,
            true,
        ));
    });
    assert_eq!(measured.count_total, 0);
    assert!(
        matches!(result.unwrap(), Err(Fault::ProjectPcmUpperBound { required, .. }) if required.get() == 32_768)
    );
}

#[test]
fn whole_project_relocates_modulation_and_effect_chains_under_both_mix_policies() {
    for single in [
        crate::tests::owned_patch_cases::modulation_storage_fixture(),
        crate::tests::owned_patch_cases::effect_storage_fixture(),
    ] {
        let mut data = single.document().candidate();
        second_instrument(&mut data);
        let snapshot = capture(data, single.assets().clone());
        let selected = requests(&snapshot);
        for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
            let raw = prepare(&snapshot, &selected, profile(), &limits(), policy, true).unwrap();
            assert_reference_graph(&raw, &snapshot, policy);
            assert_eq!(
                raw.derived
                    .iter()
                    .filter(|(id, _)| matches!(id.role(), DerivedNodeRole::MasterLimiter { .. }))
                    .count(),
                usize::from(policy == MixPolicy::V1Saturation)
            );
        }
    }
}

#[test]
fn temporary_bank_snapshot_is_charged_as_a_full_view_even_without_new_allocations() {
    let original = grouped();
    let first = capture(original.document().candidate(), original.assets().clone());
    let mut candidate = first.document().candidate();
    candidate.instruments[0].description =
        "Captured description without runtime graph meaning. ".repeat(1024);
    let second = capture(candidate, first.assets().clone());
    let selected_a = requests(&first);
    let selected_b = requests(&second);
    let a = ProjectGraphQuote::prepare(
        ProjectBindings::prepare(&first, &selected_a, &limits()).unwrap(),
        &limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let b = ProjectGraphQuote::prepare(
        ProjectBindings::prepare(&second, &selected_b, &limits()).unwrap(),
        &limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    assert_eq!(a.shape, b.shape);
    assert_eq!(
        a.retained, b.retained,
        "authored descriptions do not enter the returned IR"
    );
    let extra_pin = i128::from(second.retained_storage_bytes().unwrap().as_u64())
        - i128::from(first.retained_storage_bytes().unwrap().as_u64());
    assert!(extra_pin > 0);
    assert_eq!(
        i128::from(b.construction.as_u64()) - i128::from(a.construction.as_u64()),
        extra_pin
    );
}

#[test]
fn project_source_preplan_pays_fresh_group_policy_without_retaining_it() {
    use perty_engine::identity::{
        IdentityGroupStorageQuote, IdentityProducerCount, IdentityStorageError,
    };
    let snapshot = grouped();
    let selected = requests(&snapshot);
    let limits = limits();
    let input = ProjectBindings::prepare(&snapshot, &selected, &limits).unwrap();
    let timing = TimingSiteStorageQuote::for_requests(&snapshot, &selected, &limits).unwrap();
    for mix in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
        let graph = ProjectGraphQuote::prepare(input, &limits, mix).unwrap();
        let raw = prepare(&snapshot, &selected, profile(), &limits, mix, true).unwrap();
        assert!(graph.shape.nodes.get() >= raw.ir.nodes().len());
        assert_eq!(
            graph.groups.get(),
            raw.ir.declarations().voice_group_grants.len()
        );
        assert_eq!(graph.groups.get(), 2);
        assert!(graph.shape.nodes.get() > graph.groups.get());
        let expected = IdentityGroupStorageQuote::for_shape(
            PreparationEntries::new(graph.shape.nodes.get()),
            PreparationEntries::new(graph.groups.get()),
            IdentityProducerCount::new(raw.ir.declarations().note_producers.len()),
        )
        .unwrap();
        // Isolate the previously omitted fee without changing any other source
        // inputs. This layout counterfactual never constructs or admits a plan.
        let mut without_groups = graph;
        without_groups.groups = SourceStorageEntries::new(0);
        let baseline = SourceAssemblyStorageQuote::for_project(
            &snapshot,
            &selected,
            &limits,
            timing,
            without_groups,
        )
        .unwrap();
        let mut priced = None;
        let measured = allocation_counter::measure(|| {
            priced = Some(SourceAssemblyStorageQuote::for_project(
                &snapshot, &selected, &limits, timing, graph,
            ));
        });
        assert_eq!(measured.count_total, 0);
        let priced = priced.unwrap().unwrap();
        assert_eq!(
            priced.construction_backing_bound().as_u64()
                - baseline.construction_backing_bound().as_u64(),
            expected.construction_backing_bound().get()
        );
        assert_eq!(
            priced.retained_backing_bound(),
            baseline.retained_backing_bound()
        );
        // An impossible target-array layout must fail during quotation, before
        // any native buffers, serials, or compiler inputs can be consumed.
        let mut overflowing = graph;
        overflowing.shape.nodes = IrStorageEntries::new(usize::MAX);
        let measured = allocation_counter::measure(|| {
            assert!(matches!(
                SourceAssemblyStorageQuote::for_project(
                    &snapshot,
                    &selected,
                    &limits,
                    timing,
                    overflowing,
                ),
                Err(Fault::SourceStorage(
                    source_storage::SourceStorageError::Identity(IdentityStorageError::Layout)
                ))
            ));
        });
        assert_eq!(measured.count_total, 0);
    }
}

#[test]
fn managed_whole_project_prices_before_ownership_and_enters_the_public_core_compiler_once() {
    use perty_project::authoring::recording::{
        RuntimeProgramLimit, RuntimeStorage, RuntimeStorageLimits,
    };
    let snapshot = grouped();
    let selected = requests(&snapshot);
    let before = serde_json::to_string(snapshot.document()).unwrap();
    for rate in [44_100, 48_000, 96_000] {
        let target = HostProfile::harness(
            perty_engine::quantities::SampleRate::new(
                perty_core::DeviceSampleRate::new(rate).unwrap().as_f32(),
            )
            .unwrap(),
            perty_engine::time::FrameCount::new(256),
            perty_engine::quantities::ChannelLayout::Stereo,
        )
        .unwrap()
        .with_sampler_selection(profile().limits().sampler_selection().unwrap());
        let mut rate_limits = limits();
        rate_limits.pcm = PreparedBytes::measured(128_000);
        rate_limits.pcm_profile = sampler_core_bridge::preparation_profile(target).unwrap();
        for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
            let mut quoted = None;
            let measured = allocation_counter::measure(|| {
                quoted = Some(
                    NativeProgramStorageQuote::for_input(&snapshot, &selected, rate_limits, policy)
                        .unwrap(),
                );
            });
            assert_eq!(measured.count_total, 0);
            let quote = quoted.unwrap();
            let required = quote.reservation_bytes().unwrap();
            let storage = RuntimeStorage::new(RuntimeStorageLimits {
                bytes: RuntimeBytes::new(required.as_u64() - 1),
                programs: RuntimeProgramLimit::try_new(3).unwrap(),
            });
            let (refused, entries) = core_storage::hooks::with(None, false, || {
                ManagedNativeProgram::compile(
                    &storage,
                    &snapshot,
                    &selected,
                    target,
                    rate_limits,
                    policy,
                )
            });
            assert!(matches!(refused, Err(ProgramStorageError::Reservation(_))));
            assert_eq!(entries, 0);
            assert!(storage.snapshot().is_empty());
            let storage = RuntimeStorage::new(RuntimeStorageLimits {
                bytes: required,
                programs: RuntimeProgramLimit::try_new(3).unwrap(),
            });
            let mut result = None;
            let measured = allocation_counter::measure(|| {
                result = Some(core_storage::hooks::with(None, false, || {
                    ManagedNativeProgram::compile(
                        &storage,
                        &snapshot,
                        &selected,
                        target,
                        rate_limits,
                        policy,
                    )
                }));
            });
            let (managed, entries) = result.unwrap();
            let managed = managed.unwrap();
            assert_eq!(
                entries, 1,
                "there must be one whole-project Core invocation"
            );
            assert!(measured.bytes_max <= quote.construction_backing_bound().as_u64());
            assert!(
                u64::try_from(measured.bytes_current).unwrap()
                    <= quote.retained_backing_bound().as_u64()
            );
            assert_eq!(managed.charged_bytes(), required);
            assert_eq!(managed.requests(), selected);
            assert_eq!(managed.capture().revision(), snapshot.revision());
            // This is a price/custody/entry-count witness. It makes no assertion that
            // a grouped render plan is admitted while the public Core fence remains.
            drop(managed);
            assert!(storage.snapshot().is_empty());
        }
    }
    assert_eq!(serde_json::to_string(snapshot.document()).unwrap(), before);
}

#[cfg(feature = "mixed-source-rehearsal")]
#[test]
fn whole_project_mixed_preflight_requires_explicit_live_binding_before_any_core_entry() {
    let snapshot = grouped();
    let selected = requests(&snapshot);
    let split =
        MixedVoiceSplit::new(HeldNoteCount::measured(2), HeldNoteCount::measured(2)).unwrap();
    let mut result = None;
    let measured = allocation_counter::measure(|| {
        result = Some(core_storage::hooks::with(None, false, || {
            super::super::compile_mixed(
                &snapshot,
                &selected,
                profile(),
                limits(),
                MixPolicy::FloatHeadroom,
                split,
            )
        }));
    });
    let (result, entries) = result.unwrap();
    assert_eq!(entries, 0);
    assert_eq!(measured.count_total, 0);
    assert!(matches!(
        result,
        Err(Fault::Project {
            field: "multi-instrument live binding and source grants",
            ..
        })
    ));
}
