//! What the song's Tracker shows, for inspection. Positions are local pixels.
use super::*;
use crate::components::inspection::{identity, number, object};
use pert_ui::{InspectValue as Value, SemanticRole, Semantics};

impl SongTracker {
    pub(super) fn details(&self) -> ComponentDetails {
        let semantics = Semantics::new(SemanticRole::Table).name("Tracker, all tracks");
        let mut details = ComponentDetails {
            semantics: Some(semantics),
            ..Default::default()
        };
        if let Some(plan) = &self.plan {
            let state = self.inspect_song(plan);
            details.properties.insert("song".into(), state);
        }
        details
    }

    fn inspect_song(&self, plan: &Plan) -> Value {
        let shown = self.shown(plan);
        let window = plan.window(
            shown.start,
            shown.len(),
            self.slots(plan).map(|(_, slot, _)| slot),
        );
        let clip = self.clip(plan).map(|clip| identity(clip.id.as_u64()));
        object([
            (
                "cursor",
                object([
                    ("row", number(plan.row(self.cursor))),
                    ("column", number(self.slot(plan))),
                    ("field", number(self.field)),
                    ("clip", clip.unwrap_or(Value::Bool(false))),
                ]),
            ),
            ("typed", Value::Text(self.digits.clone())),
            ("selected_notes", number(self.marked.len())),
            (
                "held_chord",
                Value::List(
                    self.held
                        .iter()
                        .flat_map(|held| held.pitches())
                        .map(|pitch| Value::Text(note_name(pitch)))
                        .collect(),
                ),
            ),
            ("ticks_per_row", number(plan.spacing.as_u64())),
            ("rows", number(plan.count())),
            ("first_row", number(shown.start)),
            ("visible_rows", number(shown.len())),
            ("row_height", Value::from(ROW)),
            ("first_row_y", Value::from(self.origin(plan).y(TOP))),
            ("columns", self.inspect_columns(plan)),
            ("clips", self.inspect_clips(plan, &window)),
            ("cells", self.inspect_cells(plan, &window)),
            (
                "playing_row",
                self.playing.map_or(Value::Bool(false), number),
            ),
        ])
    }

    fn inspect_columns(&self, plan: &Plan) -> Value {
        let columns = self.slots(plan).filter_map(|(index, slot, x)| {
            let (group, what) = match slot {
                Slot::Curve(group, i) => (group, plan.curves[i].title()),
                Slot::Clips(group) => (group, "clips".to_owned()),
                Slot::Voice(group, voice) => (group, format!("voice {}", voice + 1)),
            };
            let group = plan.groups.get(group)?;
            let edges =
                (0..self.fields(slot)).map(|field| Value::from(x + self.field_box(slot, field).0));
            Some(object([
                ("column", number(index)),
                ("track", Value::Text(group.name.clone())),
                ("lane", number(group.lane + 1)),
                ("shows", Value::Text(what)),
                ("fields_x", Value::List(edges.collect())),
                ("width", Value::from(self.width(slot))),
            ]))
        });
        Value::List(columns.collect())
    }

    fn inspect_clips(&self, plan: &Plan, window: &Window) -> Value {
        let mut texts = Vec::new();
        for row in self.shown(plan) {
            for (index, slot, _) in self.slots(plan) {
                if let Slot::Clips(group) = slot {
                    let text = self.clip_text(plan, window, row, group);
                    if !text.is_empty() {
                        texts.push(object([
                            ("row", number(row)),
                            ("column", number(index)),
                            ("text", Value::Text(text)),
                        ]));
                    }
                }
            }
        }
        Value::List(texts)
    }

    /// The note starts in view, one entry for each time that a note is played.
    fn inspect_cells(&self, plan: &Plan, window: &Window) -> Value {
        let mut cells = Vec::new();
        for ((row, group, voice), hits) in &window.cells {
            let slot = Slot::Voice(*group, *voice);
            let Some((column, ..)) = self.slots(plan).find(|(_, s, _)| *s == slot) else {
                continue;
            };
            for hit in hits {
                let Some((note, tone)) = plan.note(hit) else {
                    continue;
                };
                cells.push(object([
                    ("row", number(*row)),
                    ("column", number(column)),
                    ("note", Value::Text(note_name(tone.pitch))),
                    ("clip", identity(hit.placement.as_u64())),
                    ("pass", number(hit.pass.get().saturating_add(1))),
                    (
                        "selected",
                        Value::Bool(self.marked.contains(&(hit.pattern, hit.note))),
                    ),
                    ("tick", number(hit.start.as_u64())),
                    (
                        "ends",
                        if note.duration.is_some() {
                            number(hit.end.as_u64())
                        } else {
                            Value::Text("automatic".into())
                        },
                    ),
                ]));
            }
        }
        Value::List(cells)
    }
}
