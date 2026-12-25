//! Module bounds, automatic placement and port hit testing in canvas coordinates.
use super::*;

impl<A: Adapter> GraphCanvas<A> {
    pub(super) fn transform(&self) -> ViewTransform {
        match self.gesture {
            Gesture::Pan { preview, .. } | Gesture::Overview { preview, .. } => preview,
            _ => self.view,
        }
    }

    pub(super) fn rect(&self, node: &Node) -> Result<Rect, GeometryError> {
        let mut position = node.position.get();
        if let Gesture::Move {
            id, start, current, ..
        } = self.gesture
            && id == node.id
        {
            position = position.offset(current.x() - start.x(), current.y() - start.y())?;
        }
        let size = node.size.get();
        Rect::new(position.x(), position.y(), size.width(), size.height())
    }

    /// Stack only cards without saved positions below the authored layout.
    pub(super) fn place_missing_cards(&self) -> Result<(), GeometryError> {
        let missing = std::mem::take(&mut *self.unplaced.borrow_mut());
        if missing.is_empty() {
            return Ok(());
        }
        let mut top = self
            .nodes
            .iter()
            .filter(|node| !missing.contains(&node.id))
            .map(|node| node.position.get().y() + node.size.get().height() + CARD_GAP)
            .fold(MARGIN, f32::max);
        for node in self.nodes.iter().filter(|node| missing.contains(&node.id)) {
            node.position.set(Point::new(MARGIN, top)?);
            top += node.size.get().height() + CARD_GAP;
        }
        Ok(())
    }

    /// Puts new cards at the top left of the view, each beside the one before
    /// it so that their sockets stay accessible. Cards already there stay put.
    pub(super) fn place_added_cards(&self) -> Result<(), GeometryError> {
        let added = std::mem::take(&mut *self.added.borrow_mut());
        for (index, id) in added.iter().enumerate() {
            let others = self
                .nodes
                .iter()
                .filter(|n| !added[index..].contains(&n.id));
            let spot = beside(self.view, others.map(Node::card))?;
            if let Some(node) = self.nodes.iter().find(|n| n.id == *id) {
                node.position.set(spot);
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
        let point = self.view.invert(local)?;
        for node in self.nodes.iter().rev() {
            if self.rect(node)?.contains(point) {
                for &port in &node.ports {
                    let ep = Endpoint::new(node.id, port);
                    if let Some(center) = self.endpoint_position(ep)? {
                        let radius = SOCKET_REACH * self.view.scale().get();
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
