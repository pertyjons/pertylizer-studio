mod automation;
mod buses;
mod clocks;
mod curves;
mod live;
mod live_release;
mod mod_grid_identity;
mod mod_grids;
mod review;
mod sampler;
mod shared_tracks;

use perty_core::{
    midi::MidiNote,
    units::{Cents, DeviceSampleRate, Gain},
};
use perty_core::{
    modulation::{LfoWaveform, TuringScale},
    sampler::{PlayDirection, SamplerPlayMode},
};
use perty_project::{
    archive::{self, ArchiveLimits, DecodedArchive},
    assets::{
        CanonicalAsset, CanonicalAssets, PcmShape, SourceChannelCount, SourceFrameCount,
        SourceSampleRate,
    },
    authoring::{
        AllocationAuthority,
        revision::{OpenInstanceCount, OpenInstanceRegistry, ProjectSnapshot},
    },
    automation::{
        AbsoluteTarget, AutomationCurve, AutomationPoint, CurveStrength, ProjectAutomationLane,
        SongTick, TargetOwner, TrackAutomationLane, TrackLaneTarget,
    },
    document::{
        AllocationMode, AudioTap, AudioTapOwner, AutomationTrack, ReturnBus, ReturnSend,
        StealingStrategy, TapPosition, Track, TrackMetadata, TrackPerformanceMix,
    },
    graph::{
        GraphDefinition, GraphEdge, GraphEndpoint, GraphNode, NodeDefinition, SamplerDefinition,
    },
    mod_grid::{
        ModCombine, ModGridAudioTap, ModGridCandidate, ModGridConfig, ModGridDefinition,
        ModGridEdge, ModGridNode, ModGridScope, ModGridTarget, ModGridVersion, ModMidiCcVersion,
        ModMidiChannelSelection, ModTransportSource, TargetRelativeDepth,
    },
    native::{
        AuthoredBeatDivision, AuthoredDecibels, AuthoredMilliseconds, CompressionRatio,
        CompressorDefinition, EuclideanDefinition, EuclideanPulses, EuclideanRotation,
        EuclideanSteps, GateSeed, LfoDefinition, PhaseCycle, RandomGatesDefinition,
        StereoOutputDefinition, TuringLength, TuringMachineDefinition,
    },
    notes::ClipTick,
    parameter_reference::ParameterSelector,
    patterns::ClipLength,
    sampling::{
        KeyRange, SampleAsset, SampleDefaults, SampleFrame, SampleFrameLength, SampleLoop,
        SampleMap, SampleOrigin, SampleRegion, SampleSource, SampleVelocity, SampleZone,
        SampleZoneSettings, SamplingData, UnitValue, VelocityRange, ZoneFineTune, ZoneGain,
        ZoneSelection,
    },
    timeline::{
        AutomationClip, AutomationPlacement, ClipLane, ClipPoint, LoopMode, MixParameter,
        NodeBinding, NodeBindingSlot, Placement, RelativeTarget,
    },
    transport::{TempoBpm, TempoChange, TempoShape},
    values::{
        AuthoredCents, Frequency, LinearGain, ModulationRate, Pan, ParameterKey, PortKey,
        ProjectColor, VoiceLimit,
    },
};
use perty_render::owned_patch::jobs::{ArrangementPreview, ObservationTarget};
use std::io::Cursor;

fn decode_subtractive() -> (perty_project::document::ProjectCandidate, CanonicalAssets) {
    let source = include_bytes!("../../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("expected native project")
    };
    (document.into_candidate(), assets)
}

fn build_sampler_snapshot(
    source_rate: u32,
    frames: usize,
    crossfade: u64,
    direction: PlayDirection,
    stereo_out: bool,
) -> ProjectSnapshot {
    let (mut candidate, mut assets) = decode_subtractive();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();

    let mut pcm = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f32 / (frames.saturating_sub(1).max(1)) as f32;
        pcm.push(-0.8 + 1.6 * t);
        pcm.push(0.8 - 1.6 * t);
    }
    let shape = PcmShape::new(
        SourceSampleRate::try_from(DeviceSampleRate::new(source_rate).unwrap()).unwrap(),
        SourceChannelCount::try_from(2).unwrap(),
        SourceFrameCount::try_from(frames as u64).unwrap(),
    );
    let pcm_asset = assets
        .insert(CanonicalAsset::from_pcm(shape, &pcm).unwrap())
        .unwrap();

    let sample_id = batch.allocate().unwrap();
    let map_id = batch.allocate().unwrap();
    let zone_id = batch.allocate().unwrap();
    let full = SampleRegion::new(SampleFrame::new(0), SampleFrame::new(frames as u64)).unwrap();
    let looping = SampleLoop::new(full, SampleFrameLength::new(crossfade));
    let sample = SampleAsset::new(
        sample_id,
        "Ramp".into(),
        "Ramp sample".into(),
        pcm_asset,
        SampleDefaults::new(Some(MidiNote::new(60).unwrap()), Some(full), Some(looping)).unwrap(),
        SampleSource::new(SampleOrigin::Generated {}, None),
    );
    let settings = SampleZoneSettings::new(
        KeyRange::new(MidiNote::MIN, MidiNote::MAX).unwrap(),
        VelocityRange::new(
            SampleVelocity::new(UnitValue::try_from(0.0).unwrap()),
            SampleVelocity::new(UnitValue::try_from(1.0).unwrap()),
        )
        .unwrap(),
        MidiNote::new(60).unwrap(),
        ZoneFineTune::try_from(Cents::ZERO).unwrap(),
        full,
        Some(looping),
        ZoneGain::try_from(Gain::UNITY).unwrap(),
    )
    .unwrap();
    let zone = SampleZone::new(zone_id, sample_id, settings);
    let map = SampleMap::new(
        map_id,
        "RampMap".into(),
        ZoneSelection::FirstMatch,
        vec![zone],
    )
    .unwrap();
    candidate.sampling = SamplingData::new(vec![sample], vec![map]).unwrap();

    // Replace the patch graph with Sampler -> StereoOutput.
    let patch = &mut candidate.instruments[0].patch;
    let sampler_id = batch.allocate().unwrap();
    let output_id = batch.allocate().unwrap();
    let port = |name: &str| PortKey::try_from(name.to_owned()).unwrap();
    patch.graph.nodes = vec![
        perty_project::graph::GraphNode {
            id: sampler_id,
            description: "Test sampler".into(),
            definition: NodeDefinition::Sampler(SamplerDefinition {
                map: map_id,
                play_mode: SamplerPlayMode::Loop,
                direction,
                pitch_tracking: false,
                fine_tune: AuthoredCents::try_from(Cents::ZERO).unwrap(),
                start_offset: UnitValue::try_from(0.0).unwrap(),
                level: LinearGain::try_from(Gain::UNITY).unwrap(),
                velocity_sensitivity: UnitValue::try_from(0.0).unwrap(),
            }),
        },
        perty_project::graph::GraphNode {
            id: output_id,
            description: "Stereo out".into(),
            definition: NodeDefinition::StereoOutput(StereoOutputDefinition {
                level: LinearGain::try_from(Gain::UNITY).unwrap(),
                pan: Pan::try_from(0.0_f32).unwrap(),
                mute: false,
                limiter_enabled: false,
                dither: false,
            }),
        },
    ];
    let (l_out, r_out) = if stereo_out {
        ("out_l", "out_r")
    } else {
        ("out", "out")
    };
    patch.graph.edges = vec![
        GraphEdge {
            id: batch.allocate().unwrap(),
            from: GraphEndpoint {
                node: sampler_id,
                port: port(l_out),
            },
            to: GraphEndpoint {
                node: output_id,
                port: port("in_l"),
            },
        },
        GraphEdge {
            id: batch.allocate().unwrap(),
            from: GraphEndpoint {
                node: sampler_id,
                port: port(r_out),
            },
            to: GraphEndpoint {
                node: output_id,
                port: port("in_r"),
            },
        },
    ];
    patch.graph.output = Some(GraphEndpoint {
        node: output_id,
        port: port("out"),
    });
    patch.graph.nodes.sort_by_key(|n| n.id);
    candidate.instruments[0].channel.inserts.nodes.clear();
    candidate.instruments[0].channel.inserts.edges.clear();
    candidate.instruments[0].channel.insert_order.clear();
    candidate.master.effects.nodes.clear();
    candidate.master.effects.edges.clear();
    candidate.master.effect_order.clear();
    candidate.editor.layouts.clear();
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();

    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    registry.open(candidate, assets).unwrap().snapshot()
}

/// Plays the arrangement and checks what it says that it plays without.
fn plays_without(snapshot: &perty_project::authoring::revision::ProjectSnapshot, reason: &str) {
    let rate = perty_core::units::DeviceSampleRate::DVD_QUALITY;
    let playback =
        perty_render::owned_patch::jobs::arrangement_playback::ArrangementPlayback::prepare(
            snapshot, rate,
        )
        .unwrap();
    let warning = playback.parameter_warning().unwrap_or_default().to_owned();
    assert!(warning.contains(reason), "{warning:?}");
}

fn rms(frames: &[[f32; 2]]) -> f32 {
    if frames.is_empty() {
        return 0.0;
    }
    let sum: f64 = frames
        .iter()
        .map(|f| f64::from(f[0]) * f64::from(f[0]) + f64::from(f[1]) * f64::from(f[1]))
        .sum();
    (sum / (frames.len() as f64 * 2.0)).sqrt() as f32
}

fn test_limits(
    host: perty_engine::profile::HostProfile,
) -> perty_render::owned_patch::NativeLimits {
    use perty_engine::{
        quantities::{EdgeCount, NodeCount, PreparedBytes},
        schedule::exact::notes::{ExactNoteBuildLimits, ExactNoteEventCount},
        tempo::projection::{ProjectionInputCount, ProjectionLimits, ProjectionWork},
    };
    use perty_project::{
        note_clock::NoteClockSegmentCount,
        note_grid::NoteGridAnalysisLimits,
        note_sources::NoteSourceCount,
        note_transforms::{NoteMaterialCount, NoteTransformLimits, NoteTransformWork},
    };
    use perty_render::{owned_patch, sampler_core_bridge};
    owned_patch::NativeLimits {
        passes: owned_patch::SourcePassCount::new(4096),
        graph_nodes: NodeCount::measured(4096),
        graph_edges: EdgeCount::measured(8192),
        source: NoteTransformLimits {
            graph: NoteGridAnalysisLimits {
                nodes: 4096.try_into().unwrap(),
                edges: 8192.try_into().unwrap(),
            },
            sources: NoteSourceCount::new(65_536),
            material: NoteMaterialCount::new(65_536),
            work: NoteTransformWork::new(16_000_000),
        },
        clock: NoteClockSegmentCount::new(4096),
        projection: ProjectionLimits {
            inputs: ProjectionInputCount::new(65_536),
            work: ProjectionWork::new(16_000_000),
        },
        notes: ExactNoteBuildLimits {
            events: ExactNoteEventCount::new(131_072),
            work: ProjectionWork::new(16_000_000),
        },
        pcm: PreparedBytes::measured(128 << 20),
        pcm_profile: sampler_core_bridge::preparation_profile(host).unwrap(),
    }
}
