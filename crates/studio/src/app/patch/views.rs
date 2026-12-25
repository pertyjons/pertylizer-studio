//! Keeps one mounted view per instrument.
use super::*;

pub(super) struct InstrumentViews {
    pub(super) follow: super::super::inspector::Follow,
    pub(super) children: Vec<Element>,
    pub(super) active: ReadSignal<Option<String>>,
    pub(super) selected: Option<String>,
}

impl pert_ui::component::Component for InstrumentViews {
    // A changed sample catalogue redescribes the surrounding menu only.
    // The instrument slots belong to this mounted canvas for the whole session.
    fn retain_initial_children(&self) -> bool {
        true
    }
    fn take_children(&mut self) -> Vec<Element> {
        std::mem::take(&mut self.children)
    }
    fn update(&mut self, cx: &mut pert_ui::component::UpdateContext) -> Result<(), RuntimeError> {
        self.selected = cx.read(&self.active)?;
        self.follow.update(cx)
    }
    fn deliver_notifications(
        &mut self,
        _: &mut pert_ui::component::EventContext,
    ) -> Result<(), RuntimeError> {
        self.follow.open()
    }
    fn stacks_children(&self) -> bool {
        true
    }
    fn child_visible(&self, key: &str) -> bool {
        self.selected.as_deref() == Some(key.strip_prefix("slot-").unwrap_or(key))
    }
    fn measure(
        &self,
        _: &pert_ui::component::MeasureContext<'_>,
        space: pert_ui::component::Constraints,
    ) -> Result<Size, RuntimeError> {
        Ok(Size::new(
            space.width().unwrap_or(1000.0),
            space.height().unwrap_or(600.0),
        )?)
    }
    fn arrange(
        &self,
        cx: &mut pert_ui::component::ArrangeContext<'_>,
        size: Size,
    ) -> Result<(), RuntimeError> {
        for i in 0..cx.len() {
            cx.place(i, pert_ui::Rect::from_size(size))?;
        }
        Ok(())
    }
}
