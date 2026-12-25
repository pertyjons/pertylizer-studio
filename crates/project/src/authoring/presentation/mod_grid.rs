//! Grid-owned fields. A hosted module also retains its DSP register.
mod presets;
use super::{ModulePresentation, table::modules};
use crate::mod_grid::ModGridConfig;
pub use presets::creation_presets;
pub(crate) use presets::reset;

pub static MODULES: &[ModulePresentation] = modules! {
    Grid;
    "module" Utility "Hosted module" / "Module"
    "Runs a DSP module in a modulation grid." ["control"] {
        Advanced "Grid" {
            "grid_seed" "Grid seed" / "Seed" "Optional random seed for this module instance.";
        }
    }
    "macro" Modulator "Macro" / "Macro"
    "Provides a named modulation value." ["control"] {
        Primary "" {
            "name" "Macro name" / "Name" "Name shown for the macro.";
            "value" "Macro value" / "Value" "Normalized modulation value.";
        }
    }
    "transport" Modulator "Transport" / "Transport"
    "Reads a value from the song transport." ["time"] {
        Primary "" {
            "source" "Transport source" / "Source" "Choose the timing signal to read.";
        }
    }
    "midi_cc" Modulator "MIDI Controller" / "MIDI CC"
    "Reads MIDI control changes." ["controller"] {
        Primary "" {
            "cc" "Controller number" / "CC" "MIDI controller number from 0 to 127.";
            "channel" "Channel selection" / "Channel" "Listen to all channels or request a channel.";
        }
    }
    "audio_tap" Modulator "Audio Tap" / "Audio Tap"
    "Reads a signal from a project audio source." ["audio"] {
        Primary "" {
            "source" "Audio source" / "Source" "Project audio tap to monitor.";
        }
    }
    "target" Output "Modulation Target" / "Target"
    "Applies modulation to a project parameter." ["destination"] {
        Primary "" {
            "target" "Target parameter" / "Target" "Project parameter to modulate.";
            "amount" "Relative depth" / "Depth" "Modulation depth relative to the target.";
            "combine" "Combine mode" / "Mode" "How to combine modulation with the target value.";
        }
    }
};

pub fn module(config: &ModGridConfig) -> Option<&'static ModulePresentation> {
    let variant = match config {
        ModGridConfig::Module { .. } => "module",
        ModGridConfig::Macro { .. } => "macro",
        ModGridConfig::Transport { .. } => "transport",
        ModGridConfig::MidiCc { .. } => "midi_cc",
        ModGridConfig::AudioTap { .. } => "audio_tap",
        ModGridConfig::Target { .. } => "target",
    };
    MODULES.iter().find(|m| m.variant == variant)
}
