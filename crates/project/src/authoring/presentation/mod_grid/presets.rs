//! Reset and creation share the same defaults. Only creation chooses new references.
use super::super::{PresetError, lfo};
use crate::{
    automation::{AbsoluteTarget, TargetOwner},
    document::{AudioTap, AudioTapOwner, TapPosition},
    graph::NodeDefinition,
    identity::BusId,
    mod_grid::{
        ModCombine, ModGridAudioTap, ModGridConfig as Mod, ModGridTarget, ModMidiCcVersion,
        ModMidiChannelSelection, ModTransportSource, TargetRelativeDepth,
    },
    sampling::UnitValue,
    values::ParameterKey,
};

fn macro_node() -> Mod {
    Mod::Macro {
        name: "Macro".into(),
        value: UnitValue::MIN,
    }
}
fn transport() -> Mod {
    Mod::Transport {
        source: ModTransportSource::BeatPhase,
    }
}
fn midi() -> Mod {
    Mod::MidiCc {
        version: ModMidiCcVersion,
        cc: perty_core::MidiCcNumber::MOD_WHEEL,
        channel: ModMidiChannelSelection::Omni {},
    }
}
fn target(target: ModGridTarget) -> Result<Mod, PresetError> {
    Ok(Mod::Target {
        target,
        amount: TargetRelativeDepth::try_from(0.25)?,
        combine: ModCombine::Add,
    })
}

pub fn creation_presets(master: BusId) -> Result<[Mod; 6], PresetError> {
    Ok([
        Mod::Module {
            definition: Box::new(NodeDefinition::Lfo(lfo::creation_preset()?)),
            seed: None,
        },
        macro_node(),
        transport(),
        midi(),
        Mod::AudioTap {
            source: ModGridAudioTap::Point(AudioTap {
                owner: AudioTapOwner::Bus(master),
                position: TapPosition::PostEffects,
            }),
        },
        target(ModGridTarget::Absolute(AbsoluteTarget {
            owner: TargetOwner::Bus(master),
            parameter: ParameterKey::try_from("volume".to_owned())?.into(),
        }))?,
    ])
}

pub(crate) fn reset(config: &Mod) -> Result<Mod, PresetError> {
    Ok(match config {
        Mod::Macro { .. } => macro_node(),
        Mod::Transport { .. } => transport(),
        Mod::MidiCc { .. } => midi(),
        Mod::Target {
            target: reference, ..
        } => target(reference.clone())?,
        Mod::AudioTap { .. } => config.clone(),
        Mod::Module { definition, .. } => Mod::Module {
            definition: definition.clone(),
            seed: None,
        },
    })
}
