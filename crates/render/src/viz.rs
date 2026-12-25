//! Renderer-agnostic 2D audio visualization runtime (`ADR-0027`, Studio 2D visualization API).
//!
//! Provides shared coordinate scales (time, log/linear frequency, decibels/LUFS, bipolar
//! amplitude), bidirectional domain↔viewport mapping for hover readouts, reusable semantic 2D
//! drawing primitives ([`VizScene`]), built-in scene builders for every analyzer in
//! [`crate::analysis`], and a deterministic SVG renderer for headless tests and CLI inspection.
//!
//! Contains zero GUI framework dependencies (`pert-ui`, `egui`, etc.) so any frontend can map
//! [`VizScene`] directly onto its own 2D painter.

pub mod builders;
pub mod scales;
pub mod scene;

pub use builders::{
    LevelMeterViewSpec, OscilloscopeViewSpec, ResponseCurvePoint, ResponseCurveSpec,
    SpectrogramRows, SpectrogramViewSpec, SpectrumViewMode, SpectrumViewSpec, VectorscopeViewSpec,
    WaveformBucketCount, WaveformChannel, WaveformFrame, WaveformViewSpec, build_level_meter_scene,
    build_oscilloscope_scene, build_response_curve_scene, build_spectrogram_scene,
    build_spectrum_scene, build_tuner_scene, build_vectorscope_scene,
    build_waveform_overview_scene,
};
pub use scales::{
    AxisScale, AxisTick, DecibelScale, LinearScale, LogFrequencyScale, TimeScale, TimeUnit,
    VizError,
};
pub use scene::{LabelAlign, ScatterSample, VizPoint, VizPrimitive, VizRect, VizRole, VizScene};
