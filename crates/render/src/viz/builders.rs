//! Built-in 2D scene builders connecting every [`crate::analysis`] analyzer and generic
//! frequency/time response curves to [`VizScene`].
mod level_meter;
mod oscilloscope;
mod response_curve;
mod spectrogram;
mod spectrum;
mod tuner;
mod vectorscope;
mod waveform;
pub use level_meter::{LevelMeterViewSpec, build_level_meter_scene};
pub use oscilloscope::{OscilloscopeViewSpec, build_oscilloscope_scene};
pub use response_curve::{ResponseCurvePoint, ResponseCurveSpec, build_response_curve_scene};
pub use spectrogram::{SpectrogramRows, SpectrogramViewSpec, build_spectrogram_scene};
pub use spectrum::{SpectrumViewMode, SpectrumViewSpec, build_spectrum_scene};
pub use tuner::build_tuner_scene;
pub use vectorscope::{VectorscopeViewSpec, build_vectorscope_scene};
pub use waveform::{
    WaveformBucketCount, WaveformChannel, WaveformFrame, WaveformViewSpec,
    build_waveform_overview_scene,
};

use super::scales::{DecibelScale, LinearScale, LogFrequencyScale, TimeScale, TimeUnit, VizError};
use super::scene::{LabelAlign, ScatterSample, VizPoint, VizPrimitive, VizRect, VizRole, VizScene};
use crate::analysis::{
    LevelReading, OscilloscopeFrame, PitchEstimate, SpectrogramAnalyzer, SpectrumAnalyzer,
    SpectrumReference, TriggerMode, VectorscopeAnalyzer, VectorscopePoint, WaveformBucket,
    WaveformMipmap,
};
