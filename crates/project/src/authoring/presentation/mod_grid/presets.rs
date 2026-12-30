//! Reset and creation share the same defaults. Only creation chooses new references.
use super::super::{PresetError, lfo};
use crate::{
    authoring::parameter_domains,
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
        cc: perty_core::midi::MidiCcNumber::MOD_WHEEL,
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

fn module(definition: NodeDefinition) -> Mod {
    Mod::Module {
        definition: Box::new(definition),
        seed: None,
    }
}
/// A module as a patch creates it, with the defaults of the parameter register.
fn registered(variant: &'static str) -> Result<Mod, PresetError> {
    let mut body = serde_json::Map::new();
    for field in parameter_domains::fields(variant) {
        let missing = PresetError::Default(variant);
        // A path in several parts belongs to a list, which none of these modules has.
        let key = (field.path.strip_prefix('/')).filter(|key| !key.contains('/'));
        let (Some(key), Some(token)) = (key, field.default_value) else {
            return Err(missing);
        };
        body.insert(key.to_owned(), serde_json::from_str(token)?);
    }
    // Decode from text so native numeric types see the exact JSON tokens.
    let encoded = serde_json::json!({ variant: body }).to_string();
    Ok(module(serde_json::from_str(&encoded)?))
}

/// The renderer plays every module here.
pub fn creation_presets(master: BusId) -> Result<[Mod; 11], PresetError> {
    Ok([
        module(NodeDefinition::Lfo(lfo::creation_preset()?)),
        registered("euclidean")?,
        registered("random_gates")?,
        registered("turing_machine")?,
        registered("kinetic_modulator")?,
        registered("envelope_follower")?,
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
