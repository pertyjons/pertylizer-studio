//! Runtime-local glyphs from Pertylizer Font 1.430.
//! Codepoints follow assets/icons/codepoints.json in the font repository.
mod script;
mod tools;
use pert_ui::{FontData, Icon, IconGlyph, Runtime, RuntimeError, ToolEdge, ToolWindowOptionIcons};
use perty_project::authoring::presentation::Category;
use std::rc::Rc;

// The font aliases FONT_FAMILY and match_case to the same Aa symbol.
const FONT_FAMILY: char = '\u{E190}';

pub(crate) struct Icons {
    pub(crate) tools: tools::ToolIcons,
    pub(crate) script: script::ScriptIcons,
    pub(crate) zoom_actual_size: IconGlyph,
    pub(crate) theme_light: IconGlyph,
    pub(crate) theme_dark: IconGlyph,
    pub(crate) density_compact: IconGlyph,
    pub(crate) density_standard: IconGlyph,
    pub(crate) density_comfortable: IconGlyph,
    pub(crate) modulation_source: IconGlyph,
    pub(crate) utility: IconGlyph,
    pub(crate) font_family: IconGlyph,
    modules: std::collections::BTreeMap<&'static str, IconGlyph>,
    pub(crate) auto_arrange: IconGlyph,
    pub(crate) panic: IconGlyph,
    pub(crate) headphones: IconGlyph,
    pub(crate) sustain_pedal: IconGlyph,
    pub(crate) metronome: IconGlyph,
    pub(crate) time_signature: IconGlyph,
    pub(crate) timeline_marker: IconGlyph,
    pub(crate) master_track: IconGlyph,
    pub(crate) home: IconGlyph,
    pub(crate) patch_cable: IconGlyph,
    pub(crate) arrangement: IconGlyph,
    pub(crate) mixer: IconGlyph,
    pub(crate) note_fx: IconGlyph,
    pub(crate) mod_graph: IconGlyph,
    pub(crate) sampler: IconGlyph,
    pub(crate) sample_import: IconGlyph,
    pub(crate) sample_map: IconGlyph,
    pub(crate) inspector: IconGlyph,
    pub(crate) waveform_time: IconGlyph,
    pub(crate) signal_source: IconGlyph,
    pub(crate) mixer_tap: IconGlyph,
    pub(crate) render_note: IconGlyph,
    pub(crate) analysis_overview: IconGlyph,
    pub(crate) audio_capture: IconGlyph,
    pub(crate) spectrogram: IconGlyph,
    pub(crate) goniometer: IconGlyph,
    pub(crate) audio_analyze: IconGlyph,
    pub(crate) project: IconGlyph,
    pub(crate) pad_synth: IconGlyph,
    pub(crate) instrument_drums: IconGlyph,
    pub(crate) arpeggiator: IconGlyph,
    pub(crate) effects: IconGlyph,
    pub(crate) synth_module: IconGlyph,
    pub(crate) instrument_bass: IconGlyph,
    pub(crate) instrument_lead: IconGlyph,
    pub(crate) palette: IconGlyph,

    pub(crate) piano: IconGlyph,
    pub(crate) zoom_in: IconGlyph,
    pub(crate) zoom_out: IconGlyph,
    pub(crate) piano_roll: IconGlyph,
    pub(crate) note_history: IconGlyph,
    pub(crate) terminal_box: IconGlyph,
    pub(crate) sidebar_left: IconGlyph,
    /// The rows that move a panel, in its header menu and on its stripe.
    pub(crate) panel_options: ToolWindowOptionIcons,
    pub(crate) reset_default: IconGlyph,
    pub(crate) follow_selection: IconGlyph,
    pub(crate) auto_open: IconGlyph,
    pub(crate) pin: IconGlyph,
    pub(crate) note_list: IconGlyph,
}

impl Icons {
    pub(crate) fn category(&self, category: Category) -> IconGlyph {
        match category {
            Category::Oscillator => self.module("oscillator"),
            Category::Sampler => self.sampler.clone(),
            Category::Filter => self.module("filter"),
            Category::Envelope => self.module("envelope"),
            Category::Modulator => self.modulation_source.clone(),
            Category::Spatial => self.module("spatial_panner"),
            Category::Mixer => self.mixer.clone(),
            Category::Effect => self.effects.clone(),
            Category::Utility => self.utility.clone(),
            Category::Analysis => self.audio_analyze.clone(),
            Category::Output => self.module("stereo_output"),
            _ => self.synth_module.clone(),
        }
    }

    pub(crate) fn module(&self, variant: &str) -> IconGlyph {
        let kind = if variant.starts_with("sampler/") {
            "sampler"
        } else {
            variant
                .strip_prefix("note/")
                .or_else(|| variant.strip_prefix("mod/"))
                .unwrap_or(variant)
        };
        self.modules.get(kind).unwrap_or(&self.synth_module).clone()
    }

    pub(crate) fn register(ui: &Runtime) -> Result<Rc<Self>, RuntimeError> {
        let fonts = ui.fonts();
        let face = fonts.register(FontData::from_static(include_bytes!(
            "../assets/pertylizer-font/pertylizer-font.ttf"
        )))?;
        let glyph = |code| fonts.icon_glyph(face.clone(), code);
        let icons = Rc::new(Self {
            tools: tools::ToolIcons::register(glyph)?,
            script: script::ScriptIcons::register(glyph)?,
            modules: MODULES
                .iter()
                .map(|&(name, code)| Ok((name, glyph(code)?)))
                .collect::<Result<_, RuntimeError>>()?,
            zoom_actual_size: glyph('\u{E198}')?,
            theme_light: glyph('\u{E199}')?,
            theme_dark: glyph('\u{E19A}')?,
            density_compact: glyph('\u{E19B}')?,
            density_standard: glyph('\u{E19C}')?,
            density_comfortable: glyph('\u{E19D}')?,
            modulation_source: glyph('\u{E0B5}')?,
            utility: glyph('\u{E0D9}')?,
            font_family: glyph(FONT_FAMILY)?,
            auto_arrange: glyph('\u{E1A1}')?,
            panic: glyph('\u{E0B4}')?,
            headphones: glyph('\u{E054}')?,
            sustain_pedal: glyph('\u{E165}')?,
            metronome: glyph('\u{E060}')?,
            time_signature: glyph('\u{E18F}')?,
            timeline_marker: glyph('\u{E06F}')?,
            master_track: glyph('\u{E04B}')?,
            home: glyph('\u{E0C2}')?,
            patch_cable: glyph('\u{E134}')?,
            arrangement: glyph('\u{E070}')?,
            mixer: glyph('\u{E043}')?,
            note_fx: glyph('\u{E125}')?,
            mod_graph: glyph('\u{E0D7}')?,
            sampler: glyph('\u{E006}')?,
            sample_import: glyph('\u{E0E2}')?,
            sample_map: glyph('\u{E1A7}')?,
            inspector: glyph('\u{E1A8}')?,
            waveform_time: glyph('\u{E1A5}')?,
            signal_source: glyph('\u{E0BA}')?,
            mixer_tap: glyph('\u{E1A3}')?,
            render_note: glyph('\u{E1A2}')?,
            analysis_overview: glyph('\u{E1A4}')?,
            audio_capture: glyph('\u{E1A6}')?,
            spectrogram: glyph('\u{E15A}')?,
            goniometer: glyph('\u{E07F}')?,
            audio_analyze: glyph('\u{E0C0}')?,
            project: glyph('\u{E08C}')?,
            pad_synth: glyph('\u{E116}')?,
            instrument_drums: glyph('\u{E1A0}')?,
            arpeggiator: glyph('\u{E06D}')?,
            effects: glyph('\u{E0D8}')?,
            synth_module: glyph('\u{E0CC}')?,
            instrument_bass: glyph('\u{E19E}')?,
            instrument_lead: glyph('\u{E19F}')?,
            palette: glyph('\u{E099}')?,

            piano: glyph('\u{E064}')?,
            zoom_in: glyph('\u{E0D1}')?,
            zoom_out: glyph('\u{E0D2}')?,
            piano_roll: glyph('\u{E065}')?,
            note_history: glyph('\u{E195}')?,
            terminal_box: glyph('\u{E096}')?,
            sidebar_left: glyph('\u{E10B}')?,
            panel_options: ToolWindowOptionIcons::new()
                .with_move_submenu(glyph('\u{E1AC}')?)
                .with_overlay(glyph('\u{E1AD}')?)
                .with_edge(ToolEdge::Top, glyph('\u{E1AB}')?)
                .with_edge(ToolEdge::Left, glyph('\u{E10B}')?)
                .with_edge(ToolEdge::Right, glyph('\u{E10C}')?)
                .with_edge(ToolEdge::Bottom, glyph('\u{E10D}')?)
                .with_dock(glyph('\u{E1AA}')?)
                .with_float(glyph('\u{E1A9}')?)
                .with_window(Icon::OpenInNew),
            reset_default: glyph('\u{E16D}')?,
            follow_selection: glyph('\u{E196}')?,
            auto_open: glyph('\u{E197}')?,
            pin: glyph('\u{E0C3}')?,
            note_list: glyph('\u{E194}')?,
        });
        let overrides = ROLES
            .iter()
            .map(|&(role, code)| Ok((role, glyph(code)?)))
            .collect::<Result<Vec<_>, RuntimeError>>()?;
        ui.icons().set_overrides(overrides)?;
        Ok(icons)
    }
}

const MODULES: &[(&str, char)] = &[
    ("additive_osc", '\u{E005}'),
    ("am_formant", '\u{E117}'),
    ("amplifier", '\u{E022}'),
    ("arpeggiator", '\u{E06D}'),
    ("audio_input", '\u{E009}'),
    ("audio_tap", '\u{E0E3}'),
    ("bbd_delay", '\u{E034}'),
    ("beat_detector", '\u{E115}'),
    ("body_resonance", '\u{E0CF}'),
    ("chaotic_osc", '\u{E112}'),
    ("chord", '\u{E069}'),
    ("chorus", '\u{E038}'),
    ("compressor", '\u{E01D}'),
    ("convolver", '\u{E0CD}'),
    ("crossover_splitter", '\u{E11A}'),
    ("delay", '\u{E033}'),
    ("distortion", '\u{E03C}'),
    ("drift_generator", '\u{E111}'),
    ("ensemble_chorus", '\u{E0D4}'),
    ("envelope", '\u{E027}'),
    ("envelope_follower", '\u{E028}'),
    ("eq", '\u{E01B}'),
    ("euclidean", '\u{E02E}'),
    ("filter", '\u{E014}'),
    ("flanger", '\u{E039}'),
    ("fof", '\u{E11E}'),
    ("fooglers", '\u{E114}'),
    ("formant_filter", '\u{E113}'),
    ("fractal_osc", '\u{E008}'),
    ("frequency_shifter", '\u{E030}'),
    ("granular_fx", '\u{E121}'),
    ("granular_osc", '\u{E007}'),
    ("humanize", '\u{E06C}'),
    ("keyboard_panner", '\u{E032}'),
    ("kinetic_modulator", '\u{E02D}'),
    ("la_synth", '\u{E10F}'),
    ("ladder_filter", '\u{E01A}'),
    ("level_meter", '\u{E07D}'),
    ("lfo", '\u{E026}'),
    ("limiter", '\u{E01E}'),
    ("macro", '\u{E0FE}'),
    ("math_oscillator", '\u{E001}'),
    ("mechanical_noise", '\u{E00C}'),
    ("mid_side", '\u{E025}'),
    ("midi_cc", '\u{E161}'),
    ("mixer", '\u{E043}'),
    ("mod_matrix", '\u{E02A}'),
    ("modal_resonator", '\u{E0CE}'),
    ("module", '\u{E0CC}'),
    ("mseg", '\u{E029}'),
    ("noise", '\u{E003}'),
    ("note_lfo", '\u{E026}'),
    ("oscillator", '\u{E000}'),
    ("oscilloscope", '\u{E07C}'),
    ("pad_synth", '\u{E116}'),
    ("phase_vocoder", '\u{E03E}'),
    ("phaser", '\u{E03A}'),
    ("pitch_tracker", '\u{E110}'),
    ("probability_gate", '\u{E12F}'),
    ("random_gates", '\u{E02F}'),
    ("ratchet", '\u{E14B}'),
    ("reverb", '\u{E035}'),
    ("reverse_gate_reverb", '\u{E037}'),
    ("ring_mod", '\u{E02C}'),
    ("sampler", '\u{E006}'),
    ("scale_quantize", '\u{E130}'),
    ("script", '\u{E0D5}'),
    ("shimmer_reverb", '\u{E036}'),
    ("sid_oscillator", '\u{E11F}'),
    ("signal_monitor", '\u{E080}'),
    ("spatial_panner", '\u{E120}'),
    ("spectral_blur", '\u{E03F}'),
    ("spectrum_analyzer", '\u{E07E}'),
    ("step_lfo", '\u{E066}'),
    ("stereo_output", '\u{E04F}'),
    ("sub_oscillator", '\u{E002}'),
    ("target", '\u{E0B6}'),
    ("tilt_eq", '\u{E118}'),
    ("transient_shaper", '\u{E023}'),
    ("transport", '\u{E056}'),
    ("turing_machine", '\u{E031}'),
    ("univibe", '\u{E119}'),
    ("vector_mixer", '\u{E10E}'),
    ("vocal_tract", '\u{E11D}'),
    ("vocoder", '\u{E11B}'),
    ("voice_synth", '\u{E11C}'),
    ("waveshaper", '\u{E0D3}'),
    ("wavetable_oscillator", '\u{E004}'),
];

const ROLES: &[(Icon, char)] = &[
    (Icon::Close, '\u{E083}'),
    (Icon::Settings, '\u{E090}'),
    (Icon::ChevronDown, '\u{E0AB}'),
    (Icon::ChevronUp, '\u{E0AA}'),
    (Icon::ChevronLeft, '\u{E0AC}'),
    (Icon::ChevronRight, '\u{E0AD}'),
    (Icon::Check, '\u{E0F0}'),
    (Icon::Save, '\u{E08B}'),
    (Icon::Add, '\u{E082}'),
    (Icon::Remove, '\u{E0D0}'),
    (Icon::MoreHorizontal, '\u{E0F1}'),
    (Icon::MoreVertical, '\u{E0A3}'),
    (Icon::Download, '\u{E0DC}'),
    (Icon::Link, '\u{E0A0}'),
    (Icon::Info, '\u{E094}'),
    (Icon::Warning, '\u{E093}'),
    (Icon::Error, '\u{E092}'),
    (Icon::Power, '\u{E0C9}'),
    (Icon::Search, '\u{E0A2}'),
    (Icon::Refresh, '\u{E0C6}'),
    (Icon::Delete, '\u{E084}'),
    (Icon::CheckboxChecked, '\u{E0AF}'),
    (Icon::CheckboxUnchecked, '\u{E0AE}'),
    (Icon::RadioChecked, '\u{E0B1}'),
    (Icon::RadioUnchecked, '\u{E0B0}'),
    (Icon::First, '\u{E05C}'),
    (Icon::Previous, '\u{E12A}'),
    (Icon::Next, '\u{E12B}'),
    (Icon::Last, '\u{E05D}'),
    (Icon::PlayArrow, '\u{E056}'),
    (Icon::Pause, '\u{E057}'),
    (Icon::Stop, '\u{E058}'),
    (Icon::Record, '\u{E059}'),
    (Icon::Repeat, '\u{E05E}'),
    (Icon::Undo, '\u{E08E}'),
    (Icon::Redo, '\u{E08F}'),
    (Icon::Edit, '\u{E085}'),
    (Icon::Tune, '\u{E043}'),
    (Icon::Microphone, '\u{E055}'),
    (Icon::VolumeOn, '\u{E0E0}'),
    (Icon::VolumeOff, '\u{E0E8}'),
    (Icon::OpenInNew, '\u{E0BC}'),
    (Icon::Folder, '\u{E08A}'),
    (Icon::Visibility, '\u{E09E}'),
    (Icon::VisibilityOff, '\u{E09F}'),
    (Icon::Back, '\u{E0A6}'),
    (Icon::Forward, '\u{E0A7}'),
    (Icon::History, '\u{E0C1}'),
    (Icon::Copy, '\u{E086}'),
    (Icon::Cut, '\u{E087}'),
    (Icon::Paste, '\u{E088}'),
    (Icon::MatchCase, FONT_FAMILY),
    (Icon::WholeWord, '\u{E191}'),
    (Icon::Timer, '\u{E192}'),
    (Icon::File, '\u{E193}'),
    (Icon::Duplicate, '\u{E086}'),
];

#[cfg(test)]
mod tests;
