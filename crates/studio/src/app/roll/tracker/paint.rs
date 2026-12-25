use super::*;
use perty_project::automation::SongTick;

pub(super) const OFFSETS: [f32; 4] = [0., 48., 88., 153.];

fn pitch_name(note: MidiNote) -> String {
    let pitch = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ][usize::from(note.pitch_class())];
    let octave = note.octave();
    if octave < 0 {
        format!("{pitch}{octave}")
    } else {
        format!("{pitch:-<2}{octave}")
    }
}

fn number(value: u64, hex: bool, width: usize) -> String {
    if hex {
        format!("{value:0width$X}")
    } else {
        format!("{value:0width$}")
    }
}

fn right(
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

impl Roll {
    pub(in crate::app::roll) fn paint_tracker(
        &self,
        p: &mut Painter,
        bar: &Bar,
    ) -> Result<(), DrawError> {
        use ColorRole::{
            Info, Muted, OnSurface, Outline, Primary, Secondary, SurfaceContainer, Warning,
        };
        let t = &self.tracker;
        let width = p.size().width();
        let played = t.take_cells(bar, &self.take);
        let play = self.playhead.map(|tick| anchor(tick, t.spacing));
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

        for (v, x, _) in t.visible() {
            let fields = if t.compact_voice(v) { 1 } else { 4 };
            let role = if v == t.voice { Primary } else { Muted };
            for (field, label) in [
                format!("{}{}", if t.compact_voice(v) { "+" } else { "V" }, v + 1),
                "Vel".into(),
                "Len".into(),
                "Off".into(),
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
        for r in 0..t.rows.get() {
            let row = t.top(bar) + r;
            if row >= t.count(bar) {
                break;
            }
            let at = t.tick(row);
            let tick = at.as_u64();
            let beat = SongTick::TICKS_PER_QUARTER;
            let y = (r + 1) as f32 * ROW;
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
                let hidden = voices.first().is_some_and(|v| *v < t.leftmost())
                    || voices
                        .last()
                        .is_some_and(|v| *v >= t.leftmost() + t.visible().count());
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
            for (v, x, w) in t.visible() {
                let fields = if t.compact_voice(v) { 1 } else { 4 };
                let slot = Rect::new(x, y, w, ROW)?;
                p.fill_rect(Rect::new(x, y, 1., ROW)?, p.color(Outline));
                let hit = t
                    .lanes
                    .columns
                    .get(v)
                    .and_then(|lane| lane.range(..=at).next_back());
                let mut values = [
                    "···".to_owned(),
                    if t.hex { "··" } else { "···" }.into(),
                    "····".into(),
                    "···".into(),
                ];
                let mut roles = [Muted; 4];
                if let Some((&start, &(id, index))) = hit
                    && let Some((_, tone)) = bar.notes.get(index)
                    && let Ok(n) = bar.note(id)
                {
                    if start == at {
                        if self.marked.contains(&id) {
                            p.fill_rect(slot, p.color(ColorRole::SelectionFocused));
                        }
                        let velocity = (tone.velocity.as_unit().as_normalized().as_f32() * 127.)
                            .round() as u64;
                        values = [
                            pitch_name(tone.pitch),
                            number(velocity, t.hex, if t.hex { 2 } else { 3 }),
                            n.duration.map_or_else(
                                || "Auto".into(),
                                |_| number(tone.length.as_u64(), t.hex, 4),
                            ),
                            format!("+{}", number(tone.start.as_u64() - tick, t.hex, 2)),
                        ];
                        roles = [OnSurface, Info, Secondary, Warning];
                    } else if n.duration.is_some() && tone.end() > at && w >= 32. {
                        values[0].clear();
                        p.fill_rect(Rect::new(x + 30., y, 2., ROW)?, p.color(Secondary));
                    }
                }
                // A note of the pattern keeps its cell. Only free cells show played keys.
                if roles == [Muted; 4]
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
                        let velocity = part.tone.velocity.as_unit().as_normalized().as_f32();
                        values = [
                            pitch_name(part.tone.pitch),
                            number(
                                (velocity * 127.).round() as u64,
                                t.hex,
                                if t.hex { 2 } else { 3 },
                            ),
                            number(part.tone.length.as_u64(), t.hex, 4),
                            format!("+{}", number(part.tone.start.as_u64() - tick, t.hex, 2)),
                        ];
                        roles = [role; 4];
                    } else if w >= 32. {
                        values[0].clear();
                        p.fill_rect(Rect::new(x + 30., y, 2., ROW)?, color);
                    }
                }
                for field in 0..fields {
                    let left = x + t.field_x(v, field);
                    let w = t.field_width(v, field);
                    if w <= 0. {
                        continue;
                    }
                    if anchor(t.cursor, t.spacing) == at && v == t.voice && field == t.field {
                        let accent = p.color(Primary);
                        p.draw_shape(
                            Rect::new(left, y, w, ROW)?,
                            Shape::RECTANGLE,
                            ShapeStyle::fill(accent.scale_alpha(0.18)?)
                                .with_border(Length::from(1), accent),
                        )?;
                        if !t.digits.is_empty() {
                            values[field].clone_from(&t.digits);
                            roles[field] = Primary;
                        }
                    }
                    right(p, left, y, w, &values[field], roles[field])?;
                }
            }
        }
        self.paint_navigation(p, bar)
    }
}

#[cfg(test)]
mod tests;
