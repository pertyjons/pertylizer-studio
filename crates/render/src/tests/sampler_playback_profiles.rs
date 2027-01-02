//! Native codec, actual sampler waveforms and attributable editing-only refusals.
use super::*;
use perty_core::sampler::{PlayDirection, SamplerPlayMode};
use perty_project::{
    format::{DecodedEnvelope, FormatReadLimits, SemanticProjectDigest, encode_envelope},
    sampling::{SampleFrameLength, SampleLoop, UnitValue},
};

const PCM: [f32; 8] = [0.125, -0.25, 0.5, -0.75, 0.0, 0.25, -0.5, 1.0];

fn snapshot(
    direction: PlayDirection,
    mode: SamplerPlayMode,
    crop: SampleRegion,
    looping: Option<SampleLoop>,
    offset: UnitValue,
) -> ProjectSnapshot {
    let (mut data, assets) = sample_map_fixture::fixture();
    let NodeDefinition::Sampler(node) = &mut data.master.effects.effects[0].node.definition else {
        panic!("sampler fixture");
    };
    node.direction = direction;
    node.play_mode = mode;
    node.start_offset = offset;
    let map = &data.sampling.maps()[0];
    let original = map.zones()[0];
    let settings = original.settings();
    let settings = SampleZoneSettings::new(
        settings.keys(),
        settings.velocities(),
        settings.root_key(),
        settings.fine_tune(),
        crop,
        looping,
        settings.gain(),
    )
    .unwrap();
    data.sampling = SamplingData::new(
        data.sampling.samples().to_vec(),
        vec![
            SampleMap::new(
                map.id(),
                map.name().into(),
                map.selection(),
                vec![SampleZone::new(original.id(), original.sample(), settings)],
            )
            .unwrap(),
        ],
    )
    .unwrap();
    let document = data.validate(&assets).unwrap();
    let encoded = encode_envelope(
        &document,
        &assets,
        perty_project::format::PublicationId::from([7; 32]),
        FormatReadLimits::DEFAULT,
    )
    .unwrap();
    let restored = DecodedEnvelope::decode(&encoded, FormatReadLimits::DEFAULT)
        .unwrap()
        .validate(&assets)
        .unwrap();
    assert_eq!(document, restored);
    assert_eq!(
        SemanticProjectDigest::of(&document).unwrap(),
        SemanticProjectDigest::of(&restored).unwrap()
    );
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    registry
        .open_with(restored.candidate(), assets, |bytes| {
            bytes.fill(235);
            Ok(())
        })
        .unwrap()
        .snapshot()
}

fn assert_audio(snapshot: &ProjectSnapshot, expected: &[f32]) {
    let before = SemanticProjectDigest::of(snapshot.document()).unwrap();
    let assets: Vec<_> = snapshot
        .assets()
        .iter()
        .map(|asset| (asset.id(), asset.bytes().to_vec()))
        .collect();
    // Ten quanta include the initial output latency, all 512 release frames,
    // and a silent tail. render_timed respects the host's callback maximum.
    let actual = render_timed(
        snapshot,
        &[69],
        FrameCount::new(2),
        FrameCount::new(10 * u64::from(QUANTUM_FRAMES)),
    );
    assert!(actual.iter().all(|sample| sample.is_finite()));
    assert!(actual.len() > expected.len());
    assert_eq!(&actual[..expected.len()], expected);
    assert!(actual[expected.len()..].iter().all(|sample| *sample == 0.0));
    assert_eq!(
        SemanticProjectDigest::of(snapshot.document()).unwrap(),
        before
    );
    assert_eq!(
        snapshot
            .assets()
            .iter()
            .map(|asset| (asset.id(), asset.bytes().to_vec()))
            .collect::<Vec<_>>(),
        assets
    );
}

fn released(values: impl IntoIterator<Item = f32>) -> Vec<f32> {
    values
        .into_iter()
        .enumerate()
        .map(|(frame, sample)| {
            let fade = if frame < 2 {
                1.0
            } else {
                f32::from(u16::try_from(514 - frame).unwrap()) / 512.0
            };
            sample * fade
        })
        .collect()
}

#[test]
fn one_shot_directions_crops_and_offsets_have_exact_waveforms_after_reopen() {
    let full = SampleRegion::new(SampleFrame::new(0), SampleFrame::new(8)).unwrap();
    let crop = SampleRegion::new(SampleFrame::new(2), SampleFrame::new(6)).unwrap();
    for (direction, region, offset, indices) in [
        (
            PlayDirection::Forward,
            full,
            0.0,
            vec![0, 1, 2, 3, 4, 5, 6, 7],
        ),
        (
            PlayDirection::Reverse,
            full,
            0.0,
            vec![7, 6, 5, 4, 3, 2, 1, 0],
        ),
        (PlayDirection::PingPong, crop, 0.0, vec![2, 3, 4, 5]),
        (PlayDirection::Forward, crop, 0.0, vec![2, 3, 4, 5]),
        (PlayDirection::Reverse, crop, 0.0, vec![5, 4, 3, 2]),
        (PlayDirection::Forward, crop, 0.5, vec![4, 5]),
        (PlayDirection::Reverse, crop, 0.5, vec![4, 3, 2]),
        (PlayDirection::Forward, crop, 1.0, vec![]),
        (PlayDirection::Reverse, crop, 1.0, vec![]),
    ] {
        let snapshot = snapshot(
            direction,
            SamplerPlayMode::OneShot,
            region,
            None,
            UnitValue::try_from(offset).unwrap(),
        );
        assert_audio(
            &snapshot,
            &indices
                .into_iter()
                .map(|index| PCM[index])
                .collect::<Vec<_>>(),
        );
    }
}

#[test]
fn sustain_off_edge_has_the_specified_fade_before_natural_end() {
    let crop = SampleRegion::new(SampleFrame::new(0), SampleFrame::new(8)).unwrap();
    for direction in [PlayDirection::Forward, PlayDirection::Reverse] {
        let indices: Vec<_> = match direction {
            PlayDirection::Forward => (0..8).collect(),
            _ => (0..8).rev().collect(),
        };
        let snapshot = snapshot(
            direction,
            SamplerPlayMode::Sustain,
            crop,
            None,
            UnitValue::try_from(0.0).unwrap(),
        );
        assert_audio(
            &snapshot,
            &released(indices.into_iter().map(|index| PCM[index])),
        );
    }
}

#[test]
fn loop_direction_prefix_suffix_wrap_and_release_have_exact_waveforms() {
    let crop = SampleRegion::new(SampleFrame::new(1), SampleFrame::new(7)).unwrap();
    let looping = SampleLoop::new(
        SampleRegion::new(SampleFrame::new(2), SampleFrame::new(5)).unwrap(),
        SampleFrameLength::new(0),
    );
    for (direction, offset, prefix, cycle) in [
        (PlayDirection::PingPong, 0.0, vec![1], vec![2, 3, 4, 3]),
        (PlayDirection::Forward, 0.0, vec![1], vec![2, 3, 4]),
        (PlayDirection::Reverse, 0.0, vec![6, 5], vec![4, 3, 2]),
        (PlayDirection::Forward, 1.0, vec![], vec![4, 2, 3]),
        (PlayDirection::Reverse, 1.0, vec![], vec![4, 3, 2]),
    ] {
        let snapshot = snapshot(
            direction,
            SamplerPlayMode::Loop,
            crop,
            Some(looping),
            UnitValue::try_from(offset).unwrap(),
        );
        let indices = prefix
            .into_iter()
            .chain(cycle.into_iter().cycle())
            .take(514);
        assert_audio(
            &snapshot,
            &released(indices.into_iter().map(|index| PCM[index])),
        );
    }
}

#[test]
fn unsupported_authored_profiles_reopen_unchanged_and_refuse_by_their_actual_cause() {
    let crop = SampleRegion::new(SampleFrame::new(0), SampleFrame::new(8)).unwrap();
    let missing = snapshot(
        PlayDirection::Forward,
        SamplerPlayMode::Loop,
        crop,
        None,
        UnitValue::try_from(0.0).unwrap(),
    );
    let (ir, host) = sampler_core_bridge::lower(
        &missing,
        node(&missing),
        &missing.document().data().tunings[0],
        super::host(),
        PreparedBytes::measured(32),
    )
    .unwrap();
    let outcome = compile(&ir, &RenderConfig::new(host));
    assert!(
        matches!(outcome.plan(), Err(CoreCompileError::NodeNotPreparable { node, fault: CorePreparationFault::LoopWithoutRegion }) if *node == CoreNodeId::new(1))
    );
    assert_eq!(node(&missing).play_mode, SamplerPlayMode::Loop);

    // Valid crossfade (1 <= 3/2) on Forward Loop lowers cleanly and renders raised-cosine blend.
    let valid_looping = SampleLoop::new(
        SampleRegion::new(SampleFrame::new(2), SampleFrame::new(5)).unwrap(),
        SampleFrameLength::new(1),
    );
    let valid_crossfade = snapshot(
        PlayDirection::Forward,
        SamplerPlayMode::Loop,
        crop,
        Some(valid_looping),
        UnitValue::try_from(0.0).unwrap(),
    );
    let (lowered_crossfade, crossfade_host) = sampler_core_bridge::lower(
        &valid_crossfade,
        node(&valid_crossfade),
        &valid_crossfade.document().data().tunings[0],
        super::host(),
        PreparedBytes::measured(32),
    )
    .unwrap();
    assert!(
        compile(&lowered_crossfade, &RenderConfig::new(crossfade_host))
            .plan()
            .is_ok()
    );

    // Crossfade > loop_len / 2 (2 > 3/2) refuses explicitly without clamping.
    let oversized_looping = SampleLoop::new(
        SampleRegion::new(SampleFrame::new(2), SampleFrame::new(5)).unwrap(),
        SampleFrameLength::new(2),
    );
    let oversized_crossfade = snapshot(
        PlayDirection::Forward,
        SamplerPlayMode::Loop,
        crop,
        Some(oversized_looping),
        UnitValue::try_from(0.0).unwrap(),
    );
    assert!(matches!(
        sampler_core_bridge::lower(
            &oversized_crossfade,
            node(&oversized_crossfade),
            &oversized_crossfade.document().data().tunings[0],
            super::host(),
            PreparedBytes::measured(32)
        ),
        Err(sampler_core_bridge::BridgeError::Unsupported(
            "loop crossfade law"
        ))
    ));
    assert_eq!(
        oversized_crossfade.document().data().sampling.maps()[0].zones()[0]
            .settings()
            .loop_region()
            .unwrap()
            .crossfade(),
        SampleFrameLength::new(2)
    );
}

#[test]
fn ping_pong_plays_the_whole_loop_and_ignores_its_crossfade() {
    let crop = SampleRegion::new(SampleFrame::new(1), SampleFrame::new(7)).unwrap();
    let looping = SampleLoop::new(
        SampleRegion::new(SampleFrame::new(2), SampleFrame::new(6)).unwrap(),
        SampleFrameLength::new(2),
    );
    let snapshot = snapshot(
        PlayDirection::PingPong,
        SamplerPlayMode::Loop,
        crop,
        Some(looping),
        UnitValue::try_from(0.0).unwrap(),
    );
    let indices = std::iter::once(1).chain([2, 3, 4, 5, 4, 3].into_iter().cycle());
    assert_audio(
        &snapshot,
        &released(indices.take(514).map(|index| PCM[index])),
    );
}

#[test]
fn fractional_offsets_clamp_crop_interpolation_and_wrap_loop_neighbors() {
    let crop = SampleRegion::new(SampleFrame::new(2), SampleFrame::new(6)).unwrap();
    for (direction, offset, golden) in [
        (PlayDirection::Forward, 0.625, vec![0.125, 0.25]),
        (
            PlayDirection::Reverse,
            0.875,
            vec![0.25, 0.125, -0.375, -0.125],
        ),
    ] {
        // At position 5.5, the exclusive crop neighbor is sample 6 (-0.5).
        // Correct clamping repeats sample 5 (0.25) instead of blending it.
        let snapshot = snapshot(
            direction,
            SamplerPlayMode::OneShot,
            crop,
            None,
            UnitValue::try_from(offset).unwrap(),
        );
        assert_audio(&snapshot, &golden);
    }
    let crop = SampleRegion::new(SampleFrame::new(1), SampleFrame::new(7)).unwrap();
    let looping = SampleLoop::new(
        SampleRegion::new(SampleFrame::new(2), SampleFrame::new(5)).unwrap(),
        SampleFrameLength::new(0),
    );
    for (direction, cycle) in [
        (PlayDirection::Forward, [-0.125, -0.375, 0.25]),
        (PlayDirection::Reverse, [-0.125, 0.25, -0.375]),
    ] {
        // Offset 0.25 starts at 2.5. At 4.5, interpolate sample 4 (0)
        // with loop-start sample 2 (0.5), not out-of-loop sample 5 (0.25).
        let snapshot = snapshot(
            direction,
            SamplerPlayMode::Loop,
            crop,
            Some(looping),
            UnitValue::try_from(0.25).unwrap(),
        );
        assert_audio(&snapshot, &released(cycle.into_iter().cycle().take(514)));
    }
}
