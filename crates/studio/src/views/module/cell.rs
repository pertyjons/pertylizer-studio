//! A dial or stepper with its caption and readout, one grid cell wide.
use pert_ui::{ColumnMinimum, IntoElement, component::*};

/// The modulation marks beside a dial.
#[derive(Clone, Copy, Default)]
pub(super) struct Marks {
    pub lfo: bool,
    pub envelope: bool,
}

pub(super) const CAPTION: f32 = 18.0;
pub(super) const READOUT: f32 = 18.0;
const GAP: f32 = 2.0;

/// Room beside the dial for a caption or readout wider than it.
const SIDES: u16 = 46;
/// Space between the rows of a card's grids. Columns touch: each cell already
/// holds the room its caption and readout need.
pub(super) const ROW_GAP: u16 = 4;

/// Column width includes extra caption space at compact density. Only
/// the dial itself uses the preferred extras diameter.
pub(super) fn width(cx: &MeasureContext<'_>) -> f32 {
    cx.metric(MetricRole::ControlHeight) + 8.0 + f32::from(SIDES)
}

/// The same width as a grid's column minimum, resolved at every layout so it
/// follows the theme's density. A cell that measures wider widens its column.
pub(super) fn minimum() -> ColumnMinimum {
    ColumnMinimum::metric_plus(MetricRole::ControlHeight, Length::from(SIDES + 8))
}

pub(super) struct NumberCell {
    children: Vec<Element>,
    marks: Marks,
    /// The fields Mod Matrix routes target on this card, and this cell's.
    routed: Option<(pert_ui::ReadSignal<Vec<String>>, String)>,
    matrix: bool,
    has_dial: bool,
    dial_center: std::cell::Cell<f32>,
    badge: bool,
}

impl NumberCell {
    /// `face` is the dial; a stepper has none and fills the dial's place itself.
    pub fn new(
        caption: &str,
        face: Option<Element>,
        value: Element,
        badge: Option<Element>,
        marks: Marks,
    ) -> Self {
        let has_dial = face.is_some();
        let has_badge = badge.is_some();
        let caption = pert_ui::Label::new(caption.to_owned())
            .style(pert_ui::TextStyle::Caption)
            .overflow(pert_ui::TextOverflow::Ellipsis)
            .key("caption");
        Self {
            children: std::iter::once(caption)
                .chain(face)
                .chain([value])
                .chain(badge)
                .collect(),
            marks,
            routed: None,
            matrix: false,
            has_dial,
            dial_center: Default::default(),
            badge: has_badge,
        }
    }

    /// Marks the cell while the signal lists its field as a route's target.
    pub fn routed(mut self, fields: Option<pert_ui::ReadSignal<Vec<String>>>, key: &str) -> Self {
        self.routed = fields.map(|fields| (fields, key.to_owned()));
        self
    }
}

impl Component for NumberCell {
    fn take_children(&mut self) -> Vec<Element> {
        std::mem::take(&mut self.children)
    }
    fn inspect(&self) -> ComponentDetails {
        let marks = [
            (self.marks.lfo, "lfo"),
            (self.marks.envelope, "envelope"),
            (self.matrix, "matrix"),
        ]
        .into_iter()
        .filter_map(|(shown, name)| shown.then_some(name))
        .collect::<Vec<_>>()
        .join(" ");
        ComponentDetails {
            properties: [("marks".to_owned(), InspectValue::Text(marks))]
                .into_iter()
                .collect(),
            ..ComponentDetails::default()
        }
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        if let Some((fields, key)) = &self.routed {
            self.matrix = cx.read_paint(fields)?.contains(key);
        }
        Ok(())
    }
    fn measure(&self, cx: &MeasureContext<'_>, space: Constraints) -> Result<Size, RuntimeError> {
        Ok(Size::new(
            space.width().unwrap_or_else(|| width(cx)),
            CAPTION + GAP + crate::components::dial_diameter(cx.density()) + READOUT,
        )?)
    }
    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        let dial = crate::components::dial_diameter(cx.measurement().density());
        let badge = if self.badge {
            cx.measure(cx.len() - 1, Constraints::default())?.width()
        } else {
            0.0
        };
        let room = (size.width() - badge - 2.0).max(0.0);
        let caption = cx.measure(0, Constraints::default())?.width().min(room);
        let left = ((size.width() - caption - badge) / 2.0).max(0.0);
        cx.place(0, Rect::new(left, 0.0, caption, CAPTION)?)?;
        let top = CAPTION + GAP;
        self.dial_center.set(top + dial / 2.);
        if self.has_dial {
            let x = (size.width() - dial) / 2.0;
            cx.place(1, Rect::new(x, top, dial, dial)?)?;
            cx.place(2, Rect::new(1.0, top + dial, size.width() - 2.0, READOUT)?)?;
        } else {
            let height = 28.0_f32.min(dial);
            let y = top + (dial - height) / 2.0;
            cx.place(1, Rect::new(4.0, y, size.width() - 8.0, height)?)?;
        }
        if self.badge {
            let last = cx.len() - 1;
            cx.place(last, Rect::new(left + caption + 1.0, 0.0, badge, CAPTION)?)?;
        }
        Ok(())
    }
    fn paint_foreground(&self, p: &mut Painter) -> Result<(), DrawError> {
        let y = self.dial_center.get() - 4.0;
        let width = p.size().width();
        for (shown, x, role, outline) in [
            (
                self.marks.lfo,
                2.0,
                ColorRole::Secondary,
                &[(0., 5.), (3., 1.), (7., 9.), (11., 5.)][..],
            ),
            (
                self.marks.envelope,
                width - 13.,
                ColorRole::Primary,
                &[(0., 9.), (3., 0.), (6., 5.), (9., 5.), (12., 9.)][..],
            ),
        ] {
            if shown {
                let points = outline
                    .iter()
                    .map(|(dx, dy)| Point::new(x + dx * 0.72, y + dy * 0.72))
                    .collect::<Result<Vec<_>, _>>()?;
                let color = p.color(role);
                p.stroke_polyline(
                    &points,
                    StrokeStyle::new(Length::new(1.08)?).with_cap(pert_ui::LineCap::Round),
                    color,
                )?;
            }
        }
        // A two-by-two grid of cells under the LFO mark.
        if self.matrix {
            let color = p.color(ColorRole::Secondary);
            for (dx, dy) in [(0., 0.), (3.5, 0.), (0., 3.5), (3.5, 3.5)] {
                p.fill_rect(Rect::new(2.0 + dx, y + 10.0 + dy, 2.5, 2.5)?, color);
            }
        }
        Ok(())
    }
}
