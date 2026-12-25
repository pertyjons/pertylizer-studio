//! Lowers Mod Grid modules and their sockets.
use super::*;

pub(super) fn lower_module_kind(
    snapshot: &ProjectSnapshot,
    definition: &NodeDefinition,
    seed: Option<perty_project::mod_grid::ModModuleSeed>,
    node_id: NodeId,
) -> Lowered<IrNodeKind> {
    if !matches!(
        definition,
        NodeDefinition::Lfo(_)
            | NodeDefinition::EnvelopeFollower(_)
            | NodeDefinition::Euclidean(_)
            | NodeDefinition::RandomGates(_)
            | NodeDefinition::TuringMachine(_)
            | NodeDefinition::KineticModulator(_)
    ) {
        return Err(ModGridRefusal::ModuleKind.into());
    }
    let data = snapshot.document().data();
    let synth_node = GraphNode {
        id: node_id,
        description: String::new(),
        definition: definition.clone(),
    };
    let mut kind = native_kinds::kind(&synth_node, Some(&data.transport))?
        .ok_or(ModGridRefusal::ModuleKind)?;
    match &mut kind {
        IrNodeKind::Lfo { seed: ir_seed, .. } => {
            if let Some(seed) = seed {
                *ir_seed = Some(perty_engine::ir::LfoSeed::from_identity(seed.as_u64()));
            }
        }
        IrNodeKind::Euclidean { settings } => {
            settings.tempo = clock_tempo(&data.transport, node_id)?;
        }
        IrNodeKind::RandomGates { settings } => {
            settings.tempo = clock_tempo(&data.transport, node_id)?;
            if let Some(seed) = seed {
                settings.seed = perty_engine::voice::VoiceNoiseSeed::from_identity(seed.as_u64());
            }
        }
        IrNodeKind::TuringMachine { settings } => {
            if seed.is_some() {
                return Err(ModGridRefusal::Seed.into());
            }
            settings.tempo = clock_tempo(&data.transport, node_id)?;
        }
        _ => {}
    }
    Ok(kind)
}

pub(super) fn module_outlet(config: &ModGridConfig, port: &str) -> Option<(PortId, SignalDomain)> {
    match config {
        ModGridConfig::Macro { .. }
        | ModGridConfig::Transport { .. }
        | ModGridConfig::MidiCc { .. }
        | ModGridConfig::AudioTap { .. } => {
            (port == "out").then_some((PortId::FIRST, SignalDomain::Control))
        }
        ModGridConfig::Module { definition, .. } => match (definition.as_ref(), port) {
            (NodeDefinition::Lfo(_), "out")
            | (NodeDefinition::EnvelopeFollower(_), "out")
            | (NodeDefinition::KineticModulator(_), "out") => {
                Some((PortId::FIRST, SignalDomain::Control))
            }
            (NodeDefinition::Euclidean(_), "gate") | (NodeDefinition::RandomGates(_), "gate") => {
                Some((PortId::FIRST, SignalDomain::Control))
            }
            (NodeDefinition::Euclidean(_), "accent") | (NodeDefinition::RandomGates(_), "cv") => {
                Some((PortId::new(1), SignalDomain::Control))
            }
            (NodeDefinition::TuringMachine(_), "pitch") => {
                Some((PortId::FIRST, SignalDomain::Control))
            }
            (NodeDefinition::TuringMachine(_), "gate") => {
                Some((PortId::new(1), SignalDomain::Control))
            }
            _ => None,
        },
        ModGridConfig::Target { .. } => None,
    }
}

pub(super) fn module_inlet(config: &ModGridConfig, port: &str) -> Option<(PortId, SignalDomain)> {
    match config {
        ModGridConfig::Module { definition, .. } => match (definition.as_ref(), port) {
            (NodeDefinition::Lfo(_), "retrigger") => Some((PortId::FIRST, SignalDomain::Control)),
            (NodeDefinition::Lfo(_), "rate_cv") => Some((PortId::new(1), SignalDomain::Control)),
            (
                NodeDefinition::Euclidean(_)
                | NodeDefinition::RandomGates(_)
                | NodeDefinition::TuringMachine(_),
                "clock",
            ) => Some((PortId::FIRST, SignalDomain::Control)),
            (NodeDefinition::KineticModulator(_), "trigger") => {
                Some((PortId::FIRST, SignalDomain::Control))
            }
            (NodeDefinition::KineticModulator(_), "duration_cv") => {
                Some((PortId::new(1), SignalDomain::Control))
            }
            (NodeDefinition::EnvelopeFollower(_), "in") => {
                Some((PortId::FIRST, SignalDomain::Audio))
            }
            _ => None,
        },
        _ => None,
    }
}
