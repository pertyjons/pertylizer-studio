//! Paints tracks, clips and the playhead.
use super::*;

impl Timeline {
    pub(super) fn paint_timeline(&self, p: &mut Painter) -> Result<(), DrawError> {
        let ink = p.color(ColorRole::OnSurface);
        let Some(g) = self.grid.get() else {
            let msg = if !self.meter {
                "Bar placement requires a constant 4/4 meter"
            } else if self.rows.is_empty() {
                "Add an instrument track or cycle More tracks"
            } else {
                "Enlarge the timeline"
            };
            return p.text(msg, None, pert_ui::TextStyle::Caption)?.paint(
                p,
                Point::new(8., 4.)?,
                ink,
            );
        };
        if self.out_of_range {
            p.text("Out of range", None, pert_ui::TextStyle::Caption)?
                .paint(p, Point::new(70., 4.)?, ink)?;
        }
        let h = g.height;
        g.ruler(p, |column| format!("Bar {}", u64::from(column) + 1))?;
        let gutter = Rect::new(0., TOP, LEFT, g.body.height())?;
        g.overview(
            p,
            self.rows.iter().enumerate().flat_map(|(i, row)| {
                row.cells
                    .iter()
                    .map(move |c| crate::components::interval::Span {
                        row: i as u32,
                        start: c.left(),
                        end: c.right(),
                        color: row.color,
                        selected: self.marked.contains(&c.placement.id),
                    })
            }),
            self.playhead.map(|at| bars(at.as_u64())),
        )?;
        p.with_clip(gutter, |p| -> Result<(), DrawError> {
            for i in g.visible_rows() {
                let Some(row) = self.rows.get(i as usize) else {
                    continue;
                };
                let y = g.y(i);
                p.fill_rect(Rect::new(0., y, 4., h - 1.)?, row.color);
                p.with_clip(
                    Rect::new(6., y, LEFT - 38., h)?,
                    |p| -> Result<(), DrawError> {
                        p.text(&row.name, None, pert_ui::TextStyle::Caption)?.paint(
                            p,
                            Point::new(9., y + 4.)?,
                            ink,
                        )
                    },
                )?;
                let mute = RowData::mute(y)?;
                p.fill_rect(
                    mute,
                    p.color(if row.mix.mute {
                        ColorRole::Primary
                    } else {
                        ColorRole::SurfaceContainer
                    }),
                );
                p.text("M", None, pert_ui::TextStyle::Caption)?.paint(
                    p,
                    Point::new(mute.x() + 6., mute.y() + 1.)?,
                    if row.mix.mute {
                        p.color(ColorRole::OnPrimary)
                    } else {
                        ink
                    },
                )?;
                let volume = RowData::volume(y, h)?;
                p.fill_rect(volume, p.color(ColorRole::SurfaceContainer));
                let width = (LEFT - 24.) * row.mix.volume.as_normalized().as_f32();
                p.fill_rect(Rect::new(12., volume.y() + 4., width, 4.)?, row.color);
            }
            Ok(())
        })?;
        p.with_clip(g.body, |p| -> Result<(), DrawError> {
            for i in g.visible_rows() {
                let Some(row) = self.rows.get(i as usize) else {
                    continue;
                };
                let y = g.y(i);
                for j in g.divisions() {
                    let x = g.x(f64::from(j));
                    p.fill_rect(
                        Rect::new(x + 1., y + 1., (g.width() - 2.).max(0.), h - 2.)?,
                        p.color(ColorRole::SurfaceContainer),
                    );
                }
                for c in &row.cells {
                    let x = g.x(c.left());
                    let end = g.x(c.right());
                    if end <= LEFT || x >= LEFT + g.body.width() {
                        continue;
                    }
                    let w = (end - x).max(2.);
                    let rect = Rect::new(x + 1., y + 1., w - 1., h - 2.)?;
                    let selected = self.marked.contains(&c.placement.id);
                    let accent = if self.playhead.is_some_and(|t| c.active(t)) {
                        ink
                    } else {
                        row.color
                    };
                    p.fill_rect(rect, accent.scale_alpha(if selected { 0.5 } else { 0.20 })?);
                    p.with_clip(rect, |p| -> Result<(), DrawError> {
                        p.fill_rect(
                            Rect::new(x + 1., y + 1., 3., h - 2.)?,
                            if selected { ink } else { accent },
                        );
                        let label = format!(
                            "P{} · {}{}{}",
                            c.placement.pattern.as_u64(),
                            if c.shared { "linked" } else { "unique" },
                            if c.modified {
                                format!(
                                    " · {:?} · {:+} st · {:.2}×",
                                    c.placement.loop_mode,
                                    c.placement.transpose.as_semitones().as_f32(),
                                    c.placement.gain.as_gain().as_f32()
                                )
                            } else {
                                String::new()
                            },
                            if c.bar.is_none() { " · view only" } else { "" }
                        );
                        p.text(&label, None, pert_ui::TextStyle::Caption)?.paint(
                            p,
                            Point::new(x.max(LEFT) + 7., y + 2.)?,
                            ink,
                        )?;
                        if let Some(bar) = &c.bar {
                            for (_, n) in &bar.notes {
                                let left = x + bars(n.start.as_u64()) as f32 * g.width();
                                let length = bars(n.length.as_u64()) as f32 * g.width();
                                let top = y
                                    + 21.
                                    + (h - 28.)
                                        * f32::from(
                                            HIGH.as_u8().saturating_sub(n.pitch.as_u8()).min(12),
                                        )
                                        / f32::from(HIGH.as_u8() - LOW.as_u8());
                                p.fill_rect(Rect::new(left, top, length.max(1.), 3.)?, accent);
                            }
                        }
                        Ok(())
                    })?;
                }
            }
            Ok(())
        })?;
        if let Some(offset) = self.playhead {
            let x = g.x(offset.as_u64() as f64 / BAR.as_u64() as f64);
            if x >= LEFT && x < p.size().width() {
                p.fill_line(
                    Rect::new(
                        x,
                        crate::components::interval::MAP_HEIGHT,
                        2.,
                        p.size().height() - crate::components::interval::MAP_HEIGHT,
                    )?,
                    ink,
                );
            }
        }
        self.draw_drag(p)
    }
}
