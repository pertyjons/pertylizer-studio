//! Window onto a bounded sheet. Only the editor knows what a column or row means.
//! Keep origins local to the sheet so long song positions never pass through f32.
mod geometry;
use geometry::View;
pub(crate) use geometry::{Geometry, RulerCell, Zone};
mod overview;
pub(crate) use overview::{HEADER, MAP_HEIGHT, Span};
use pert_ui::{AxisMapping, GeometryError, TextStyle, component::*};
use std::cell::Cell;

/// Horizontal playhead position shared by an editor and its automation lanes.
#[derive(Clone, Copy)]
pub(crate) enum FollowAnchor {
    Song,
    Pattern,
}

/// View changes can originate during layout or Follow updates. Notify only
/// the sibling and let it repaint after the current update.
#[derive(Default)]
struct Horizontal {
    position: Cell<Option<(f64, f64)>>,
    panes: [std::cell::RefCell<Option<Notifier>>; 2],
}

/// Each mounted editor retains its own view through layout and document updates.
pub(crate) struct IntervalGrid {
    geometry: std::rc::Rc<Cell<Option<Geometry>>>,
    view: Cell<View>,
    /// Scale and first column only. Each pane owns its vertical scroll.
    horizontal: Option<(std::rc::Rc<Horizontal>, usize)>,
    scrubbing: bool,
    overview: Option<overview::Grab>,
    pub corner_map: bool,
    pan: Option<(Point, Geometry)>,
}

impl Default for IntervalGrid {
    fn default() -> Self {
        Self {
            geometry: Default::default(),
            view: Cell::new(View::FIT),
            horizontal: None,
            scrubbing: false,
            overview: None,
            corner_map: false,
            pan: None,
        }
    }
}

impl IntervalGrid {
    pub fn pair() -> (Self, Self) {
        let link = std::rc::Rc::new(Horizontal::default());
        let pane = |index| Self {
            horizontal: Some((link.clone(), index)),
            ..Self::default()
        };
        (pane(0), pane(1))
    }

    pub fn sync(&self, cx: &mut UpdateContext) -> Result<(), GeometryError> {
        if let Some((link, index)) = &self.horizontal {
            link.panes[*index].replace(Some(cx.notifier()));
        }
        self.receive()
    }

    pub fn notified(&self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        let before = self.view.get();
        self.receive()?;
        if self.view.get() != before {
            cx.invalidate(Invalidation::Paint);
        }
        Ok(())
    }

    /// The receiving pane may be shorter. Clamp locally without moving its peer.
    fn receive(&self) -> Result<(), GeometryError> {
        if let Some((link, _)) = &self.horizontal
            && let Some((scale, first)) = link.position.get()
        {
            let view = self.view.get();
            if (scale, first) != (view.scale, view.first) {
                self.apply(View {
                    scale,
                    first,
                    ..view
                })?;
            }
        }
        Ok(())
    }

    pub fn observer(&self) -> std::rc::Rc<Cell<Option<Geometry>>> {
        self.geometry.clone()
    }
    pub fn get(&self) -> Option<Geometry> {
        self.geometry.get()
    }

    #[cfg(test)]
    pub fn arrange(
        &self,
        body: Option<Rect>,
        columns: u32,
        rows: u32,
        min_height: f32,
    ) -> Result<(), GeometryError> {
        self.sheet(body, columns, rows, min_height, columns)
    }
    pub fn sheet(
        &self,
        body: Option<Rect>,
        columns: u32,
        rows: u32,
        min_height: f32,
        window: u32,
    ) -> Result<(), GeometryError> {
        let Some(body) = body.filter(|r| !r.is_empty() && rows > 0 && columns > 0) else {
            self.geometry.set(None);
            return Ok(());
        };
        let g = Geometry::layout(
            body,
            columns,
            rows,
            min_height,
            window.min(columns),
            self.view.get(),
        )?;
        self.view.set(g.view);
        self.geometry.set(Some(g));
        Ok(())
    }

    fn show(&self, view: View) -> Result<(), GeometryError> {
        let old = self.view.get();
        self.apply(view)?;
        let new = self.view.get();
        if let Some((link, index)) = &self.horizontal
            && (old.scale, old.first) != (new.scale, new.first)
        {
            link.position.set(Some((new.scale, new.first)));
            if let Some(peer) = link.panes[1 - index].borrow().as_ref() {
                peer.request();
            }
        }
        Ok(())
    }

    fn apply(&self, view: View) -> Result<(), GeometryError> {
        self.view.set(view);
        if let Some(g) = self.get() {
            self.sheet(Some(g.body), g.columns, g.rows, g.height, g.window)?;
        }
        Ok(())
    }

    pub fn jump(&self, delta: f64) -> Result<(), GeometryError> {
        let view = self.view.get();
        self.show(View {
            first: view.first + delta,
            ..view
        })
    }
    pub fn scroll_row(&self, row: usize) -> Result<(), GeometryError> {
        if let Some(g) = self.get() {
            self.show(View {
                down: row as f32 * g.height,
                ..g.view
            })?;
        }
        Ok(())
    }
    /// Track absolute playback time so seeks, loops and skipped updates never drift.
    pub fn follow(&self, column: f64, anchor: FollowAnchor) -> Result<(), GeometryError> {
        let Some(g) = self.get() else {
            return Ok(());
        };
        let fraction = match anchor {
            FollowAnchor::Song => 0.7,
            FollowAnchor::Pattern => 0.5,
        };
        let (left, width) = g.window();
        let first = (column - width * fraction).clamp(0., g.view.max_first(g.columns, g.window));
        if first != left {
            self.show(View { first, ..g.view })?;
        }
        Ok(())
    }

    /// Advance by windows, without animating or changing zoom.
    pub fn reveal(&self, column: f64) -> Result<(), GeometryError> {
        if let Some(g) = self.get() {
            let (left, width) = g.window();
            if column < left || column >= left + width {
                self.jump((column / width).floor() * width - left)?;
            }
        }
        Ok(())
    }
    pub fn panning(&self) -> bool {
        self.scrubbing || self.overview.is_some() || self.pan.is_some()
    }

    pub fn reset_input(&mut self) {
        self.scrubbing = false;
        self.overview = None;
        self.pan = None;
    }

    pub fn key(&mut self, cx: &EventContext, key: KeyCode) -> Result<InputOutcome, RuntimeError> {
        if self.scrubbing {
            if key == KeyCode::Escape {
                self.scrubbing = false;
                cx.release_pointer();
            }
            return Ok(InputOutcome::Handled);
        }
        if self.finish_overview(cx, key)? {
            return Ok(InputOutcome::Handled);
        }
        match key {
            KeyCode::Equal | KeyCode::Minus if cx.modifiers().primary() => {
                let Some(g) = self.get() else {
                    return Ok(InputOutcome::Ignored);
                };
                self.show(g.zoom(
                    Point::new(g.body.x() + g.body.width() / 2., g.body.y())?,
                    if key == KeyCode::Equal { 2. } else { 0.5 },
                )?)?;
            }
            KeyCode::Home => self.show(View::FIT)?,
            KeyCode::Escape => {
                let Some((_, start)) = self.pan else {
                    return Ok(InputOutcome::Ignored);
                };
                self.show(start.view)?;
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        if self.pan.take().is_some() {
            cx.release_pointer();
        }
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }

    /// Consume navigation before the editor interprets a press as an edit.
    pub fn navigate(
        &mut self,
        cx: &EventContext,
        event: PointerEvent,
        follow: &pert_ui::Signal<bool>,
        mut seek: impl FnMut(f64) -> Result<(), RuntimeError>,
    ) -> Result<bool, RuntimeError> {
        if let Some((anchor, start)) = self.pan {
            match event.kind() {
                PointerKind::Move => {
                    let at = event.position();
                    self.show(start.pan(at.x() - anchor.x(), at.y() - anchor.y())?)?;
                    cx.invalidate(Invalidation::Paint);
                }
                PointerKind::Release(PointerButton::Middle) => {
                    self.pan = None;
                    cx.release_pointer();
                }
                _ => {}
            }
            return Ok(true);
        }
        if self.scrubbing {
            if event.kind() == PointerKind::Release(PointerButton::Primary) {
                self.scrubbing = false;
                cx.release_pointer();
            } else if event.kind() == PointerKind::Move
                && !event.is_refresh()
                && let (Some(g), Some(at)) = (self.get(), cx.to_local(event.position()))
            {
                seek(g.column(at.x().clamp(g.body.x(), g.body.x() + g.body.width() - 0.01)))?;
            }
            return Ok(true);
        }
        if self.overview_input(cx, event, follow)? {
            return Ok(true);
        }
        if event.is_outside() {
            return Ok(false);
        }
        let (Some(g), Some(at)) = (self.get(), cx.to_local(event.position())) else {
            return Ok(false);
        };
        if event.kind() == PointerKind::Press(PointerButton::Primary)
            && at.x() >= g.body.x()
            && (MAP_HEIGHT..HEADER).contains(&at.y())
        {
            seek(g.column(at.x()))?;
            cx.capture_pointer()?;
            self.scrubbing = true;
            return Ok(true);
        }
        let view = match event.kind() {
            PointerKind::Press(PointerButton::Middle) => {
                cx.capture_pointer()?;
                follow.set(false)?;
                self.pan = Some((event.position(), g));
                return Ok(true);
            }
            PointerKind::Pinch(factor) => g.zoom(at, f64::from(factor.get()))?,
            PointerKind::Scroll(delta) if cx.modifiers().primary() => {
                g.zoom(at, (-f64::from(delta.y()) / 200.).exp2())?
            }
            PointerKind::Scroll(delta) if delta.x().abs() > delta.y().abs() => {
                g.pan(-delta.x(), 0.)?
            }
            PointerKind::Scroll(delta) if cx.modifiers().shift => g.pan(-delta.y(), 0.)?,
            PointerKind::Scroll(delta) => g.pan(0., -delta.y())?,
            _ => return Ok(false),
        };
        self.show(view)?;
        if self.view.get() == g.view
            && matches!(event.kind(), PointerKind::Scroll(_))
            && !cx.modifiers().primary()
        {
            return Ok(false);
        }
        follow.set(false)?;
        cx.request_focus();
        cx.invalidate(Invalidation::Paint);
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
