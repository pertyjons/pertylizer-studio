//! What an editor says about a module: its name and category, and for each
//! field a label, a short caption, a description and the group it belongs to.
//! Limits, units and defaults stay in the field register.
use crate::{graph::NodeDefinition, identity::NodeId, scripts::ScriptDomain};
use thiserror::Error;

mod effects;
pub mod filter;
mod generators;
pub mod grid_ports;
pub mod lfo;
pub mod mod_grid;
mod modulators;
pub mod note_grid;
mod ports;
mod processors;
mod table;

/// How a card, a menu and a message all name one module.
#[must_use]
pub fn node_title(short_name: &str, node: NodeId) -> String {
    format!("{short_name} · {}", node.as_u64())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Category {
    Oscillator,
    Sampler,
    Filter,
    Envelope,
    Modulator,
    Spatial,
    Mixer,
    Effect,
    Utility,
    Analysis,
    Output,
}

impl Category {
    pub const ALL: [Self; 11] = [
        Self::Oscillator,
        Self::Sampler,
        Self::Filter,
        Self::Envelope,
        Self::Modulator,
        Self::Spatial,
        Self::Mixer,
        Self::Effect,
        Self::Utility,
        Self::Analysis,
        Self::Output,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Oscillator => "Oscillator",
            Self::Sampler => "Sampler",
            Self::Filter => "Filter",
            Self::Envelope => "Envelope",
            Self::Modulator => "Modulator",
            Self::Spatial => "Spatial",
            Self::Mixer => "Mixer",
            Self::Effect => "Effect",
            Self::Utility => "Utility",
            Self::Analysis => "Analysis",
            Self::Output => "Output",
        }
    }

    /// The branch of a module browser the category belongs to.
    #[must_use]
    pub const fn branch(self) -> &'static str {
        match self {
            Self::Oscillator | Self::Sampler => "Generators",
            Self::Envelope | Self::Modulator => "Modulators",
            Self::Filter | Self::Spatial | Self::Mixer | Self::Effect | Self::Utility => {
                "Processors"
            }
            Self::Analysis | Self::Output => "Outputs",
        }
    }
}

/// How prominent a group is. Advanced groups may start closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Primary,
    Advanced,
}

/// A field's text. An array's fields share one entry, `segments/*/time`.
#[derive(Debug)]
#[must_use]
pub struct FieldText {
    pub key: &'static str,
    pub label: &'static str,
    /// For a card, where the group's title supplies the context.
    pub caption: &'static str,
    pub description: &'static str,
}

/// Fields shown together, in order. A group without a title opens the card.
#[derive(Debug)]
#[must_use]
pub struct Group {
    pub title: &'static str,
    pub tier: Tier,
    pub fields: &'static [FieldText],
}

/// Static type information, available before creating a project instance.
#[derive(Debug)]
#[must_use]
pub struct ModulePresentation {
    pub variant: &'static str,
    pub name: &'static str,
    pub short_name: &'static str,
    pub description: &'static str,
    pub category: Category,
    /// Destination for Add Module on an instrument. Grid entries have no
    /// instrument destination. Existing graphs keep their authored placement.
    pub instrument_graph: Option<super::operations::InstrumentGraph>,
    pub tags: &'static [&'static str],
    pub groups: &'static [Group],
}

/// Where a field's text was found.
#[must_use]
pub struct Placed {
    pub group: usize,
    /// The position among all of the module's entries.
    pub order: usize,
    pub text: &'static FieldText,
}

impl ModulePresentation {
    /// The text for a field address, `/attack` or `/segments/2/time`.
    #[must_use]
    pub fn field(&self, path: &str) -> Option<Placed> {
        let key = path.trim_start_matches('/');
        let mut order = 0;
        for (group, entry) in self.groups.iter().enumerate() {
            for text in entry.fields {
                if matches_address(text.key, key) {
                    return Some(Placed { group, order, text });
                }
                order += 1;
            }
        }
        None
    }
}

fn matches_address(pattern: &str, key: &str) -> bool {
    let mut pattern = pattern.split('/');
    let mut key = key.split('/');
    loop {
        match (pattern.next(), key.next()) {
            (None, None) => return true,
            (Some("*"), Some(_)) => {}
            (Some(expected), Some(part)) if expected == part => {}
            _ => return false,
        }
    }
}

/// Every DSP module type with a presentation. Note Grid has its own catalogue.
pub fn modules() -> impl Iterator<Item = &'static ModulePresentation> {
    [
        generators::MODULES,
        modulators::MODULES,
        processors::MODULES,
        effects::MODULES,
    ]
    .into_iter()
    .flatten()
}

/// The presentation of a native node variant.
#[must_use]
pub fn module(variant: &str) -> Option<&'static ModulePresentation> {
    modules().find(|module| module.variant == variant)
}

/// The presentation of a node's type.
pub fn module_type(
    node: &NodeDefinition,
) -> Result<Option<&'static ModulePresentation>, super::parameter_fields::FieldError> {
    let variant = super::parameter_fields::ParameterOwner::Native(node).variant()?;
    Ok(module(&variant))
}

/// Type of port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PortType {
    /// Audio signal (typically -1 to +1).
    Audio,
    /// Control signal (typically 0 to 1 or -1 to +1).
    Control,
    /// Gate/trigger signal (0 or 1).
    Gate,
    /// MIDI data.
    Midi,
}

impl PortType {
    /// Every signal type in stable catalog order.
    pub const ALL: [Self; 4] = [Self::Audio, Self::Control, Self::Gate, Self::Midi];

    /// Stable lowercase identifier used by schemas and discovery.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::Control => "control",
            Self::Gate => "gate",
            Self::Midi => "midi",
        }
    }

    /// Canonical port-compatibility contract: whether a signal leaving an
    /// output port of `self` may drive an input port of type `dest`.
    #[must_use]
    pub fn can_drive(self, dest: Self) -> bool {
        matches!(
            (self, dest),
            (Self::Audio, Self::Audio)
                | (Self::Audio, Self::Control)
                | (Self::Control, Self::Audio)
                | (Self::Control, Self::Control)
                | (Self::Control, Self::Gate)
                | (Self::Gate, Self::Gate)
                | (Self::Gate, Self::Control)
                | (Self::Midi, Self::Midi)
        )
    }
}

impl std::fmt::Display for PortType {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.id())
    }
}

/// Direction of a port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PortDirection {
    Input,
    Output,
}

impl PortDirection {
    /// Stable lowercase identifier used by descriptor catalogs.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Input => "input",
            Self::Output => "output",
        }
    }
}

/// Value semantics for a module port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PortValueDomain {
    /// Any finite audio sample; nominal linear amplitude is -1 to +1.
    Audio,
    /// Any finite control value with no narrower universal nominal range.
    Control,
    /// Any finite normalized control value; nominal range is 0 to 1.
    Unipolar,
    /// Any finite normalized control value; nominal range is -1 to +1.
    Bipolar,
    /// Any finite gate value, thresholded at 0.5; conventional values are 0/1.
    Gate,
    /// Pitch measured in octaves (+1 doubles frequency); per-module clamped.
    Octaves,
    /// Pitch measured in semitones (+12 doubles frequency); per-module clamped.
    Semitones,
    /// Any finite additive offset in SID frequency-register units.
    SidFrequencyRegisterOffset,
    /// Any finite additive offset in SID pulse-width-register units.
    SidPulseWidthRegisterOffset,
    /// MIDI channel/system messages rather than numeric sample values.
    Midi,
}

impl PortValueDomain {
    /// Stable lowercase identifier used by descriptor catalogs.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::Control => "control",
            Self::Unipolar => "unipolar",
            Self::Bipolar => "bipolar",
            Self::Gate => "gate",
            Self::Octaves => "octaves",
            Self::Semitones => "semitones",
            Self::SidFrequencyRegisterOffset => "sid_frequency_register_offset",
            Self::SidPulseWidthRegisterOffset => "sid_pulse_width_register_offset",
            Self::Midi => "midi",
        }
    }
}

/// The three-letter YAMS lexical module prefix for a native node variant name.
#[must_use]
pub fn script_module_prefix(variant: &str) -> Option<&'static str> {
    Some(match variant {
        "oscillator" => "osc",
        "math_oscillator" => "mth",
        "sub_oscillator" => "sub",
        "noise" => "nse",
        "filter" => "flt",
        "envelope" => "env",
        "lfo" => "lfo",
        "amplifier" => "amp",
        "mixer" => "mix",
        "stereo_output" => "out",
        "delay" => "dly",
        "reverb" => "rev",
        "distortion" => "dst",
        "chorus" => "chr",
        "phaser" => "phs",
        "flanger" => "fln",
        "compressor" => "cmp",
        "eq" => "equ",
        "waveshaper" => "wsh",
        "oscilloscope" => "scp",
        "level_meter" => "mtr",
        "spectrum_analyzer" => "spa",
        "mod_matrix" => "mmx",
        "ring_mod" => "rng",
        "envelope_follower" => "efl",
        "wavetable_oscillator" | "wavetable_osc" => "wtb",
        "mseg" => "msg",
        "additive_osc" => "add",
        "bbd_delay" => "bbd",
        "mid_side" => "mds",
        "limiter" => "lmt",
        "euclidean" => "euc",
        "turing_machine" => "tur",
        "random_gates" => "rgt",
        "keyboard_panner" => "kbp",
        "body_resonance" => "bdy",
        "mechanical_noise" => "mec",
        "granular_osc" => "grn",
        "convolver" => "cnv",
        "phase_vocoder" => "pvc",
        "kinetic_modulator" => "kin",
        "signal_monitor" => "smn",
        "frequency_shifter" => "fsf",
        "vector_mixer" => "vec",
        "la_synth" => "las",
        "pitch_tracker" => "ptr",
        "ensemble_chorus" => "enc",
        "shimmer_reverb" => "shr",
        "granular_fx" => "gfx",
        "spectral_blur" => "sbl",
        "modal_resonator" => "mdr",
        "reverse_gate_reverb" => "rgr",
        "fractal_osc" => "frc",
        "sampler" => "sam",
        "audio_input" => "ain",
        "audio_utility" => "utl",
        "noise_gate" => "gat",
        "slew_limiter" => "slw",
        "sample_hold" => "snh",
        "clock_divider" => "cdv",
        "attenuverter" => "atv",
        "ladder_filter" => "ldr",
        "drift_generator" => "drf",
        "chaotic_osc" => "cha",
        "formant_filter" => "fmt",
        "comb_filter" => "cmb",
        "fm_synth" => "fms",
        "fooglers" => "fog",
        "beat_detector" => "btd",
        "pad_synth" => "pad",
        "am_formant" => "amf",
        "tilt_eq" => "teq",
        "univibe" => "uvb",
        "crossover_splitter" => "cxo",
        "vocoder" => "vcd",
        "transient_shaper" => "tsh",
        "voice_synth" => "vox",
        "vocal_tract" => "vtr",
        "fof" => "fof",
        "script" => "scr",
        "audio_script" => "asc",
        "sid_oscillator" => "sid",
        "spatial_panner" => "spp",
        _ => return None,
    })
}

/// A socket of a module type, in display order. A project may hold a cable on
/// a socket that a renderer cannot execute; the socket still means this.
#[derive(Debug)]
#[must_use]
pub struct PortPresentation {
    pub key: &'static str,
    pub name: &'static str,
    pub short_name: &'static str,
    pub description: &'static str,
    pub direction: PortDirection,
    pub signal: PortType,
    /// The values the socket expects or produces.
    pub domain: PortValueDomain,
    /// The field an input modulates, `/cutoff`.
    pub parameter: Option<&'static str>,
}

/// The sockets of a native node variant. Empty for a type without sockets,
/// such as an insert effect that runs in chain order.
#[must_use]
pub fn ports(variant: &str) -> &'static [PortPresentation] {
    ports::PORTS
        .iter()
        .find(|(name, _)| *name == variant)
        .map_or(&[], |(_, ports)| ports)
}

/// The sockets of a Script.
#[must_use]
pub fn script_ports(domain: ScriptDomain) -> &'static [PortPresentation] {
    ports(match domain {
        ScriptDomain::Control => "script",
        ScriptDomain::AudioMono => "script/audio_mono",
        ScriptDomain::AudioStereo => "script/audio_stereo",
    })
}

/// The sockets of one module.
pub fn node_ports(
    definition: &NodeDefinition,
) -> Result<&'static [PortPresentation], super::parameter_fields::FieldError> {
    Ok(match definition {
        NodeDefinition::Script(script) => script_ports(script.domain()),
        _ => ports(&super::parameter_fields::ParameterOwner::Native(definition).variant()?),
    })
}

/// The socket that a saved port name means. `out1` is the other name of a Script's `out`.
#[must_use]
pub fn socket_key(port: &str) -> &str {
    if port == "out1" { "out" } else { port }
}

/// Every variant with sockets, and its sockets.
pub fn all_ports() -> impl Iterator<Item = (&'static str, &'static [PortPresentation])> {
    ports::PORTS.iter().copied()
}

/// A single-voice sine source for creating an authored audio chain.
pub fn oscillator_preset() -> Result<crate::graph::OscillatorDefinition, PresetError> {
    use perty_core::{
        oscillator::{AntiAliasMode, FmMode, Waveform},
        units::{Cents, Gain, Hertz, Seconds, Semitones},
    };
    Ok(crate::graph::OscillatorDefinition {
        waveform: Waveform::Sine,
        frequency: Hertz::A4.try_into()?,
        detune: Cents::ZERO.try_into()?,
        octave: Semitones::ZERO.try_into()?,
        pulse_width: 0.5.try_into()?,
        level: Gain::new(0.5)
            .map_err(|_| crate::values::ValueError::Range)?
            .try_into()?,
        phase: 0.0.try_into()?,
        fm_mode: FmMode::Exponential,
        fm_amount: 1.0.try_into()?,
        unison_voices: 1.try_into()?,
        unison_detune: Cents::new(10.)
            .map_err(|_| crate::values::ValueError::Range)?
            .try_into()?,
        unison_spread: 0.5.try_into()?,
        unison_phase_random: 0.0.try_into()?,
        cross_mod_amount: 0.0.try_into()?,
        anti_alias: AntiAliasMode::PolyBlep,
        glide_time: Seconds::ZERO.try_into()?,
    })
}

#[derive(Debug, Error)]
pub enum PresetError {
    #[error(transparent)]
    Value(#[from] crate::values::ValueError),
    #[error(transparent)]
    Sampling(#[from] crate::sampling::SamplingError),
    #[error("{0} has a parameter without a usable default")]
    Default(&'static str),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

#[cfg(test)]
mod tests;
