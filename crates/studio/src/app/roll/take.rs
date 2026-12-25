//! Draws the keys played over a loop beside the notes of the pattern.
use super::*;
use crate::app::playback::Part;
use crate::components::inspection::number;
use pert_ui::InspectValue as Value;

/// Recorded keys look different from keys that are only shown.
pub(super) fn role(part: &Part) -> ColorRole {
    if part.recorded {
        ColorRole::Error
    } else {
        ColorRole::Success
    }
}

impl Roll {
    pub(super) fn paint_take(&self, p: &mut Painter, g: Geometry) -> Result<(), DrawError> {
        for part in self.take.iter().filter(|part| self.shows(part.tone.pitch)) {
            let color = p.color(role(part));
            let (fill, border) = if part.latest {
                (0.45, 1.)
            } else {
                (0.12, 0.45)
            };
            p.draw_shape(
                note_box(g, part.tone, self.high)?.inset(Length::from(1)),
                Shape::rounded(Length::new(3.)?),
                ShapeStyle::fill(color.scale_alpha(fill)?)
                    .with_border(Length::from(1), color.scale_alpha(border)?),
            )?;
        }
        Ok(())
    }

    /// The played keys, with their Tracker voice when that view is open.
    pub(super) fn inspect_take(&self) -> Value {
        let cells = match &self.bar {
            Ok(bar) if self.tracker.enabled => self.tracker.take_cells(bar, &self.take),
            _ => tracker::TakeCells::default(),
        };
        let part = |(index, part): (usize, &Part)| {
            let mut fields = vec![
                ("note", Value::Text(note_name(part.tone.pitch))),
                ("start", number(part.tone.start.as_u64())),
                ("length", number(part.tone.length.as_u64())),
                ("pass", number(part.pass.as_u64().saturating_add(1))),
                ("latest", Value::Bool(part.latest)),
                ("held", Value::Bool(part.held)),
                ("continued", Value::Bool(part.continued)),
                ("recorded", Value::Bool(part.recorded)),
            ];
            if let Some(voice) = cells.voice(index) {
                fields.push(("voice", number(voice + 1)));
            }
            Value::Object(
                fields
                    .into_iter()
                    .map(|(name, value)| (name.to_owned(), value))
                    .collect(),
            )
        };
        Value::List(self.take.iter().enumerate().map(part).collect())
    }
}
