//! Paints the grid, notes and playhead.
use super::*;

impl Roll {
    pub(super) fn paint_roll(&self, p: &mut Painter) -> Result<(), DrawError> {
        if self.tracker.enabled
            && let Ok(bar) = &self.bar
        {
            return self.paint_tracker(p, bar);
        }
        let ink = p.color(ColorRole::OnSurface);
        let (Some(g), Ok(bar)) = (self.grid.get(), &self.bar) else {
            let reason = self
                .bar
                .as_ref()
                .err()
                .copied()
                .unwrap_or("Enlarge the Piano Roll");
            return p.text(reason, None, pert_ui::TextStyle::Caption)?.paint(
                p,
                Point::new(8., 8.)?,
                ink,
            );
        };
        self.paint_lane(p, g, bar)?;
        let cells: Vec<_> = g.cells(|i| phrase::beat(i, g.width())).collect();
        g.ruler(p, &cells)?;
        let map_color = p.color(ColorRole::Secondary);
        let spans = || {
            bar.notes
                .iter()
                .filter(|(_, n)| self.shows(n.pitch))
                .map(|(id, n)| crate::components::interval::Span {
                    row: u32::from(self.high.as_u8() - n.pitch.as_u8()),
                    start: step(n.start),
                    end: step(n.end()),
                    color: map_color,
                    selected: self.marked.contains(id),
                })
        };
        g.overview(p, spans(), self.playhead.map(step))?;
        self.paint_keys(p, g, bar)?;
        p.with_clip(g.body, |p| -> Result<(), DrawError> {
            self.paint_divisions(p, g)?;
            self.paint_ghosts(p, g)?;
            self.paint_notes(p, g, bar)?;
            self.paint_hits(p, g)?;
            self.paint_take(p, g)?;
            self.paint_marks(p, g)?;
            Ok(())
        })?;
        if self.grid.corner_map {
            g.paint_corner(p, spans(), self.playhead.map(step))?;
        }
        Ok(())
    }

    /// Whether the visible keys include `pitch`.
    pub(super) fn shows(&self, pitch: MidiNote) -> bool {
        (self.low..=self.high).contains(&pitch)
    }

    /// The keys that sound at the playhead.
    fn active_keys(&self, bar: &Bar) -> [bool; 128] {
        let mut active_keys = [false; 128];
        if let Some(at) = self.playhead {
            for (_, n) in bar.notes.iter().take_while(|(_, n)| n.start <= at) {
                if at < n.end() && n.velocity.as_unit() != UnitValue::MIN {
                    active_keys[usize::from(n.pitch.as_u8())] = true;
                }
            }
        }
        active_keys
    }

    fn paint_keys(&self, p: &mut Painter, g: Geometry, bar: &Bar) -> Result<(), DrawError> {
        let line = p.color(ColorRole::Outline);
        let size = p.size();
        let active_keys = self.active_keys(bar);
        p.with_clip(
            Rect::new(0., TOP, size.width(), g.body.height())?,
            |p| -> Result<(), DrawError> {
                for key in self.low.as_u8()..=self.high.as_u8() {
                    let Ok(note) = MidiNote::new(key) else {
                        continue;
                    };
                    let y = g.y(self.high.as_u8() - note.as_u8());
                    if matches!(note.pitch_class(), 1 | 3 | 6 | 8 | 10) {
                        p.fill_rect(
                            Rect::new(0., y, size.width(), g.height)?,
                            p.color(ColorRole::SurfaceContainer),
                        );
                    }
                    let black = matches!(note.pitch_class(), 1 | 3 | 6 | 8 | 10);
                    let key_width = if black { LEFT * 0.78 } else { LEFT - 1. };
                    let sounding =
                        self.keys.first() == Some(note) || active_keys[usize::from(note.as_u8())];
                    let key_color = if sounding {
                        p.color(ColorRole::Primary)
                    } else {
                        crate::app::keyboard::key_color(note)
                    };
                    p.fill_rect(Rect::new(0., y, key_width, g.height - 1.)?, key_color);
                    if g.height >= 14. || note.pitch_class() == 0 {
                        let label = p.text(&note_name(note), None, pert_ui::TextStyle::Caption)?;
                        let top = y + (g.height - label.size().height()) / 2.;
                        label.paint(
                            p,
                            Point::new(4., top)?,
                            if sounding {
                                p.color(ColorRole::OnPrimary)
                            } else {
                                crate::app::keyboard::key_ink(note)
                            },
                        )?;
                    }
                    p.fill_line(Rect::new(LEFT, y, size.width() - LEFT, 1.)?, line);
                }
                Ok(())
            },
        )
    }

    fn paint_divisions(&self, p: &mut Painter, g: Geometry) -> Result<(), DrawError> {
        let line = p.color(ColorRole::Outline);
        let size = p.size();
        for i in g.divisions() {
            let x = g.x(f64::from(i));
            let beat = i % 4 == 0;
            p.fill_line(
                Rect::new(x, TOP, if beat { 2. } else { 1. }, size.height() - TOP)?,
                line,
            );
        }
        let unit = self.snap.as_u64();
        let gap = g.width() * unit as f32 / STEP.as_u64() as f32;
        if gap >= 4. {
            let start = u64::from(g.visible_columns().start) * STEP.as_u64() / unit;
            let end = u64::from(g.visible_columns().end) * STEP.as_u64() / unit;
            for i in start..=end {
                p.fill_line(
                    Rect::new(g.x(step(ClipTick::new(i * unit))), TOP, 1., g.body.height())?,
                    p.color(ColorRole::Primary).scale_alpha(0.35)?,
                );
            }
        }
        Ok(())
    }

    /// Notes of other patterns, and the places dragged notes came from.
    fn paint_ghosts(&self, p: &mut Painter, g: Geometry) -> Result<(), DrawError> {
        let ink = p.color(ColorRole::OnSurface);
        if let Some(inputs) = &self.cache {
            let color = p
                .color(inputs.color)
                .scale_alpha(f32::from(inputs.opacity) / 100.)?;
            for n in &self.ghosts {
                if self.shows(n.pitch) {
                    p.fill_rect(note_box(g, *n, self.high)?.inset(Length::from(1)), color);
                }
            }
        }
        for n in &self.originals {
            if self.shows(n.pitch) {
                p.fill_rect(
                    note_box(g, *n, self.high)?.inset(Length::from(1)),
                    ink.scale_alpha(0.20)?,
                );
            }
        }
        Ok(())
    }

    /// The grace notes of ornaments as outlines over the notes, without what Note Grids make of them. A bar
    /// at the start marks hits that come before the pattern and are not heard.
    fn paint_hits(&self, p: &mut Painter, g: Geometry) -> Result<(), DrawError> {
        // A drag shows where the notes go. Their hits follow when it is done.
        if self.drag.is_some() {
            return Ok(());
        }
        // Seen on the background and on notes, also on selected ones.
        let color = p.color(ColorRole::OnSurface);
        for hit in self.hits.heard.iter().filter(|hit| self.shows(hit.pitch)) {
            let area = note_box(g, *hit, self.high)?;
            let area = Rect::new(area.x(), area.y(), area.width().max(4.), area.height())?;
            p.draw_shape(
                area.inset(Length::from(1)),
                Shape::rounded(Length::new(2.)?),
                ShapeStyle::fill(color.scale_alpha(0.12)?).with_border(Length::from(1), color),
            )?;
        }
        for pitch in self.hits.early.iter().filter(|p| self.shows(**p)) {
            let y = g.y(self.high.as_u8() - pitch.as_u8());
            p.fill_rect(
                Rect::new(g.x(0.), y + 1., 3., (g.height - 2.).max(1.))?,
                p.color(ColorRole::Warning),
            );
        }
        Ok(())
    }

    /// The notes as an ongoing drag would leave them.
    fn dragged(&self, bar: &Bar) -> Vec<Tone> {
        let mut preview = Vec::new();
        if let Some(d) = &self.drag
            && let Some(tone) = d.preview
        {
            if let Some((_, old)) = d.original
                && d.zone == Zone::Body
            {
                let dt = i64::try_from(tone.start.as_u64())
                    .ok()
                    .zip(i64::try_from(old.start.as_u64()).ok())
                    .map(|(a, b)| a - b);
                if let Some(dt) = dt
                    && let Some(group) = self.shifted(
                        bar,
                        dt,
                        i16::from(tone.pitch.as_u8()) - i16::from(old.pitch.as_u8()),
                    )
                    && group.iter().all(|(_, t)| {
                        self.shows(t.pitch) && t.end().as_u64() <= bar.length.as_u64()
                    })
                {
                    preview.extend(group.into_iter().map(|(_, n)| n));
                }
            } else {
                preview.push(tone);
            }
        }
        preview
    }

    fn paint_notes(&self, p: &mut Painter, g: Geometry, bar: &Bar) -> Result<(), DrawError> {
        let preview = self.dragged(bar);
        let show_original = preview.is_empty();
        for (tone, active) in bar
            .notes
            .iter()
            .filter(|(id, _)| {
                show_original
                    || !self.drag.as_ref().is_some_and(|d| {
                        d.original.is_some_and(|(key, _)| {
                            key == *id || (d.zone == Zone::Body && self.marked.contains(id))
                        })
                    })
            })
            .map(|(id, n)| (*n, self.marked.contains(id)))
            .chain(preview.into_iter().map(|n| (n, true)))
            .filter(|(tone, _)| self.shows(tone.pitch))
        {
            let x = g.x(step(tone.start));
            let end = g.x(step(tone.end()));
            let y = g.y(self.high.as_u8() - tone.pitch.as_u8());
            let color = p.color(
                if self.playhead.is_some_and(|at| {
                    tone.start <= at && at < tone.end() && tone.velocity.as_unit() != UnitValue::MIN
                }) {
                    ColorRole::OnSurface
                } else if active {
                    ColorRole::Secondary
                } else {
                    ColorRole::Primary
                },
            );
            p.draw_shape(
                Rect::new(x, y, (end - x).max(3.), g.height)?.inset(Length::new(1.)?),
                Shape::rounded(Length::new(3.)?),
                ShapeStyle::fill(color),
            )?;
            if end - x < 12. || g.height < 8. {
                continue;
            }
            for edge in [x + 3., end - 5.] {
                p.fill_line(
                    Rect::new(edge, y + 3., 2., g.height - 6.)?,
                    p.color(ColorRole::Surface),
                );
            }
        }
        Ok(())
    }

    /// The playhead and the selection rectangle.
    fn paint_marks(&self, p: &mut Painter, g: Geometry) -> Result<(), DrawError> {
        let ink = p.color(ColorRole::OnSurface);
        if let Some(tick) = self.playhead {
            p.fill_line(Rect::new(g.x(step(tick)), TOP, 2., g.body.height())?, ink);
        }
        if let Some((start, end, _)) = self.band {
            let color = p.color(ColorRole::Primary);
            p.draw_shape(
                Rect::from_corners(start, end)?,
                Shape::RECTANGLE,
                ShapeStyle::fill(color.scale_alpha(0.14)?).with_border(Length::from(1), color),
            )?;
        }
        Ok(())
    }
}
