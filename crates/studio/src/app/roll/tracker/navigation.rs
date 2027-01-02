//! The thumb and overview move only the viewport. Both use the arranged geometry.
use super::*;
use pert_ui::{Orientation, ScrollbarMetrics};
use std::cell::Cell;

pub(super) struct Navigation {
    pub size: Cell<Option<Size>>,
    pub metrics: Cell<ScrollbarMetrics>,
    pub drag: Option<Drag>,
    hover: Option<Orientation>,
}
impl Default for Navigation {
    fn default() -> Self {
        Self {
            size: Cell::new(None),
            metrics: Cell::new(ScrollbarMetrics::STANDARD),
            drag: None,
            hover: None,
        }
    }
}
#[derive(Clone, Copy)]
pub(super) enum Drag {
    Thumb(Thumb),
    Map(Point, Scroll),
}

struct Map {
    area: Rect,
    window: Rect,
    voices: usize,
}

impl Tracker {
    /// What the overview and its margin take from the right side.
    pub(super) fn map_cover(&self) -> f32 {
        self.map_corner().map_or(0., |(size, _)| size.width() + 8.)
    }

    /// The size and place of the overview, if it is shown and has room.
    fn map_corner(&self) -> Option<(Size, (f32, f32))> {
        let size = self.nav.size.get().filter(|_| self.show_map)?;
        let w = (size.width() * 0.16).clamp(54., 104.);
        let h = ((size.height() - ROW) * 0.46).clamp(44., 164.);
        let x = size.width() - self.nav.metrics.get().lane() - w - 8.;
        let y = size.height() - self.nav.metrics.get().lane() - h - 8.;
        let map = Size::new(w, h).ok()?;
        (x >= GUTTER && y >= ROW).then_some((map, (x, y)))
    }

    pub(super) fn body_height(&self, size: Size) -> f32 {
        let bottom = if self.max_left() > 0 {
            self.nav.metrics.get().lane()
        } else {
            0.
        };
        (size.height() - ROW - bottom).max(0.)
    }

    fn bars(&self, bar: &Bar) -> Result<Bars, pert_ui::GeometryError> {
        let Some(size) = self.nav.size.get() else {
            return Ok(Bars::default());
        };
        Bars::new(
            size,
            self.nav.metrics.get(),
            ROW,
            self.origin(bar),
            self.last_top(bar),
            self.extent(),
            self.max_left(),
        )
    }

    fn map(&self, bar: &Bar) -> Result<Option<Map>, pert_ui::GeometryError> {
        let Some((size, (x, y))) = self.map_corner() else {
            return Ok(None);
        };
        let (w, h) = (size.width(), size.height());
        let area = Rect::new(x, y, w, h)?;
        let rows = self.count(bar);
        let voices = self.extent();
        // The columns after the last scroll position, so that the window has room to travel.
        let seen = voices - self.max_left().min(voices);
        let view_width = (w * seen as f32 / voices as f32).clamp(3., w);
        let view_height = (h * (rows - self.last_top(bar)) as f32 / rows as f32).clamp(3., h);
        let origin = self.origin(bar);
        let window = Rect::new(
            x + (w - view_width) * origin.left as f32 / self.max_left().max(1) as f32,
            y + (h - view_height) * origin.row() as f32 / self.last_top(bar).max(1) as f32,
            view_width,
            view_height,
        )?;
        Ok(Some(Map {
            area,
            window,
            voices,
        }))
    }

    pub(super) fn navigate(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
        at: Point,
        bar: &Bar,
        follow: &Signal<bool>,
    ) -> Result<bool, RuntimeError> {
        let bars = self.bars(bar)?;
        let map = self.map(bar)?;
        let hover = bars.hit(at);
        if self.nav.hover != hover {
            self.nav.hover = hover;
            cx.invalidate(Invalidation::Paint);
        }
        if event.kind() == PointerKind::Press(PointerButton::Primary) {
            let start = self.origin(bar);
            let drag = if let Some(thumb) = bars.grab(at, start) {
                Drag::Thumb(thumb)
            } else if let Some(map) = &map
                && map.area.contains(at)
            {
                let w = map.window;
                Drag::Map(
                    if w.contains(at) {
                        Point::new(at.x() - w.x(), at.y() - w.y())?
                    } else {
                        Point::new(w.width() / 2., w.height() / 2.)?
                    },
                    start,
                )
            } else {
                return Ok(false);
            };
            follow.set(false)?;
            cx.capture_pointer()?;
            self.nav.drag = Some(drag);
        }
        let Some(drag) = self.nav.drag else {
            return Ok(false);
        };
        let release = event.kind() == PointerKind::Release(PointerButton::Primary);
        if !event.is_refresh() {
            match drag {
                Drag::Thumb(thumb) => bars.drag(thumb, at, &mut self.scroll),
                Drag::Map(inset, _) => {
                    if let Some(map) = map {
                        let position = |p: f32, travel: f32, limit: usize| {
                            f64::from((p / travel.max(1.)).clamp(0., 1.)) * limit as f64
                        };
                        let row = position(
                            at.y() - map.area.y() - inset.y(),
                            map.area.height() - map.window.height(),
                            self.last_top(bar),
                        );
                        let left = position(
                            at.x() - map.area.x() - inset.x(),
                            map.area.width() - map.window.width(),
                            self.max_left(),
                        );
                        self.scroll.map(row, left.round() as usize);
                    }
                }
            }
        }
        if release {
            self.nav.drag = None;
            cx.release_pointer();
        }
        cx.invalidate(Invalidation::Paint);
        Ok(true)
    }
    pub(super) fn cancel_navigation(&mut self) {
        if let Some(drag) = self.nav.drag.take() {
            self.scroll = match drag {
                Drag::Thumb(thumb) => thumb.start,
                Drag::Map(_, start) => start,
            };
        }
    }
}

impl Roll {
    pub(super) fn paint_navigation(&self, p: &mut Painter, bar: &Bar) -> Result<(), DrawError> {
        let t = &self.tracker;
        let active = match t.nav.drag {
            Some(Drag::Thumb(thumb)) => Some(thumb.axis),
            _ => t.nav.hover,
        };
        t.bars(bar)?.paint(p, active);
        let Some(map) = t.map(bar)? else {
            return Ok(());
        };
        let area = map.area;
        let accent = p.color(ColorRole::Primary);
        let outline = p.color(ColorRole::Outline);
        p.draw_shape(
            area,
            Shape::RECTANGLE,
            ShapeStyle::fill(p.color(ColorRole::SurfaceContainer))
                .with_border(Length::from(1), outline),
        )?;
        let lane = area.width() / map.voices as f32;
        let y = |tick: ClipTick| {
            area.y() + area.height() * (tick.as_u64() as f64 / bar.length.as_u64() as f64) as f32
        };
        p.with_clip(area, |p| -> Result<(), DrawError> {
            self.paint_lane_map(p, area, lane, bar)?;
            for (voice, notes) in t.lanes.columns.iter().enumerate() {
                let voice = voice + t.lane_count();
                for &(id, index) in notes.values() {
                    if let Some((_, tone)) = bar.notes.get(index) {
                        let color = if self.marked.contains(&id) {
                            ColorRole::Warning
                        } else {
                            ColorRole::OnSurface
                        };
                        p.fill_rect(
                            Rect::new(
                                area.x() + (voice as f32 + 0.12) * lane,
                                y(tone.start),
                                (lane * 0.76).max(1.),
                                (y(tone.end()) - y(tone.start)).max(1.5),
                            )?,
                            p.color(color),
                        );
                    }
                }
            }
            p.draw_shape(
                map.window,
                Shape::RECTANGLE,
                ShapeStyle::fill(accent.scale_alpha(0.20)?).with_border(Length::from(1), accent),
            )?;
            if let Some(head) = self.playhead {
                p.fill_rect(
                    Rect::new(area.x(), y(head), area.width(), 2.)?,
                    p.color(ColorRole::Error),
                );
            }
            Ok(())
        })
    }
}
