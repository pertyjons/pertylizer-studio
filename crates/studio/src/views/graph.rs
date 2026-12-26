//! Shared module layout, navigation, gestures and cable rendering.
//! Each editor resolves visual sockets to its own typed connection proposal.
mod follow;
mod inspect;
use super::module_frame::ModuleFrame;
use super::ports::{self, Port};
use super::style::{
    CARD_GAP, GRID_SPACING, MARGIN, SOCKET_INSET, SOCKET_REACH, TITLE_ACTIONS_WIDTH, TITLE_HEIGHT,
    title_actions_width, title_height,
};
use pert_ui::component::*;
use pert_ui::{GeometryError, ViewScale};
use perty_project::authoring::presentation::PortDirection;
use perty_project::{
    editor::NodeLayout,
    identity::{EdgeId, NodeId},
};
use std::cell::{Cell, RefCell};

const INITIAL_SCALE: f32 = 0.68;

mod cards;
mod geometry;
pub(super) use cards::land;
mod gestures;
mod overview;
pub(crate) use overview::CanvasAction;
mod paint;
mod placement;
mod positions;
use gestures::Gesture;
use positions::{CanvasLayout, Card};
pub(crate) use positions::{CanvasMemory, Origin};

/// Selection is shared with the outline, including its nested field rows.
pub(crate) fn selection_key(node: NodeId) -> String {
    format!("module-{}", card_key(node))
}

pub(crate) fn selection_node(key: &str) -> Option<NodeId> {
    key.split('/')
        .next()?
        .strip_prefix("module-node-")?
        .parse()
        .ok()
}

/// The element key of a node's card.
pub(super) fn card_key(node: NodeId) -> String {
    format!("node-{}", node.as_u64())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Endpoint {
    pub(super) module: NodeId,
    pub(super) port: Port,
}

impl Endpoint {
    pub(super) const fn new(module: NodeId, port: Port) -> Self {
        Self { module, port }
    }
}

struct Node {
    category: Option<perty_project::authoring::presentation::Category>,
    id: NodeId,
    home: Cell<Point>,
    position: Cell<Point>,
    size: Cell<Size>,
    /// The size that the other cards keep clear of. Text metrics shift a little with
    /// the view scale, which must not move any card.
    room: Cell<Size>,
    ports: Vec<Port>,
}

impl Node {
    fn card(&self) -> Card {
        Card {
            id: self.id,
            home: self.home.get(),
            position: self.position.get(),
            size: self.room.get(),
        }
    }

    fn put(&self, point: Point) {
        self.home.set(point);
        self.position.set(point);
    }

    /// Takes a measured size. Returns whether the card needs other room than before.
    /// `rescaled` tells that only the view scale changed since the last measurement.
    fn measured(&self, size: Size, rescaled: bool) -> bool {
        let before = self.size.replace(size);
        let room = self.room.get();
        let differs = |a: Size, b: Size, share: f32| {
            let far = |a: f32, b: f32| (a - b).abs() > 1. + share * b;
            far(a.width(), b.width()) || far(a.height(), b.height())
        };
        let grown = if room == Size::ZERO {
            true
        } else if before == Size::ZERO {
            // A rebuilt canvas may show the card at another scale than its room was measured.
            differs(size, room, 0.05)
        } else {
            !rescaled && differs(size, before, 0.)
        };
        if grown {
            self.room.set(size);
        }
        grown
    }
}

pub(super) struct Cable {
    pub signal: ports::Signal,
    pub from: Endpoint,
    pub to: Endpoint,
    pub id: EdgeId,
}

/// Endpoints arrive in output-to-input order, even during a reverse drag.
pub(crate) trait Adapter: 'static {
    type Connection: Clone + 'static;
    const NAME: &'static str;
    fn inspect_audio(
        &self,
        _cx: &mut EventContext,
        _local: Point,
        _node: NodeId,
        _socket: Option<Endpoint>,
    ) -> Result<bool, RuntimeError> {
        Ok(false)
    }
    fn connect(&self, from: Endpoint, to: Endpoint) -> Result<Self::Connection, &'static str>;
    fn hint(&self, cable: &Self::Connection) -> Result<&'static str, &'static str>;
    fn related(
        &self,
        _cx: &mut UpdateContext,
        _selected: Option<NodeId>,
    ) -> Result<Vec<NodeId>, RuntimeError> {
        Ok(Vec::new())
    }
}

/// A projection rebuilt on structural edits. A card supplies both its painted
/// frame and its hit-test ports, so the two cannot drift apart.
#[derive(Default)]
pub(super) struct Scene {
    pub modules: super::outline::Modules,
    pub live: super::module::Live,
    pub cables: Vec<Cable>,
    cards: Vec<(NodeId, ModuleFrame)>,
}

impl Scene {
    pub fn push(&mut self, id: NodeId, frame: ModuleFrame) {
        self.cards.push((id, frame));
    }
}

pub(crate) struct GraphCanvas<A: Adapter> {
    memory: CanvasMemory<A::Connection>,
    adapter: A,
    live: super::module::Live,
    nodes: Vec<Node>,
    children: Vec<Element>,
    modules: super::outline::Modules,
    cables: Vec<Cable>,
    navigation: super::outline::ModuleNavigation,
    highlighted: Vec<EdgeId>,
    selected: Option<NodeId>,
    follow: Option<crate::components::panels::inspector::Follow<NodeId>>,
    related: Vec<NodeId>,
    view: Cell<ViewTransform>,
    viewport: Cell<Size>,
    /// The view as opened around cards without saved positions, until it is changed.
    opened: Cell<Option<(ViewTransform, Size)>>,
    gesture: Gesture,
    actions: Option<pert_ui::Signal<Option<CanvasAction>>>,
    map_area: Cell<Option<Rect>>,
    unplaced: RefCell<Vec<NodeId>>,
    /// Cards to place once their size is known.
    added: RefCell<Vec<NodeId>>,
    /// Cards that the canvas has not shown before. The view moves to them.
    fresh: RefCell<Vec<NodeId>>,
    /// Whether cards may be in the way of each other.
    crowded: Cell<bool>,
    measured_at: Cell<ViewScale>,
    title_height: Cell<f32>,
    title_actions_width: Cell<f32>,
}

impl<A: Adapter> GraphCanvas<A> {
    pub(super) fn new(
        adapter: A,
        scene: Scene,
        navigation: &super::outline::ModuleNavigation,
        origin: Origin,
        layouts: &[NodeLayout],
    ) -> Result<Self, GeometryError> {
        let mut nodes = Vec::new();
        let mut children = Vec::new();
        let mut unplaced = Vec::new();
        for (id, frame) in scene.cards {
            let position = match layouts.iter().find(|l| l.node == id) {
                Some(layout) => origin.shown(layout.position)?,
                None => {
                    unplaced.push(id);
                    Point::new(MARGIN, MARGIN)?
                }
            };
            nodes.push(Node {
                category: frame.category,
                id,
                home: Cell::new(position),
                position: Cell::new(position),
                ports: frame.ports().to_vec(),
                size: Cell::new(Size::ZERO),
                room: Cell::new(Size::ZERO),
            });
            let frame = frame.select_on_focus(navigation.selection.clone(), selection_key(id));
            children.push(Element::new(card_key(id), frame));
        }
        Ok(Self {
            memory: CanvasMemory::new(origin, layouts),
            adapter,
            live: scene.live,
            nodes,
            children,
            selected: None,
            follow: None,
            modules: scene.modules,
            cables: scene.cables,
            navigation: navigation.clone(),
            highlighted: Vec::new(),
            related: Vec::new(),
            view: Cell::new(ViewTransform::new(
                ViewScale::new(INITIAL_SCALE)?,
                Point::new(0., 0.)?,
            )),
            viewport: Cell::new(Size::ZERO),
            opened: Cell::default(),
            gesture: Gesture::Idle,
            actions: None,
            map_area: Cell::default(),
            unplaced: RefCell::new(unplaced),
            added: RefCell::default(),
            fresh: RefCell::default(),
            crowded: Cell::new(true),
            measured_at: Cell::default(),
            title_height: Cell::new(TITLE_HEIGHT),
            title_actions_width: Cell::new(TITLE_ACTIONS_WIDTH),
        })
    }

    pub(crate) fn follow_inspector(
        &mut self,
        follow: crate::components::panels::inspector::Follow<NodeId>,
    ) {
        self.follow = Some(follow);
    }
    pub(crate) fn session(&self) -> CanvasMemory<A::Connection> {
        self.memory.clone()
    }

    pub(crate) fn restore_session(
        &mut self,
        memory: CanvasMemory<A::Connection>,
    ) -> Result<(), GeometryError> {
        if let Some(CanvasLayout { view, cards, .. }) = &*memory.layout.borrow() {
            self.view.set(*view);
            self.nodes.sort_by_key(|n| {
                cards
                    .iter()
                    .position(|card| card.id == n.id)
                    .unwrap_or(usize::MAX)
            });
            for node in &self.nodes {
                if let Some(card) = cards.iter().find(|card| card.id == node.id) {
                    node.home.set(card.home);
                    node.position.set(card.position);
                    node.room.set(card.size);
                    if card.size == Size::ZERO {
                        self.fresh.borrow_mut().push(node.id);
                    }
                } else {
                    self.added.borrow_mut().push(node.id);
                    self.fresh.borrow_mut().push(node.id);
                }
            }
            self.unplaced.borrow_mut().clear();
        }
        self.memory = memory;
        Ok(())
    }

    fn space(&self) -> placement::Viewport {
        placement::Viewport {
            size: self.viewport.get(),
            map: self.map_area(),
        }
    }

    fn remember_session(&self) {
        self.memory.remember(
            self.view.get(),
            self.space(),
            self.nodes.iter().map(Node::card),
        );
    }

    pub(crate) fn modules(&self) -> super::outline::Modules {
        self.modules.clone()
    }
}

impl<A: Adapter> Component for GraphCanvas<A> {
    /// A canvas shown again at the same revision takes new cards, so it must also
    /// keep the bindings that let those cards follow the document.
    fn reconcile(&mut self, next: Self) -> Option<pert_ui::Invalidation> {
        self.live = next.live;
        None
    }

    fn take_children(&mut self) -> Vec<Element> {
        std::mem::take(&mut self.children)
    }

    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        self.follow_scene(cx)
    }

    fn deliver_notifications(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        self.deliver_moves(cx)
    }

    fn focusable(&self) -> bool {
        true
    }

    fn clips_children(&self) -> bool {
        true
    }

    fn stacks_children(&self) -> bool {
        true
    }

    fn child_stacking_priority(&self, key: &str) -> i32 {
        // Keep drawing and the reverse-order hit test in agreement. Unique
        // priorities prevent the runtime from independently raising a child.
        self.nodes
            .iter()
            .position(|node| card_key(node.id) == key)
            .and_then(|index| i32::try_from(index).ok())
            .unwrap_or(-1)
    }

    fn child_transform(&self) -> ViewTransform {
        self.transform()
    }

    fn measure(&self, _: &MeasureContext<'_>, space: Constraints) -> Result<Size, RuntimeError> {
        Ok(Size::new(
            space.width().unwrap_or(1000.0),
            space.height().unwrap_or(600.0),
        )?)
    }

    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        let control_height = cx.metric(MetricRole::ControlHeight);
        // Keep the map clear of the fixed toolbar in short viewports.
        self.map_area.set(
            if self.actions.is_some()
                && size.width() >= 104.
                && size.height() >= control_height + 62.
            {
                Some(crate::components::corner_area(Rect::from_size(size))?)
            } else {
                None
            },
        );
        self.title_height.set(title_height(control_height));
        self.title_actions_width
            .set(title_actions_width(control_height));
        let rescaled = self.measured_at.replace(self.view.get().scale()) != self.view.get().scale();
        for index in 0..cx.len() {
            let key = cx.measurement().key(index)?;
            if let Some(node) = self.nodes.iter().find(|node| card_key(node.id) == key)
                && node.measured(cx.measure(index, Constraints::default())?, rescaled)
            {
                self.crowded.set(true);
            }
        }
        self.viewport.set(size);
        let scale = self.view.get().scale();
        self.place_missing_cards()?;
        self.place_added_cards()?;
        self.place_fresh_cards()?;
        self.separate_cards()?;
        self.reveal_fresh_cards()?;
        if self.view.get().scale() != scale {
            // The runtime reads a scale before it arranges, so it needs another pass.
            cx.request_update();
        }
        self.remember_session();
        for index in 0..cx.len() {
            let key = cx.measurement().key(index)?;
            if let Some(node) = self.nodes.iter().find(|node| card_key(node.id) == key) {
                cx.place(index, self.rect(node)?)?;
            }
        }
        Ok(())
    }

    fn pointer_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        self.pointer(cx, event)
    }

    fn keyboard_event(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        keyboard: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        if event.transition != KeyTransition::Pressed {
            return Ok(InputOutcome::Ignored);
        }
        if event.requests_context_menu(keyboard.modifiers()) {
            self.memory.menu_position.set(None);
        }
        match keyboard.control_key(event) {
            KeyCode::Escape => self.cancel_input(cx),
            KeyCode::Home => {
                self.cancel_input(cx);
                self.view.set(ViewTransform::IDENTITY);
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        cx.invalidate(Invalidation::Layout);
        Ok(InputOutcome::Handled)
    }

    fn cancel_input(&mut self, cx: &mut EventContext) {
        self.input_reset();
        cx.release_pointer();
        cx.invalidate(Invalidation::Layout);
    }

    fn input_reset(&mut self) {
        self.gesture = Gesture::Idle;
    }

    fn focus_lost(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        self.cancel_input(cx);
        Ok(())
    }

    fn paint(&self, painter: &mut Painter) -> Result<(), DrawError> {
        self.background(painter)
    }
    fn paint_foreground(&self, painter: &mut Painter) -> Result<(), DrawError> {
        self.foreground(painter)?;
        self.paint_map(painter)
    }
    fn hit_test_foreground(&self, point: Point) -> bool {
        self.map_area().is_some_and(|area| area.contains(point))
    }

    fn inspect(&self) -> ComponentDetails {
        self.inspect_canvas()
    }
}

#[cfg(test)]
mod tests;
