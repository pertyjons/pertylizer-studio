//! Draws the rows of the song.
use super::{
    super::paint::{covered_line, held_line, right},
    *,
};
use ColorRole::{Info, Muted, OnSurface, Outline, Primary, Secondary, SurfaceContainer, Warning};
use cells::{number, texts};

impl SongTracker {
    pub(super) fn paint_song(&self, p: &mut Painter) -> Result<(), DrawError> {
        let Some(plan) = &self.plan else {
            return Ok(());
        };
        let width = p.size().width();
        p.fill_rect(Rect::new(0., 0., width, TOP)?, p.color(SurfaceContainer));
        if plan.slots.is_empty() {
            let text = "Add an instrument track to see its notes here";
            let text = p.text(text, None, pert_ui::TextStyle::Body)?;
            return text.paint(p, Point::new(8., 3.)?, p.color(Muted));
        }
        let head = if self.held.is_some() {
            "● Held"
        } else {
            "Time Row"
        };
        right(p, 0., ROW, GUTTER, head, Primary)?;
        self.paint_heads(p, plan)?;
        let shown = self.shown(plan);
        let window = plan.window(
            shown.start,
            shown.len(),
            self.slots(plan).map(|(_, slot, _)| slot),
        );
        for (index, row) in shown.enumerate() {
            self.paint_row(p, plan, &window, row, TOP + index as f32 * ROW)?;
        }
        self.paint_curves(p, plan)?;
        if let Some(bar) = self.scrollbar(plan)? {
            p.fill_rect(bar.track(), p.color(SurfaceContainer));
            bar.paint(p, self.grab.is_some());
        }
        Ok(())
    }

    fn paint_heads(&self, p: &mut Painter, plan: &Plan) -> Result<(), DrawError> {
        let here = self.slot(plan);
        let mut named = None;
        for (index, slot, x) in self.slots(plan) {
            let (Slot::Clips(group) | Slot::Curve(group, _) | Slot::Voice(group, _)) = slot;
            let role = if index == here { Primary } else { Muted };
            if named != Some(group)
                && let Some(entry) = plan.groups.get(group)
            {
                named = Some(group);
                // The name goes on over the voices of the track.
                let end = (self.slots(plan))
                    .filter(|(_, slot, _)| {
                        matches!(slot, Slot::Clips(g) | Slot::Curve(g,_) | Slot::Voice(g, _) if *g == group)
                    })
                    .map(|(_, slot, x)| x + self.width(slot))
                    .fold(x, f32::max);
                let mut name = entry.name.clone();
                if entry.lane > 0 {
                    name.push_str(&format!(" · overlap {}", entry.lane));
                }
                p.fill_rect(Rect::new(x, 0., 1., TOP)?, p.color(Outline));
                left(p, x + 1., 0., end - x - 1., &name, OnSurface)?;
            }
            let labels = match slot {
                Slot::Curve(_, i) => {
                    left(
                        p,
                        x + 5.,
                        ROW,
                        self.width(slot) - 5.,
                        &plan.curves[i].title(),
                        role,
                    )?;
                    continue;
                }
                Slot::Clips(_) => {
                    left(p, x + 5., ROW, self.width(slot) - 5., "Clip", role)?;
                    continue;
                }
                Slot::Voice(_, voice) => [
                    format!("V{}", voice + 1),
                    "Vel".into(),
                    "Len".into(),
                    "Off".into(),
                    "Cmd".into(),
                ],
            };
            for (field, label) in labels.iter().take(self.fields(slot)).enumerate() {
                let (offset, width) = self.field_box(slot, field);
                right(p, x + offset, ROW, width, label, role)?;
            }
        }
        Ok(())
    }

    fn paint_row(
        &self,
        p: &mut Painter,
        plan: &Plan,
        window: &Window,
        row: usize,
        y: f32,
    ) -> Result<(), DrawError> {
        let width = p.size().width();
        let tick = plan.tick(row).as_u64();
        let beat = SongTick::TICKS_PER_QUARTER;
        let strong = tick.is_multiple_of(beat);
        let playing = self.playing == Some(row);
        if playing || strong {
            let role = if playing {
                ColorRole::SelectionFocused
            } else {
                SurfaceContainer
            };
            p.fill_rect(Rect::new(0., y, width, ROW)?, p.color(role));
        }
        if playing {
            p.fill_rect(Rect::new(0., y, 3., ROW)?, p.color(Primary));
        }
        let label = number(row as u64, self.hex(), 2);
        let label_width = (label.len() as f32 * 9. + 8.).min(GUTTER);
        let role = if strong { Primary } else { Muted };
        right(p, GUTTER - label_width, y, label_width, &label, role)?;
        if strong && self.meter && label_width < GUTTER {
            let text = format!(
                "{}.{}",
                tick / phrase::BAR.as_u64() + 1,
                tick / beat % 4 + 1
            );
            right(p, 0., y, GUTTER - label_width, &text, Primary)?;
        }
        let here = self.slot(plan);
        for (index, slot, x) in self.slots(plan) {
            let cursor = index == here && plan.row(self.cursor) == row;
            p.fill_rect(Rect::new(x, y, 1., ROW)?, p.color(Outline));
            match slot {
                Slot::Curve(..) => {}
                Slot::Clips(group) => self.paint_clip(p, plan, window, (row, group), (x, y))?,
                Slot::Voice(group, voice) => {
                    self.paint_note(p, plan, window, (row, group, voice), (x, y), cursor)?;
                }
            }
            if cursor {
                let (offset, width) = self.field_box(slot, self.field);
                let accent = p.color(Primary);
                p.draw_shape(
                    Rect::new(x + offset, y, width, ROW)?,
                    Shape::RECTANGLE,
                    ShapeStyle::fill(accent.scale_alpha(0.18)?)
                        .with_border(Length::from(1), accent),
                )?;
            }
        }
        Ok(())
    }

    /// The name where a clip starts and at the top of the view, and its later passes.
    fn paint_clip(
        &self,
        p: &mut Painter,
        plan: &Plan,
        window: &Window,
        (row, group): (usize, usize),
        (x, y): (f32, f32),
    ) -> Result<(), DrawError> {
        let Some(clip) = plan.clip(group, row) else {
            return Ok(());
        };
        let armed = self.seen.as_ref().and_then(|seen| seen.armed) == Some(clip.id);
        let line = if armed { Primary } else { Muted };
        p.fill_rect(Rect::new(x + 3., y, 3., ROW)?, p.color(line));
        let text = self.clip_text(plan, window, row, group);
        let role = match (plan.row(clip.start) == row, armed) {
            (_, true) => Primary,
            (true, false) => OnSurface,
            (false, false) => Muted,
        };
        left(p, x + 9., y, CLIPS.min(self.available()) - 9., &text, role)
    }

    /// What the column with the clips says in a row.
    pub(super) fn clip_text(
        &self,
        plan: &Plan,
        window: &Window,
        row: usize,
        group: usize,
    ) -> String {
        let starts = |clip: &&Clip| plan.row(clip.start) == row;
        let mut names = plan.clips(group, row).filter(starts);
        if let Some(clip) = names.next() {
            return match names.count() {
                0 => clip.label.clone(),
                more => format!("{} +{more}", clip.label),
            };
        }
        if let Some(pass) = window.passes.get(&(row, group)) {
            return format!("↻ {}", pass.get().saturating_add(1));
        }
        let first = row == self.top(plan);
        let clip = plan.clip(group, row).filter(|_| first);
        clip.map_or_else(String::new, |clip| clip.label.clone())
    }

    fn paint_note(
        &self,
        p: &mut Painter,
        plan: &Plan,
        window: &Window,
        (row, group, voice): (usize, usize, usize),
        (x, y): (f32, f32),
        cursor: bool,
    ) -> Result<(), DrawError> {
        let slot = Slot::Voice(group, voice);
        let typed = cursor && !self.digits.is_empty();
        let Some(clip) = plan.clip(group, row) else {
            if typed {
                // A block can end after its clip.
                let (offset, width) = self.field_box(slot, self.field);
                return right(p, x + offset, y, width, &self.digits, Primary);
            }
            return Ok(());
        };
        if plan.problem(clip).is_some() {
            return right(p, x, y, self.width(slot), "?", Warning);
        }
        let mut values = cells::blank(self.hex());
        let mut marked = false;
        let mut roles = [Muted; FIELDS];
        let hits = window.cells.get(&(row, group, voice));
        let wide = self.width(slot) >= 32.;
        let held = wide && window.held.contains(&(row, group, voice));
        let covered = wide && window.covered.contains(&(row, group, voice));
        match hits.map(Vec::as_slice) {
            Some([hit]) => {
                if let Some((note, tone)) = plan.note(hit) {
                    marked = self.marked.contains(&(hit.pattern, hit.note));
                    let codes = commands::Code::of(note);
                    let chosen = if cursor {
                        commands::current(self.chosen, &codes)
                    } else {
                        None
                    };
                    let offset = hit.start.as_u64() - plan.tick(row).as_u64();
                    values = texts(note, &tone, offset, self.hex(), chosen);
                    // The accent colour is hard to read on a marked note.
                    let command = match (codes.is_empty(), marked) {
                        (true, _) => Muted,
                        (false, true) => OnSurface,
                        (false, false) => Primary,
                    };
                    roles = [OnSurface, Info, Secondary, Warning, command];
                }
            }
            Some(several) => {
                let more = window.dense.contains(&(row, group, voice));
                values[0] = format!("{}{}", several.len(), if more { "+" } else { "×" });
                roles[0] = Warning;
                let mut hits = several.iter();
                marked = hits.any(|hit| self.marked.contains(&(hit.pattern, hit.note)));
            }
            None if held => {
                values[0].clear();
                p.fill_rect(held_line(x, y)?, p.color(Secondary));
            }
            None if covered => values[0].clear(),
            None => {}
        }
        if marked {
            let cell = Rect::new(x + 1., y, self.width(slot) - 1., ROW)?;
            p.fill_rect(cell, p.color(ColorRole::SelectionFocused));
        }
        if covered {
            let edge = x + self.field_box(slot, 0).1;
            p.fill_rect(covered_line(edge, y)?, p.color(Secondary));
        }
        if typed {
            values[self.field].clone_from(&self.digits);
            roles[self.field] = if marked { OnSurface } else { Primary };
        }
        for field in 0..self.fields(slot) {
            let (offset, width) = self.field_box(slot, field);
            right(p, x + offset, y, width, &values[field], roles[field])?;
        }
        Ok(())
    }
}

/// Text from the left, cut off where the column ends.
pub(super) fn left(
    p: &mut Painter,
    x: f32,
    y: f32,
    width: f32,
    value: &str,
    role: ColorRole,
) -> Result<(), DrawError> {
    if value.is_empty() || width <= 0. {
        return Ok(());
    }
    let layout = p.text(value, None, pert_ui::TextStyle::Body)?;
    p.with_clip(Rect::new(x, y, width, ROW)?, |p| {
        layout.paint(p, Point::new(x + 3., y + 3.)?, p.color(role))
    })
}
