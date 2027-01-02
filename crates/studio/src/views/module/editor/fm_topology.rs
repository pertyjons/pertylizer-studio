//! Visual 4-operator FM routing diagram driven directly by `FmAlgorithm::topology()`.
use super::{Fields, Slot};
use pert_ui::ChoiceId;
use pert_ui::component::*;
use perty_core::oscillator::FmAlgorithm;
use std::cell::Cell;

pub(super) const HELP: &str = "4-operator FM routing topology. Highlighted boxes are audio \
carriers; arrows show phase modulation paths and Op 4 carries internal self-feedback.";

const HEIGHT: f32 = 82.0;
const OP_W: f32 = 34.0;
const OP_H: f32 = 24.0;

pub(super) struct FmTopologyView {
    algorithm: Slot<ChoiceId>,
    columns: usize,
    selected: FmAlgorithm,
    size: Cell<Size>,
}

fn parse_algorithm(id: &ChoiceId) -> FmAlgorithm {
    serde_json::from_str(id.as_str()).unwrap_or_default()
}

impl FmTopologyView {
    pub fn new(fields: &Fields<'_>, columns: usize) -> Option<Self> {
        let algorithm = fields.choice("algorithm")?;
        Some(Self {
            algorithm,
            columns,
            selected: FmAlgorithm::default(),
            size: Cell::new(Size::ZERO),
        })
    }
}

impl Component for FmTopologyView {
    fn take_children(&mut self) -> Vec<Element> {
        Vec::new()
    }

    fn measure(&self, cx: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        let size = Size::new(super::width(cx, self.columns), HEIGHT)?;
        self.size.set(size);
        Ok(size)
    }

    fn arrange(&self, _: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        self.size.set(size);
        Ok(())
    }

    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let id = self.algorithm.read(cx)?;
        self.selected = parse_algorithm(&id);
        Ok(())
    }

    fn paint(&self, painter: &mut Painter) -> Result<(), DrawError> {
        let size = self.size.get();
        if size.width() <= 0.0 || size.height() <= 0.0 {
            return Ok(());
        }
        let surface = painter.color(ColorRole::SurfaceContainer);
        let outline = painter.color(ColorRole::Outline);
        let accent = painter.color(ColorRole::Primary);
        let fg = painter.color(ColorRole::OnSurface);
        let quiet = painter.color(ColorRole::Muted);
        let radius = Length::new(painter.metric(MetricRole::CornerRadius))?;
        let border = Length::new(painter.metric(MetricRole::BorderWidth))?;
        let panel_rect = Rect::new(0.0, 0.0, size.width(), size.height())?;
        painter.draw_shape(
            panel_rect,
            Shape::rounded(radius),
            ShapeStyle::fill(surface).with_border(border, outline),
        )?;

        let topo = self.selected.topology();
        // Place Op 4 on the left flowing right to Op 1 (`4 -> 3 -> 2 -> 1`).
        let pad_x = 12.0_f32;
        let usable_w = (size.width() - pad_x * 2.0 - OP_W).max(1.0);
        let box_y = 24.0_f32;
        let mut centers = [(0.0_f32, 0.0_f32); 4];
        for op in 0..4usize {
            let col = 3 - op; // op 3 (Op 4) at col 0 .. op 0 (Op 1) at col 3
            let x = pad_x + usable_w * (col as f32 / 3.0);
            centers[op] = (x + OP_W * 0.5, box_y + OP_H * 0.5);
        }

        let line = StrokeStyle::new(Length::new(1.5)?);
        // Self-feedback loop above Op 4 (index 3) with downward entry arrowhead.
        let (fb_cx, _) = centers[3];
        let fb_top = box_y - 10.0;
        let fb_pts = [
            Point::new(fb_cx - 7.0, box_y)?,
            Point::new(fb_cx - 7.0, fb_top)?,
            Point::new(fb_cx + 7.0, fb_top)?,
            Point::new(fb_cx + 7.0, box_y)?,
        ];
        painter.stroke_polyline(&fb_pts, line, quiet)?;
        let fb_head = [
            Point::new(fb_cx + 4.5, box_y - 3.5)?,
            Point::new(fb_cx + 7.0, box_y)?,
            Point::new(fb_cx + 9.5, box_y - 3.5)?,
        ];
        painter.stroke_polyline(&fb_head, line, quiet)?;

        // Modulation edges (source > target, flowing left-to-right) with directional arrowheads.
        for (edge_idx, &(src, dst)) in topo.mod_edges.iter().enumerate() {
            let (sx, sy) = centers[src as usize];
            let (dx, dy) = centers[dst as usize];
            let span = (src - dst) as f32;
            if span <= 1.0 {
                let x0 = sx + OP_W * 0.5;
                let x1 = dx - OP_W * 0.5;
                let pts = [Point::new(x0, sy)?, Point::new(x1, dy)?];
                painter.stroke_polyline(&pts, line, accent)?;
                let head = [
                    Point::new(x1 - 4.0, dy - 3.0)?,
                    Point::new(x1, dy)?,
                    Point::new(x1 - 4.0, dy + 3.0)?,
                ];
                painter.stroke_polyline(&head, line, accent)?;
            } else {
                // Stagger parallel arcs above intermediate boxes so Fan/Tree edges stay distinct.
                let arc_y = (box_y - 5.0 - (span - 1.0) * 5.0 - edge_idx as f32 * 2.0).max(3.0);
                let dst_x = dx - 4.0 + (edge_idx as f32) * 3.0;
                let pts = [
                    Point::new(sx, box_y)?,
                    Point::new(sx, arc_y)?,
                    Point::new(dst_x, arc_y)?,
                    Point::new(dst_x, box_y)?,
                ];
                painter.stroke_polyline(&pts, line, accent)?;
                let head = [
                    Point::new(dst_x - 3.0, box_y - 3.5)?,
                    Point::new(dst_x, box_y)?,
                    Point::new(dst_x + 3.0, box_y - 3.5)?,
                ];
                painter.stroke_polyline(&head, line, accent)?;
            }
        }

        // Draw operator boxes (`1..=4`) with carrier highlight.
        let op_shape = Shape::rounded(Length::new(4.0)?);
        for op in 0..4usize {
            let (cx, _) = centers[op];
            let x = cx - OP_W * 0.5;
            let rect = Rect::new(x, box_y, OP_W, OP_H)?;
            let is_carrier = (topo.carriers_mask & (1 << op)) != 0;
            let fill = if is_carrier {
                accent.with_alpha(0.24)?
            } else {
                surface
            };
            painter.draw_shape(
                rect,
                op_shape,
                ShapeStyle::fill(fill)
                    .with_border(border, if is_carrier { accent } else { outline }),
            )?;
            let label = ["1", "2", "3", "4*"][op];
            let text = painter.text(label, None, pert_ui::TextStyle::Caption)?;
            text.paint(
                painter,
                Point::new(x + 10.0, box_y + 5.0)?,
                if is_carrier { fg } else { quiet },
            )?;
            if is_carrier {
                // Short vertical tick to the output bus below.
                let tick = [
                    Point::new(cx, box_y + OP_H)?,
                    Point::new(cx, box_y + OP_H + 7.0)?,
                ];
                painter.stroke_polyline(&tick, line, accent)?;
            }
        }

        let caption = painter.text(topo.diagram, None, pert_ui::TextStyle::Caption)?;
        caption.paint(painter, Point::new(8.0, size.height() - 18.0)?, quiet)?;
        Ok(())
    }

    fn inspect(&self) -> ComponentDetails {
        let topo = self.selected.topology();
        super::details(
            "FM routing",
            HELP,
            Some(topo.diagram.to_owned()),
            &[
                ("diagram", topo.diagram.to_owned()),
                ("carriers", topo.carrier_count.to_string()),
            ],
        )
    }
}
