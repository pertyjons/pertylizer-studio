//! Admit a saved script graph and its bindings.
use super::*;

#[derive(Debug, thiserror::Error)]
pub(super) enum Fault {
    #[error("graph {graph}: {reason}")]
    Graph {
        graph: GraphId,
        reason: &'static str,
    },
    #[error(
        "graph {graph}: authored processing order for {role:?} is unqualified in this graph oracle"
    )]
    Ordered { graph: GraphId, role: DspGraphRole },
    #[error("node {owner:?}, source {span:?}: {reason}")]
    Node {
        owner: LogicalNodeIdentity,
        span: Option<Span>,
        reason: String,
    },
    #[error("node {owner:?}: {error}")]
    Preparation {
        owner: LogicalNodeIdentity,
        error: SavedScriptProbeError,
    },
    #[error("node {owner:?}: {diagnostics:?}")]
    Script {
        owner: LogicalNodeIdentity,
        diagnostics: Vec<perty_script::diag::Diagnostic>,
    },
    #[error("graph {graph}: {error}")]
    Associations {
        graph: GraphId,
        error: perty_engine::logical::LogicalNodeMapError,
    },
    #[error("graph {graph}: structural cable {edge} is unqualified in this graph oracle")]
    Cable { graph: GraphId, edge: EdgeId },
    #[error("graph {graph}: {error}")]
    Ir {
        graph: GraphId,
        error: perty_engine::ir::IrError,
    },
    #[error("graph {graph}: {error}")]
    Core {
        graph: GraphId,
        error: perty_engine::diagnostics::CompileError,
        report: Box<perty_engine::report::ResourceReport>,
        warnings: Box<Warnings>,
    },
}
struct InterfaceOnly(GraphIr);
struct ActualGraph(GraphIr);
#[derive(Debug)]
pub(super) struct SourceWarning {
    pub(super) owner: LogicalNodeIdentity,
    pub(super) diagnostic: perty_script::diag::Diagnostic,
}
#[derive(Debug)]
pub(super) struct Warnings {
    pub(super) core: Vec<perty_engine::diagnostics::CompileWarning>,
    pub(super) source: Vec<SourceWarning>,
}
#[derive(Debug)]
pub(super) struct AdmittedGraph {
    pub(super) plan: CompiledPlan,
    pub(super) derived: Vec<(CoreNode, DerivedNodeIdentity)>,
    pub(super) report: perty_engine::report::ResourceReport,
    pub(super) warnings: Warnings,
}
#[derive(Debug, PartialEq)]
struct Interface<'a> {
    identity: Option<CanonicalScriptIdentity>,
    domain: CoreDomain,
    rate: perty_engine::quantities::SampleRate,
    outputs: Vec<PortSpec>,
    // Extra bits make signed-zero comparison exact; these are representation internals.
    parameters: Vec<(
        ParameterId,
        InstalledParameterDescription<'a>,
        u32,
        Option<u32>,
    )>,
}
fn interface<'a>(
    graph: &'a GraphIr,
    node: CoreNode,
    layout: ChannelLayout,
) -> Option<Interface<'a>> {
    let installed = graph.node(node)?;
    let program = graph
        .scripts()
        .iter()
        .find(|program| program.node() == node)?;
    let parameters = program
        .parameters()
        .iter()
        .map(|parameter| {
            let description = graph.parameter_description(node, parameter.id)?;
            Some((
                parameter.id,
                description,
                description.declaration().default.as_f32().to_bits(),
                description
                    .script_initial()
                    .map(|value| value.as_f32().to_bits()),
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Interface {
        identity: program.canonical_identity(),
        domain: program.domain(),
        rate: program.rate(),
        outputs: graph
            .ports_of(installed.kind(), layout)
            .into_iter()
            .filter(|port| port.direction() == PortDirection::Output)
            .collect(),
        parameters,
    })
}
fn unsupported(definition: &NodeDefinition) -> Option<&'static str> {
    match definition {
        NodeDefinition::Script(_) | NodeDefinition::Lfo(_) => None,
        NodeDefinition::Oscillator(_) => Some("oscillator"),
        NodeDefinition::Amplifier(_) => Some("amplifier"),
        NodeDefinition::Sampler(_) => Some("sampler"),
        NodeDefinition::ModMatrix(_) => Some("ModMatrix and owned child execution"),
        NodeDefinition::LevelMeter(_) => Some("authored observation"),
        NodeDefinition::Oscilloscope(_) => Some("authored observation"),
        NodeDefinition::SignalMonitor(_) => Some("authored observation"),
        NodeDefinition::SpectrumAnalyzer(_) => Some("authored observation"),
        NodeDefinition::AudioInput(_) => Some("audio input"),
        NodeDefinition::AudioUtility(_) => Some("audio utility"),
        NodeDefinition::Chorus(_) => Some("chorus"),
        NodeDefinition::Compressor(_) => Some("compressor"),
        NodeDefinition::NoiseGate(_) => Some("noise gate"),
        NodeDefinition::SlewLimiter(_) => Some("slew limiter"),
        NodeDefinition::SampleHold(_) => Some("sample hold"),
        NodeDefinition::ClockDivider(_) => Some("clock divider"),
        NodeDefinition::Attenuverter(_) => Some("attenuverter"),
        NodeDefinition::CombFilter(_) => Some("comb filter"),
        NodeDefinition::FmSynth(_) => Some("FM synth"),
        NodeDefinition::Delay(_) => Some("delay"),
        NodeDefinition::Waveshaper(_) => Some("waveshaper"),
        NodeDefinition::Phaser(_) => Some("phaser"),
        NodeDefinition::Univibe(_) => Some("univibe"),
        NodeDefinition::Flanger(_) => Some("flanger"),
        NodeDefinition::EnsembleChorus(_) => Some("ensemble chorus"),
        NodeDefinition::TransientShaper(_) => Some("transient shaper"),
        NodeDefinition::CrossoverSplitter(_) => Some("crossover splitter"),
        NodeDefinition::FrequencyShifter(_) => Some("frequency shifter"),
        NodeDefinition::ModalResonator(_) => Some("modal resonator"),
        NodeDefinition::BbdDelay(_) => Some("BBD delay"),
        NodeDefinition::ReverseGateReverb(_) => Some("reverse gate reverb"),
        NodeDefinition::GranularFx(_) => Some("granular FX"),
        NodeDefinition::ShimmerReverb(_) => Some("shimmer reverb"),
        NodeDefinition::Vocoder(_) => Some("vocoder"),
        NodeDefinition::SubOscillator(_) => Some("sub oscillator"),
        NodeDefinition::AdditiveOsc(_) => Some("additive osc"),
        NodeDefinition::AmFormant(_) => Some("am formant"),
        NodeDefinition::MechanicalNoise(_) => Some("mechanical noise"),
        NodeDefinition::RingMod(_) => Some("ring mod"),
        NodeDefinition::LadderFilter(_) => Some("ladder filter"),
        NodeDefinition::FormantFilter(_) => Some("formant filter"),
        NodeDefinition::BodyResonance(_) => Some("body resonance"),
        NodeDefinition::EnvelopeFollower(_) => Some("envelope follower"),
        NodeDefinition::DriftGenerator(_) => Some("drift generator"),
        NodeDefinition::BeatDetector(_) => Some("beat detector"),
        NodeDefinition::ChaoticOsc(_) => Some("chaotic osc"),
        NodeDefinition::Convolver(_) => Some("convolver"),
        NodeDefinition::Euclidean(_) => Some("euclidean"),
        NodeDefinition::Fof(_) => Some("fof"),
        NodeDefinition::Fooglers(_) => Some("fooglers"),
        NodeDefinition::FractalOsc(_) => Some("fractal osc"),
        NodeDefinition::GranularOsc(_) => Some("granular osc"),
        NodeDefinition::KeyboardPanner(_) => Some("keyboard panner"),
        NodeDefinition::KineticModulator(_) => Some("kinetic modulator"),
        NodeDefinition::LaSynth(_) => Some("la synth"),
        NodeDefinition::MathOscillator(_) => Some("math oscillator"),
        NodeDefinition::PadSynth(_) => Some("pad synth"),
        NodeDefinition::PhaseVocoder(_) => Some("phase vocoder"),
        NodeDefinition::PitchTracker(_) => Some("pitch tracker"),
        NodeDefinition::RandomGates(_) => Some("random gates"),
        NodeDefinition::SidOscillator(_) => Some("sid oscillator"),
        NodeDefinition::SpatialPanner(_) => Some("spatial panner"),
        NodeDefinition::SpectralBlur(_) => Some("spectral blur"),
        NodeDefinition::TuringMachine(_) => Some("turing machine"),
        NodeDefinition::VectorMixer(_) => Some("vector mixer"),
        NodeDefinition::VocalTract(_) => Some("vocal tract"),
        NodeDefinition::VoiceSynth(_) => Some("voice synth"),
        NodeDefinition::MidSide(_) => Some("mid/side"),
        NodeDefinition::TiltEq(_) => Some("tilt EQ"),
        NodeDefinition::Distortion(_) => Some("distortion"),
        NodeDefinition::Envelope(_) => Some("envelope"),
        NodeDefinition::Eq(_) => Some("EQ"),
        NodeDefinition::Filter(_) => Some("filter"),
        NodeDefinition::Limiter(_) => Some("limiter"),
        NodeDefinition::Mixer(_) => Some("mixer"),
        NodeDefinition::Mseg(_) => Some("MSEG"),
        NodeDefinition::Noise(_) => Some("noise"),
        NodeDefinition::Reverb(_) => Some("reverb"),
        NodeDefinition::StereoOutput(_) => Some("stereo output"),
        NodeDefinition::WavetableOscillator(_) => Some("wavetable oscillator"),
    }
}
fn native_kind(document: &ProjectDocument, node: &GraphNode) -> Result<Option<IrNodeKind>, Fault> {
    if let Some(kind) = unsupported(&node.definition) {
        return Err(node_fault(
            document,
            node.id,
            None,
            format!("{kind} execution is unqualified in this graph oracle"),
        ));
    }
    let NodeDefinition::Lfo(lfo) = &node.definition else {
        return Ok(None);
    };
    if lfo.tempo_sync {
        return Err(node_fault(
            document,
            node.id,
            None,
            "tempo-synced LFO execution is unqualified",
        ));
    }
    if lfo.retrigger {
        return Err(node_fault(
            document,
            node.id,
            None,
            "retrigger-enabled LFO execution is unqualified",
        ));
    }
    use perty_core::modulation::LfoWaveform as Saved;
    use perty_engine::ir::{LfoPolarity, LfoWaveform as Core};
    use perty_engine::quantities::{
        Hertz as EngineHertz, NormalizedValue as EngineNormalized, PhaseOffset,
    };
    let waveform = match lfo.waveform {
        Saved::Sine => Core::Sine,
        Saved::Triangle => Core::Triangle,
        Saved::Sawtooth => Core::Sawtooth,
        Saved::Square => Core::Square,
        Saved::SampleAndHold | Saved::SmoothRandom => {
            return Err(node_fault(
                document,
                node.id,
                None,
                "random LFO seed execution is unqualified",
            ));
        }
    };
    let unit = |error| node_fault(document, node.id, None, error);
    let quantity = |error| node_fault(document, node.id, None, error);
    Ok(Some(IrNodeKind::Lfo {
        restart_on_assignment: false,
        waveform,
        rate: EngineHertz::new(lfo.rate.as_hertz().as_f32()).map_err(unit)?,
        depth: EngineNormalized::new(lfo.depth.as_normalized().as_f32()).map_err(unit)?,
        phase_offset: PhaseOffset::new(lfo.phase.as_f32()).map_err(quantity)?,
        polarity: LfoPolarity::Bipolar,
        tempo_sync: None,
        seed: None,
    }))
}
pub(super) fn lfo_setting(name: &str) -> Result<ParameterId, String> {
    perty_engine::node::driven::parameter(perty_engine::node::NodeKindId::Lfo, name)
        .ok_or_else(|| format!("no LFO setting {name:?}"))
}
// Closed canonical key translation. Core display names and declaration positions
// are discovery metadata and never resolve an authored native address.
fn native_parameter(
    document: &ProjectDocument,
    node: NodeId,
    map: &LogicalNodeMap<'_>,
    key: &ParameterKey,
) -> Result<ParameterId, String> {
    let installed = map
        .node(logical(document, node))
        .map_err(|error| error.to_string())?;
    match (installed.kind(), key.as_str()) {
        (IrNodeKind::Lfo { .. }, name @ ("rate" | "depth")) => lfo_setting(name),
        _ => Err(format!("unqualified native parameter key {key:?}")),
    }
}
pub(super) fn logical(document: &ProjectDocument, node: NodeId) -> CoreLogical {
    CoreLogical::new(document.data().allocation.namespace(), node.as_u64()).unwrap()
}
fn node_fault(
    document: &ProjectDocument,
    node: NodeId,
    span: Option<Span>,
    reason: impl ToString,
) -> Fault {
    Fault::Node {
        owner: LogicalNodeIdentity::new(document.data().allocation.namespace(), node),
        span,
        reason: reason.to_string(),
    }
}
fn resolve(
    document: &ProjectDocument,
    map: &LogicalNodeMap<'_>,
    target: &ScriptBindingTarget,
) -> Result<Option<LogicalScriptSource>, String> {
    let port = |key: &PortKey| {
        if key.as_str() == "out" {
            Ok(PortId::FIRST)
        } else {
            Err(format!("unqualified Script output key {key:?}"))
        }
    };
    let result = match target {
        ScriptBindingTarget::Constant(_) => return Ok(None),
        ScriptBindingTarget::Signal { node, port: key } => {
            map.control_source(logical(document, *node), port(key)?)
        }
        ScriptBindingTarget::AudioSignal {
            node,
            port: key,
            layout,
            channel,
        } => {
            let layout = match layout {
                ScriptAudioLayout::Mono => ChannelLayout::Mono,
                ScriptAudioLayout::Stereo => ChannelLayout::Stereo,
            };
            let channel = match channel {
                ScriptAudioChannel::Mono | ScriptAudioChannel::Left => ScriptChannel::Left,
                ScriptAudioChannel::Right => ScriptChannel::Right,
            };
            map.audio_source(logical(document, *node), port(key)?, layout, channel)
        }
        ScriptBindingTarget::Parameter {
            address,
            layer,
            representation,
        } => {
            if *representation != ScriptParameterRepresentation::Physical {
                return Err(
                    "descriptor normalization is unqualified in this graph oracle".to_owned(),
                );
            }
            let (node, parameter) = match address {
                ScriptParameterAddress::Script { node, parameter } => {
                    (*node, ParameterId::new(parameter.as_u16()))
                }
                ScriptParameterAddress::Native { node, parameter } => {
                    (*node, native_parameter(document, *node, map, parameter)?)
                }
            };
            let read = match layer {
                ModulationParameterLayer::Base => ParameterRead::Base,
                ModulationParameterLayer::Automated => ParameterRead::Automated,
                ModulationParameterLayer::PreviousResolved => ParameterRead::PreviousResolved,
            };
            map.parameter_source(logical(document, node), parameter, read)
        }
    };
    result.map(Some).map_err(|error| error.to_string())
}
fn address_table(
    graph: &GraphDefinition,
    rows: &[(NodeId, CoreNode)],
    output: CoreNode,
) -> Result<BTreeMap<NodeId, CoreNode>, Fault> {
    let fault = |reason| Fault::Graph {
        graph: graph.id,
        reason,
    };
    let mut table = BTreeMap::new();
    let mut slots = BTreeSet::new();
    for &(node, compact) in rows {
        if !graph.nodes.iter().any(|installed| installed.id == node) {
            return Err(fault("extra compact association outside requested graph"));
        }
        if table.insert(node, compact).is_some() {
            return Err(fault("duplicate canonical node association"));
        }
        if compact == output {
            return Err(fault(
                "renderer output collides with an authored node address",
            ));
        }
        if !slots.insert(compact) {
            return Err(fault("duplicate compact node association"));
        }
    }
    if graph.nodes.iter().any(|node| !table.contains_key(&node.id)) {
        return Err(fault("missing compact node association"));
    }
    Ok(table)
}
fn admit(
    graph: GraphId,
    ir: ActualGraph,
    profile: HostProfile,
    source: Vec<SourceWarning>,
) -> Result<AdmittedGraph, Fault> {
    let derived =
        ir.0.nodes()
            .iter()
            .filter_map(|node| {
                node.derived_identity()
                    .map(|identity| (node.id(), identity))
            })
            .collect();
    let outcome = compile(&ir.0, &RenderConfig::new(profile));
    let report = outcome.report().clone();
    let warnings = Warnings {
        core: outcome.warnings().to_vec(),
        source,
    };
    match outcome.into_plan() {
        Ok(plan) => Ok(AdmittedGraph {
            plan,
            derived,
            report,
            warnings,
        }),
        Err(error) => Err(Fault::Core {
            graph,
            error,
            report: Box::new(report),
            warnings: Box::new(warnings),
        }),
    }
}
pub(super) fn prepare(
    document: &ProjectDocument,
    graph_id: GraphId,
    rows: &[(NodeId, CoreNode)],
    output: CoreNode,
    profile: HostProfile,
) -> Result<AdmittedGraph, Fault> {
    let container = document.dsp_container(graph_id).ok_or(Fault::Graph {
        graph: graph_id,
        reason: "requested graph is not captured",
    })?;
    let DspContainer::Patch(graph) = container else {
        return Err(Fault::Ordered {
            graph: graph_id,
            role: container.role(),
        });
    };
    let table = address_table(graph, rows, output)?;
    if let Some(edge) = graph.edges.first() {
        return Err(Fault::Cable {
            graph: graph_id,
            edge: edge.id,
        });
    }
    if graph.nodes.is_empty() && graph.output.is_none() {
        return admit(graph_id, ActualGraph(GraphIr::empty()), profile, vec![]);
    }
    let endpoint = graph.output.as_ref().ok_or(Fault::Graph {
        graph: graph_id,
        reason: "nonempty graph has no explicit output",
    })?;
    if endpoint.port.as_str() != "out" {
        return Err(node_fault(
            document,
            endpoint.node,
            None,
            "unqualified Script graph output key",
        ));
    }
    let rate = profile.capabilities().sample_rate();
    let layout = profile.capabilities().channel_layout();
    let mut prepared = BTreeMap::new();
    let mut native = BTreeMap::new();
    for node in &graph.nodes {
        if let Some(kind) = native_kind(document, node)? {
            native.insert(node.id, kind);
            continue;
        }
        let capture = prepare_saved_script_probe(document, node.id, table[&node.id], rate)
            .map_err(|error| Fault::Preparation {
                owner: LogicalNodeIdentity::new(document.data().allocation.namespace(), node.id),
                error,
            })?;
        for input in capture.source.inputs() {
            if !matches!(
                input,
                SourceInput::Module { .. }
                    | SourceInput::LocalParam(_)
                    | SourceInput::Context(Context::Sr | Context::Cr | Context::FirstSample)
            ) {
                return Err(node_fault(
                    document,
                    node.id,
                    capture.source.input_span(input),
                    format!("intrinsic provider is unqualified: {input:?}"),
                ));
            }
        }
        prepared.insert(node.id, capture);
    }
    // Scratch programs supply only fixed metadata. This graph is never admitted.
    let mut source_builder = GraphIr::builder();
    for (&node, &kind) in &native {
        source_builder = source_builder.logical_node(
            table[&node],
            logical(document, node),
            kind,
            ExecutionScope::Global,
        );
    }
    for (&node, capture) in &prepared {
        let scratch: Vec<_> = capture
            .source
            .inputs()
            .iter()
            .filter(|input| matches!(input, SourceInput::Module { .. }))
            .map(|input| CoreBinding {
                input: input.clone(),
                source: ScriptSource::Constant(ParameterValue::new(0.0).unwrap()),
            })
            .collect();
        let program = capture
            .source
            .clone()
            .bind(&mut capture.identity.clone(), &scratch)
            .map_err(|diagnostics| Fault::Script {
                owner: LogicalNodeIdentity::new(document.data().allocation.namespace(), node),
                diagnostics,
            })?;
        let program = apply_saved_script_values(capture.definition, program).map_err(|error| {
            Fault::Preparation {
                owner: LogicalNodeIdentity::new(document.data().allocation.namespace(), node),
                error,
            }
        })?;
        source_builder = source_builder.script(program, ExecutionScope::Global);
    }
    let interfaces = InterfaceOnly(source_builder.build().map_err(|error| Fault::Ir {
        graph: graph_id,
        error,
    })?);
    let associations = rows
        .iter()
        .map(|&(node, compact)| (logical(document, node), compact));
    let map = LogicalNodeMap::new(&interfaces.0, layout, associations).map_err(|error| {
        Fault::Associations {
            graph: graph_id,
            error,
        }
    })?;
    // Build a distinct graph solely from fully resolved actual programs.
    let mut final_builder = GraphIr::builder();
    for (&node, &kind) in &native {
        final_builder = final_builder.logical_node(
            table[&node],
            logical(document, node),
            kind,
            ExecutionScope::Global,
        );
    }
    let mut source_warnings = Vec::new();
    for (&node, capture) in &prepared {
        for row in capture.definition.bindings().rows() {
            let input = SourceInput::Module {
                module: row.selector.module().as_str().to_owned(),
                instance: row.selector.instance().as_u32(),
                member: row.selector.member().as_str().to_owned(),
            };
            resolve(document, &map, &row.target).map_err(|error| {
                node_fault(
                    document,
                    node,
                    capture.source.input_span(&input),
                    format!("{:?}: {error}", row.selector),
                )
            })?;
        }
        let active = capture
            .definition
            .bindings()
            .resolve_compiled_modules(capture.source.inputs())
            .map_err(|error| {
                let span = match &error {
                    ScriptBindingError::MissingSelector { selector } => {
                        capture.source.input_span(&SourceInput::Module {
                            module: selector.module().as_str().to_owned(),
                            instance: selector.instance().as_u32(),
                            member: selector.member().as_str().to_owned(),
                        })
                    }
                    _ => None,
                };
                node_fault(document, node, span, error)
            })?;
        let mut constants = Vec::new();
        let mut bindings = Vec::new();
        for row in active {
            match row.target {
                ScriptBindingTarget::Constant(value) => constants.push(CoreBinding {
                    input: row.input.clone(),
                    source: ScriptSource::Constant(ParameterValue::new(value.as_f32()).unwrap()),
                }),
                target => {
                    let source = resolve(document, &map, target)
                        .map_err(|error| {
                            node_fault(document, node, capture.source.input_span(row.input), error)
                        })?
                        .ok_or_else(|| {
                            node_fault(
                                document,
                                node,
                                capture.source.input_span(row.input),
                                "nonconstant target lost its logical source",
                            )
                        })?;
                    bindings.push(LogicalScriptBinding {
                        input: row.input.clone(),
                        source,
                    });
                }
            }
        }
        let program = capture
            .source
            .clone()
            .bind_with_logical(&mut capture.identity.clone(), &constants, &bindings)
            .map_err(|diagnostics| Fault::Script {
                owner: LogicalNodeIdentity::new(document.data().allocation.namespace(), node),
                diagnostics,
            })?;
        let program = apply_saved_script_values(capture.definition, program).map_err(|error| {
            Fault::Preparation {
                owner: LogicalNodeIdentity::new(document.data().allocation.namespace(), node),
                error,
            }
        })?;
        source_warnings.extend(program.warnings().iter().cloned().map(|diagnostic| {
            SourceWarning {
                owner: LogicalNodeIdentity::new(document.data().allocation.namespace(), node),
                diagnostic,
            }
        }));
        final_builder = final_builder.script(program, ExecutionScope::Global);
    }
    let out = table.get(&endpoint.node).copied().ok_or(Fault::Graph {
        graph: graph_id,
        reason: "output is not a requested root node",
    })?;
    let capture = prepared.get(&endpoint.node).ok_or(Fault::Graph {
        graph: graph_id,
        reason: "standalone audio graph output is not a prepared audio Script",
    })?;
    if !matches!(capture.source.domain(), CoreDomain::Audio(_)) {
        return Err(node_fault(
            document,
            endpoint.node,
            None,
            "standalone audio graph output is not audio",
        ));
    }
    let graph_owner =
        LogicalGraphIdentity::new(document.data().allocation.namespace(), graph_id.as_u64())
            .unwrap();
    let output_identity =
        DerivedNodeIdentity::new(DerivedNodeRole::GraphOutput { owner: graph_owner }).unwrap();
    let final_graph = final_builder
        .derived_node(
            output,
            output_identity,
            IrNodeKind::Output,
            ExecutionScope::Global,
        )
        .connect(
            (out, PortId::FIRST),
            (output, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .map_err(|error| Fault::Ir {
            graph: graph_id,
            error,
        })?;
    for (&node, &compact) in &table {
        if native.contains_key(&node) {
            if interfaces.0.node(compact) != final_graph.node(compact) {
                return Err(Fault::Graph {
                    graph: graph_id,
                    reason: "interface and actual native nodes disagree",
                });
            }
            continue;
        }
        match (
            interface(&interfaces.0, compact, layout),
            interface(&final_graph, compact, layout),
        ) {
            (Some(before), Some(after)) if before == after => {}
            _ => {
                return Err(Fault::Graph {
                    graph: graph_id,
                    reason: "scratch and actual Script interfaces disagree",
                });
            }
        }
    }
    admit(graph_id, ActualGraph(final_graph), profile, source_warnings)
}
