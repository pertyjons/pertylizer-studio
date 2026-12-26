//! Render times of the latest playback as JSON.
use crate::app::PlaybackReading;
use serde_json::{Value, json};
use std::time::Duration;

pub(super) fn describe(reading: PlaybackReading) -> Value {
    let milliseconds = |time: Duration| (time.as_secs_f64() * 1e6).round() / 1e3;
    let load = reading.load.map(|load| {
        json!({
            "blocks": load.blocks,
            "block_ms": milliseconds(load.period),
            "last_ms": milliseconds(load.last),
            "mean_ms": milliseconds(load.mean),
            "longest_ms": milliseconds(load.longest),
            "longest_at_seconds": (load.longest_at.as_secs_f64() * 1e3).round() / 1e3,
            "mean_percent": load.percent(load.mean).round(),
            "longest_percent": load.percent(load.longest).round(),
            "percent_99_of_100": load.most,
            "blocks_too_slow": load.late,
        })
    });
    json!({
        "source": reading.source,
        "playing": reading.playing,
        // Only a device can lack frames.
        "audio_output": reading.device,
        "missing_frames": (reading.load.filter(|_| reading.device))
            .map(|load| load.missing.as_u64()),
        "render": load,
    })
}
