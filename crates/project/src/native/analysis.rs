//! Meters, analyzers and signal observation.
use super::*;

// Authored observation settings only. peak_hold is peak retention in seconds.
// For both waveform views, time_scale is the complete capture-window duration
// in seconds, never seconds per grid division. A zero window is retained for
// editing but requires a host diagnostic instead of an empty capture.
// trigger_level is a normalized knob: threshold = 2 * trigger_level - 1 on the
// pre-display-gain left input sample; 0.5 selects a zero-crossing trigger.
// gain scales only displayed waveform/spectrum magnitudes, never audible audio.
// Initially frozen means a new host subscription starts paused; captured frames,
// current pause state and peaks are never serialized.
definition!(LevelMeterDefinition {
    peak_hold: AuthoredSeconds
});
definition!(OscilloscopeDefinition {
    time_scale: AuthoredSeconds,
    gain: LinearGain,
    trigger_level: UnitValue,
    initially_frozen: bool
});
definition!(SignalMonitorDefinition {
    time_scale: AuthoredSeconds,
    gain: LinearGain,
    trigger_level: UnitValue,
    initially_frozen: bool
});
definition!(SpectrumAnalyzerDefinition { gain: LinearGain });
definition!(AudioInputDefinition { level: LinearGain });
definition!(EnvelopeFollowerDefinition {
    attack: FollowerAttack,
    release: FollowerRelease,
    sensitivity: UnitValue
});
definition!(BeatDetectorDefinition {
    sensitivity: UnitValue,
    filter_freq: DetectorFilter,
    hold_time: DetectorHold,
});
definition!(PitchTrackerDefinition {
    sensitivity: UnitValue,
    min_freq: TrackerMinimum,
    max_freq: TrackerMaximum,
    smoothing: UnitValue,
});
