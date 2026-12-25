//! What the Tracker shows, for inspection. Positions are local pixels.
use super::*;
use crate::components::inspection::{number, object};
use pert_ui::InspectValue as Value;

const FIELDS: [&str; 4] = ["note", "velocity", "length", "offset"];

impl Roll {
    pub(in crate::app::roll) fn inspect_tracker(&self, bar: &Bar) -> Value {
        let t = &self.tracker;
        let top = t.top(bar);
        let rows = t.rows.get().min(t.count(bar).saturating_sub(top));
        let held = t.pending.as_ref();
        object([
            (
                "cursor",
                object([
                    ("tick", number(t.cursor.as_u64())),
                    ("row", number(t.cursor.as_u64() / t.spacing.as_u64())),
                    ("voice", number(t.voice + 1)),
                    (
                        "field",
                        Value::Text(FIELDS.get(t.field).copied().unwrap_or("note").into()),
                    ),
                ]),
            ),
            ("typed", Value::Text(t.digits.clone())),
            ("ticks_per_row", number(t.spacing.as_u64())),
            ("rows", number(t.count(bar))),
            ("first_row", number(top)),
            ("visible_rows", number(rows)),
            ("row_height", Value::Number(f64::from(ROW))),
            ("first_row_y", Value::Number(f64::from(ROW))),
            ("voices", self.inspect_voices()),
            ("selected_notes", number(self.marked.len())),
            (
                "held_chord",
                Value::List(held.map_or_else(Vec::new, |chord| chord.pitches().collect())),
            ),
            (
                "playing_row",
                self.playhead.map_or(Value::Bool(false), |at| {
                    number(at.as_u64() / t.spacing.as_u64())
                }),
            ),
            ("cells", Value::List(self.inspect_cells(bar, top, rows))),
        ])
    }

    /// Visible columns with the left edge of each field.
    fn inspect_voices(&self) -> Value {
        let t = &self.tracker;
        let columns = t.visible().map(|(voice, x, width)| {
            let fields = if t.compact_voice(voice) { 1 } else { 4 };
            let edges = (0..fields).map(|f| Value::Number(f64::from(x + t.field_x(voice, f))));
            object([
                ("voice", number(voice + 1)),
                ("fields_x", Value::List(edges.collect())),
                ("width", Value::Number(f64::from(width))),
            ])
        });
        Value::List(columns.collect())
    }

    /// Visible note starts, in row order.
    fn inspect_cells(&self, bar: &Bar, top: usize, rows: usize) -> Vec<Value> {
        let t = &self.tracker;
        let mut cells = Vec::new();
        for row in top..top + rows {
            let at = t.tick(row);
            for (voice, _, _) in t.visible() {
                let Some(&(id, index)) = t.lanes.columns.get(voice).and_then(|lane| lane.get(&at))
                else {
                    continue;
                };
                let (Some((_, tone)), Ok(note)) = (bar.notes.get(index), bar.note(id)) else {
                    continue;
                };
                let velocity = tone.velocity.as_unit().as_normalized().as_f32() * 127.;
                let mut cell = vec![
                    ("row", number(row)),
                    ("voice", number(voice + 1)),
                    ("note", Value::Text(note_name(tone.pitch))),
                    ("velocity", Value::Number(f64::from(velocity.round()))),
                    ("length", number(tone.length.as_u64())),
                    ("offset", number(tone.start.as_u64() - at.as_u64())),
                ];
                if note.duration.is_none() {
                    cell.push(("automatic_length", Value::Bool(true)));
                }
                if self.marked.contains(&id) {
                    cell.push(("selected", Value::Bool(true)));
                }
                cells.push(Value::Object(
                    cell.into_iter()
                        .map(|(name, v)| (name.to_owned(), v))
                        .collect(),
                ));
            }
        }
        cells
    }
}
