//! Follows the scene, selection and card moves.
use super::*;

impl<A: Adapter> GraphCanvas<A> {
    pub(super) fn follow_scene(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        if let Some(actions) = &self.actions
            && cx.read(&actions.read_only())?.is_some()
        {
            cx.notifier().request();
        }
        let active = cx.read_paint(&self.navigation.selection.active())?;
        self.selected = active
            .as_deref()
            .and_then(selection_node)
            .filter(|id| self.nodes.iter().any(|n| n.id == *id));
        if let Some(follow) = &mut self.follow {
            follow.update(cx)?;
        }
        let trace = cx.read_paint(&self.navigation.trace.read_only())?;
        self.highlighted = trace
            .filter(|(node, _)| Some(*node) == self.selected)
            .map(|(_, edges)| edges)
            .unwrap_or_default();
        if let Some(node) = cx.read(&self.navigation.locate.read_only())?
            && self.selected == Some(node)
        {
            cx.notifier().request();
        }
        // Keep the session's paint and hit-test order together, including after deselection.
        if let Some(selected) = self.selected
            && self.nodes.last().is_some_and(|node| node.id != selected)
            && let Some(index) = self.nodes.iter().position(|node| node.id == selected)
        {
            self.nodes[index..].rotate_left(1);
            cx.request_layout();
        }
        self.related = self.adapter.related(cx, self.selected)?;
        Ok(())
    }

    pub(super) fn deliver_moves(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        if let Some(follow) = &mut self.follow {
            follow.open()?;
        }
        self.apply_action(cx)?;
        let Some(id) = self.navigation.locate.get()? else {
            return Ok(());
        };
        let Some(node) = self.nodes.iter().find(|node| node.id == id) else {
            return Ok(());
        };
        self.navigation.locate.set(None)?;
        if let Some(size) = cx.size() {
            let card = self.rect(node)?;
            let scale = self.view.get().scale();
            // Keep the heading accessible even for a card taller than the viewport.
            let offset = |span: f32, start: f32, extent: f32| {
                ((span - extent * scale.get()) / 2.).max(0.) - start * scale.get()
            };
            self.view.set(ViewTransform::new(
                scale,
                Point::new(
                    offset(size.width(), card.x(), card.width()),
                    offset(size.height(), card.y(), card.height()),
                )?,
            ));
            cx.invalidate(Invalidation::Layout);
        }
        Ok(())
    }
}
