//! P05-R002: actual Core observation over a captured canonical monitor graph.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;
#[path = "support/native_configurations.rs"]
mod native_configurations;
use perty_core::Gain;
use perty_engine::{
    compile::{RenderConfig, compile},
    ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId as CoreNode, PortId, SignalDomain},
    observe::ObservationSubscriptions,
    plan::CompiledPlan,
    profile::{HostProfile, ObservationLimits, RenderLimits},
    publish::PublicationArbiter,
    quantities::{Amplitude, ChannelLayout, Hertz, SampleRate},
    render::{AudioBlockMut, PreparedRenderer},
    schedule::{AdmittedCompiledStream, CompiledEventScheduler},
    stream::StreamControl,
    time::{FrameCount, PlanPosition, QUANTUM_FRAMES, SampleTime, StreamAnchor},
};
use perty_project::choices::{AntiAliasMode, FmMode, Waveform};
use perty_project::{
    assets::CanonicalAssets,
    authoring::{
        AllocationAuthority,
        revision::{
            DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry, ProjectSnapshot,
        },
    },
    document::ProjectCandidate,
    format::SemanticProjectDigest,
    graph::{
        GraphDefinition, GraphEdge, GraphEndpoint, GraphNode, NodeDefinition, OscillatorDefinition,
    },
    identity::{EditorLayoutId, NodeId},
    native::{
        LevelMeterDefinition, OscilloscopeDefinition, SignalMonitorDefinition,
        SpectrumAnalyzerDefinition,
    },
    values::{LinearGain, PortKey},
};
use serde_json::json;
const SOURCE: CoreNode = CoreNode::new(1);
const MONITOR: CoreNode = CoreNode::new(2);
const OUTPUT: CoreNode = CoreNode::new(3);
const Q: usize = QUANTUM_FRAMES as usize;
const QUANTA: usize = 26;
fn endpoint(node: NodeId, port: &str) -> GraphEndpoint {
    GraphEndpoint {
        node,
        port: PortKey::try_from(port.to_owned()).unwrap(),
    }
}
fn fixture() -> (ProjectCandidate, CanonicalAssets, NodeId, NodeId) {
    let (mut data, assets) = canonical_fixture::fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let source = batch.allocate().unwrap();
    let monitor = batch.allocate().unwrap();
    let graph = data.master.effects.id;
    data.master.effects = GraphDefinition {
        id: graph,
        nodes: vec![
            GraphNode { id: source, description: "Audible source".into(), definition: serde_json::from_value(json!({"oscillator":{"waveform":Waveform::Sine,"frequency":220.0,"detune":0.0,"octave":0.0,"pulse_width":0.5,"level":0.5,"phase":0.0,"fm_mode":FmMode::default(),"fm_amount":0.0,"unison_voices":1,"unison_detune":0.0,"unison_spread":0.0,"unison_phase_random":0.0,"cross_mod_amount":0.0,"anti_alias":AntiAliasMode::default(),"glide_time":0.0}})).unwrap() },
            GraphNode { id: monitor, description: "Authored monitor".into(), definition: serde_json::from_value(json!({"signal_monitor":{"time_scale":0.25,"gain":0.5,"trigger_level":0.625,"initially_frozen":false}})).unwrap() },
        ],
        edges: vec![GraphEdge { id: batch.allocate().unwrap(), from: endpoint(source, "out"), to: endpoint(monitor, "in") }],
        output: Some(endpoint(monitor, "out")),
    };
    data.master.effect_order = vec![source, monitor];
    data.editor.layouts.push(serde_json::from_value(json!({"id":batch.allocate::<EditorLayoutId>().unwrap(),"version":2,"scope":{"kind":"graph","graph":graph},"nodes":[{"node":source,"position":{"x":0.0,"y":0.0}},{"node":monitor,"position":{"x":100.0,"y":0.0}}],"groups":[],"viewport":null})).unwrap());
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    (data, assets, source, monitor)
}
fn profile(rate: SampleRate) -> HostProfile {
    let base = HostProfile::harness(
        rate,
        FrameCount::new(u64::from(QUANTUM_FRAMES)),
        ChannelLayout::Mono,
    )
    .unwrap();
    let limits = base.limits();
    let observation = ObservationLimits::new(
        limits.observation().max_observation_taps(),
        FrameCount::new(4 * u64::from(QUANTUM_FRAMES)),
        limits.observation().analyzer_fft_size(),
    )
    .unwrap();
    let limits = RenderLimits::new(
        limits.stream(),
        limits.graph(),
        limits.voices(),
        limits.events(),
        observation,
        limits.mixing(),
        limits.memory(),
        limits.script(),
        limits.recording(),
        limits.cost(),
    )
    .unwrap();
    HostProfile::new(base.capabilities(), limits).unwrap()
}
/// A deliberately fixed two-node fixture projection, never a general lowerer.
fn plan(
    snapshot: &ProjectSnapshot,
    source: NodeId,
    monitor: NodeId,
    host: HostProfile,
) -> CompiledPlan {
    let graph = &snapshot.document().data().master.effects;
    assert_eq!(graph.nodes.len(), 2);
    let NodeDefinition::Oscillator(OscillatorDefinition {
        waveform,
        frequency,
        detune,
        octave,
        pulse_width,
        level,
        phase,
        fm_mode,
        fm_amount,
        unison_voices,
        unison_detune,
        unison_spread,
        unison_phase_random,
        cross_mod_amount,
        anti_alias,
        glide_time,
    }) = &graph
        .nodes
        .iter()
        .find(|node| node.id == source)
        .unwrap()
        .definition
    else {
        panic!("source")
    };
    assert_eq!(*waveform, Waveform::Sine);
    assert_eq!(*fm_mode, FmMode::default());
    assert_eq!(*anti_alias, AntiAliasMode::default());
    assert_eq!(unison_voices.as_u32(), 1);
    assert_eq!(pulse_width.as_normalized().as_f32(), 0.5);
    for neutral in [
        detune.as_cents().as_f32(),
        octave.as_semitones().as_f32(),
        phase.as_normalized().as_f32(),
        fm_amount.as_bipolar().as_f32(),
        unison_detune.as_cents().as_f32(),
        unison_spread.as_normalized().as_f32(),
        unison_phase_random.as_normalized().as_f32(),
        cross_mod_amount.as_normalized().as_f32(),
        glide_time.as_seconds().as_f32(),
    ] {
        assert_eq!(
            neutral.to_bits(),
            0.0_f32.to_bits(),
            "unsupported non-neutral source setting"
        );
    }
    assert!(matches!(
        graph
            .nodes
            .iter()
            .find(|node| node.id == monitor)
            .unwrap()
            .definition,
        NodeDefinition::SignalMonitor(_)
    ));
    assert_eq!(graph.edges.len(), 1);
    assert_eq!(graph.edges[0].from, endpoint(source, "out"));
    assert_eq!(graph.edges[0].to, endpoint(monitor, "in"));
    assert_eq!(graph.output, Some(endpoint(monitor, "out")));
    let ir = GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Sine {
                frequency: Hertz::new(frequency.as_hertz().as_f32()).unwrap(),
                amplitude: Amplitude::new(level.as_gain().as_f32()).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(MONITOR, IrNodeKind::Monitor, ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (MONITOR, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (MONITOR, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap();
    compile(&ir, &RenderConfig::new(host)).into_plan().unwrap()
}
struct Driver {
    renderer: PreparedRenderer,
    scheduler: CompiledEventScheduler,
    arbiter: PublicationArbiter,
    _control: StreamControl,
    output: Vec<f32>,
}
impl Driver {
    fn new(plan: &CompiledPlan, profile: HostProfile) -> Self {
        let (mut control, renderer) = StreamControl::open(
            plan.clone(),
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .unwrap();
        let stream = AdmittedCompiledStream::admit(plan, &[]).unwrap();
        let scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
        Self {
            renderer,
            scheduler,
            arbiter: PublicationArbiter::prepare(&profile).unwrap(),
            _control: control,
            output: Vec::new(),
        }
    }
    fn quantum(&mut self, observer: Option<&mut ObservationSubscriptions>) {
        let mut samples = [0.0; Q];
        let block = AudioBlockMut::new(&mut samples, Q, ChannelLayout::Mono).unwrap();
        self.scheduler
            .render_observed(&mut self.renderer, &mut self.arbiter, None, observer, block)
            .unwrap();
        self.output.extend_from_slice(&samples);
    }
}
fn tap_matches_output(driver: &Driver, samples: &[f32], frames: FrameCount) {
    let count = usize::try_from(frames.as_u64()).unwrap();
    assert!(count > 0);
    let start = driver.output.len().checked_sub(count).unwrap();
    assert!(
        samples[..count]
            .iter()
            .zip(&driver.output[start..])
            .all(|(tap, audio)| tap.to_bits() == audio.to_bits())
    );
}
fn unchanged(
    owner: &DocumentRevisionOwner,
    before: &ProjectSnapshot,
    bytes: &str,
    digest: SemanticProjectDigest,
) {
    let now = owner.snapshot();
    assert_eq!(now.revision(), before.revision());
    assert_eq!(now.document(), before.document());
    assert_eq!(serde_json::to_string(now.document()).unwrap(), bytes);
    assert_eq!(SemanticProjectDigest::of(now.document()).unwrap(), digest);
}
#[test]
fn opening_reading_saturating_closing_and_reopening_observation_changes_no_project_digest_or_audio()
{
    let (candidate, assets, source, monitor) = fixture();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(2));
    let owner = registry.open(candidate, assets).unwrap();
    let snapshot = owner.snapshot();
    let before = serde_json::to_string(snapshot.document()).unwrap();
    let digest = SemanticProjectDigest::of(snapshot.document()).unwrap();
    for rate in [
        SampleRate::new(44_100.0).unwrap(),
        SampleRate::new(48_000.0).unwrap(),
    ] {
        let host = profile(rate);
        let plan = plan(&snapshot, source, monitor, host);
        let plan_id = plan.id();
        assert_eq!(plan.taps().len(), 1);
        unchanged(&owner, &snapshot, &before, digest);
        let tap = plan.resolve_tap(MONITOR, PortId::FIRST).unwrap();
        let mut baseline = Driver::new(&plan, host);
        for _ in 0..QUANTA {
            baseline.quantum(None);
        }
        unchanged(&owner, &snapshot, &before, digest);
        let mut observed = Driver::new(&plan, host);
        observed.quantum(None);
        unchanged(&owner, &snapshot, &before, digest);
        let mut store = ObservationSubscriptions::prepare(&host, &plan).unwrap();
        let first_store = store.id();
        let subscription = store.subscribe(&plan, tap).unwrap();
        unchanged(&owner, &snapshot, &before, digest);
        let mut readback = [0.0; 4 * Q];
        let mut audible_tap = false;
        for _ in 0..8 {
            observed.quantum(Some(&mut store));
            let read = store.read(subscription, &mut readback).unwrap();
            assert_eq!(read.dropped, FrameCount::new(0));
            assert_eq!(read.frames, FrameCount::new(u64::from(QUANTUM_FRAMES)));
            assert_eq!(read.behind, FrameCount::new(0));
            tap_matches_output(&observed, &readback, read.frames);
            audible_tap |= readback[..usize::try_from(read.frames.as_u64()).unwrap()]
                .iter()
                .any(|value| *value != 0.0);
        }
        assert!(audible_tap);
        unchanged(&owner, &snapshot, &before, digest);
        for _ in 0..8 {
            observed.quantum(Some(&mut store));
        }
        let saturated = store.read(subscription, &mut readback).unwrap();
        assert_eq!(
            saturated.dropped,
            FrameCount::new(4 * u64::from(QUANTUM_FRAMES))
        );
        assert_eq!(
            saturated.frames,
            FrameCount::new(4 * u64::from(QUANTUM_FRAMES))
        );
        tap_matches_output(&observed, &readback, saturated.frames);
        unchanged(&owner, &snapshot, &before, digest);
        drop(store);
        unchanged(&owner, &snapshot, &before, digest);
        observed.quantum(None);
        unchanged(&owner, &snapshot, &before, digest);
        let mut reopened = ObservationSubscriptions::prepare(&host, &plan).unwrap();
        assert_ne!(reopened.id(), first_store);
        let subscription = reopened.subscribe(&plan, tap).unwrap();
        unchanged(&owner, &snapshot, &before, digest);
        for _ in 0..8 {
            observed.quantum(Some(&mut reopened));
            let read = reopened.read(subscription, &mut readback).unwrap();
            assert_eq!(read.dropped, FrameCount::new(0));
            assert_eq!(read.frames, FrameCount::new(u64::from(QUANTUM_FRAMES)));
            assert_eq!(read.behind, FrameCount::new(0));
            tap_matches_output(&observed, &readback, read.frames);
        }
        unchanged(&owner, &snapshot, &before, digest);
        drop(reopened);
        unchanged(&owner, &snapshot, &before, digest);
        assert_eq!(plan.id(), plan_id);
        assert_eq!(baseline.output.len(), observed.output.len());
        assert!(baseline.output.iter().any(|sample| *sample != 0.0));
        assert!(
            baseline
                .output
                .iter()
                .zip(&observed.output)
                .all(|(left, right)| left.to_bits() == right.to_bits())
        );
    }
    let revalidated = snapshot
        .document()
        .candidate()
        .validate(snapshot.assets())
        .unwrap();
    assert_eq!(SemanticProjectDigest::of(&revalidated).unwrap(), digest);
    assert_eq!(serde_json::to_string(&revalidated).unwrap(), before);
    let mut changed = snapshot.document().candidate();
    let NodeDefinition::SignalMonitor(monitor) = &mut changed
        .master
        .effects
        .nodes
        .iter_mut()
        .find(|node| node.id == monitor)
        .unwrap()
        .definition
    else {
        panic!("monitor")
    };
    monitor.gain = LinearGain::try_from(Gain::new(0.75).unwrap()).unwrap();
    let changed = changed.validate(snapshot.assets()).unwrap();
    assert_ne!(SemanticProjectDigest::of(&changed).unwrap(), digest);
}

/// No `..`: adding even a skipped/defaulted runtime field to these authored
/// types makes this pin fail to compile, rather than escaping a JSON assertion.
fn pin_analyzer_fields(definition: &NodeDefinition) {
    match definition {
        NodeDefinition::LevelMeter(LevelMeterDefinition { peak_hold: _ })
        | NodeDefinition::SpectrumAnalyzer(SpectrumAnalyzerDefinition { gain: _ })
        | NodeDefinition::Oscilloscope(OscilloscopeDefinition {
            time_scale: _,
            gain: _,
            trigger_level: _,
            initially_frozen: _,
        })
        | NodeDefinition::SignalMonitor(SignalMonitorDefinition {
            time_scale: _,
            gain: _,
            trigger_level: _,
            initially_frozen: _,
        }) => {}
        _ => panic!("expected one of the four authored analyzer kinds"),
    }
}
#[test]
fn analyzer_authoring_has_exactly_the_pinned_fields_and_refuses_runtime_state() {
    let mut checked = 0;
    for (kind, body) in native_configurations::cases() {
        if !matches!(
            kind,
            "level_meter" | "oscilloscope" | "signal_monitor" | "spectrum_analyzer"
        ) {
            continue;
        }
        let definition: NodeDefinition =
            serde_json::from_value(json!({kind:body.clone()})).unwrap();
        pin_analyzer_fields(&definition);
        assert_eq!(
            serde_json::to_value(&definition).unwrap(),
            json!({kind:body.clone()})
        );
        for (field, value) in [
            ("subscribers", json!([])),
            ("frames", json!([0.25])),
            ("freeze_snapshot", json!([0.5])),
            ("meter_peaks", json!([0.75])),
            ("connections", json!([])),
            ("runtime_frozen", json!(true)),
            ("dropped_frames", json!(4)),
        ] {
            let mut invalid = body.clone();
            invalid[field] = value;
            assert!(
                serde_json::from_value::<NodeDefinition>(json!({kind:invalid})).is_err(),
                "{kind}.{field}"
            );
        }
        checked += 1;
    }
    assert_eq!(checked, 4);
}
