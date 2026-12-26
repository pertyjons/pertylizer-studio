//! Module bounds, automatic placement and port hit testing in canvas coordinates.
use super::*;

impl<A: Adapter> GraphCanvas<A> {
    pub(super) fn transform(&self) -> ViewTransform {
        match self.gesture {
            Gesture::Pan { preview, .. } | Gesture::Overview { preview, .. } => preview,
            _ => self.view.get(),
        }
    }

    pub(super) fn rect(&self, node: &Node) -> Result<Rect, GeometryError> {
        let mut position = node.position.get();
        if let Gesture::Move {
            id, start, current, ..
        } = self.gesture
            && id == node.id
            && start != current
        {
            position = placement::snapped(
                position.offset(current.x() - start.x(), current.y() - start.y())?,
            )?;
        }
        let size = node.size.get();
        Rect::new(position.x(), position.y(), size.width(), size.height())
    }

    fn open_fitted(&self) -> Result<(), GeometryError> {
        self.fit(self.viewport.get(), INITIAL_SCALE)?;
        self.opened
            .set(Some((self.view.get(), self.viewport.get())));
        Ok(())
    }

    /// Follows the signal flow when no card has a saved position. Otherwise the cards
    /// without one are stacked below the authored layout.
    pub(super) fn place_missing_cards(&self) -> Result<(), GeometryError> {
        let missing = std::mem::take(&mut *self.unplaced.borrow_mut());
        // Side panels can take their width after the first layout.
        if self
            .opened
            .get()
            .is_some_and(|(view, size)| view == self.view.get() && size != self.viewport.get())
        {
            self.open_fitted()?;
        }
        if missing.is_empty() {
            return Ok(());
        }
        if missing.len() == self.nodes.len() {
            let edges = (self.cables.iter()).map(|cable| (cable.from.module, cable.to.module));
            let cards = self.nodes.iter().map(Node::card);
            for (id, point) in placement::columns(cards, edges, self.viewport.get())? {
                if let Some(node) = self.nodes.iter().find(|node| node.id == id) {
                    node.put(point);
                }
            }
            return self.open_fitted();
        }
        let mut top = self
            .nodes
            .iter()
            .filter(|node| !missing.contains(&node.id))
            .map(|node| node.position.get().y() + node.size.get().height() + CARD_GAP)
            .fold(MARGIN, f32::max);
        for node in self.nodes.iter().filter(|node| missing.contains(&node.id)) {
            node.put(Point::new(MARGIN, top)?);
            top += node.size.get().height() + CARD_GAP;
        }
        Ok(())
    }

    /// Puts new cards where they cover no other. Cards already there stay put.
    pub(super) fn place_added_cards(&self) -> Result<(), GeometryError> {
        let added = std::mem::take(&mut *self.added.borrow_mut());
        for (index, id) in added.iter().enumerate() {
            let others = self
                .nodes
                .iter()
                .filter(|n| !added[index..].contains(&n.id));
            if let Some(node) = self.nodes.iter().find(|n| n.id == *id) {
                node.put(placement::free_spot(
                    self.view.get(),
                    self.space(),
                    node.room.get(),
                    others.map(Node::card),
                )?);
            }
        }
        Ok(())
    }

    /// Finds room for cards that were given a point before their size was known.
    pub(super) fn place_fresh_cards(&self) -> Result<(), GeometryError> {
        for id in &*self.fresh.borrow() {
            if let Some(node) = self.nodes.iter().find(|node| node.id == *id) {
                self.drop_card(node, node.home.get())?;
            }
        }
        Ok(())
    }

    /// Puts a card at the free place closest to a point.
    fn drop_card(&self, node: &Node, at: Point) -> Result<(), GeometryError> {
        let others = (self.nodes.iter())
            .filter(|other| other.id != node.id)
            .map(|other| other.card().rect())
            .collect::<Result<Vec<_>, _>>()?;
        node.put(placement::nearest(at, node.room.get(), &others, false)?);
        Ok(())
    }

    /// Ends a drag. The document saves every card where it is shown, so that is also
    /// where the others belong from now on.
    pub(super) fn drop_dragged(&self, node: &Node) -> Result<(), GeometryError> {
        let rect = self.rect(node)?;
        self.drop_card(node, Point::new(rect.x(), rect.y())?)?;
        for node in &self.nodes {
            node.put(node.position.get());
        }
        Ok(())
    }

    /// Moves cards out of the way of cards that are larger than their places allow.
    pub(super) fn separate_cards(&self) -> Result<(), GeometryError> {
        if matches!(self.gesture, Gesture::Move { .. }) || !self.crowded.replace(false) {
            return Ok(());
        }
        let cards: Vec<_> = self.nodes.iter().map(Node::card).collect();
        for (id, point) in placement::separated(&cards)? {
            if let Some(node) = self.nodes.iter().find(|node| node.id == id) {
                node.position.set(point);
            }
        }
        Ok(())
    }

    /// Moves the view just enough to show cards that were added outside it.
    pub(super) fn reveal_fresh_cards(&self) -> Result<(), GeometryError> {
        for id in std::mem::take(&mut *self.fresh.borrow_mut()) {
            if let Some(node) = self.nodes.iter().find(|node| node.id == id) {
                self.view.set(placement::revealed(
                    self.view.get(),
                    self.viewport.get(),
                    self.rect(node)?,
                )?);
            }
        }
        Ok(())
    }

    pub(super) fn endpoint_position(
        &self,
        endpoint: Endpoint,
    ) -> Result<Option<Point>, GeometryError> {
        let Some(node) = self.nodes.iter().find(|node| node.id == endpoint.module) else {
            return Ok(None);
        };
        let rect = self.rect(node)?;
        let socket = ports::socket(
            Size::new(rect.width(), rect.height())?,
            &node.ports,
            endpoint.port,
            self.title_height.get(),
        )?;
        self.transform()
            .apply(socket.offset(rect.x(), rect.y())?)
            .map(Some)
    }

    pub(super) fn socket_at(&self, local: Point) -> Result<Option<Endpoint>, GeometryError> {
        let point = self.view.get().invert(local)?;
        for node in self.nodes.iter().rev() {
            if self.rect(node)?.contains(point) {
                for &port in &node.ports {
                    let ep = Endpoint::new(node.id, port);
                    if let Some(center) = self.endpoint_position(ep)? {
                        let radius = SOCKET_REACH * self.view.get().scale().get();
                        if center.distance(local) <= radius {
                            return Ok(Some(ep));
                        }
                    }
                }
                break;
            }
        }
        Ok(None)
    }
}
