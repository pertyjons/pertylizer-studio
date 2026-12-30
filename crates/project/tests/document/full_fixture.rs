//! One project with every section filled in.
use super::*;
use perty_project::{
    assets::AssetEncoding,
    scripts::{ScriptDefinition, ScriptDomain, ScriptParameterHistory},
};

pub(super) fn all_fixture() -> (ProjectCandidate, CanonicalAssets) {
    let (candidate, assets, _, _) = samples(b"exact original source");
    let (candidate, assets) = add_buses(candidate, assets);
    let (candidate, assets) = add_timeline_fixture(candidate, assets);
    add_note_grid_fixture(candidate, assets)
}

pub(super) fn all_roots(data: &ProjectCandidate) -> Vec<EntityIdentity> {
    data.tunings
        .iter()
        .map(|t| EntityIdentity::of(t.id()))
        .chain(
            data.sampling
                .samples()
                .iter()
                .map(|s| EntityIdentity::of(s.id())),
        )
        .chain(
            data.sampling
                .maps()
                .iter()
                .map(|m| EntityIdentity::of(m.id())),
        )
        .chain(data.patterns.iter().map(|p| EntityIdentity::of(p.id)))
        .chain(data.note_graphs.iter().map(|g| EntityIdentity::of(g.id)))
        .chain(
            data.mod_grids
                .iter()
                .map(|g| EntityIdentity::of(g.data().id)),
        )
        .chain(
            data.automation_clips
                .iter()
                .map(|c| EntityIdentity::of(c.id)),
        )
        .chain(data.placements.iter().map(|p| EntityIdentity::of(p.id())))
        .chain(
            data.transport
                .sections
                .iter()
                .map(|s| EntityIdentity::of(s.id)),
        )
        .chain(data.instruments.iter().map(|i| EntityIdentity::of(i.id)))
        .chain(data.tracks.iter().map(|t| EntityIdentity::of(t.id())))
        .chain([EntityIdentity::of(data.master.id)])
        .chain(data.returns.iter().map(|b| EntityIdentity::of(b.id)))
        .chain(data.automation.iter().map(|l| EntityIdentity::of(l.id)))
        .chain(data.editor.layouts.iter().map(|l| EntityIdentity::of(l.id)))
        .collect()
}

fn pcm(values: &[f32]) -> CanonicalAsset {
    CanonicalAsset::from_pcm(
        PcmShape::new(
            SourceSampleRate::try_from(DeviceSampleRate::CD_QUALITY).unwrap(),
            SourceChannelCount::try_from(1).unwrap(),
            SourceFrameCount::try_from(u64::try_from(values.len()).unwrap()).unwrap(),
        ),
        values,
    )
    .unwrap()
}

fn samples(original: &[u8]) -> (ProjectCandidate, CanonicalAssets, [SampleId; 2], SampleId) {
    let (mut candidate, _) = fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let sample = candidate.sampling.samples()[0].id();
    let map = candidate.sampling.maps()[0].id();
    let old_zone = candidate.sampling.maps()[0].zones()[0].id();
    let second = mint(&mut batch);
    let excluded = mint(&mut batch);
    let new_zone = mint(&mut batch);
    let mut assets = CanonicalAssets::default();
    let audio = assets
        .insert(pcm(&[0.25, -0.25, 0.0, -0.0, 0.5, -0.5, 0.75, -0.75]))
        .unwrap();
    let original = assets
        .insert(
            CanonicalAsset::from_bytes(
                AssetEncoding::SourceBytesV1,
                original.to_vec().into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    let excluded_audio = assets.insert(pcm(&[0.75; 8])).unwrap();
    let region = SampleRegion::new(SampleFrame::new(0), SampleFrame::new(8)).unwrap();
    let loop_region = SampleLoop::new(
        SampleRegion::new(SampleFrame::new(1), SampleFrame::new(6)).unwrap(),
        SampleFrameLength::new(2),
    );
    let first = SampleAsset::new(
        sample,
        "Imported audio".into(),
        "Metadata and exact original bytes".into(),
        audio,
        SampleDefaults::new(Some(MidiNote::C4), Some(region), Some(loop_region)).unwrap(),
        SampleSource::new(
            SampleOrigin::Imported {
                path_hint: Some("../inert/not-opened.wav".into()),
            },
            Some(original),
        ),
    );
    let second_sample = SampleAsset::new(
        second,
        "Same PCM, another entity".into(),
        "Independent defaults".into(),
        audio,
        SampleDefaults::new(None, None, None).unwrap(),
        SampleSource::new(SampleOrigin::Generated {}, None),
    );
    let excluded_sample = SampleAsset::new(
        excluded,
        "Not selected".into(),
        "Must not transfer".into(),
        excluded_audio,
        SampleDefaults::new(None, None, None).unwrap(),
        SampleSource::new(SampleOrigin::Recorded {}, None),
    );
    let settings = SampleZoneSettings::new(
        KeyRange::FULL,
        VelocityRange::FULL,
        MidiNote::A4,
        ZoneFineTune::try_from(Cents::new(-12.5).unwrap()).unwrap(),
        region,
        Some(loop_region),
        ZoneGain::try_from(Gain::new(0.75).unwrap()).unwrap(),
    )
    .unwrap();
    let second_settings = SampleZoneSettings::new(
        KeyRange::FULL,
        VelocityRange::FULL,
        MidiNote::C4,
        ZoneFineTune::try_from(Cents::new(7.5).unwrap()).unwrap(),
        SampleRegion::new(SampleFrame::new(1), SampleFrame::new(7)).unwrap(),
        None,
        ZoneGain::try_from(Gain::new(0.5).unwrap()).unwrap(),
    )
    .unwrap();
    let map = SampleMap::new(
        map,
        "Ordered overlapping zones".into(),
        ZoneSelection::FirstMatch,
        vec![
            SampleZone::new(new_zone, second, second_settings),
            SampleZone::new(old_zone, sample, settings),
        ],
    )
    .unwrap();
    candidate.sampling =
        SamplingData::new(vec![first, second_sample, excluded_sample], vec![map]).unwrap();
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets, [sample, second], excluded)
}

fn add_buses(
    mut candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> (ProjectCandidate, CanonicalAssets) {
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    for _ in 0..2 {
        let effects = graph(&mut batch);
        let effect_order = effects.nodes.iter().map(|n| n.id).collect();
        candidate.returns.push(ReturnBus {
            id: mint(&mut batch),
            metadata: metadata(),
            mix: TrackPerformanceMix {
                volume: unit(0.6),
                pan: Pan::try_from(-0.25).unwrap(),
                mute: true,
            },
            effects,
            effect_order,
            sends: vec![],
        });
    }
    candidate.returns[0].sends = vec![
        ReturnSend {
            target: candidate.returns[1].id,
            level: unit(0.3),
            enabled: false,
        },
        ReturnSend {
            target: candidate.returns[2].id,
            level: unit(0.8),
            enabled: true,
        },
    ];
    let script = GraphNode {
        id: mint(&mut batch),
        description: "Editable uncompiled bus Script".into(),
        definition: NodeDefinition::Script(ScriptDefinition::new(
            ScriptDomain::AudioStereo,
            "invalid saved Script, reserved names stay"
                .to_owned()
                .into(),
            mint(&mut batch),
            perty_project::script_parameters::ScriptParameterState::new(
                ScriptParameterHistory::empty()
                    .reserve([key("removed"), key("retained")])
                    .unwrap(),
                vec![
                    script_parameter_values_conformance::row(0, -0.0),
                    script_parameter_values_conformance::row(1, -42.5),
                ],
            )
            .unwrap(),
            perty_project::script_bindings::ScriptBindingTable::empty(),
        )),
    };
    let bus = &mut candidate.returns[0];
    let first = bus.effects.nodes[0].id;
    bus.effect_order = vec![script.id, first];
    bus.effects.edges.push(GraphEdge {
        id: mint(&mut batch),
        from: GraphEndpoint {
            node: first,
            port: port("out"),
        },
        to: GraphEndpoint {
            node: script.id,
            port: port("in1"),
        },
    });
    bus.effects.output = Some(GraphEndpoint {
        node: script.id,
        port: port("out"),
    });
    bus.effects.nodes.push(script);
    let node = amplifier(&mut batch);
    candidate.master.effect_order.insert(0, node.id);
    candidate.master.effects.nodes.push(node);
    for graph in [&candidate.returns[0].effects, &candidate.master.effects] {
        candidate.editor.layouts.push(GraphLayout {
            version: perty_project::editor::EditorLayoutVersion,
            id: mint(&mut batch),
            scope: perty_project::editor::EditorLayoutScope::Graph { graph: graph.id },
            nodes: graph
                .nodes
                .iter()
                .map(|n| NodeLayout {
                    node: n.id,
                    position: position(9.0),
                })
                .collect(),
            groups: vec![],
            viewport: Some(Viewport {
                origin: position(18.0),
                zoom: ViewZoom::try_from(1.5).unwrap(),
            }),
        });
    }
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets)
}
