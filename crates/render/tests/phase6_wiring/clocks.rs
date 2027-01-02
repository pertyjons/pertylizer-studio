//! LFO and rhythm clocks under tempo changes.
use super::*;

#[test]
fn slice5_tempo_changing_lfo_and_rhythm_clocks() {
    let (base_cand, assets) = decode_subtractive();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(16));

    // 1. Tempo-synced LFO wired to Filter cutoff_cv under Step and LinearPeriod tempo changes.
    let mut lfo_cand = base_cand.clone();
    lfo_cand.transport.default_tempo = TempoBpm::try_from(120.0).unwrap();
    let auth = AllocationAuthority::open(lfo_cand.allocation.clone());
    let mut batch = auth.begin();
    let lfo_id = batch.allocate().unwrap();
    let filter_id = lfo_cand.instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Filter(_)))
        .unwrap()
        .id;
    let port = |name: &str| PortKey::try_from(name.to_owned()).unwrap();
    lfo_cand.instruments[0].patch.graph.nodes.push(GraphNode {
        id: lfo_id,
        description: "Synced LFO".into(),
        definition: NodeDefinition::Lfo(LfoDefinition {
            waveform: LfoWaveform::Sine,
            rate: ModulationRate::try_from(perty_core::units::Hertz::new(1.0).unwrap()).unwrap(),
            depth: UnitValue::try_from(1.0).unwrap(),
            phase: PhaseCycle::try_from(0.0_f32).unwrap(),
            tempo_sync: true,
            sync_division: AuthoredBeatDivision::try_from(1.0_f32).unwrap(),
            retrigger: false,
            seed: GateSeed::new(42),
        }),
    });
    lfo_cand.instruments[0].patch.graph.edges.push(GraphEdge {
        id: batch.allocate().unwrap(),
        from: GraphEndpoint {
            node: lfo_id,
            port: port("out"),
        },
        to: GraphEndpoint {
            node: filter_id,
            port: port("cutoff_cv"),
        },
    });
    lfo_cand.allocation = batch.candidate_snapshot(&auth).unwrap();

    let lfo_const_snap = registry
        .open(lfo_cand.clone(), assets.clone())
        .unwrap()
        .snapshot();
    let lfo_const =
        ArrangementPreview::prepare(&lfo_const_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();

    let mut lfo_step_cand = lfo_cand.clone();
    lfo_step_cand.transport.tempo_changes.push(TempoChange {
        at: SongTick::new(480),
        bpm: TempoBpm::try_from(240.0).unwrap(),
        shape: TempoShape::Step,
    });
    let lfo_step_snap = registry
        .open(lfo_step_cand, assets.clone())
        .unwrap()
        .snapshot();
    let lfo_step =
        ArrangementPreview::prepare(&lfo_step_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    let min_len = lfo_const.stereo().len().min(lfo_step.stereo().len());
    let lfo_diff = lfo_const.stereo()[..min_len]
        .iter()
        .zip(lfo_step.stereo()[..min_len].iter())
        .map(|(a, b)| (a[0] - b[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        lfo_diff > 1e-2,
        "tempo-synced LFO must diverge after tempo change, diff={lfo_diff}"
    );

    let mut lfo_ramp_cand = lfo_cand;
    lfo_ramp_cand.transport.tempo_changes = vec![
        TempoChange {
            at: SongTick::new(0),
            bpm: TempoBpm::try_from(60.0).unwrap(),
            shape: TempoShape::LinearPeriod,
        },
        TempoChange {
            at: SongTick::new(1920),
            bpm: TempoBpm::try_from(180.0).unwrap(),
            shape: TempoShape::Step,
        },
    ];
    let lfo_ramp_snap = registry
        .open(lfo_ramp_cand, assets.clone())
        .unwrap()
        .snapshot();
    let lfo_ramp =
        ArrangementPreview::prepare(&lfo_ramp_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    assert!(rms(lfo_ramp.stereo()) > 1e-3);

    // 2. Euclidean, RandomGates, and TuringMachine compile and track tempo changes on internal clock.
    for (label, make_def, out_port) in [
        (
            "euclidean",
            NodeDefinition::Euclidean(EuclideanDefinition {
                steps: EuclideanSteps::try_from(8_u8).unwrap(),
                pulses: EuclideanPulses::try_from(5_u8).unwrap(),
                rotation: EuclideanRotation::try_from(0_u8).unwrap(),
                swing: UnitValue::try_from(0.0).unwrap(),
            }),
            "gate",
        ),
        (
            "random_gates",
            NodeDefinition::RandomGates(RandomGatesDefinition {
                density: UnitValue::try_from(0.9).unwrap(),
                seed: GateSeed::new(7),
                burst: UnitValue::try_from(0.0).unwrap(),
                gate_len: UnitValue::try_from(0.5).unwrap(),
            }),
            "gate",
        ),
        (
            "turing_machine",
            NodeDefinition::TuringMachine(TuringMachineDefinition {
                length: TuringLength::try_from(8_u8).unwrap(),
                mutation: UnitValue::try_from(0.25).unwrap(),
                range: UnitValue::try_from(0.5).unwrap(),
                scale: TuringScale::Chromatic,
            }),
            "pitch",
        ),
    ] {
        let mut cand = base_cand.clone();
        cand.transport.default_tempo = TempoBpm::try_from(60.0).unwrap();
        let auth = AllocationAuthority::open(cand.allocation.clone());
        let mut batch = auth.begin();
        let clk_id = batch.allocate().unwrap();
        let filt_id = cand.instruments[0]
            .patch
            .graph
            .nodes
            .iter()
            .find(|n| matches!(n.definition, NodeDefinition::Filter(_)))
            .unwrap()
            .id;
        cand.instruments[0].patch.graph.nodes.push(GraphNode {
            id: clk_id,
            description: label.into(),
            definition: make_def,
        });
        cand.instruments[0].patch.graph.edges.push(GraphEdge {
            id: batch.allocate().unwrap(),
            from: GraphEndpoint {
                node: clk_id,
                port: port(out_port),
            },
            to: GraphEndpoint {
                node: filt_id,
                port: port("cutoff_cv"),
            },
        });
        cand.allocation = batch.candidate_snapshot(&auth).unwrap();

        let const_snap = registry
            .open(cand.clone(), assets.clone())
            .unwrap()
            .snapshot();
        let const_audio =
            ArrangementPreview::prepare(&const_snap, DeviceSampleRate::DVD_QUALITY, || false)
                .unwrap()
                .unwrap();

        cand.transport.tempo_changes.push(TempoChange {
            at: SongTick::new(240),
            bpm: TempoBpm::try_from(180.0).unwrap(),
            shape: TempoShape::Step,
        });
        let changed_snap = registry.open(cand, assets.clone()).unwrap().snapshot();
        let changed_audio =
            ArrangementPreview::prepare(&changed_snap, DeviceSampleRate::DVD_QUALITY, || false)
                .unwrap()
                .unwrap();
        let n = const_audio.stereo().len().min(changed_audio.stereo().len());
        let diff = const_audio.stereo()[..n]
            .iter()
            .zip(changed_audio.stereo()[..n].iter())
            .map(|(a, b)| (a[0] - b[0]).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            diff > 1e-3,
            "{label} must audibly track tempo change, diff={diff}"
        );
    }
}
