//! Native wire identities and labels for typed choice parameters.
use super::ParameterDomain;
use perty_core::{effects::*, filter::*, modulation::*, oscillator::*, sampler::*, sid::*};
use serde::Serialize;
use serde_json::Value;

/// Gives `$then` the choice types of `perty_core` that an editor shows.
macro_rules! with_choice_types {
    ($then:ident) => {
        $then!(
            AntiAliasMode,
            ChannelMode,
            ChaoticSystem,
            CompressorDetector,
            DelayMode,
            DistortionMode,
            EasingCurve,
            EqShape,
            FftSizeOption,
            FilterMode,
            FilterModel,
            FmAlgorithm,
            FmMode,
            FmWaveform,
            FrequencyShifterMode,
            GrainSource,
            GrainWindow,
            ImpulseResponse,
            KineticLoopMode,
            LaAttackType,
            LfoWaveform,
            MathAlgo,
            MechanicalNoiseType,
            NoiseType,
            PlayDirection,
            Polarity,
            ReverseGateMode,
            ReverseGateTrigger,
            SampleHoldMode,
            SampleHoldSource,
            SamplerPlayMode,
            SidClock,
            SidModel,
            SidQuality,
            SlewShape,
            SubOscOctave,
            SubOscWaveform,
            TuringScale,
            Waveform,
            WaveshaperCurve,
            WavetableSelect,
            WavetableWarp
        )
    };
}

type Choices = Vec<(Value, String)>;

/// One selectable value as an editor presents it.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct ChoiceOption {
    pub value: Value,
    pub label: String,
    pub help: Option<&'static str>,
}

fn options<T: Copy + Serialize>(
    items: &[T],
    name: fn(T) -> &'static str,
    help: fn(T) -> &'static str,
) -> Result<Vec<ChoiceOption>, serde_json::Error> {
    items
        .iter()
        .map(|&item| {
            Ok(ChoiceOption {
                value: serde_json::to_value(item)?,
                label: name(item).to_owned(),
                help: Some(help(item)),
            })
        })
        .collect()
}

fn encoded<T: Serialize + std::fmt::Debug>(items: &[T]) -> Result<Choices, serde_json::Error> {
    items
        .iter()
        .map(|item| Ok((serde_json::to_value(item)?, format!("{item:?}"))))
        .collect()
}

impl ParameterDomain {
    pub fn choices(&self) -> Result<Vec<(Value, String)>, serde_json::Error> {
        macro_rules! enums {
            ($($ty:ident),+) => {
                match self.authored_type {
                    $(stringify!($ty) => encoded(&$ty::ALL),)+
                    "TuringLength" => encoded(&[8_u8, 16]),
                    "bool" => encoded(&[false, true]),
                    _ => Ok(Vec::new()),
                }
            };
        }
        with_choice_types!(enums)
    }

    /// The choices with the domain type's own display names and descriptions.
    pub fn choice_options(&self) -> Result<Vec<ChoiceOption>, serde_json::Error> {
        macro_rules! named {
            ($($ty:ident),+) => {
                match self.authored_type {
                    $(stringify!($ty) => options(&$ty::ALL, $ty::name, $ty::description),)+
                    _ => Ok(self
                        .choices()?
                        .into_iter()
                        .map(|(value, label)| ChoiceOption { value, label, help: None })
                        .collect()),
                }
            };
        }
        with_choice_types!(named)
    }
}
