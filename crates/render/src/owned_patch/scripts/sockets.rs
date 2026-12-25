//! Script sockets and macro sources.
use super::*;

pub(in super::super) const ALL_MACROS: [MacroSource; 6] = [
    MacroSource::Velocity,
    MacroSource::NoteNumber,
    MacroSource::PolyAftertouch,
    MacroSource::ModWheel,
    MacroSource::Aftertouch,
    MacroSource::PitchBend,
];

pub(in super::super) const fn macro_index(source: MacroSource) -> usize {
    match source {
        MacroSource::Velocity => 0,
        MacroSource::NoteNumber => 1,
        MacroSource::PolyAftertouch => 2,
        MacroSource::ModWheel => 3,
        MacroSource::Aftertouch => 4,
        MacroSource::PitchBend => 5,
    }
}

pub(in super::super) const fn map_script_macro(source: symbols::Macro) -> MacroSource {
    match source {
        symbols::Macro::Velocity => MacroSource::Velocity,
        symbols::Macro::Note => MacroSource::NoteNumber,
        symbols::Macro::PolyAt => MacroSource::PolyAftertouch,
        symbols::Macro::ModWheel => MacroSource::ModWheel,
        symbols::Macro::Aftertouch => MacroSource::Aftertouch,
        symbols::Macro::PitchBend => MacroSource::PitchBend,
    }
}

pub(in super::super) fn macro_role_kind_scope(
    owner: LogicalInstrumentIdentity,
    source: MacroSource,
) -> (DerivedNodeRole, IrNodeKind, ExecutionScope) {
    match source {
        MacroSource::Velocity => (
            DerivedNodeRole::InstrumentNoteSource {
                owner,
                source: NoteSource::Velocity,
            },
            IrNodeKind::NoteSource {
                kind: NoteSource::Velocity,
            },
            ExecutionScope::Voice,
        ),
        MacroSource::NoteNumber => (
            DerivedNodeRole::InstrumentNoteSource {
                owner,
                source: NoteSource::NoteNumber,
            },
            IrNodeKind::NoteSource {
                kind: NoteSource::NoteNumber,
            },
            ExecutionScope::Voice,
        ),
        MacroSource::PolyAftertouch => (
            DerivedNodeRole::InstrumentNoteSource {
                owner,
                source: NoteSource::Pressure,
            },
            IrNodeKind::NoteSource {
                kind: NoteSource::Pressure,
            },
            ExecutionScope::Voice,
        ),
        MacroSource::ModWheel => (
            DerivedNodeRole::InstrumentController {
                owner,
                kind: ControllerKind::ModWheel,
            },
            IrNodeKind::Controller {
                kind: ControllerKind::ModWheel,
            },
            ExecutionScope::Channel(ChannelTag::new(0)),
        ),
        MacroSource::Aftertouch => (
            DerivedNodeRole::InstrumentController {
                owner,
                kind: ControllerKind::Aftertouch,
            },
            IrNodeKind::Controller {
                kind: ControllerKind::Aftertouch,
            },
            ExecutionScope::Channel(ChannelTag::new(0)),
        ),
        MacroSource::PitchBend => (
            DerivedNodeRole::InstrumentController {
                owner,
                kind: ControllerKind::PitchBend,
            },
            IrNodeKind::Controller {
                kind: ControllerKind::PitchBend,
            },
            ExecutionScope::Channel(ChannelTag::new(0)),
        ),
    }
}

pub(in super::super) fn validate_script_input_port(
    def: &ScriptDefinition,
    port: &str,
    domain: SignalDomain,
) -> bool {
    match def.domain() {
        ScriptDomain::Control => {
            domain == SignalDomain::Control && matches!(port, "in1" | "in2" | "in3" | "in4")
        }
        ScriptDomain::AudioMono => domain == SignalDomain::Audio && port == "in",
        ScriptDomain::AudioStereo => {
            domain == SignalDomain::Audio && matches!(port, "in" | "in_l" | "in_r")
        }
    }
}

pub(in super::super) fn is_stereo_output_port(def: &NodeDefinition, port: &str) -> bool {
    match def {
        NodeDefinition::StereoOutput(_) => port == "out",
        NodeDefinition::Script(script) => {
            script.domain() == ScriptDomain::AudioStereo && port == "out"
        }
        _ => false,
    }
}

pub(in super::super) fn is_prepass_signal_node(graph: &GraphDefinition, node_id: NodeId) -> bool {
    let Some(node) = graph.nodes.iter().find(|n| n.id == node_id) else {
        return false;
    };
    let kind_runs_ahead = matches!(
        node.definition,
        NodeDefinition::Lfo(_) | NodeDefinition::DriftGenerator(_)
    );
    kind_runs_ahead && !graph.edges.iter().any(|edge| edge.to.node == node_id)
}

/// Resolves a control/modulation outlet port, including virtual Mod Matrix / Script
/// outputs (`KineticModulator` `vel` / `acc`) that are not physical patch sockets.
pub(in super::super) fn modulation_outlet(def: &NodeDefinition, name: &str) -> Option<PortId> {
    match (def, name) {
        (NodeDefinition::KineticModulator(_), "vel") => Some(PortId::new(1)),
        (NodeDefinition::KineticModulator(_), "acc") => Some(PortId::new(2)),
        _ => authored_outlet(def, name),
    }
}
