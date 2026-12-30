//! Choices of the multimode filter.

use crate::choice::choice;

choice! {
    /// Filter types.
    FilterMode {
        #[default]
        Lowpass = "Lowpass", "Passes frequencies below cutoff and attenuates above — removes brightness.";
        Highpass = "Highpass", "Passes frequencies above cutoff and attenuates below — removes body and rumble.";
        Bandpass = "Bandpass", "Passes a band around cutoff, attenuating both sides — narrow and nasal.";
        Notch = "Notch", "Attenuates a narrow band at cutoff, passing the rest — removes one frequency.";
        Peak = "Peak", "Boosts or cuts a band around cutoff — a resonant bell EQ.";
        LowShelf = "Low Shelf", "Boosts or cuts everything below cutoff — a bass tilt.";
        HighShelf = "High Shelf", "Boosts or cuts everything above cutoff — a treble tilt.";
    }
}

choice! {
    /// Filter character model.
    ///
    /// Selects the analog filter algorithm used for processing.
    /// Standard uses the existing SVF, while Fluid/Screamer/Acid
    /// provide distinct analog character.
    FilterModel {
        #[default]
        Standard = "Standard", "Clean state-variable filter — neutral, transparent character.";
        Fluid = "Fluid", "Morphing SVF — crossfades LP→BP→HP→Notch via the Morph control.";
        Screamer = "Screamer", "Aggressive, overdriven voicing — screaming resonance.";
        Acid = "Acid", "TB-303-style ladder voicing — squelchy, acid resonance.";
        /// Algorithm source: <https://github.com/bdejong/musicdsp/blob/master/source/Filters/240-karlsen-fast-ladder.rst>
        Karlsen = "Karlsen", "Karlsen fast ladder with constant Q — warm, self-oscillating ladder tone.";
    }
}
