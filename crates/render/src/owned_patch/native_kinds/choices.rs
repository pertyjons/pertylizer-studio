//! Maps authored choices to engine choices.
use super::*;

pub(super) fn map_filter_mode(v: FilterMode) -> ev::FilterMode {
    match v {
        FilterMode::Lowpass => ev::FilterMode::Lowpass,
        FilterMode::Highpass => ev::FilterMode::Highpass,
        FilterMode::Bandpass => ev::FilterMode::Bandpass,
        FilterMode::Notch => ev::FilterMode::Notch,
        FilterMode::Peak => ev::FilterMode::Peak,
        FilterMode::LowShelf => ev::FilterMode::LowShelf,
        FilterMode::HighShelf => ev::FilterMode::HighShelf,
    }
}

pub(super) fn map_filter_model(v: FilterModel) -> ev::FilterModel {
    match v {
        FilterModel::Standard => ev::FilterModel::Standard,
        FilterModel::Fluid => ev::FilterModel::Fluid,
        FilterModel::Screamer => ev::FilterModel::Screamer,
        FilterModel::Acid => ev::FilterModel::Acid,
        FilterModel::Karlsen => ev::FilterModel::Karlsen,
    }
}

pub(super) fn map_sub_osc_waveform(
    v: perty_project::choices::SubOscWaveform,
) -> ev::SubOscWaveform {
    match v {
        perty_project::choices::SubOscWaveform::Sine => ev::SubOscWaveform::Sine,
        perty_project::choices::SubOscWaveform::Triangle => ev::SubOscWaveform::Triangle,
        perty_project::choices::SubOscWaveform::Sawtooth => ev::SubOscWaveform::Sawtooth,
        perty_project::choices::SubOscWaveform::Square => ev::SubOscWaveform::Square,
        perty_project::choices::SubOscWaveform::Pulse25 => ev::SubOscWaveform::Pulse25,
        perty_project::choices::SubOscWaveform::DsfSaw => ev::SubOscWaveform::DsfSaw,
    }
}

pub(super) fn map_sub_osc_octave(v: perty_project::choices::SubOscOctave) -> ev::SubOscOctave {
    match v {
        perty_project::choices::SubOscOctave::MinusOne => ev::SubOscOctave::MinusOne,
        perty_project::choices::SubOscOctave::MinusTwo => ev::SubOscOctave::MinusTwo,
    }
}

pub(super) fn map_waveform(v: perty_project::choices::Waveform) -> ev::Waveform {
    match v {
        perty_project::choices::Waveform::Sine => ev::Waveform::Sine,
        perty_project::choices::Waveform::Triangle => ev::Waveform::Triangle,
        perty_project::choices::Waveform::Sawtooth => ev::Waveform::Sawtooth,
        perty_project::choices::Waveform::Square => ev::Waveform::Square,
        perty_project::choices::Waveform::Pulse => ev::Waveform::Pulse,
        perty_project::choices::Waveform::DsfSaw => ev::Waveform::DsfSaw,
    }
}

pub(super) fn map_mechanical_noise_type(
    v: perty_project::choices::MechanicalNoiseType,
) -> ev::MechanicalNoiseType {
    match v {
        perty_project::choices::MechanicalNoiseType::KeyDown => ev::MechanicalNoiseType::KeyDown,
        perty_project::choices::MechanicalNoiseType::KeyUp => ev::MechanicalNoiseType::KeyUp,
        perty_project::choices::MechanicalNoiseType::Pedal => ev::MechanicalNoiseType::Pedal,
        perty_project::choices::MechanicalNoiseType::Hammer => ev::MechanicalNoiseType::Hammer,
    }
}

pub(super) fn map_easing_curve(v: perty_project::choices::EasingCurve) -> ev::EasingCurve {
    match v {
        perty_project::choices::EasingCurve::Linear => ev::EasingCurve::Linear,
        perty_project::choices::EasingCurve::QuadOut => ev::EasingCurve::QuadOut,
        perty_project::choices::EasingCurve::CubicOut => ev::EasingCurve::CubicOut,
        perty_project::choices::EasingCurve::QuartOut => ev::EasingCurve::QuartOut,
        perty_project::choices::EasingCurve::QuintOut => ev::EasingCurve::QuintOut,
        perty_project::choices::EasingCurve::ExpoOut => ev::EasingCurve::ExpoOut,
        perty_project::choices::EasingCurve::CircOut => ev::EasingCurve::CircOut,
        perty_project::choices::EasingCurve::BackOut => ev::EasingCurve::BackOut,
        perty_project::choices::EasingCurve::ElasticOut => ev::EasingCurve::ElasticOut,
        perty_project::choices::EasingCurve::BounceOut => ev::EasingCurve::BounceOut,
    }
}

pub(super) fn map_kinetic_loop_mode(
    v: perty_project::choices::KineticLoopMode,
) -> ev::KineticLoopMode {
    match v {
        perty_project::choices::KineticLoopMode::OneShot => ev::KineticLoopMode::OneShot,
        perty_project::choices::KineticLoopMode::Loop => ev::KineticLoopMode::Loop,
        perty_project::choices::KineticLoopMode::PingPong => ev::KineticLoopMode::PingPong,
    }
}

pub(super) fn map_chaotic_system(v: perty_project::choices::ChaoticSystem) -> ev::ChaoticSystem {
    match v {
        perty_project::choices::ChaoticSystem::Rossler => ev::ChaoticSystem::Rossler,
        perty_project::choices::ChaoticSystem::Lorenz => ev::ChaoticSystem::Lorenz,
    }
}

pub(super) fn map_math_algo(v: perty_project::choices::MathAlgo) -> ev::MathAlgo {
    match v {
        perty_project::choices::MathAlgo::SineFM => ev::MathAlgo::SineFM,
        perty_project::choices::MathAlgo::TanChaos => ev::MathAlgo::TanChaos,
        perty_project::choices::MathAlgo::SuperSaw => ev::MathAlgo::SuperSaw,
        perty_project::choices::MathAlgo::BitWise => ev::MathAlgo::BitWise,
        perty_project::choices::MathAlgo::WaveFolder => ev::MathAlgo::WaveFolder,
        perty_project::choices::MathAlgo::Formant => ev::MathAlgo::Formant,
        perty_project::choices::MathAlgo::PhaseDist => ev::MathAlgo::PhaseDist,
        perty_project::choices::MathAlgo::Metallic => ev::MathAlgo::Metallic,
        perty_project::choices::MathAlgo::Fractal => ev::MathAlgo::Fractal,
        perty_project::choices::MathAlgo::Chebyshev => ev::MathAlgo::Chebyshev,
        perty_project::choices::MathAlgo::Bytebeat => ev::MathAlgo::Bytebeat,
        perty_project::choices::MathAlgo::Lorenz => ev::MathAlgo::Lorenz,
        perty_project::choices::MathAlgo::KarplusStrong => ev::MathAlgo::KarplusStrong,
        perty_project::choices::MathAlgo::Walsh => ev::MathAlgo::Walsh,
        perty_project::choices::MathAlgo::Logistic => ev::MathAlgo::Logistic,
        perty_project::choices::MathAlgo::Pulsar => ev::MathAlgo::Pulsar,
        perty_project::choices::MathAlgo::Shepard => ev::MathAlgo::Shepard,
        perty_project::choices::MathAlgo::FeedbackFM => ev::MathAlgo::FeedbackFM,
        perty_project::choices::MathAlgo::Vosim => ev::MathAlgo::Vosim,
    }
}

pub(super) fn map_polarity(v: perty_project::choices::Polarity) -> ev::Polarity {
    match v {
        perty_project::choices::Polarity::Normal => ev::Polarity::Normal,
        perty_project::choices::Polarity::Inverted => ev::Polarity::Inverted,
    }
}

pub(super) fn map_turing_scale(v: perty_project::choices::TuringScale) -> ev::TuringScale {
    match v {
        perty_project::choices::TuringScale::Chromatic => ev::TuringScale::Chromatic,
        perty_project::choices::TuringScale::Major => ev::TuringScale::Major,
        perty_project::choices::TuringScale::Minor => ev::TuringScale::Minor,
        perty_project::choices::TuringScale::Pentatonic => ev::TuringScale::Pentatonic,
    }
}

pub(super) fn map_grain_window(v: perty_project::choices::GrainWindow) -> ev::GrainWindow {
    match v {
        perty_project::choices::GrainWindow::Hann => ev::GrainWindow::Hann,
        perty_project::choices::GrainWindow::Gaussian => ev::GrainWindow::Gaussian,
        perty_project::choices::GrainWindow::Trapezoid => ev::GrainWindow::Trapezoid,
    }
}

pub(super) fn map_grain_source(v: perty_project::choices::GrainSource) -> ev::GrainSource {
    match v {
        perty_project::choices::GrainSource::Saw => ev::GrainSource::Saw,
        perty_project::choices::GrainSource::Sine => ev::GrainSource::Sine,
        perty_project::choices::GrainSource::Square => ev::GrainSource::Square,
        perty_project::choices::GrainSource::Triangle => ev::GrainSource::Triangle,
        perty_project::choices::GrainSource::Noise => ev::GrainSource::Noise,
    }
}

pub(super) fn map_sid_model(v: perty_project::choices::SidModel) -> ev::SidModel {
    match v {
        perty_project::choices::SidModel::Mos6581 => ev::SidModel::Mos6581,
        perty_project::choices::SidModel::Mos8580 => ev::SidModel::Mos8580,
    }
}

pub(super) fn map_sid_clock(v: perty_project::choices::SidClock) -> ev::SidClock {
    match v {
        perty_project::choices::SidClock::Pal => ev::SidClock::Pal,
        perty_project::choices::SidClock::Ntsc => ev::SidClock::Ntsc,
    }
}

pub(super) fn map_sid_quality(v: perty_project::choices::SidQuality) -> ev::SidQuality {
    match v {
        perty_project::choices::SidQuality::Fast => ev::SidQuality::Fast,
        perty_project::choices::SidQuality::High => ev::SidQuality::High,
    }
}

pub(super) fn map_oscillator_waveform(v: Waveform) -> ev::OscillatorWaveform {
    match v {
        Waveform::Sine => ev::OscillatorWaveform::Sine,
        Waveform::Triangle => ev::OscillatorWaveform::Triangle,
        Waveform::Sawtooth => ev::OscillatorWaveform::Sawtooth,
        Waveform::Square => ev::OscillatorWaveform::Square,
        Waveform::Pulse => ev::OscillatorWaveform::Pulse,
        Waveform::DsfSaw => ev::OscillatorWaveform::DsfSaw,
    }
}

pub(super) fn map_oscillator_fm_mode(v: FmMode) -> ev::OscillatorFmMode {
    match v {
        FmMode::Exponential => ev::OscillatorFmMode::Exponential,
        FmMode::Linear => ev::OscillatorFmMode::Linear,
    }
}

pub(super) fn map_oscillator_anti_alias(v: AntiAliasMode) -> ev::OscillatorAntiAlias {
    match v {
        AntiAliasMode::PolyBlep => ev::OscillatorAntiAlias::PolyBlep,
        AntiAliasMode::MinBlep => ev::OscillatorAntiAlias::MinBlep,
        AntiAliasMode::Raw => ev::OscillatorAntiAlias::Raw,
    }
}
