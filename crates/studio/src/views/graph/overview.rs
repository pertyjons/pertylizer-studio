//! Fixed-size patch overview. Its projection stays fixed during a drag.
use super::*;
use pert_ui::{Shape, ShapeStyle};

#[derive(Clone, PartialEq)]
pub(crate) enum PatchAction {
    ZoomIn,
    ZoomOut,
    ActualSize,
    Arrange(Vec<(NodeId, Point)>),
}

#[derive(Clone, Copy)]
pub(super) struct Projection {
    area: Rect,
    world: Rect,
}

impl Projection {
    // A large graph can need a ratio far below ViewScale::MIN.
    fn ratio(self) -> f32 {
        ((self.area.width() - 10.) / self.world.width())
            .min((self.area.height() - 10.) / self.world.height())
    }

    fn project(self, rect: Rect) -> Result<Rect, GeometryError> {
        let scale = self.ratio();
        Rect::new(
            self.area.center().x() + (rect.x() - self.world.center().x()) * scale,
            self.area.center().y() + (rect.y() - self.world.center().y()) * scale,
            rect.width() * scale,
            rect.height() * scale,
        )
    }
}

impl<A: Adapter> GraphCanvas<A> {
    pub(crate) fn patch_tools(&mut self, actions: pert_ui::Signal<Option<PatchAction>>) {
        self.actions = Some(actions);
    }

    pub(super) fn apply_action(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        let Some(actions) = &self.actions else {
            return Ok(());
        };
        let Some(action) = actions.get()? else {
            return Ok(());
        };
        actions.set(None)?;
        self.cancel_input(cx);
        match (action, cx.size()) {
            (PatchAction::ZoomIn, Some(size)) => self.zoom(1.1, Rect::from_size(size).center())?,
            (PatchAction::ZoomOut, Some(size)) => {
                self.zoom(1. / 1.1, Rect::from_size(size).center())?
            }
            (PatchAction::ActualSize, Some(size)) => {
                self.zoom_to(ViewScale::ONE, Rect::from_size(size).center())?
            }
            (PatchAction::Arrange(positions), size) => {
                let mut bounds: Option<Rect> = None;
                for (id, point) in positions {
                    if let Some(node) = self.nodes.iter().find(|n| n.id == id) {
                        node.position.set(point);
                        let card = self.rect(node)?;
                        bounds = Some(match bounds {
                            Some(rect) => rect.union(card)?,
                            None => card,
                        });
                    }
                }
                // Apply positions even before the first layout. Only reframing needs a size.
                if let (Some(rect), Some(size)) = (bounds, size) {
                    let center = Rect::from_size(size).center();
                    let fit = (size.width() / (rect.width() + 2. * MARGIN))
                        .min(size.height() / (rect.height() + 2. * MARGIN));
                    // Keep controls usable at the initial scale on large patches.
                    // Anchor overflowing axes at the first column and row.
                    let scale = ViewScale::new(fit.clamp(INITIAL_SCALE, 1.))?;
                    self.view = ViewTransform::new(
                        scale,
                        Point::new(
                            (center.x() - rect.center().x() * scale.get()).max(0.),
                            (center.y() - rect.center().y() * scale.get()).max(0.),
                        )?,
                    );
                }
            }
            (_, None) => return Ok(()),
        }
        cx.invalidate(Invalidation::Layout);
        Ok(())
    }

    pub(super) fn map_area(&self) -> Option<Rect> {
        let area = self.map_area.get()?;
        (!self.nodes.is_empty()).then_some(area)
    }

    fn viewport(&self, size: Size) -> Result<Rect, GeometryError> {
        let view = self.transform();
        let top = view.invert(Point::new(0., 0.)?)?;
        Rect::new(
            top.x(),
            top.y(),
            size.width() / view.scale().get(),
            size.height() / view.scale().get(),
        )
    }

    fn projection(&self, area: Rect, size: Size) -> Result<Projection, GeometryError> {
        if let Gesture::Overview { projection, .. } = self.gesture {
            return Ok(projection);
        }
        let mut world = self.viewport(size)?;
        for node in &self.nodes {
            world = world.union(self.rect(node)?)?;
        }
        Ok(Projection { area, world })
    }

    pub(super) fn paint_map(&self, p: &mut Painter) -> Result<(), DrawError> {
        let Some(area) = self.map_area() else {
            return Ok(());
        };
        let map = self.projection(area, p.size())?;
        let viewport = map.project(self.viewport(p.size())?)?;
        p.draw_shape(
            area,
            Shape::RECTANGLE,
            ShapeStyle::fill(p.color(ColorRole::SurfaceContainer))
                .with_border(Length::from(1), p.color(ColorRole::Outline)),
        )?;
        p.with_clip(area, |p| -> Result<(), DrawError> {
            let mut cards = std::collections::BTreeMap::new();
            for node in &self.nodes {
                cards.insert(node.id, map.project(self.rect(node)?)?);
            }
            for cable in &self.cables {
                if let (Some(a), Some(b)) =
                    (cards.get(&cable.from.module), cards.get(&cable.to.module))
                {
                    p.stroke_polyline(
                        &[a.center(), b.center()],
                        StrokeStyle::new(Length::from(1)),
                        p.color(ColorRole::Outline),
                    )?;
                }
            }
            let surface = p.color(ColorRole::Surface);
            let ink = p.color(ColorRole::OnSurface);
            let dark = crate::views::style::is_dark(surface, ink);
            for node in &self.nodes {
                let Some(card) = cards.get(&node.id) else {
                    continue;
                };
                let selected = Some(node.id) == self.selected;
                let color = node
                    .category
                    .map_or(ink, |category| crate::views::style::accent(category, dark));
                let rect = Rect::new(
                    card.x(),
                    card.y(),
                    (card.width() - 1.).max(2.),
                    (card.height() - 1.).max(2.),
                )?;
                let border = if selected {
                    p.color(ColorRole::Warning)
                } else {
                    color
                };
                p.draw_shape(
                    rect,
                    Shape::RECTANGLE,
                    ShapeStyle::fill(surface.mix(color, 0.3)?)
                        .with_border(Length::from(if selected { 2 } else { 1 }), border),
                )?;
                p.fill_rect(
                    Rect::new(rect.x(), rect.y(), rect.width(), rect.height().min(3.))?,
                    border,
                );
            }
            let accent = p.color(ColorRole::Primary);
            p.draw_shape(
                viewport,
                Shape::RECTANGLE,
                ShapeStyle::fill(accent.scale_alpha(0.24)?).with_border(Length::from(2), accent),
            )?;
            Ok(())
        })
    }

    pub(super) fn overview_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
        at: Point,
    ) -> Result<bool, RuntimeError> {
        if let Gesture::Overview {
            start,
            projection,
            origin,
            ..
        } = self.gesture
        {
            if !event.is_refresh()
                && matches!(
                    event.kind(),
                    PointerKind::Move | PointerKind::Release(PointerButton::Primary)
                )
            {
                let factor = origin.scale().get() / projection.ratio();
                let preview = ViewTransform::new(
                    origin.scale(),
                    origin
                        .offset()
                        .offset((start.x() - at.x()) * factor, (start.y() - at.y()) * factor)?,
                );
                if matches!(event.kind(), PointerKind::Release(_)) {
                    self.view = preview;
                    self.gesture = Gesture::Idle;
                    cx.release_pointer();
                } else {
                    self.gesture = Gesture::Overview {
                        start,
                        projection,
                        origin,
                        preview,
                    };
                }
                cx.invalidate(Invalidation::Layout);
            }
            return Ok(true);
        }
        let Some(area) = self.map_area().filter(|area| area.contains(at)) else {
            return Ok(false);
        };
        if !matches!(self.gesture, Gesture::Idle) {
            return Ok(false);
        }
        if matches!(event.kind(), PointerKind::Press(PointerButton::Primary))
            && let Some(size) = cx.size()
        {
            let projection = self.projection(area, size)?;
            let window = projection.project(self.viewport(size)?)?;
            let origin = if window.contains(at) {
                self.view
            } else {
                let factor = self.view.scale().get() / projection.ratio();
                ViewTransform::new(
                    self.view.scale(),
                    self.view.offset().offset(
                        (window.center().x() - at.x()) * factor,
                        (window.center().y() - at.y()) * factor,
                    )?,
                )
            };
            cx.request_focus();
            cx.capture_pointer()?;
            self.gesture = Gesture::Overview {
                start: at,
                projection,
                origin,
                preview: origin,
            };
            cx.invalidate(Invalidation::Layout);
        }
        Ok(true)
    }
}
