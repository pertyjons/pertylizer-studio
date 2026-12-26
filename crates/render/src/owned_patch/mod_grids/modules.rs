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

/// The outputs of a grid module. Every one of them is a control signal.
pub(super) fn module_outlets(config: &ModGridConfig) -> &'static [(&'static str, PortId)] {
    const OUT: &[(&str, PortId)] = &[("out", PortId::FIRST)];
    const EUCLIDEAN: &[(&str, PortId)] = &[("gate", PortId::FIRST), ("accent", PortId::new(1))];
    const RANDOM: &[(&str, PortId)] = &[("gate", PortId::FIRST), ("cv", PortId::new(1))];
    const TURING: &[(&str, PortId)] = &[("pitch", PortId::FIRST), ("gate", PortId::new(1))];
    match config {
        ModGridConfig::Macro { .. }
        | ModGridConfig::Transport { .. }
        | ModGridConfig::MidiCc { .. }
        | ModGridConfig::AudioTap { .. } => OUT,
        ModGridConfig::Module { definition, .. } => match definition.as_ref() {
            NodeDefinition::Lfo(_)
            | NodeDefinition::EnvelopeFollower(_)
            | NodeDefinition::KineticModulator(_) => OUT,
            NodeDefinition::Euclidean(_) => EUCLIDEAN,
            NodeDefinition::RandomGates(_) => RANDOM,
            NodeDefinition::TuringMachine(_) => TURING,
            _ => &[],
        },
        ModGridConfig::Target { .. } => &[],
    }
}

pub(super) fn module_outlet(config: &ModGridConfig, port: &str) -> Option<(PortId, SignalDomain)> {
    module_outlets(config)
        .iter()
        .find_map(|(name, id)| (*name == port).then_some((*id, SignalDomain::Control)))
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
