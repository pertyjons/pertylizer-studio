//! What the timeline shows, for inspection. Positions are local pixels.
use super::*;
use crate::components::inspection::{identity, object};
use pert_ui::{InspectValue as Value, SemanticRole, Semantics};

impl Timeline {
    pub(super) fn inspect_timeline(&self) -> ComponentDetails {
        let mut details = ComponentDetails {
            semantics: Some(Semantics::new(SemanticRole::Table).name("Arrangement timeline")),
            ..Default::default()
        };
        let Some(g) = self.grid.get() else {
            return details;
        };
        let (first, count) = g.window();
        let bar = |at| self.bars.position(at);
        let [from, to] = [first, first + count].map(|at| bar(time(at)));
        let shown = self.bars.at(time(first));
        let [left, right] = [shown.start, shown.end].map(|at| bars::x(g, at));
        let state = object([
            ("first_bar", Value::Number(from + 1.)),
            ("visible_bars", Value::Number(to - from)),
            ("bar_width", Value::from(right - left)),
            ("first_bar_x", Value::from(g.x(first))),
            ("loop", self.inspect_loop(g)),
            ("sections", self.inspect_sections(g)),
            ("meter", self.inspect_meter(g)),
            ("tempo", self.inspect_tempo(g)),
            ("tracks", self.inspect_tracks(g)),
            (
                "playing_bar",
                self.playhead.map_or(Value::Bool(false), |at| {
                    Value::Number(bar(SongTick::new(at.as_u64())) + 1.)
                }),
            ),
        ]);
        details.properties.insert("timeline".into(), state);
        details
    }

    /// Visible tracks with the clips that reach into the visible bars.
    /// `y` and `height` describe the part that is in view.
    fn inspect_tracks(&self, g: crate::components::interval::Geometry) -> Value {
        let rows = g.visible_rows().filter_map(|index| {
            let row = self.rows.get(index as usize)?;
            // The first and last rows can be partly out of view.
            let top = g.y(index).max(g.body.y());
            let bottom = (g.y(index) + g.height).min(g.body.y() + g.body.height());
            if bottom <= top {
                return None;
            }
            let clips = row.cells.iter().filter_map(|clip| {
                let left = g.x(clip.left()).max(LEFT);
                let right = g.x(clip.right()).min(LEFT + g.body.width());
                (right > left).then(|| self.inspect_clip(clip, left, right))
            });
            Some(object([
                ("track", identity(row.id.as_u64())),
                ("name", Value::Text(row.name.clone())),
                ("muted", Value::Bool(row.mix.mute)),
                ("y", Value::from(top)),
                ("height", Value::from(bottom - top)),
                ("clips", Value::List(clips.collect())),
            ]))
        });
        Value::List(rows.collect())
    }

    /// `x` and `width` describe the part that is in view.
    fn inspect_clip(&self, clip: &Clip, left: f32, right: f32) -> Value {
        let id = clip.placement.id;
        let start = clip.placement.start;
        let end = SongTick::new(start.as_u64().saturating_add(clip.length.as_u64()));
        let [from, to] = [start, end].map(|at| self.bars.position(at));
        object([
            ("clip", identity(id.as_u64())),
            ("pattern", identity(clip.placement.pattern.as_u64())),
            ("start_bar", Value::Number(from + 1.)),
            ("bars", Value::Number(to - from)),
            ("linked", Value::Bool(clip.shared)),
            ("selected", Value::Bool(self.marked.contains(&id))),
            (
                "playing",
                Value::Bool(self.playhead.is_some_and(|at| clip.active(at))),
            ),
            ("x", Value::from(left)),
            ("width", Value::from(right - left)),
        ])
    }
}
