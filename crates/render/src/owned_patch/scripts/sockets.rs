//! Script sockets and macro sources.
use super::*;

/// A value of the note, the keyboard or the transport that an instrument's rows and Scripts
/// share. One node supplies it to all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in super::super) enum SharedSource {
    Note(NoteSource),
    Controller(ControllerKind),
    Transport(TransportClockSource),
}

/// The nodes that supply the shared values of one instrument.
pub(in super::super) type SharedSources = BTreeMap<SharedSource, CoreNode>;

impl From<MacroSource> for SharedSource {
    fn from(source: MacroSource) -> Self {
        match source {
            MacroSource::Velocity => Self::Note(NoteSource::Velocity),
            MacroSource::NoteNumber => Self::Note(NoteSource::NoteNumber),
            MacroSource::PolyAftertouch => Self::Note(NoteSource::Pressure),
            MacroSource::ModWheel => Self::Controller(ControllerKind::ModWheel),
            MacroSource::Aftertouch => Self::Controller(ControllerKind::Aftertouch),
            MacroSource::PitchBend => Self::Controller(ControllerKind::PitchBend),
        }
    }
}

impl SharedSource {
    /// The shared value that a Script reads under this name. The rest of the names are its
    /// own: its rates, the start of its note and whether the song plays.
    pub(in super::super) const fn of_context(context: symbols::Context) -> Option<Self> {
        use symbols::Context;
        Some(match context {
            Context::Gate => Self::Note(NoteSource::Gate),
            Context::NoteHz => Self::Note(NoteSource::Frequency),
            Context::Beat => Self::Transport(TransportClockSource::PositionBeats),
            Context::BarPhase => Self::Transport(TransportClockSource::BarPhase),
            Context::Tempo => Self::Transport(TransportClockSource::BeatsPerMinute),
            Context::GateOn
            | Context::Age
            | Context::Cr
            | Context::Sr
            | Context::Playing
            | Context::FirstSample => return None,
        })
    }

    pub(in super::super) fn of_input(input: &SourceInput) -> Option<Self> {
        match input {
            SourceInput::Macro(source) => Some(map_script_macro(*source).into()),
            SourceInput::Context(context) => Self::of_context(*context),
            _ => None,
        }
    }

    /// The pitch arrives with the samples of a note, after the modulation is worked out.
    pub(in super::super) const fn runs_ahead(self) -> bool {
        !matches!(self, Self::Note(NoteSource::Frequency))
    }

    /// The node that supplies the value. `reader` is at fault when nothing can.
    pub(in super::super) fn node(
        self,
        owner: LogicalInstrumentIdentity,
        snapshot: &ProjectSnapshot,
        reader: NodeId,
    ) -> Result<(DerivedNodeRole, IrNodeKind, ExecutionScope)> {
        Ok(match self {
            Self::Note(source) => (
                DerivedNodeRole::InstrumentNoteSource { owner, source },
                IrNodeKind::NoteSource { kind: source },
                ExecutionScope::Voice,
            ),
            Self::Controller(kind) => (
                DerivedNodeRole::InstrumentController { owner, kind },
                IrNodeKind::Controller { kind },
                ExecutionScope::Channel(ChannelTag::new(0)),
            ),
            Self::Transport(source) => (
                DerivedNodeRole::InstrumentTransport { owner, source },
                transport_clock(&snapshot.document().data().transport, source)?
                    .ok_or_else(|| unsupported(reader, "the bar in a song that changes meter"))?,
                ExecutionScope::Global,
            ),
        })
    }
}

const fn map_script_macro(source: symbols::Macro) -> MacroSource {
    match source {
        symbols::Macro::Velocity => MacroSource::Velocity,
        symbols::Macro::Note => MacroSource::NoteNumber,
        symbols::Macro::PolyAt => MacroSource::PolyAftertouch,
        symbols::Macro::ModWheel => MacroSource::ModWheel,
        symbols::Macro::Aftertouch => MacroSource::Aftertouch,
        symbols::Macro::PitchBend => MacroSource::PitchBend,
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
