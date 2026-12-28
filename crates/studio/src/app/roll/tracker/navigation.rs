//! The thumb and overview move only the viewport. Both use the arranged geometry.
use super::*;
use pert_ui::{Orientation, ScrollbarGeometry, ScrollbarGrab, ScrollbarMetrics};
use std::cell::Cell;

pub(super) struct Navigation {
    pub size: Cell<Option<Size>>,
    pub metrics: Cell<ScrollbarMetrics>,
    pub drag: Option<Drag>,
    hover: bool,
}
impl Default for Navigation {
    fn default() -> Self {
        Self {
            size: Cell::new(None),
            metrics: Cell::new(ScrollbarMetrics::STANDARD),
            drag: None,
            hover: false,
        }
    }
}
#[derive(Clone, Copy)]
pub(super) struct Drag {
    first: usize,
    left: usize,
    grip: Grip,
}
#[derive(Clone, Copy)]
enum Grip {
    Thumb(ScrollbarGrab),
    Map(Point),
}

struct Map {
    area: Rect,
    window: Rect,
    rows: usize,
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
        let y = size.height() - h - 8.;
        let map = Size::new(w, h).ok()?;
        (x >= GUTTER && y >= ROW).then_some((map, (x, y)))
    }

    fn scrollbar(&self, bar: &Bar) -> Result<Option<ScrollbarGeometry>, pert_ui::GeometryError> {
        let Some(size) = self.nav.size.get() else {
            return Ok(None);
        };
        let height = (size.height() - ROW).max(0.);
        let extra = self.count(bar).saturating_sub(self.rows.get());
        ScrollbarGeometry::new(
            self.nav.metrics.get(),
            Rect::new(0., ROW, size.width(), height)?,
            Orientation::Vertical,
            f64::from(height) + extra as f64 * f64::from(ROW),
            self.top(bar) as f64 * f64::from(ROW),
            0.,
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
        let view_height = (h * self.rows.get() as f32 / rows as f32).clamp(3., h);
        let place = |first: usize, limit: usize, travel: f32| {
            travel * first.min(limit) as f32 / limit.max(1) as f32
        };
        let window = Rect::new(
            x + place(self.leftmost(), self.max_left(), w - view_width),
            y + place(
                self.top(bar),
                rows.saturating_sub(self.rows.get()),
                h - view_height,
            ),
            view_width,
            view_height,
        )?;
        Ok(Some(Map {
            area,
            window,
            rows,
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
        let scroll = self.scrollbar(bar)?;
        let map = self.map(bar)?;
        let hover = scroll.is_some_and(|s| s.track().contains(at));
        if self.nav.hover != hover {
            self.nav.hover = hover;
            cx.invalidate(Invalidation::Paint);
        }
        if event.kind() == PointerKind::Press(PointerButton::Primary) {
            let grip = if let Some(scroll) = scroll.filter(|s| s.track().contains(at)) {
                Grip::Thumb(scroll.grab(at))
            } else if let Some(map) = &map
                && map.area.contains(at)
            {
                let w = map.window;
                Grip::Map(if w.contains(at) {
                    Point::new(at.x() - w.x(), at.y() - w.y())?
                } else {
                    Point::new(w.width() / 2., w.height() / 2.)?
                })
            } else {
                return Ok(false);
            };
            follow.set(false)?;
            cx.capture_pointer()?;
            self.nav.drag = Some(Drag {
                grip,
                first: self.top(bar),
                left: self.leftmost(),
            });
        }
        let Some(drag) = self.nav.drag else {
            return Ok(false);
        };
        let release = event.kind() == PointerKind::Release(PointerButton::Primary);
        if !event.is_refresh() {
            match drag.grip {
                Grip::Thumb(grab) => {
                    if let Some(offset) = scroll.and_then(|s| s.offset_for_pointer(at, grab)) {
                        self.first = (offset / f64::from(ROW)).round() as usize;
                    }
                }
                Grip::Map(inset) => {
                    if let Some(map) = map {
                        let position = |p: f32, travel: f32, limit: usize| {
                            ((p / travel.max(1.)).clamp(0., 1.) * limit as f32).round() as usize
                        };
                        self.first = position(
                            at.y() - map.area.y() - inset.y(),
                            map.area.height() - map.window.height(),
                            map.rows.saturating_sub(self.rows.get()),
                        );
                        self.left = position(
                            at.x() - map.area.x() - inset.x(),
                            map.area.width() - map.window.width(),
                            self.max_left(),
                        );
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
            self.first = drag.first;
            self.left = drag.left;
        }
    }
}

impl Roll {
    pub(super) fn paint_navigation(&self, p: &mut Painter, bar: &Bar) -> Result<(), DrawError> {
        let t = &self.tracker;
        if let Some(scroll) = t.scrollbar(bar)? {
            p.fill_rect(scroll.track(), p.color(ColorRole::SurfaceContainer));
            scroll.paint(
                p,
                t.nav.hover
                    || matches!(
                        t.nav.drag,
                        Some(Drag {
                            grip: Grip::Thumb(_),
                            ..
                        })
                    ),
            );
        }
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
