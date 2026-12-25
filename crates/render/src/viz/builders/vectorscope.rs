//! Stereo vectorscope.
use super::*;

/// Display options for [`build_vectorscope_scene`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct VectorscopeViewSpec {
    pub show_correlation_bar: bool,
}

impl Default for VectorscopeViewSpec {
    fn default() -> Self {
        Self {
            show_correlation_bar: true,
        }
    }
}

/// Build a 2D stereo vectorscope / goniometer scene with M/S crosshairs and correlation bar.
pub fn build_vectorscope_scene(
    analyzer: &VectorscopeAnalyzer,
    spec: &VectorscopeViewSpec,
    scene: &mut VizScene,
) {
    scene.clear();
    scene.title = "Vectorscope".to_owned();

    let scope_height = if spec.show_correlation_bar { 0.86 } else { 1.0 };
    let cx = 0.5_f32;
    let cy = scope_height * 0.5;
    let radius = scope_height * 0.45;

    // Crosshair and diagonal L/R axes.
    scene.push(VizPrimitive::GridLine {
        start: VizPoint::new(cx, cy - radius),
        end: VizPoint::new(cx, cy + radius),
        role: VizRole::GridMajor,
    });
    scene.push(VizPrimitive::GridLine {
        start: VizPoint::new(cx - radius, cy),
        end: VizPoint::new(cx + radius, cy),
        role: VizRole::GridMajor,
    });
    scene.push(VizPrimitive::GridLine {
        start: VizPoint::new(cx - radius * 0.707, cy - radius * 0.707),
        end: VizPoint::new(cx + radius * 0.707, cy + radius * 0.707),
        role: VizRole::GridMinor,
    });
    scene.push(VizPrimitive::GridLine {
        start: VizPoint::new(cx + radius * 0.707, cy - radius * 0.707),
        end: VizPoint::new(cx - radius * 0.707, cy + radius * 0.707),
        role: VizRole::GridMinor,
    });

    let mut raw_points: Vec<VectorscopePoint> = Vec::new();
    analyzer.points(&mut raw_points);
    let scatter: Vec<ScatterSample> = raw_points
        .iter()
        .map(|p| ScatterSample {
            x: (cx + p.x.clamp(-1.0, 1.0) * radius).clamp(0.0, 1.0),
            y: (cy - p.y.clamp(-1.0, 1.0) * radius).clamp(0.0, scope_height),
            intensity: (1.0 - p.age).clamp(0.05, 1.0),
        })
        .collect();
    scene.push(VizPrimitive::ScatterCloud {
        points: scatter,
        role: VizRole::PrimaryTrace,
    });

    if spec.show_correlation_bar {
        let metrics = analyzer.metrics();
        let corr_norm = ((metrics.correlation + 1.0) * 0.5).clamp(0.0, 1.0);
        let role = if metrics.correlation >= 0.0 {
            VizRole::CorrelationPositive
        } else {
            VizRole::CorrelationNegative
        };
        scene.push(VizPrimitive::MeterBar {
            rect: VizRect::new(0.1, 0.90, 0.8, 0.05),
            vertical: false,
            fill_norm: corr_norm,
            rms_norm: None,
            peak_hold_norm: Some(0.5),
            clipped: metrics.correlation < -0.5,
            role,
        });
        scene.push(VizPrimitive::Label {
            at: VizPoint::new(0.5, 0.99),
            text: format!(
                "Corr {:+.2}  Width {:.0}%  Bal {:+.2}",
                metrics.correlation,
                metrics.width * 100.0,
                metrics.balance
            ),
            role: VizRole::AxisLabel,
            align: LabelAlign::Center,
        });
    }
}
