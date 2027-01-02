use super::*;
use cells::{number, pitch_name};
use perty_project::automation::SongTick;

pub(super) const OFFSETS: [f32; FIELDS] = [0., 48., 88., 153., 210.];

pub(super) fn right(
    p: &mut Painter,
    x: f32,
    y: f32,
    width: f32,
    value: &str,
    role: ColorRole,
) -> Result<(), DrawError> {
    let layout = p.text(value, None, pert_ui::TextStyle::Monospace)?;
    p.with_clip(Rect::new(x, y, width, ROW)?, |p| -> Result<(), DrawError> {
        if layout.size().width() > width - 6. {
            p.text("…", None, pert_ui::TextStyle::Monospace)?.paint(
                p,
                Point::new(x + 4., y + 3.)?,
                p.color(role),
            )
        } else {
            layout.paint(
                p,
                Point::new(x + width - layout.size().width() - 4., y + 3.)?,
                p.color(role),
            )
        }
    })
}

impl Tracker {
    fn field_width(&self, v: usize, field: usize) -> f32 {
        self.field_x(v, field + 1) - self.field_x(v, field)
    }
}

/// The line of a note that sounds on.
pub(super) fn held_line(x: f32, y: f32) -> Result<Rect, DrawError> {
    Ok(Rect::new(x + 30., y, 2., ROW)?)
}

/// The line of a note that sounds on under a later one, at the right edge of the note column.
pub(super) fn covered_line(edge: f32, y: f32) -> Result<Rect, DrawError> {
    Ok(Rect::new(edge - 2., y, 2., ROW)?)
}

impl Roll {
    pub(in crate::app::roll) fn paint_tracker(
        &self,
        p: &mut Painter,
        bar: &Bar,
    ) -> Result<(), DrawError> {
        use ColorRole::{Muted, Primary, SurfaceContainer};
        let t = &self.tracker;
        let width = p.size().width();
        p.fill_rect(Rect::new(0., 0., width, ROW)?, p.color(SurfaceContainer));
        right(
            p,
            0.,
            0.,
            GUTTER,
            if t.pending.is_some() {
                "● Held"
            } else {
                "Time Row"
            },
            Primary,
        )?;
        self.paint_lane_names(p)?;

        for (v, x, _) in t.visible() {
            let fields = if t.compact_voice(v) { 1 } else { FIELDS };
            let role = if v == t.voice && t.lane().is_none() {
                Primary
            } else {
                Muted
            };
            for (field, label) in [
                format!("{}{}", if t.compact_voice(v) { "+" } else { "V" }, v + 1),
                "Vel".into(),
                "Len".into(),
                "Off".into(),
                "Cmd".into(),
            ]
            .iter()
            .take(fields)
            .enumerate()
            {
                right(
                    p,
                    x + t.field_x(v, field),
                    0.,
                    t.field_width(v, field),
                    label,
                    role,
                )?;
            }
        }
        let body = Rect::new(0., ROW, width, t.body_height(p.size()))?;
        p.with_clip(body, |p| self.paint_tracker_rows(p, bar))?;
        self.paint_navigation(p, bar)
    }

    fn paint_tracker_rows(&self, p: &mut Painter, bar: &Bar) -> Result<(), DrawError> {
        use ColorRole::{
            Info, Muted, OnSurface, Outline, Primary, Secondary, SurfaceContainer, Warning,
        };
        let t = &self.tracker;
        let width = p.size().width();
        let played = t.take_cells(&self.take);
        let play = self.playhead.map(|tick| anchor(tick, t.spacing));
        let start = t.origin(bar).y(ROW);
        for (r, row) in t.shown(bar).enumerate() {
            let at = t.tick(row);
            let tick = at.as_u64();
            let beat = SongTick::TICKS_PER_QUARTER;
            let y = start + r as f32 * ROW;
            let strong = tick.is_multiple_of(beat);
            if strong || play == Some(at) {
                p.fill_rect(
                    Rect::new(0., y, width, ROW)?,
                    p.color(if play == Some(at) {
                        ColorRole::SelectionFocused
                    } else {
                        SurfaceContainer
                    }),
                );
            }
            if play == Some(at) {
                p.fill_rect(Rect::new(0., y, 3., ROW)?, p.color(Primary));
            }
            let row_label = number(row as u64, t.hex, 2);
            let row_width = (row_label.len() as f32 * 9. + 8.).min(GUTTER);
            if let Some(voices) = t.lanes.attacks.get(&at)
                && voices.len() > 1
                && row_width < GUTTER
            {
                let first = t.leftmost().saturating_sub(t.lane_count());
                let hidden = voices.first().is_some_and(|v| *v < first)
                    || (voices.last()).is_some_and(|v| *v >= first + t.visible().count());
                right(
                    p,
                    0.,
                    y,
                    GUTTER - row_width,
                    &format!("{}{}", voices.len(), if hidden { "+" } else { "×" }),
                    if hidden { Warning } else { Secondary },
                )?;
            } else if strong && row_width < GUTTER {
                right(
                    p,
                    0.,
                    y,
                    GUTTER - row_width,
                    &format!(
                        "{}.{}",
                        tick / phrase::BAR.as_u64() + 1,
                        tick / beat % 4 + 1
                    ),
                    Primary,
                )?;
            }
            right(
                p,
                GUTTER - row_width,
                y,
                row_width,
                &row_label,
                if strong { Primary } else { Muted },
            )?;
            self.paint_lane_row(p, bar, row, y)?;
            for (v, x, w) in t.visible() {
                let fields = if t.compact_voice(v) { 1 } else { FIELDS };
                let slot = Rect::new(x, y, w, ROW)?;
                p.fill_rect(Rect::new(x, y, 1., ROW)?, p.color(Outline));
                let hit = t.lanes.columns.get(v).and_then(|lane| lane.get(&at));
                let mut values = cells::blank(t.hex);
                let mut roles = [Muted; FIELDS];
                let mut marked = false;
                let mut covered = t.lanes.covered(v, at, at);
                if let Some(&(id, index)) = hit
                    && let Some((_, tone)) = bar.notes.get(index)
                    && let Ok(n) = bar.note(id)
                {
                    marked = self.marked.contains(&id);
                    if marked {
                        p.fill_rect(slot, p.color(ColorRole::SelectionFocused));
                    }
                    let here = v == t.voice && anchor(t.cursor, t.spacing) == at;
                    // The cursor shows the command it is on, other cells the first.
                    let codes = commands::Code::of(n);
                    let chosen = if here { t.command(&codes) } else { None };
                    values = cells::texts(n, tone, tone.start.as_u64() - tick, t.hex, chosen);
                    // The accent colour is hard to read on a marked note.
                    let command = match (codes.is_empty(), marked) {
                        (true, _) => Muted,
                        (false, true) => OnSurface,
                        (false, false) => Primary,
                    };
                    roles = [OnSurface, Info, Secondary, Warning, command];
                    covered = t.lanes.covered(v, at, tone.start);
                } else if w >= 32. && t.lanes.last_sounds(bar, v, at) {
                    values[0].clear();
                    p.fill_rect(held_line(x, y)?, p.color(Secondary));
                } else if covered {
                    values[0].clear();
                }
                if covered && w >= 32. {
                    let edge = x + t.field_width(v, 0);
                    p.fill_rect(covered_line(edge, y)?, p.color(Secondary));
                }
                // A note of the pattern keeps its cell. Only free cells show played keys.
                if roles == [Muted; FIELDS]
                    && values[0] == "···"
                    && let Some((part, first)) = played.at(&self.take, v, at)
                {
                    let color = p.color(crate::app::roll::take::role(&part));
                    let (fill, role) = if part.latest {
                        (0.18, OnSurface)
                    } else {
                        (0.07, Muted)
                    };
                    p.fill_rect(slot, color.scale_alpha(fill)?);
                    // A key held over the wrap has no second attack.
                    if first && !part.continued {
                        values = [
                            pitch_name(part.tone.pitch),
                            cells::velocity(&part.tone, t.hex),
                            number(part.tone.length.as_u64(), t.hex, 4),
                            format!("+{}", number(part.tone.start.as_u64() - tick, t.hex, 2)),
                            "··".into(),
                        ];
                        roles = [role; FIELDS];
                    } else if w >= 32. {
                        values[0].clear();
                        p.fill_rect(held_line(x, y)?, color);
                    }
                }
                for field in 0..fields {
                    let left = x + t.field_x(v, field);
                    let w = t.field_width(v, field);
                    if w <= 0. {
                        continue;
                    }
                    if t.lane().is_none()
                        && anchor(t.cursor, t.spacing) == at
                        && v == t.voice
                        && field == t.field
                    {
                        let accent = p.color(Primary);
                        p.draw_shape(
                            Rect::new(left, y, w, ROW)?,
                            Shape::RECTANGLE,
                            ShapeStyle::fill(accent.scale_alpha(0.18)?)
                                .with_border(Length::from(1), accent),
                        )?;
                        if !t.digits.is_empty() {
                            values[field].clone_from(&t.digits);
                            roles[field] = if marked { OnSurface } else { Primary };
                        }
                    }
                    right(p, left, y, w, &values[field], roles[field])?;
                }
            }
        }
        t.paint_plots(p, bar)
    }
}
