//! Oscilloscope traces.
use super::*;

/// Display options for [`build_oscilloscope_scene`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct OscilloscopeViewSpec {
    pub amplitude_scale: LinearScale,
    pub trigger_overlay: Option<TriggerMode>,
    /// Maximum rendered points (downsamples via min/max envelope when trace exceeds this).
    pub max_points: usize,
}

impl Default for OscilloscopeViewSpec {
    fn default() -> Self {
        Self {
            amplitude_scale: LinearScale::BIPOLAR,
            trigger_overlay: None,
            max_points: 512,
        }
    }
}

/// Build a 2D oscilloscope scene (grid, time ticks, trigger marker, L/R traces).
#[allow(clippy::cast_precision_loss)]
pub fn build_oscilloscope_scene(
    frame: &OscilloscopeFrame,
    spec: &OscilloscopeViewSpec,
    scene: &mut VizScene,
) {
    scene.clear();
    scene.title = "Oscilloscope".to_owned();

    // Horizontal amplitude grid.
    for tick in spec.amplitude_scale.ticks(4) {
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
        if tick.major && !tick.label.is_empty() {
            scene.push(VizPrimitive::Label {
                at: VizPoint::new(0.01, (y - 0.01).clamp(0.04, 0.98)),
                text: tick.label,
                role: VizRole::AxisLabel,
                align: LabelAlign::Left,
            });
        }
    }

    // Vertical time grid.
    let dur_ms = (frame.left.len() as f64 / f64::from(frame.sample_rate.as_u32())) * 1000.0;
    if let Ok(time_scale) = TimeScale::new(0.0, dur_ms.max(0.001), TimeUnit::Milliseconds) {
        for tick in time_scale.ticks(4) {
            scene.push(VizPrimitive::GridLine {
                start: VizPoint::new(tick.norm, 0.0),
                end: VizPoint::new(tick.norm, 1.0),
                role: if tick.major {
                    VizRole::GridMajor
                } else {
                    VizRole::GridMinor
                },
            });
            if tick.major {
                scene.push(VizPrimitive::Label {
                    at: VizPoint::new(tick.norm.clamp(0.03, 0.97), 0.98),
                    text: tick.label,
                    role: VizRole::AxisLabel,
                    align: LabelAlign::Center,
                });
            }
        }
    }

    // Trigger threshold overlay (scaled by the frame's applied display gain so the line
    // matches the displayed trace amplitude).
    if let Some(TriggerMode::RisingEdge(lvl) | TriggerMode::FallingEdge(lvl)) = spec.trigger_overlay
    {
        let displayed_level = f64::from(lvl.as_f32()) * f64::from(frame.gain.as_f32());
        let y = 1.0 - spec.amplitude_scale.domain_to_norm(displayed_level);
        scene.push(VizPrimitive::MarkerLine {
            horizontal: true,
            pos: y,
            label: Some(format!("Trig {:+.2}", lvl.as_f32())),
            role: VizRole::MarkerTrigger,
        });
    }

    let push_trace = |samples: &[f32], role: VizRole, out: &mut VizScene| {
        if samples.len() < 2 {
            return;
        }
        let limit = spec.max_points.max(2);
        if samples.len() <= limit {
            let denom = (samples.len() - 1) as f32;
            let points = samples
                .iter()
                .enumerate()
                .map(|(i, &s)| {
                    let x = i as f32 / denom;
                    let y = 1.0 - spec.amplitude_scale.domain_to_norm(f64::from(s));
                    VizPoint::new(x, y)
                })
                .collect();
            out.push(VizPrimitive::Polyline {
                points,
                role,
                stroke_width: 1.5,
            });
        } else {
            let mut xs = Vec::with_capacity(limit);
            let mut y_top = Vec::with_capacity(limit);
            let mut y_bottom = Vec::with_capacity(limit);
            for b in 0..limit {
                let i0 = (b * samples.len()) / limit;
                let i1 = (((b + 1) * samples.len()) / limit)
                    .max(i0 + 1)
                    .min(samples.len());
                let mut lo = f32::INFINITY;
                let mut hi = f32::NEG_INFINITY;
                for &s in &samples[i0..i1] {
                    if s < lo {
                        lo = s;
                    }
                    if s > hi {
                        hi = s;
                    }
                }
                xs.push(b as f32 / (limit - 1) as f32);
                y_top.push(1.0 - spec.amplitude_scale.domain_to_norm(f64::from(hi)));
                y_bottom.push(1.0 - spec.amplitude_scale.domain_to_norm(f64::from(lo)));
            }
            out.push(VizPrimitive::MinMaxBand {
                xs,
                y_top,
                y_bottom,
                role,
            });
        }
    };

    if let Some(right) = &frame.right {
        push_trace(right, VizRole::SecondaryTrace, scene);
    }
    push_trace(&frame.left, VizRole::PrimaryTrace, scene);
}
