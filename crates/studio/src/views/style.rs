//! Metrics in unscaled canvas coordinates, shared by measurement, painting and input.
use pert_ui::Color;
use perty_project::authoring::presentation::Category;

pub(super) const MARGIN: f32 = 24.0;
pub(super) const CARD_GAP: f32 = 12.0;
pub(super) const GRID_SPACING: f32 = 24.0;
pub(super) const CONTENT_INSET: f32 = 10.0;
pub(super) const TITLE_INSET: f32 = 12.0;
pub(super) const TITLE_TINT: f32 = 0.10;
pub(super) const SOCKET_REACH: f32 = SOCKET_RADIUS + 4.0;
pub(super) const FIRST_SOCKET: f32 = 36.0;
pub(super) const TITLE_HEIGHT: f32 = 36.0;
pub(super) const TITLE_ACTIONS_WIDTH: f32 = 64.0;
pub(super) const ACTION_GAP: f32 = 4.0;
pub(super) const ACTION_INSET: f32 = 4.0;
pub(super) const FOOTER_HEIGHT: f32 = 28.0;

pub(super) fn title_height(control_height: f32) -> f32 {
    TITLE_HEIGHT.max(control_height + 4.0)
}

pub(super) fn title_actions_width(control_height: f32) -> f32 {
    TITLE_ACTIONS_WIDTH.max(2.0 * control_height + ACTION_GAP + ACTION_INSET)
}

/// V1's category hues, in a tone for dark cards and one for light cards.
pub(super) fn accent(category: Category, dark: bool) -> Color {
    let (on_dark, on_light) = match category {
        Category::Oscillator | Category::Sampler => ((255, 148, 72), (184, 80, 10)),
        Category::Filter | Category::Effect => ((64, 206, 206), (8, 116, 122)),
        Category::Envelope | Category::Output => ((104, 208, 124), (30, 118, 54)),
        Category::Modulator | Category::Analysis => ((198, 150, 255), (126, 66, 196)),
        Category::Mixer => ((236, 196, 74), (136, 98, 0)),
        Category::Spatial => ((255, 138, 138), (186, 50, 50)),
        _ => ((168, 178, 192), (92, 102, 116)),
    };
    let (red, green, blue) = if dark { on_dark } else { on_light };
    Color::from_srgb8(red, green, blue, 255)
}

/// Whether text is lighter than the card it is drawn on.
pub(super) fn is_dark(surface: Color, text: Color) -> bool {
    let brightness = |color: Color| color.channels()[..3].iter().sum::<f32>();
    brightness(text) > brightness(surface)
}

pub(super) const ACCENT_WIDTH: f32 = 4.0;
pub(super) const SOCKET_RADIUS: f32 = 6.0;
/// From a card's edge to the center of its sockets.
pub(super) const SOCKET_INSET: f32 = 12.0;
/// From a socket's center to its label.
pub(super) const LABEL_GAP: f32 = SOCKET_RADIUS + 5.0;
/// The narrowest rail, when its labels are short.
pub(super) const RAIL_WIDTH: f32 = 28.0;
pub(super) const PITCH: f32 = 24.0;

#[cfg(test)]
mod tests;
