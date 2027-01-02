//! Zoom, visible cells and ruler divisions.
use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct View {
    pub(super) scale: f64,
    pub(super) first: f64,
    pub(super) down: f32,
}

impl View {
    pub(super) fn max_first(self, columns: u32, window: u32) -> f64 {
        (f64::from(columns) - f64::from(window) / self.scale).max(0.)
    }

    pub(super) const FIT: Self = Self {
        scale: 1.,
        first: 0.,
        down: 0.,
    };
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Geometry {
    pub body: Rect,
    pub(super) axis: AxisMapping,
    pub(super) window: u32,
    pub(super) columns: u32,
    pub(super) rows: u32,
    pub height: f32,
    pub(super) view: View,
}

impl Geometry {
    pub fn zone(self, at: Point, start: f64, end: f64) -> Zone {
        let left = self.x(start);
        let right = self.x(end);
        let handle = ((right - left) * 0.25).min(6.);
        if at.x() < left + handle {
            Zone::Start
        } else if at.x() >= right - handle {
            Zone::End
        } else {
            Zone::Body
        }
    }

    pub(super) fn layout(
        body: Rect,
        columns: u32,
        rows: u32,
        minimum_height: f32,
        window: u32,
        view: View,
    ) -> Result<Self, GeometryError> {
        let view = View {
            scale: view.scale.max(f64::from(window) / f64::from(columns)),
            ..view
        };
        let height = (body.height() / rows as f32).max(minimum_height);
        let width = f64::from(body.width()) * view.scale / f64::from(window);
        let first = view.first.clamp(0., view.max_first(columns, window));
        let down = view
            .down
            .clamp(0., (height * rows as f32 - body.height()).max(0.));
        Ok(Self {
            body,
            axis: AxisMapping::new(first, width)?,
            columns,
            window,
            rows,
            height,
            view: View {
                first,
                down,
                ..view
            },
        })
    }

    pub fn x(self, column: f64) -> f32 {
        self.body.x() + self.axis.pixel(column) as f32
    }

    pub fn y(self, row: impl Into<u32>) -> f32 {
        self.body.y() + row.into() as f32 * self.height - self.view.down
    }

    pub fn width(self) -> f32 {
        self.axis.pixels_per_unit() as f32
    }

    pub fn cell(self, at: Point) -> Option<(u32, u32)> {
        if !self.body.contains(at) {
            return None;
        }
        // Compare the same rounded edges that painting uses. Both ranges are half open.
        let row = self.visible_rows().find(|r| at.y() < self.y(*r + 1))?;
        let mut range = self.visible_columns();
        let end = range.end;
        while range.start < range.end {
            let mid = range.start + (range.end - range.start) / 2;
            if at.x() < self.x(f64::from(mid + 1)) {
                range.end = mid
            } else {
                range.start = mid + 1
            }
        }
        let column = range.start;
        if column >= end {
            return None;
        }
        Some((column, row))
    }

    // Round outwards to include partially visible cells. View offsets are
    // nonnegative and the grid bounds cap the resulting integer ranges.
    pub fn visible_rows(self) -> std::ops::Range<u32> {
        let start = (self.view.down / self.height).floor() as u32;
        start
            ..self
                .rows
                .min(((self.view.down + self.body.height()) / self.height).ceil() as u32)
    }
    pub fn column(self, x: f32) -> f64 {
        self.axis.value(f64::from(x - self.body.x()))
    }
    pub fn window(self) -> (f64, f64) {
        (self.view.first, f64::from(self.window) / self.view.scale)
    }
    pub fn divisions(self) -> impl Iterator<Item = u32> {
        self.visible_columns()
            .step_by((3. / self.width()).ceil().max(1.) as usize)
    }
    pub fn visible_columns(self) -> std::ops::Range<u32> {
        self.view.first.floor() as u32
            ..self
                .columns
                .min((self.view.first + f64::from(self.window) / self.view.scale).ceil() as u32)
    }
    pub(super) fn zoom(self, at: Point, factor: f64) -> Result<View, GeometryError> {
        let scale =
            (self.view.scale * factor).clamp(f64::from(self.window) / f64::from(self.columns), 8.);
        let width = f64::from(self.body.width()) * scale / f64::from(self.window);
        let anchor = f64::from((at.x() - self.body.x()).clamp(0., self.body.width()));
        let axis = self.axis.zoomed_at(width, anchor)?;
        Ok(View {
            scale,
            first: axis.start(),
            ..self.view
        })
    }

    pub(super) fn pan(self, dx: f32, dy: f32) -> Result<View, GeometryError> {
        Ok(View {
            first: self.axis.panned(f64::from(dx))?.start(),
            down: self.view.down - dy,
            ..self.view
        })
    }

    /// A cell in four parts for each visible column, without those that are too narrow.
    pub fn cells(self, label: impl Fn(u32) -> String) -> Vec<RulerCell> {
        let cells = self.divisions().map(|column| RulerCell {
            start: f64::from(column),
            end: f64::from(column) + 1.,
            beat: 0.25,
            label: label(column),
        });
        cells.collect()
    }

    /// The fixed ruler shares the content axis. Show subdivisions as space permits.
    pub fn ruler(self, p: &mut Painter, cells: &[RulerCell]) -> Result<(), DrawError> {
        let area = Rect::new(
            self.body.x(),
            MAP_HEIGHT,
            self.body.width(),
            HEADER - MAP_HEIGHT,
        )?;
        let ink = p.color(ColorRole::OnSurface);
        let line = p.color(ColorRole::Outline);
        p.with_clip(area, |p| -> Result<(), DrawError> {
            p.fill_rect(area, p.color(ColorRole::SurfaceContainer));
            for cell in cells {
                let (x, end) = (self.x(cell.start), self.x(cell.end));
                if end <= area.x() || x >= area.x() + area.width() {
                    continue;
                }
                let beat = cell.beat * f64::from(self.width());
                let (part, in_beat) = if beat >= 56. {
                    (cell.beat / 4., 4)
                } else if beat >= 12. {
                    (cell.beat, 1)
                } else {
                    (cell.end - cell.start, 1)
                };
                for i in 0_u32.. {
                    let at = cell.start + f64::from(i) * part;
                    if at >= cell.end {
                        break;
                    }
                    let pos = self.x(at);
                    let h = if i == 0 {
                        area.height()
                    } else if in_beat > 1 && i % in_beat == 0 {
                        7.
                    } else {
                        3.
                    };
                    p.fill_line(Rect::new(pos, HEADER - h, 1., h)?, line);
                }
                let text = p.text(&cell.label, None, TextStyle::Caption)?;
                let left = x.max(area.x());
                if left + text.size().width() + 6. <= end {
                    text.paint(p, Point::new(left + 4., MAP_HEIGHT + 1.)?, ink)?;
                }
            }
            Ok(())
        })
    }
}

/// A part of the ruler with a name, in columns.
pub(crate) struct RulerCell {
    pub start: f64,
    pub end: f64,
    /// How long a beat is. The last one can be cut short.
    pub beat: f64,
    pub label: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Zone {
    Start,
    Body,
    End,
}
