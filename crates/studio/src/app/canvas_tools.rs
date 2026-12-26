//! The view buttons shared by every canvas with module cards.
use crate::{components::toolbar, icons::Icons, views::graph::CanvasAction};
use pert_ui::{Permission, component::EventContext, prelude::*};
use std::rc::Rc;

/// Auto arrange, then zoom out, fit, zoom in and 1:1. `prefix` starts their keys.
pub(super) fn view_tools(
    icons: &Icons,
    prefix: &str,
    enabled: impl Into<Permission> + Clone,
    arrange: impl FnMut(&mut EventContext) -> Result<(), RuntimeError> + 'static,
    send: impl Fn(CanvasAction) -> Result<(), RuntimeError> + 'static,
) -> [Element; 5] {
    let send = Rc::new(send);
    let zoom = |key: &str, icon: &pert_ui::IconGlyph, name: &str, help: &str, action| {
        let send = send.clone();
        let key = format!("{prefix}-{key}");
        let run = move |_: &mut EventContext| send(CanvasAction::clone(&action));
        toolbar::action(&key, icon.clone(), name, help, enabled.clone(), run)
    };
    [
        toolbar::action(
            &format!("{prefix}-auto-arrange"),
            icons.auto_arrange.clone(),
            "Auto arrange",
            "Arrange the modules along the signal flow and show them all",
            enabled.clone(),
            arrange,
        ),
        zoom(
            "zoom-out",
            &icons.zoom_out,
            "Zoom out",
            "Zoom out on the canvas",
            CanvasAction::ZoomOut,
        ),
        zoom(
            "zoom-fit",
            &icons.tools.zoom_fit,
            "Fit",
            "Show all modules",
            CanvasAction::Fit,
        ),
        zoom(
            "zoom-in",
            &icons.zoom_in,
            "Zoom in",
            "Zoom in on the canvas",
            CanvasAction::ZoomIn,
        ),
        zoom(
            "zoom-reset",
            &icons.zoom_actual_size,
            "Reset canvas zoom (1:1)",
            "Reset canvas zoom to 100%",
            CanvasAction::ActualSize,
        ),
    ]
}
