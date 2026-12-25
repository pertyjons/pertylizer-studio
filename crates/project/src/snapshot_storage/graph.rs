//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
use crate::snapshot_storage::{HeapBacking, SnapshotStorageBytes, SnapshotStorageError};
crate::snapshot_storage::scalar!(DspGraphRole);
crate::snapshot_storage::fields!(OscillatorDefinition {
    waveform,
    frequency,
    detune,
    octave,
    pulse_width,
    level,
    phase,
    fm_mode,
    fm_amount,
    unison_voices,
    unison_detune,
    unison_spread,
    unison_phase_random,
    cross_mod_amount,
    anti_alias,
    glide_time
});
crate::snapshot_storage::fields!(AmplifierDefinition {
    level,
    pan,
    cv_bipolar
});
crate::snapshot_storage::fields!(SamplerDefinition {
    map,
    pitch_tracking,
    level,
    play_mode,
    direction,
    velocity_sensitivity,
    fine_tune,
    start_offset
});
impl HeapBacking for NodeDefinition {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::LevelMeter(v0) => v0.heap_backing(),
            Self::Oscilloscope(v0) => v0.heap_backing(),
            Self::SignalMonitor(v0) => v0.heap_backing(),
            Self::SpectrumAnalyzer(v0) => v0.heap_backing(),
            Self::Script(v0) => v0.heap_backing(),
            Self::Oscillator(v0) => v0.heap_backing(),
            Self::Amplifier(v0) => v0.heap_backing(),
            Self::Sampler(v0) => v0.heap_backing(),
            Self::ModMatrix(v0) => v0.heap_backing(),
            Self::AudioInput(v0) => v0.heap_backing(),
            Self::Chorus(v0) => v0.heap_backing(),
            Self::Compressor(v0) => v0.heap_backing(),
            Self::Delay(v0) => v0.heap_backing(),
            Self::Waveshaper(v0) => v0.heap_backing(),
            Self::Phaser(v0) => v0.heap_backing(),
            Self::Univibe(v0) => v0.heap_backing(),
            Self::Flanger(v0) => v0.heap_backing(),
            Self::EnsembleChorus(v0) => v0.heap_backing(),
            Self::TransientShaper(v0) => v0.heap_backing(),
            Self::CrossoverSplitter(v0) => v0.heap_backing(),
            Self::FrequencyShifter(v0) => v0.heap_backing(),
            Self::ModalResonator(v0) => v0.heap_backing(),
            Self::BbdDelay(v0) => v0.heap_backing(),
            Self::ReverseGateReverb(v0) => v0.heap_backing(),
            Self::GranularFx(v0) => v0.heap_backing(),
            Self::ShimmerReverb(v0) => v0.heap_backing(),
            Self::Vocoder(v0) => v0.heap_backing(),
            Self::SubOscillator(v0) => v0.heap_backing(),
            Self::AdditiveOsc(v0) => v0.heap_backing(),
            Self::AmFormant(v0) => v0.heap_backing(),
            Self::MechanicalNoise(v0) => v0.heap_backing(),
            Self::RingMod(v0) => v0.heap_backing(),
            Self::LadderFilter(v0) => v0.heap_backing(),
            Self::FormantFilter(v0) => v0.heap_backing(),
            Self::BodyResonance(v0) => v0.heap_backing(),
            Self::EnvelopeFollower(v0) => v0.heap_backing(),
            Self::DriftGenerator(v0) => v0.heap_backing(),
            Self::BeatDetector(v0) => v0.heap_backing(),
            Self::ChaoticOsc(v0) => v0.heap_backing(),
            Self::Convolver(v0) => v0.heap_backing(),
            Self::Euclidean(v0) => v0.heap_backing(),
            Self::Fof(v0) => v0.heap_backing(),
            Self::Fooglers(v0) => v0.heap_backing(),
            Self::FractalOsc(v0) => v0.heap_backing(),
            Self::GranularOsc(v0) => v0.heap_backing(),
            Self::KeyboardPanner(v0) => v0.heap_backing(),
            Self::KineticModulator(v0) => v0.heap_backing(),
            Self::LaSynth(v0) => v0.heap_backing(),
            Self::MathOscillator(v0) => v0.heap_backing(),
            Self::PadSynth(v0) => v0.heap_backing(),
            Self::PhaseVocoder(v0) => v0.heap_backing(),
            Self::PitchTracker(v0) => v0.heap_backing(),
            Self::RandomGates(v0) => v0.heap_backing(),
            Self::SidOscillator(v0) => v0.heap_backing(),
            Self::SpatialPanner(v0) => v0.heap_backing(),
            Self::SpectralBlur(v0) => v0.heap_backing(),
            Self::TuringMachine(v0) => v0.heap_backing(),
            Self::VectorMixer(v0) => v0.heap_backing(),
            Self::VocalTract(v0) => v0.heap_backing(),
            Self::VoiceSynth(v0) => v0.heap_backing(),
            Self::MidSide(v0) => v0.heap_backing(),
            Self::TiltEq(v0) => v0.heap_backing(),
            Self::Distortion(v0) => v0.heap_backing(),
            Self::Envelope(v0) => v0.heap_backing(),
            Self::Eq(v0) => v0.heap_backing(),
            Self::Filter(v0) => v0.heap_backing(),
            Self::Lfo(v0) => v0.heap_backing(),
            Self::Limiter(v0) => v0.heap_backing(),
            Self::Mixer(v0) => v0.heap_backing(),
            Self::Mseg(v0) => v0.heap_backing(),
            Self::Noise(v0) => v0.heap_backing(),
            Self::Reverb(v0) => v0.heap_backing(),
            Self::StereoOutput(v0) => v0.heap_backing(),
            Self::WavetableOscillator(v0) => v0.heap_backing(),
        }
    }
}
crate::snapshot_storage::fields!(GraphNode {
    id,
    description,
    definition
});
crate::snapshot_storage::fields!(GraphEndpoint { node, port });
crate::snapshot_storage::fields!(GraphEdge { id, from, to });
crate::snapshot_storage::fields!(GraphDefinition {
    id,
    nodes,
    edges,
    output
});
