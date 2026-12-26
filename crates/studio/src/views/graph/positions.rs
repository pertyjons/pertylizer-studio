//! Module positions between the canvas and the project's saved layout.
use super::NodeId;
use pert_ui::{GeometryError, Runtime, component::*};
use perty_project::{
    editor::{CanvasPosition, NodeLayout},
    values::{CanvasCoordinate, ValueError},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

/// Saved columns open slightly wider than authored, for the cards' sockets.
const COLUMN_STRETCH: f32 = 1.08;
use super::{MARGIN, placement};
/// Room for most cards. A module gets its place before its card can be measured.
const TYPICAL_CARD: (f32, f32) = (500., 340.);
/// Saved and shown positions closer than this are the same position.
const SETTLED: f32 = 0.01;

/// The saved position shown at the canvas margin. It is fixed when a document
/// opens, so moving the leftmost module leaves the others where they are.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Origin {
    x: f32,
    y: f32,
}

impl Origin {
    pub fn of(layouts: &[NodeLayout]) -> Self {
        let least = |axis: fn(&CanvasPosition) -> CanvasCoordinate| {
            layouts
                .iter()
                .map(|layout| axis(&layout.position).as_f32())
                .reduce(f32::min)
                .unwrap_or_default()
        };
        Self {
            x: least(|position| position.x),
            y: least(|position| position.y),
        }
    }

    pub fn shown(self, saved: CanvasPosition) -> Result<Point, GeometryError> {
        Point::new(
            MARGIN + (saved.x.as_f32() - self.x) * COLUMN_STRETCH,
            MARGIN + saved.y.as_f32() - self.y,
        )
    }

    fn saved(self, shown: Point) -> Result<CanvasPosition, ValueError> {
        Ok(CanvasPosition {
            x: CanvasCoordinate::try_from((shown.x() - MARGIN) / COLUMN_STRETCH + self.x)?,
            y: CanvasCoordinate::try_from(shown.y() - MARGIN + self.y)?,
        })
    }
}

/// A module card as the canvas last laid it out.
#[derive(Clone, Copy, Debug)]
pub(super) struct Card {
    /// Where it was put. It is shown elsewhere while a larger card needs the room.
    pub home: Point,
    pub id: NodeId,
    pub position: Point,
    pub size: Size,
}

#[derive(Clone)]
pub(super) struct CanvasLayout {
    pub view: ViewTransform,
    pub viewport: placement::Viewport,
    pub cards: Vec<Card>,
}

impl Card {
    pub fn rect(self) -> Result<Rect, GeometryError> {
        let (at, size) = (self.position, self.size);
        Rect::new(at.x(), at.y(), size.width(), size.height())
    }
}

/// The cards as a document opened, with the saved layout they came from.
/// Undoing the first move also restores cards that had no saved position.
#[derive(Clone, Default)]
struct Opened {
    saved: Vec<NodeLayout>,
    cards: Vec<Card>,
}

type SubmitCable<C> = Rc<dyn Fn(&mut Runtime, Result<C, &'static str>) -> Result<(), RuntimeError>>;
type Moved = Rc<dyn Fn(&mut Runtime) -> Result<(), RuntimeError>>;

/// What a canvas keeps while structural edits rebuild it.
#[derive(Clone)]
pub(crate) struct CanvasMemory<C> {
    pub(crate) menu_position: Rc<Cell<Option<Point>>>,
    pub(super) layout: Rc<RefCell<Option<CanvasLayout>>>,
    pub(super) submit: Rc<RefCell<Option<SubmitCable<C>>>>,
    pub(super) moved: Rc<RefCell<Option<Moved>>>,
    opened: Rc<RefCell<Opened>>,
    origin: Origin,
}

impl<C> CanvasMemory<C> {
    pub(super) fn new(origin: Origin, saved: &[NodeLayout]) -> Self {
        Self {
            origin,
            opened: Rc::new(RefCell::new(Opened {
                saved: saved.to_vec(),
                cards: Vec::new(),
            })),
            menu_position: Default::default(),
            layout: Default::default(),
            submit: Default::default(),
            moved: Default::default(),
        }
    }

    /// Rebuild against independent layout state until the new workspace is accepted.
    /// A failed projection must leave the previous canvas and its callbacks intact.
    pub(crate) fn fork(&self) -> Self {
        Self {
            origin: self.origin,
            menu_position: Rc::new(Cell::new(self.menu_position.get())),
            layout: Rc::new(RefCell::new(self.layout.borrow().clone())),
            opened: Rc::new(RefCell::new(self.opened.borrow().clone())),
            submit: Default::default(),
            moved: Default::default(),
        }
    }

    pub(super) fn remember(
        &self,
        view: ViewTransform,
        viewport: placement::Viewport,
        cards: impl Iterator<Item = Card>,
    ) {
        let cards: Vec<_> = cards.collect();
        let mut opened = self.opened.borrow_mut();
        // Nodes added after opening have their own first unsaved position.
        for card in &cards {
            if !opened.cards.iter().any(|initial| initial.id == card.id) {
                opened.cards.push(*card);
            }
        }
        self.layout.replace(Some(CanvasLayout {
            view,
            viewport,
            cards,
        }));
    }

    pub(crate) fn has_card(&self, node: NodeId) -> bool {
        self.layout
            .borrow()
            .as_ref()
            .is_some_and(|layout| layout.cards.iter().any(|card| card.id == node))
    }

    pub fn origin(&self) -> Origin {
        self.origin
    }

    /// Where a module added without a chosen point goes.
    pub fn free_spot(&self) -> Result<Option<Point>, GeometryError> {
        self.layout
            .borrow()
            .as_ref()
            .map(|layout| {
                let size = Size::new(TYPICAL_CARD.0, TYPICAL_CARD.1)?;
                let cards = layout.cards.iter().copied();
                placement::free_spot(layout.view, layout.viewport, size, cards)
            })
            .transpose()
    }

    pub fn saved_at(&self, point: Point) -> Result<CanvasPosition, crate::document::Error> {
        Ok(self.origin.saved(placement::snapped(point)?)?)
    }

    /// Puts a card at a point, whether the canvas shows it yet or not.
    pub fn place_at(&self, node: NodeId, point: Point) {
        if let Some(layout) = self.layout.borrow_mut().as_mut() {
            match layout.cards.iter_mut().find(|card| card.id == node) {
                Some(card) => (card.home, card.position) = (point, point),
                None => layout.cards.push(Card {
                    home: point,
                    id: node,
                    position: point,
                    size: Size::ZERO,
                }),
            }
        }
    }

    /// The positions to save so that the document opens as it looks now. The
    /// first save includes cards that had no saved position.
    pub(crate) fn position_edits<T>(
        &self,
        saved: &[NodeLayout],
        mut edit: impl FnMut(NodeId, CanvasPosition) -> Option<T>,
    ) -> Result<Vec<T>, ValueError> {
        Ok(self
            .unsaved(saved)?
            .into_iter()
            .filter_map(|(node, position)| edit(node, position))
            .collect())
    }

    pub fn unsaved(
        &self,
        saved: &[NodeLayout],
    ) -> Result<Vec<(NodeId, CanvasPosition)>, ValueError> {
        let layout = self.layout.borrow();
        let Some(layout) = layout.as_ref() else {
            return Ok(Vec::new());
        };
        let mut moves = Vec::new();
        for card in &layout.cards {
            let position = self.origin.saved(card.position)?;
            let settled = saved.iter().find(|s| s.node == card.id).is_some_and(|s| {
                (s.position.x.as_f32() - position.x.as_f32()).abs() < SETTLED
                    && (s.position.y.as_f32() - position.y.as_f32()).abs() < SETTLED
            });
            if !settled {
                moves.push((card.id, position));
            }
        }
        Ok(moves)
    }

    /// Follows a saved layout changed by history. Returns whether it changed.
    pub fn follow(
        &self,
        before: &[NodeLayout],
        after: &[NodeLayout],
    ) -> Result<bool, GeometryError> {
        if before == after {
            return Ok(false);
        }
        let opened = self.opened.borrow();
        for card in &opened.cards {
            if (opened.saved == after || before.iter().any(|layout| layout.node == card.id))
                && !after.iter().any(|layout| layout.node == card.id)
            {
                self.place_at(card.id, card.position);
            }
        }
        for layout in after {
            self.place_at(layout.node, self.origin.shown(layout.position)?);
        }
        Ok(true)
    }

    pub fn on_connect(
        &self,
        submit: impl Fn(&mut Runtime, Result<C, &'static str>) -> Result<(), RuntimeError> + 'static,
    ) {
        self.submit.replace(Some(Rc::new(submit)));
    }

    /// Runs after a drag leaves a card somewhere new.
    pub fn on_move(&self, moved: impl Fn(&mut Runtime) -> Result<(), RuntimeError> + 'static) {
        self.moved.replace(Some(Rc::new(moved)));
    }
}

impl<C> CanvasMemory<C> {
    /// Every card placed along the signal flow.
    pub(crate) fn arranged(
        &self,
        edges: impl Iterator<Item = (NodeId, NodeId)>,
    ) -> Result<Vec<(NodeId, Point)>, GeometryError> {
        let layout = self.layout.borrow();
        let cards = layout
            .iter()
            .flat_map(|layout| layout.cards.iter().copied());
        let viewport = layout
            .as_ref()
            .map_or(Size::ZERO, |layout| layout.viewport.size);
        placement::columns(cards, edges, viewport)
    }
}
