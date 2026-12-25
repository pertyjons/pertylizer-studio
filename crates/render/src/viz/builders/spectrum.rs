//! Spectrum curves and bars.
use super::*;

/// Display mode for [`build_spectrum_scene`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub enum SpectrumViewMode {
    /// Live magnitude spectrum (with optional A/B reference overlay).
    #[default]
    Magnitude,
    /// Difference (`current - reference`) in dB centered at `0 dB`.
    Delta,
}

/// Display options for [`build_spectrum_scene`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct SpectrumViewSpec {
    pub freq_scale: LogFrequencyScale,
    pub db_scale: DecibelScale,
    pub delta_scale: DecibelScale,
    pub mode: SpectrumViewMode,
    pub show_peak_hold: bool,
    pub fill_under_curve: bool,
}

impl Default for SpectrumViewSpec {
    fn default() -> Self {
        Self {
            freq_scale: LogFrequencyScale::audio_default(),
            db_scale: DecibelScale::SPECTRUM,
            delta_scale: DecibelScale::DELTA,
            mode: SpectrumViewMode::Magnitude,
            show_peak_hold: true,
            fill_under_curve: true,
        }
    }
}

/// Build a 2D spectrum scene with log-Hz grid, dB scale, peak hold, and A/B reference or delta.
pub fn build_spectrum_scene(
    analyzer: &SpectrumAnalyzer,
    reference: Option<&SpectrumReference>,
    spec: &SpectrumViewSpec,
    scene: &mut VizScene,
) {
    scene.clear();
    scene.title = match spec.mode {
        SpectrumViewMode::Magnitude => "Spectrum".to_owned(),
        SpectrumViewMode::Delta => "Spectrum A/B Delta".to_owned(),
    };

    let active_db_scale = match spec.mode {
        SpectrumViewMode::Magnitude => spec.db_scale,
        SpectrumViewMode::Delta => spec.delta_scale,
    };

    // Frequency grid.
    for tick in spec.freq_scale.ticks() {
        scene.push(VizPrimitive::GridLine {
            start: VizPoint::new(tick.norm, 0.0),
            end: VizPoint::new(tick.norm, 1.0),
            role: if tick.major {
                VizRole::GridMajor
            } else {
                VizRole::GridMinor
            },
        });
        if tick.major && !tick.label.is_empty() {
            scene.push(VizPrimitive::Label {
                at: VizPoint::new(tick.norm.clamp(0.03, 0.97), 0.98),
                text: tick.label,
                role: VizRole::AxisLabel,
                align: LabelAlign::Center,
            });
        }
    }

    // Decibel grid.
    let step = match spec.mode {
        SpectrumViewMode::Magnitude => 12.0,
        SpectrumViewMode::Delta => 6.0,
    };
    for tick in active_db_scale.ticks(step) {
        let y = 1.0 - tick.norm;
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
                at: VizPoint::new(0.01, (y - 0.01).clamp(0.04, 0.95)),
                text: tick.label,
                role: VizRole::AxisLabel,
                align: LabelAlign::Left,
            });
        }
    }

    let freqs = analyzer.frequencies_hz();
    let map_curve = |mags: &[f32], scale: DecibelScale| -> Vec<VizPoint> {
        let mut pts = Vec::with_capacity(freqs.len());
        for (&hz, &db) in freqs.iter().zip(mags.iter()) {
            let hz_f64 = f64::from(hz);
            if hz_f64 < spec.freq_scale.min_hz() || hz_f64 > spec.freq_scale.max_hz() {
                continue;
            }
            let x = spec.freq_scale.hz_to_norm(hz_f64);
            let y = 1.0 - scale.db_to_norm(f64::from(db));
            pts.push(VizPoint::new(x, y));
        }
        pts
    };

    match spec.mode {
        SpectrumViewMode::Magnitude => {
            if let Some(ref_snap) = reference
                && ref_snap.sample_rate == analyzer.config().sample_rate
                && ref_snap.fft_size == analyzer.config().fft_size
                && ref_snap.magnitudes_db.len() == freqs.len()
            {
                let ref_pts = map_curve(&ref_snap.magnitudes_db, spec.db_scale);
                scene.push(VizPrimitive::Polyline {
                    points: ref_pts,
                    role: VizRole::ReferenceTrace,
                    stroke_width: 1.25,
                });
            }
            if spec.show_peak_hold {
                let peak_pts = map_curve(analyzer.peak_hold_db(), spec.db_scale);
                scene.push(VizPrimitive::Polyline {
                    points: peak_pts,
                    role: VizRole::PeakHold,
                    stroke_width: 1.0,
                });
            }
            let live_pts = map_curve(analyzer.magnitudes_db(), spec.db_scale);
            if spec.fill_under_curve {
                scene.push(VizPrimitive::FilledCurve {
                    points: live_pts.clone(),
                    baseline_y: 1.0,
                    role: VizRole::FillPrimary,
                });
            }
            scene.push(VizPrimitive::Polyline {
                points: live_pts,
                role: VizRole::PrimaryTrace,
                stroke_width: 1.5,
            });
        }
        SpectrumViewMode::Delta => {
            let zero_y = 1.0 - spec.delta_scale.db_to_norm(0.0);
            scene.push(VizPrimitive::MarkerLine {
                horizontal: true,
                pos: zero_y,
                label: Some("0 dB".to_owned()),
                role: VizRole::GridMajor,
            });
            if let Some(ref_snap) = reference {
                let mut diff = Vec::new();
                if analyzer.diff_against(ref_snap, &mut diff).is_ok() {
                    let delta_pts = map_curve(&diff, spec.delta_scale);
                    if spec.fill_under_curve {
                        scene.push(VizPrimitive::FilledCurve {
                            points: delta_pts.clone(),
                            baseline_y: zero_y,
                            role: VizRole::DeltaTrace,
                        });
                    }
                    scene.push(VizPrimitive::Polyline {
                        points: delta_pts,
                        role: VizRole::DeltaTrace,
                        stroke_width: 1.5,
                    });
                }
            }
        }
    }
}
