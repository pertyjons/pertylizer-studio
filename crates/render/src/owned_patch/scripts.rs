//! Stage 8 (ADR-0104): derived MacroSource nodes and canonical hosted/standalone Script lowering.
mod sockets;
use super::*;
use perty_core::modulation::MacroSource;
use perty_engine::{
    controller::{ControllerKind, NoteSource},
    ir::{IrNodeKind, ParameterId, PortId, SignalDomain, TransportClockSource},
    quantities::{ChannelLayout, ParameterValue, SampleRate},
    script::{
        CanonicalScriptIdentity, PreparedScriptSource, ScriptBinding, ScriptChannel,
        ScriptIdentity, ScriptParameterHistory, ScriptParameterName, ScriptProgram, ScriptSource,
        ScriptStateId,
    },
};
use perty_project::{
    graph::{GraphDefinition, NodeDefinition},
    identity::NodeId,
    script_bindings::{
        ScriptAudioChannel, ScriptAudioLayout, ScriptBindingTarget, ScriptModuleInstance,
        ScriptModuleSelector, ScriptParameterRepresentation,
    },
    scripts::{ScriptDefinition, ScriptDomain, ScriptParameterId},
    values::{ParameterKey, PortKey},
};
use perty_script::{
    AudioInputChannel,
    compile::SourceInput,
    playback::{OutputSlots, refused_outputs},
    symbols,
};
pub(super) use sockets::{
    SharedSource, SharedSources, is_prepass_signal_node, is_stereo_output_port, modulation_outlet,
    validate_script_input_port,
};

/// A new native Script reference. Graph activation and slot availability
/// are checked when the graph compiles. Stored bindings use their own layer
/// and representation.
#[must_use]
pub fn script_parameter_binding(
    node: &perty_project::graph::GraphNode,
    parameter: ParameterKey,
) -> Option<ScriptBindingTarget> {
    use perty_project::{
        mod_matrix::ModulationParameterLayer, script_bindings::ScriptParameterAddress,
    };
    let _field = driven::field(&node.definition, parameter.as_str())?;
    Some(ScriptBindingTarget::Parameter {
        address: ScriptParameterAddress::Native {
            node: node.id,
            parameter,
        },
        layer: ModulationParameterLayer::Base,
        representation: ScriptParameterRepresentation::Physical,
    })
}

/// What a Script of the domain `reader` can read of an output: a control signal, or each
/// channel of an audio signal. `mixers` are the Mixers of the graph that mix control signals.
#[must_use]
pub fn script_signal_bindings(
    mixers: &BTreeSet<NodeId>,
    node: &perty_project::graph::GraphNode,
    port: &PortKey,
    reader: ScriptDomain,
) -> Vec<ScriptBindingTarget> {
    use perty_project::voice_signals::ControlMixers;
    use {ScriptAudioChannel as Channel, ScriptAudioLayout as Layout};
    if modulation_outlet(&node.definition, port.as_str()).is_none() {
        return Vec::new();
    }
    if mixers.drives_control(node) {
        return vec![ScriptBindingTarget::Signal {
            node: node.id,
            port: port.clone(),
        }];
    }
    let channels: &[_] = if reader == ScriptDomain::Control {
        &[]
    } else if is_stereo_output_port(&node.definition, port.as_str()) {
        &[
            (Layout::Stereo, Channel::Left),
            (Layout::Stereo, Channel::Right),
        ]
    } else {
        &[(Layout::Mono, Channel::Mono)]
    };
    let target = |&(layout, channel)| ScriptBindingTarget::AudioSignal {
        node: node.id,
        port: port.clone(),
        layout,
        channel,
    };
    channels.iter().map(target).collect()
}

/// Where a Script runs, which decides how many outputs something can read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScriptPlace {
    Module,
    MatrixRow,
}

pub(super) fn prepare_source(
    script_id: NodeId,
    def: &ScriptDefinition,
    rate: SampleRate,
    place: ScriptPlace,
) -> Result<PreparedScriptSource> {
    let prepared = match def.domain() {
        ScriptDomain::Control => PreparedScriptSource::control(def.source().as_str(), rate),
        ScriptDomain::AudioMono => {
            PreparedScriptSource::audio(def.source().as_str(), rate, ChannelLayout::Mono)
        }
        ScriptDomain::AudioStereo => {
            PreparedScriptSource::audio(def.source().as_str(), rate, ChannelLayout::Stereo)
        }
    };
    let fault = |diagnostics| Fault::ScriptCompilation {
        script: script_id,
        diagnostics,
    };
    let prepared = prepared.map_err(fault)?;
    // Outputs past the layout. Studio lists every reason, so playback does too.
    let mut diagnostics = prepared.diagnostics().to_vec();
    if place == ScriptPlace::MatrixRow {
        diagnostics.extend(refused_outputs(def.source().as_str(), OutputSlots::ONE));
    }
    if diagnostics.iter().any(|diagnostic| diagnostic.is_error()) {
        Err(fault(diagnostics))
    } else {
        Ok(prepared)
    }
}

pub(super) struct ScriptGraph<'a> {
    pub snapshot: &'a ProjectSnapshot,
    pub graph: &'a GraphDefinition,
    pub active: &'a BTreeSet<NodeId>,
    pub players: driven::Players<'a>,
    pub shared: &'a SharedSources,
    /// Whether the plan plays the song, and not a key or a pattern on its own.
    pub song: bool,
    pub script_input_sums: &'a [((NodeId, &'a str), CoreNode)],
}
pub(super) fn compile_script(
    context: ScriptGraph<'_>,
    script_id: NodeId,
    core_id: CoreNode,
    def: &ScriptDefinition,
    prepared: PreparedScriptSource,
) -> Result<(ScriptProgram, bool)> {
    let ScriptGraph {
        snapshot,
        graph,
        active,
        players,
        shared,
        song,
        script_input_sums,
    } = context;
    let data = snapshot.document().data();
    let ns = namespace(snapshot);
    let logical = checked(LogicalNodeIdentity::new(ns, script_id.as_u64()))?;
    let canonical = CanonicalScriptIdentity::new(logical, ScriptStateId::new(def.state().as_u64()))
        .map_err(|_| unsupported(script_id, "script canonical identity"))?;
    let rows = def
        .parameters()
        .entries()
        .iter()
        .map(|entry| {
            Ok((
                ScriptParameterName::try_from(entry.name.as_str().to_owned())
                    .map_err(|_| unsupported(script_id, "script parameter name"))?,
                ParameterId::new(entry.id.as_u16()),
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let next = def
        .parameters()
        .next()
        .map(|id| ParameterId::new(id.as_u16()));
    let history = ScriptParameterHistory::new(next, rows)
        .map_err(|_| unsupported(script_id, "script parameter history"))?;
    let mut identity = ScriptIdentity::new_canonical_with_history(
        core_id,
        canonical,
        data.effective_seed(),
        history,
    );

    let core = |id: NodeId| {
        players
            .authored
            .get(&id)
            .copied()
            .ok_or_else(|| unsupported(script_id, "script binding target"))
    };

    let mut reads_only_prepass = def.domain() == ScriptDomain::Control;
    let mut bindings = Vec::new();
    for input in prepared.inputs() {
        match input {
            SourceInput::LocalParam(_) => {}
            SourceInput::Context(symbols::Context::Playing) => bindings.push(ScriptBinding {
                input: input.clone(),
                source: ScriptSource::Constant(if song {
                    ParameterValue::ONE
                } else {
                    ParameterValue::ZERO
                }),
            }),
            SourceInput::Macro(_) | SourceInput::Context(_) => {
                // The rest the engine knows by itself.
                let Some(source) = SharedSource::of_input(input) else {
                    continue;
                };
                reads_only_prepass &= source.runs_ahead();
                let node = *shared
                    .get(&source)
                    .ok_or_else(|| unsupported(script_id, "script shared source"))?;
                bindings.push(ScriptBinding {
                    input: input.clone(),
                    source: ScriptSource::Signal {
                        node,
                        port: PortId::FIRST,
                    },
                });
            }
            SourceInput::ControlIn(index) => {
                let port_name = match index {
                    0 => "in1",
                    1 => "in2",
                    2 => "in3",
                    3 => "in4",
                    _ => return Err(unsupported(script_id, "script control input")),
                };
                let source = if let Some(&(_, sum_id)) = script_input_sums
                    .iter()
                    .find(|&&((node, port), _)| node == script_id && port == port_name)
                {
                    reads_only_prepass = false;
                    ScriptSource::Signal {
                        node: sum_id,
                        port: PortId::FIRST,
                    }
                } else {
                    let mut matching = graph.edges.iter().filter(|e| {
                        active.contains(&e.from.node)
                            && e.to.node == script_id
                            && e.to.port.as_str() == port_name
                    });
                    if let Some(edge) = matching.next() {
                        if matching.next().is_some() {
                            return Err(unsupported(script_id, "duplicate script input cable"));
                        }
                        let src_node = graph
                            .nodes
                            .iter()
                            .find(|n| n.id == edge.from.node)
                            .ok_or_else(|| unsupported(script_id, "script control input source"))?;
                        let outlet = authored_outlet(&src_node.definition, edge.from.port.as_str())
                            .ok_or_else(|| unsupported(script_id, "script control input port"))?;
                        if !is_prepass_signal_node(graph, src_node.id) {
                            reads_only_prepass = false;
                        }
                        ScriptSource::Signal {
                            node: core(src_node.id)?,
                            port: outlet,
                        }
                    } else {
                        ScriptSource::Constant(ParameterValue::ZERO)
                    }
                };
                bindings.push(ScriptBinding {
                    input: input.clone(),
                    source,
                });
            }
            SourceInput::AudioIn(channel) => {
                reads_only_prepass = false;
                let find_sum = |port: &str| {
                    script_input_sums
                        .iter()
                        .find(|&&((node, p), _)| node == script_id && p == port)
                        .map(|&(_, sum_id)| sum_id)
                };
                let find_single_edge =
                    |port: &str| -> Result<Option<&perty_project::graph::GraphEdge>> {
                        let mut matching = graph.edges.iter().filter(|e| {
                            active.contains(&e.from.node)
                                && e.to.node == script_id
                                && e.to.port.as_str() == port
                        });
                        let first = matching.next();
                        if first.is_some() && matching.next().is_some() {
                            return Err(unsupported(script_id, "duplicate script input cable"));
                        }
                        Ok(first)
                    };
                let (port_primary, preferred_channel) = match channel {
                    AudioInputChannel::Left => ("in_l", ScriptChannel::Left),
                    AudioInputChannel::Right => ("in_r", ScriptChannel::Right),
                };
                let source = if let Some(sum_id) = find_sum(port_primary).or_else(|| find_sum("in"))
                {
                    ScriptSource::AudioSignal {
                        node: sum_id,
                        port: PortId::FIRST,
                        layout: ChannelLayout::Mono,
                        channel: ScriptChannel::Left,
                    }
                } else {
                    let edge = match find_single_edge(port_primary)? {
                        Some(edge) => Some(edge),
                        None => find_single_edge("in")?,
                    };
                    if let Some(edge) = edge {
                        let src_node = graph
                            .nodes
                            .iter()
                            .find(|n| n.id == edge.from.node)
                            .ok_or_else(|| unsupported(script_id, "script audio input source"))?;
                        let outlet = authored_outlet(&src_node.definition, edge.from.port.as_str())
                            .ok_or_else(|| unsupported(script_id, "script audio input port"))?;
                        let stereo =
                            is_stereo_output_port(&src_node.definition, edge.from.port.as_str());
                        let (layout, ch) = if stereo {
                            (ChannelLayout::Stereo, preferred_channel)
                        } else {
                            (ChannelLayout::Mono, ScriptChannel::Left)
                        };
                        ScriptSource::AudioSignal {
                            node: core(src_node.id)?,
                            port: outlet,
                            layout,
                            channel: ch,
                        }
                    } else {
                        ScriptSource::Constant(ParameterValue::ZERO)
                    }
                };
                bindings.push(ScriptBinding {
                    input: input.clone(),
                    source,
                });
            }
            SourceInput::Module {
                module,
                instance,
                member,
            } => {
                let selector = ScriptModuleSelector::new(
                    ParameterKey::try_from(module.clone())
                        .map_err(|_| unsupported(script_id, "script binding selector"))?,
                    ScriptModuleInstance::new(*instance),
                    ParameterKey::try_from(member.clone())
                        .map_err(|_| unsupported(script_id, "script binding selector"))?,
                )
                .map_err(|_| unsupported(script_id, "script binding selector"))?;
                let target = def
                    .bindings()
                    .rows()
                    .iter()
                    .find(|row| row.selector == selector)
                    .map(|row| &row.target)
                    .ok_or_else(|| unsupported(script_id, "script binding"))?;
                let source = match target {
                    ScriptBindingTarget::Signal { node, port } => {
                        let src_node = graph
                            .nodes
                            .iter()
                            .find(|n| n.id == *node)
                            .ok_or_else(|| unsupported(script_id, "script binding target"))?;
                        let outlet = modulation_outlet(&src_node.definition, port.as_str())
                            .ok_or_else(|| unsupported(script_id, "script binding port"))?;
                        if !is_prepass_signal_node(graph, src_node.id) {
                            reads_only_prepass = false;
                        }
                        ScriptSource::Signal {
                            node: core(*node)?,
                            port: outlet,
                        }
                    }
                    ScriptBindingTarget::AudioSignal {
                        node,
                        port,
                        layout,
                        channel,
                    } => {
                        reads_only_prepass = false;
                        let src_node = graph
                            .nodes
                            .iter()
                            .find(|n| n.id == *node)
                            .ok_or_else(|| unsupported(script_id, "script binding target"))?;
                        let outlet = authored_outlet(&src_node.definition, port.as_str())
                            .ok_or_else(|| unsupported(script_id, "script binding port"))?;
                        let core_layout = match layout {
                            ScriptAudioLayout::Mono => ChannelLayout::Mono,
                            ScriptAudioLayout::Stereo => ChannelLayout::Stereo,
                        };
                        let core_channel = match channel {
                            ScriptAudioChannel::Mono | ScriptAudioChannel::Left => {
                                ScriptChannel::Left
                            }
                            ScriptAudioChannel::Right => ScriptChannel::Right,
                        };
                        ScriptSource::AudioSignal {
                            node: core(*node)?,
                            port: outlet,
                            layout: core_layout,
                            channel: core_channel,
                        }
                    }
                    ScriptBindingTarget::Parameter {
                        address,
                        layer,
                        representation,
                    } => {
                        if *representation != ScriptParameterRepresentation::Physical {
                            return Err(unsupported(
                                script_id,
                                "normalized descriptor script parameter",
                            ));
                        }
                        let (parameter, _, _) = modulation::resolve_parameter_target(
                            graph,
                            address.node(),
                            &address.selector(),
                            script_id,
                        )
                        .map_err(|_| unsupported(script_id, "script binding parameter"))?;
                        let found = graph.nodes.iter().find(|node| node.id == address.node());
                        let player = match found {
                            Some(node) => players.of(node, &address.selector()),
                            // A Script in a Mod Matrix.
                            None => Some(core(address.node())?),
                        };
                        ScriptSource::Parameter {
                            node: player
                                .ok_or_else(|| unsupported(script_id, "script binding target"))?,
                            parameter,
                            read: modulation::map_parameter_layer(*layer),
                        }
                    }
                    ScriptBindingTarget::Constant(constant) => {
                        ScriptSource::Constant(checked(ParameterValue::new(constant.as_f32()))?)
                    }
                };
                bindings.push(ScriptBinding {
                    input: input.clone(),
                    source,
                });
            }
            SourceInput::NoteField(_) | SourceInput::NoteInput(_) => {
                return Err(unsupported(script_id, "script source input"));
            }
        }
    }

    let program = prepared
        .bind(&mut identity, &bindings)
        .map_err(|diagnostics| Fault::ScriptCompilation {
            script: script_id,
            diagnostics,
        })?;
    let values = program
        .parameters()
        .iter()
        .filter_map(|parameter| {
            def.parameter_state()
                .value(ScriptParameterId::new(parameter.id.as_raw()))
                .map(|value| {
                    ParameterValue::new(value.as_f32())
                        .map(|value| (parameter.id, value))
                        .map_err(|_| unsupported(script_id, "script initial value"))
                })
        })
        .collect::<Result<Vec<_>>>()?;
    let program = program
        .with_initial_values(&values)
        .map_err(|_| unsupported(script_id, "script initial value"))?;
    Ok((program, reads_only_prepass))
}

#[cfg(test)]
mod tests;
