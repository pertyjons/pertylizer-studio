//! Reset and creation share the same defaults. Only creation chooses new references.
use super::super::{PresetError, lfo};
use crate::{
    authoring::parameter_domains,
    automation::{AbsoluteTarget, TargetOwner},
    document::{AudioTap, AudioTapOwner, MidiChannelSelection, TapPosition},
    graph::NodeDefinition,
    identity::{BusId, ScriptStateId},
    mod_grid::{
        ModGridAudioTap, ModGridConfig as Mod, ModGridTarget, ModTransportSource,
        TargetRelativeDepth,
    },
    sampling::UnitValue,
    script_bindings::ScriptBindingTable,
    script_parameters::ScriptParameterState,
    scripts::{ScriptDefinition, ScriptDomain},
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
        cc: perty_core::midi::MidiCcNumber::MOD_WHEEL,
        channel: MidiChannelSelection::Omni {},
    }
}
fn target(target: ModGridTarget) -> Result<Mod, PresetError> {
    Ok(Mod::Target {
        target,
        amount: TargetRelativeDepth::try_from(0.25)?,
    })
}

fn module(definition: NodeDefinition) -> Mod {
    Mod::Module {
        definition: Box::new(definition),
    }
}
/// A module as a patch creates it, with the defaults of the parameter register
/// (supporting both scalar fields and fixed-length list fields such as MSEG segments and Mixer channels).
fn registered(variant: &'static str) -> Result<Mod, PresetError> {
    let mut config = serde_json::json!({});
    for field in parameter_domains::fields(variant) {
        for position in 0..field.entries() {
            let token = field
                .default_at(position)
                .ok_or(PresetError::Default(variant))?;
            let value: serde_json::Value = serde_json::from_str(token)?;
            let Some((list, member)) = field.path.split_once("/*") else {
                config[&field.path[1..]] = value;
                continue;
            };
            let list = &mut config[&list[1..]];
            if list.is_null() {
                *list = vec![serde_json::Value::Null; field.entries()].into();
            }
            let entry = &mut list[position];
            if let Some(member) = member.strip_prefix('/') {
                entry[member] = value;
            } else {
                *entry = value;
            }
        }
    }
    // Decode from text so native numeric types see the exact JSON tokens.
    let encoded = serde_json::json!({ variant: config }).to_string();
    Ok(module(serde_json::from_str(&encoded)?))
}

fn control_script() -> Result<Mod, PresetError> {
    let state = ScriptStateId::try_from(1_u64).map_err(|_| PresetError::Default("script"))?;
    Ok(module(NodeDefinition::Script(ScriptDefinition::new(
        ScriptDomain::Control,
        "# Control Script. Read in1..in4 and write out1..out4.\nout1 = in1\n"
            .to_owned()
            .into(),
        state,
        ScriptParameterState::empty(),
        ScriptBindingTable::empty(),
    ))))
}

/// The renderer plays every module here.
pub fn creation_presets(master: BusId) -> Result<[Mod; 22], PresetError> {
    Ok([
        module(NodeDefinition::Lfo(lfo::creation_preset()?)),
        registered("mseg")?,
        registered("drift_generator")?,
        registered("chaotic_osc")?,
        registered("mixer")?,
        registered("slew_limiter")?,
        registered("sample_hold")?,
        registered("clock_divider")?,
        registered("attenuverter")?,
        registered("euclidean")?,
        registered("random_gates")?,
        registered("turing_machine")?,
        registered("kinetic_modulator")?,
        registered("envelope_follower")?,
        registered("beat_detector")?,
        registered("pitch_tracker")?,
        control_script()?,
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
        Mod::Module { definition } => Mod::Module {
            definition: definition.clone(),
        },
    })
}
