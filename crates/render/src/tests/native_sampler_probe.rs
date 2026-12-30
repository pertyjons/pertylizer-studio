//! Resource-only host: native maps/assets, not a source-project playback wrapper.
use super::{native_sampler_protocol::*, owned_patch_cases, sampler_core_bridge};
mod pcm_reference;
use perty_core::sampler::{PlayDirection, SamplerPlayMode};
use perty_core::units::{Cents, Gain};
use perty_engine::{
    compile::{RenderConfig, compile},
    profile::HostProfile,
    quantities::{ChannelLayout, PreparedBytes, SampleRate},
    sample::PreparedSample,
    time::FrameCount,
};
use perty_project::{
    assets::{
        AssetEncoding, CanonicalAsset, CanonicalAssets, PcmPreparationGeometry,
        PcmPreparationProfile,
    },
    authoring::revision::ProjectSnapshot,
    format::{DecodedEnvelope, FormatReadLimits, SemanticProjectDigest, encode_envelope},
    graph::SamplerDefinition,
    sampling::{SampleMap, UnitValue},
    values::{AuthoredCents, LinearGain},
};
use std::collections::BTreeSet;

fn profile(host: ProbeHost) -> HostProfile {
    HostProfile::harness(
        SampleRate::new(host.rate().as_f32()).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Mono,
    )
    .unwrap()
}
fn assert_pcm_binding(
    snapshot: &ProjectSnapshot,
    map: &SampleMap,
    host: ProbeHost,
    actual: &PreparedSample,
) -> SourcePcmCheck {
    assert_eq!(
        map.zones().len(),
        1,
        "declared bundled maps each have one zone"
    );
    let zone = map.zones()[0];
    let source = snapshot
        .document()
        .data()
        .sampling
        .samples()
        .iter()
        .find(|sample| sample.id() == zone.sample())
        .unwrap();
    let original = snapshot
        .assets()
        .get(source.pcm(), AssetEncoding::PcmF32LeV1)
        .unwrap();
    let shape = original.pcm_shape().unwrap();
    assert_eq!(zone.settings().region().start().as_u64(), 0);
    assert_eq!(
        zone.settings().region().end().as_u64(),
        shape.frames().as_u64()
    );
    let geometry = PcmPreparationGeometry::for_source(
        shape,
        zone.settings().region(),
        PcmPreparationProfile::linear_clamped_v1(host.rate()).unwrap(),
    )
    .unwrap();
    assert_eq!(
        actual.frames().len(),
        geometry.frames().as_usize() * actual.channels().channels()
    );
    assert_eq!(
        actual.channels().channels(),
        usize::try_from(shape.channels().as_u32()).unwrap()
    );
    assert_eq!(
        u64::from(actual.frame_count().as_u32()),
        u64::try_from(geometry.frames().as_usize()).unwrap()
    );
    assert_eq!(actual.rate(), profile(host).capabilities().sample_rate());
    assert!(
        pcm_reference::matches_linear_source(
            original,
            PcmPreparationProfile::linear_clamped_v1(host.rate()).unwrap(),
            actual.frames(),
        ),
        "compiled map {:?} at {host:?} differs from canonical PCM {:?}",
        map.id(),
        source.pcm(),
    );
    if host.rate() == shape.rate().as_device_rate() {
        assert_eq!(
            CanonicalAsset::from_pcm(shape, actual.frames())
                .unwrap()
                .id(),
            source.pcm(),
            "the actual prepared PCM must belong to this zone's source"
        );
        SourcePcmCheck::Exact {
            asset: source.pcm(),
            rate: shape.rate(),
        }
    } else {
        SourcePcmCheck::Resampled {
            asset: source.pcm(),
            rate: shape.rate(),
        }
    }
}
fn compile_map(snapshot: &ProjectSnapshot, map: &SampleMap, host: ProbeHost) -> MapOutcome {
    let node = SamplerDefinition {
        map: map.id(),
        pitch_tracking: true,
        level: LinearGain::try_from(Gain::UNITY).unwrap(),
        play_mode: SamplerPlayMode::Sustain,
        direction: PlayDirection::Forward,
        velocity_sensitivity: UnitValue::MIN,
        fine_tune: AuthoredCents::try_from(Cents::ZERO).unwrap(),
        start_offset: UnitValue::MIN,
    };
    let bindings = sampler_bindings(snapshot.document());
    let bound = bindings
        .get(&map.id())
        .is_some_and(|nodes| !nodes.is_empty());
    let prepared = sampler_core_bridge::lower(
        snapshot,
        &node,
        &snapshot.document().data().tunings[0],
        profile(host),
        PreparedBytes::measured(16 * 1024 * 1024),
    );
    if map.zones().is_empty() {
        let Err(error) = prepared else {
            panic!("empty map must not compile");
        };
        assert!(matches!(
            error,
            sampler_core_bridge::BridgeError::Unsupported("empty map or selection policy")
        ));
        return if bound {
            MapOutcome::ExcludedBoundEmptyMap {}
        } else {
            MapOutcome::ExcludedUnboundEmptyMap {}
        };
    }
    let (ir, prepared_host) =
        prepared.unwrap_or_else(|error| panic!("map {:?} at {host:?}: {error}", map.id()));
    let plan = compile(&ir, &RenderConfig::new(prepared_host))
        .into_plan()
        .unwrap();
    assert_eq!(plan.prepared_sampler_maps().len(), 1);
    assert_eq!(
        plan.prepared_sampler_maps()[0].zones().len(),
        map.zones().len()
    );
    assert_eq!(plan.prepared_samples().len(), 1);
    let source_pcm = assert_pcm_binding(snapshot, map, host, &plan.prepared_samples()[0]);
    MapOutcome::Compiled {
        prepared_zones: plan.prepared_sampler_maps()[0].zones().len(),
        prepared_samples: plan.prepared_samples().len(),
        source_pcm,
    }
}
fn run_case(case: ProbeCase) -> ProbeResult {
    let mut assets = CanonicalAssets::default();
    for blob in case.assets {
        let asset = CanonicalAsset::from_claimed_bytes(
            blob.id,
            blob.encoding,
            blob.bytes.into_boxed_slice(),
        )
        .unwrap();
        assert_eq!(assets.insert(asset).unwrap(), blob.id);
    }
    let document = DecodedEnvelope::decode(&case.native_json, FormatReadLimits::DEFAULT)
        .unwrap()
        .validate(&assets)
        .unwrap();
    assert_eq!(
        encode_envelope(
            &document,
            &assets,
            perty_project::format::PublicationId::from([7; 32]),
            FormatReadLimits::DEFAULT
        )
        .unwrap(),
        case.native_json
    );
    let digest = SemanticProjectDigest::of(&document).unwrap();
    let original_bytes: Vec<_> = assets
        .iter()
        .map(|asset| (asset.id(), asset.encoding(), asset.bytes().to_vec()))
        .collect();
    let snapshot = owned_patch_cases::capture(document.candidate(), assets);
    assert_eq!(
        SemanticProjectDigest::of(snapshot.document()).unwrap(),
        digest
    );
    let bindings = sampler_bindings(snapshot.document());
    let maps = snapshot
        .document()
        .data()
        .sampling
        .maps()
        .iter()
        .map(|map| MapResult {
            map: map.id(),
            zones: map.zones().iter().map(|zone| zone.id()).collect(),
            sampler_nodes: bindings.get(&map.id()).cloned().unwrap_or_default(),
            hosts: [ProbeHost::Mono44100, ProbeHost::Mono48000]
                .into_iter()
                .map(|host| HostResult {
                    host,
                    outcome: compile_map(&snapshot, map, host),
                })
                .collect(),
        })
        .collect();
    assert_eq!(
        SemanticProjectDigest::of(snapshot.document()).unwrap(),
        digest
    );
    assert_eq!(
        encode_envelope(
            snapshot.document(),
            snapshot.assets(),
            perty_project::format::PublicationId::from([7; 32]),
            FormatReadLimits::DEFAULT
        )
        .unwrap(),
        case.native_json
    );
    for (id, encoding, bytes) in original_bytes {
        assert_eq!(snapshot.assets().get(id, encoding).unwrap().bytes(), bytes);
    }
    ProbeResult {
        name: case.name,
        digest: digest.bytes(),
        maps,
    }
}
#[test]
#[ignore = "invoked with actual bundled native map/asset images by native_project_parameters"]
fn qualify_actual_bundled_native_sample_maps() {
    let input_path = std::env::var_os("PERTYLIZER_NATIVE_SAMPLER_MAP_PROBE_INPUT")
        .expect("explicit native sample-map probe input");
    let output_path = std::env::var_os("PERTYLIZER_NATIVE_SAMPLER_MAP_PROBE_OUTPUT")
        .expect("explicit native sample-map probe output");
    assert!(std::fs::metadata(&input_path).unwrap().len() <= 64 * 1024 * 1024);
    let input: ProbeInput = serde_json::from_slice(&std::fs::read(input_path).unwrap()).unwrap();
    assert_eq!(input.format, ProbeFormat::NativeSamplerMapsV2);
    assert_eq!(input.cases.len(), 28);
    let mut names = BTreeSet::new();
    let mut cases = Vec::new();
    for case in input.cases {
        assert!(names.insert(case.name.clone()));
        cases.push(run_case(case));
    }
    let output = ProbeOutput {
        format: ProbeFormat::NativeSamplerMapsV2,
        cases,
    };
    std::fs::write(output_path, serde_json::to_vec_pretty(&output).unwrap()).unwrap();
}
