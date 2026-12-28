//! Reusable Studio controls independent of document and view state.
pub(crate) mod inspection;
pub(crate) mod interval;
pub(crate) mod panels;
pub(crate) mod plus_minus;
mod progressive;
pub(crate) mod status;
pub(crate) mod toolbar;

pub(crate) use progressive::{LogScale, ProgressiveKnob};

/// Preferred sizes from pert-ui-extras Knob at the pinned revision.
pub(crate) fn dial_diameter(density: pert_ui::Density) -> f32 {
    match density {
        pert_ui::Density::Compact => 32.,
        pert_ui::Density::Standard => 40.,
        pert_ui::Density::Comfortable => 48.,
    }
}

/// One caption line that ends in an ellipsis when it is wider than `width`.
/// The painter has no fitted text, so this measures shorter and shorter starts.
pub(crate) fn ellipsis(
    p: &pert_ui::component::Painter,
    text: &str,
    width: f32,
) -> Result<pert_ui::TextLayout, pert_ui::DrawError> {
    let style = pert_ui::TextStyle::Caption;
    let whole = p.text(text, None, style)?;
    if whole.size().width() <= width {
        return Ok(whole);
    }
    let cuts: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    // The longest start that fits lies between `fits` and `over`.
    let (mut fits, mut over) = (0, cuts.len());
    let short = |count: usize| {
        let end = cuts.get(count).copied().unwrap_or(text.len());
        p.text(&format!("{}…", text[..end].trim_end()), None, style)
    };
    while over - fits > 1 {
        let middle = usize::midpoint(fits, over);
        if short(middle)?.size().width() <= width {
            fits = middle;
        } else {
            over = middle;
        }
    }
    short(fits)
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
