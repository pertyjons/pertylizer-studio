//! Reusable Studio controls independent of document and view state.
pub(crate) mod inspection;
pub(crate) mod interval;
pub(crate) mod panels;
pub(crate) mod plus_minus;
mod progressive;
pub(crate) mod status;
pub(crate) mod toolbar;

pub(crate) use progressive::{LogScale, ProgressiveKnob};

/// `value` as the decimal it is shown as, for inspection: 0.8 and not
/// 0.800000011920929, which are the same `f32`. pert-ui's own controls do the same.
pub(crate) fn decimal(value: f32) -> f64 {
    value.to_string().parse().unwrap_or(f64::from(value))
}

/// Preferred sizes from pert-ui-extras Knob at the pinned revision.
pub(crate) fn dial_diameter(density: pert_ui::Density) -> f32 {
    match density {
        pert_ui::Density::Compact => 32.,
        pert_ui::Density::Standard => 40.,
        pert_ui::Density::Comfortable => 48.,
    }
}

/// Shared lower-right overview bounds in logical pixels.
pub(crate) fn corner_area(body: pert_ui::Rect) -> Result<pert_ui::Rect, pert_ui::GeometryError> {
    let width = (body.width() * 0.22).clamp(96., 200.);
    let height = (body.height() * 0.36).clamp(40., 124.);
    let x = body.x() + body.width() - width - 8.;
    let y = body.y() + body.height() - height - 8.;
    let area = pert_ui::Rect::new(x, y, width, height)?;
    Ok(area)
}
