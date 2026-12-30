//! Paint severity beside the first line of each message, outside the selection.
use super::{Level, activity::Output};
use pert_ui::{Icon, MetricRole, SelectableText, TextSelection, TextStyle, component::*};
use std::cell::RefCell;

impl Level {
    pub(crate) fn marker(self) -> (Icon, ColorRole) {
        match self {
            Self::Error => (Icon::Error, ColorRole::Error),
            Self::Warning => (Icon::Warning, ColorRole::Warning),
            Self::Info => (Icon::Info, ColorRole::Primary),
        }
    }
}

pub(super) struct Gutter {
    children: Vec<Element>,
    output: ReadSignal<Output>,
    shown: Output,
    markers: RefCell<Vec<(Level, Rect)>>,
}

impl Gutter {
    pub(super) fn new(output: ReadSignal<Output>) -> Result<Self, RuntimeError> {
        let text =
            SelectableText::new(output.map(|o| o.text.clone())?).style(TextStyle::MonospaceCaption);
        Ok(Self {
            children: vec![Element::new("console-text", text)],
            output,
            shown: Output::default(),
            markers: RefCell::default(),
        })
    }
}

impl Component for Gutter {
    fn take_children(&mut self) -> Vec<Element> {
        std::mem::take(&mut self.children)
    }

    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        self.shown = cx.read(&self.output)?;
        Ok(())
    }

    fn measure(&self, cx: &MeasureContext<'_>, space: Constraints) -> Result<Size, RuntimeError> {
        let gutter = cx.metric(MetricRole::IconSize);
        let width = space.width().map(|w| (w - gutter).max(0.));
        let text = cx.measure(0, Constraints::new(width, space.height())?)?;
        Ok(Size::new(gutter + text.width(), text.height())?)
    }

    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        let metrics = cx.measurement();
        let gutter = metrics.metric(MetricRole::IconSize).min(size.width());
        let bounds = Rect::new(gutter, 0., size.width() - gutter, size.height())?;
        // Match SelectableText's focus ring so both layouts wrap at the same width.
        let focus = metrics.metric(MetricRole::FocusWidth);
        let inset = if focus > 0. {
            focus + 2. * Painter::FOCUS_CONTRAST_WIDTH
        } else {
            0.
        };
        let inner = bounds.inset(Length::new(inset)?);
        let mut markers = self.markers.borrow_mut();
        markers.clear();
        if !inner.is_empty() && !self.shown.text.is_empty() {
            let layout = metrics.text(
                &self.shown.text,
                Some(inner.width()),
                TextStyle::MonospaceCaption,
            )?;
            for &(start, level) in &self.shown.starts {
                let line = TextSelection::snapped(&layout, start, start).caret(&layout)?;
                let edge = gutter.min(line.height());
                markers.push((
                    level,
                    Rect::new(
                        (gutter - edge) / 2.,
                        inner.y() + line.y() + (line.height() - edge) / 2.,
                        edge,
                        edge,
                    )?,
                ));
            }
        }
        cx.place(0, bounds)
    }

    fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
        for &(level, rect) in self.markers.borrow().iter() {
            let (icon, role) = level.marker();
            p.icon(icon, rect, p.color(role))?;
        }
        Ok(())
    }
}
