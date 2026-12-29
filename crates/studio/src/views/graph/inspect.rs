//! Reports the canvas to inspection tools.
use super::*;

impl<A: Adapter> GraphCanvas<A> {
    pub(super) fn inspect_canvas(&self) -> ComponentDetails {
        let view = self.view.get();
        ComponentDetails {
            properties: [
                // Tell where the canvas is, and that what it cuts off can be reached.
                (
                    "pan_x".to_owned(),
                    InspectValue::Number(crate::components::decimal(view.offset().x())),
                ),
                (
                    "pan_y".to_owned(),
                    InspectValue::Number(crate::components::decimal(view.offset().y())),
                ),
                (
                    "zoom".to_owned(),
                    InspectValue::Number(crate::components::decimal(view.scale().get())),
                ),
                (
                    "cable_count".to_owned(),
                    InspectValue::Text(self.cables.len().to_string()),
                ),
                (
                    "highlighted_cables".to_owned(),
                    InspectValue::Text(
                        self.cables
                            .iter()
                            .filter(|c| self.highlighted.contains(&c.id))
                            .count()
                            .to_string(),
                    ),
                ),
                (
                    "cable_hint".to_owned(),
                    InspectValue::Text(match self.gesture {
                        Gesture::Cable {
                            hint: Some(Ok(text) | Err(text)),
                            ..
                        } => text.to_owned(),
                        _ => String::new(),
                    }),
                ),
                (
                    "selected_module".to_owned(),
                    InspectValue::Text(self.selected.map(card_key).unwrap_or_default()),
                ),
                (
                    "route_modules".to_owned(),
                    InspectValue::Text(
                        self.related
                            .iter()
                            .map(|id| card_key(*id))
                            .collect::<Vec<_>>()
                            .join(" "),
                    ),
                ),
            ]
            .into_iter()
            .collect(),
            semantics: Some(
                Semantics::new(SemanticRole::Group)
                    .name(A::NAME)
                    .description("Drag modules; middle-drag to pan; Ctrl/Cmd+wheel to zoom."),
            ),
            ..ComponentDetails::default()
        }
    }
}
