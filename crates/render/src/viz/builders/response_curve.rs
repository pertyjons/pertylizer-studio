//! Frequency response curves.
use super::*;

/// One domain point on a generic response/envelope curve (filter magnitude, EQ, ADSR, MSEG).
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct ResponseCurvePoint {
    pub x_domain: f64,
    pub y_domain: f64,
}

/// Shared spec for reusable filter/EQ/ADSR/MSEG 2D curves.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct ResponseCurveSpec {
    pub x_scale: super::super::scales::AxisScale,
    pub y_scale: super::super::scales::AxisScale,
    pub fill_under_curve: bool,
}

/// Build a generic 2D curve scene reusable across module editors (Filter, EQ, ADSR, MSEG).
pub fn build_response_curve_scene(
    title: impl Into<String>,
    curve: &[ResponseCurvePoint],
    spec: &ResponseCurveSpec,
    scene: &mut VizScene,
) {
    scene.clear();
    scene.title = title.into();

    let points: Vec<VizPoint> = curve
        .iter()
        .map(|p| {
            let x = spec.x_scale.domain_to_norm(p.x_domain);
            let y = 1.0 - spec.y_scale.domain_to_norm(p.y_domain);
            VizPoint::new(x, y)
        })
        .collect();
    if spec.fill_under_curve && points.len() >= 2 {
        scene.push(VizPrimitive::FilledCurve {
            points: points.clone(),
            baseline_y: 1.0,
            role: VizRole::FillPrimary,
        });
    }
    if points.len() >= 2 {
        scene.push(VizPrimitive::Polyline {
            points,
            role: VizRole::PrimaryTrace,
            stroke_width: 1.75,
        });
    }
}
