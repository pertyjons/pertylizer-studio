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
    // The instrument slots belong to this mounted canvas. An added instrument gets one.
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

/// An instrument's place on the canvas. It keeps what it holds when the list of places is
/// described again, and lasts as long as the document, because undo brings back an
/// instrument that was removed.
pub(super) struct Slot(Option<Element>);

impl Slot {
    /// Without a canvas it stands for a place that is already there.
    pub(super) fn element(instrument: &str, canvas: Option<Element>) -> Element {
        Element::new(format!("slot-{instrument}"), Self(canvas))
    }
}

impl pert_ui::component::Component for Slot {
    fn retain_initial_children(&self) -> bool {
        true
    }
    fn take_children(&mut self) -> Vec<Element> {
        self.0.take().into_iter().collect()
    }
    fn update(&mut self, _: &mut pert_ui::component::UpdateContext) -> Result<(), RuntimeError> {
        Ok(())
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
