//! Level meters.
use super::*;

/// Display options for [`build_level_meter_scene`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct LevelMeterViewSpec {
    pub db_scale: DecibelScale,
    pub warning_db: f64,
    pub show_lufs_readout: bool,
}

impl Default for LevelMeterViewSpec {
    fn default() -> Self {
        Self {
            db_scale: DecibelScale::METER,
            warning_db: -6.0,
            show_lufs_readout: true,
        }
    }
}

/// Build a 2D stereo level & loudness meter scene (L/R bars, RMS, peak hold, dB scale, LUFS).
pub fn build_level_meter_scene(
    reading: &LevelReading,
    spec: &LevelMeterViewSpec,
    scene: &mut VizScene,
) {
    scene.clear();
    scene.title = "Level Meter".to_owned();

    let bar_top = 0.04_f32;
    let bar_height = 0.84_f32;
    for tick in spec.db_scale.ticks(6.0) {
        let y = bar_top + (1.0 - tick.norm) * bar_height;
        scene.push(VizPrimitive::GridLine {
            start: VizPoint::new(0.0, y),
            end: VizPoint::new(1.0, y),
            role: if tick.major {
                VizRole::GridMajor
            } else {
                VizRole::GridMinor
            },
        });
        if tick.major {
            scene.push(VizPrimitive::Label {
                at: VizPoint::new(0.98, (y - 0.01).clamp(bar_top, bar_top + bar_height)),
                text: tick.label,
                role: VizRole::AxisLabel,
                align: LabelAlign::Right,
            });
        }
    }

    let bars = [
        (0, VizRect::new(0.12, bar_top, 0.24, bar_height)),
        (1, VizRect::new(0.42, bar_top, 0.24, bar_height)),
    ];
    for (ch, rect) in bars {
        let peak_db = f64::from(reading.peak_db[ch]);
        let role = if reading.clipped[ch] {
            VizRole::MeterClip
        } else if peak_db >= spec.warning_db {
            VizRole::MeterWarning
        } else {
            VizRole::MeterNominal
        };
        scene.push(VizPrimitive::MeterBar {
            rect,
            vertical: true,
            fill_norm: spec.db_scale.db_to_norm(peak_db),
            rms_norm: Some(spec.db_scale.db_to_norm(f64::from(reading.rms_db[ch]))),
            peak_hold_norm: Some(
                spec.db_scale
                    .db_to_norm(f64::from(reading.peak_hold_db[ch])),
            ),
            clipped: reading.clipped[ch],
            role,
        });
    }

    if spec.show_lufs_readout {
        scene.push(VizPrimitive::Label {
            at: VizPoint::new(0.5, 0.96),
            text: format!(
                "M {:.1}  S {:.1}  I {:.1} LUFS  TP {:.1} dBTP",
                reading.momentary_lufs,
                reading.short_term_lufs,
                reading.integrated_lufs,
                reading.true_peak_db[0].max(reading.true_peak_db[1])
            ),
            role: VizRole::AxisLabel,
            align: LabelAlign::Center,
        });
    }
}
