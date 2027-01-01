//! What the curve shows, for inspection. Positions are local pixels.
use super::*;
use crate::components::inspection::{identity, object};
use pert_ui::{InspectValue as Value, SemanticRole, Semantics};

const HELP: &str = "Click to add a point and drag it to its place. Drag a hollow handle to \
bend the line. Right-click a point to remove it. Shift-click points or Shift-drag around them \
to select several.";

impl Editor {
    pub(super) fn inspect_curve(&self) -> ComponentDetails {
        let mut semantics = Semantics::new(SemanticRole::Group);
        semantics = match &self.plot {
            Ok(plot) => semantics.name(format!("Automation of {}", plot.name)),
            Err(reason) => semantics.name(format!("Automation. {reason}")),
        };
        semantics.description = Some(HELP.to_owned());
        let mut details = ComponentDetails {
            semantics: Some(semantics),
            ..Default::default()
        };
        let (Ok(plot), Some(g)) = (&self.plot, self.grid.get()) else {
            return details;
        };
        let points = self
            .points()
            .iter()
            .enumerate()
            .filter_map(|(index, point)| {
                let place = self.place(g, point).ok()?;
                Some(object([
                    ("time", Value::Text(Self::time(point.at))),
                    ("value", Value::Text(plot.scale.text(shape::level(point)))),
                    ("curve", Value::Text(format!("{:?}", point.curve))),
                    ("selected", Value::Bool(self.selected.contains(&index))),
                    ("x", Value::from(place.x())),
                    ("y", Value::from(place.y())),
                ]))
            });
        let state = object([
            ("lane", identity(plot.lane.id.as_u64())),
            ("changes", Value::Text(plot.name.clone())),
            ("points", Value::List(points.collect())),
        ]);
        details.properties.insert("automation".into(), state);
        details
    }
}
