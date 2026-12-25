//! Writes a scene as SVG.
use super::*;

impl VizScene {
    /// Render a deterministic headless SVG representation for visual tests and CLI dumps.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn to_svg(&self, width: u32, height: u32) -> String {
        let w = width.max(1) as f32;
        let h = height.max(1) as f32;
        let mut svg = String::with_capacity(4096);
        let _ = writeln!(
            svg,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">"##
        );
        let _ = writeln!(
            svg,
            r##"<rect x="0" y="0" width="{width}" height="{height}" fill="#111827"/>"##
        );

        for prim in &self.primitives {
            match prim {
                VizPrimitive::GridLine { start, end, role } => {
                    let _ = writeln!(
                        svg,
                        r##"<line x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}" stroke="{}" stroke-width="1"/>"##,
                        start.x * w,
                        start.y * h,
                        end.x * w,
                        end.y * h,
                        role.svg_color()
                    );
                }
                VizPrimitive::Label {
                    at,
                    text,
                    role,
                    align,
                } => {
                    let anchor = match align {
                        LabelAlign::Left => "start",
                        LabelAlign::Center => "middle",
                        LabelAlign::Right => "end",
                    };
                    let escaped = text
                        .replace('&', "&amp;")
                        .replace('<', "&lt;")
                        .replace('>', "&gt;");
                    let _ = writeln!(
                        svg,
                        r##"<text x="{:.2}" y="{:.2}" fill="{}" font-family="monospace" font-size="11" text-anchor="{anchor}">{escaped}</text>"##,
                        at.x * w,
                        at.y * h,
                        role.svg_color()
                    );
                }
                VizPrimitive::Polyline {
                    points,
                    role,
                    stroke_width,
                } => {
                    if points.len() >= 2 {
                        let _ = write!(
                            svg,
                            r##"<polyline fill="none" stroke="{}" stroke-width="{stroke_width:.2}" points=""##,
                            role.svg_color()
                        );
                        for (i, p) in points.iter().enumerate() {
                            if i > 0 {
                                svg.push(' ');
                            }
                            let _ = write!(svg, "{:.2},{:.2}", p.x * w, p.y * h);
                        }
                        svg.push_str("\"/>\n");
                    }
                }
                VizPrimitive::FilledCurve {
                    points,
                    baseline_y,
                    role,
                } => {
                    if let (Some(first), Some(last)) = (points.first(), points.last()) {
                        let _ = write!(
                            svg,
                            r##"<polygon fill="{}" fill-opacity="0.22" points="{:.2},{:.2}"##,
                            role.svg_color(),
                            first.x * w,
                            baseline_y * h
                        );
                        for p in points {
                            let _ = write!(svg, " {:.2},{:.2}", p.x * w, p.y * h);
                        }
                        let _ = writeln!(svg, " {:.2},{:.2}\"/>", last.x * w, baseline_y * h);
                    }
                }
                VizPrimitive::MinMaxBand {
                    xs,
                    y_top,
                    y_bottom,
                    role,
                } => {
                    let n = xs.len().min(y_top.len()).min(y_bottom.len());
                    if n >= 2 {
                        let _ = write!(
                            svg,
                            r##"<polygon fill="{}" fill-opacity="0.45" points=""##,
                            role.svg_color()
                        );
                        for i in 0..n {
                            if i > 0 {
                                svg.push(' ');
                            }
                            let _ = write!(svg, "{:.2},{:.2}", xs[i] * w, y_top[i] * h);
                        }
                        for i in (0..n).rev() {
                            let _ = write!(svg, " {:.2},{:.2}", xs[i] * w, y_bottom[i] * h);
                        }
                        svg.push_str("\"/>\n");
                    }
                }
                VizPrimitive::ScatterCloud { points, role } => {
                    let color = role.svg_color();
                    for p in points {
                        let op = p.intensity.clamp(0.05, 1.0);
                        let _ = writeln!(
                            svg,
                            r##"<circle cx="{:.2}" cy="{:.2}" r="1.2" fill="{color}" fill-opacity="{op:.2}"/>"##,
                            p.x * w,
                            p.y * h
                        );
                    }
                }
                VizPrimitive::Heatmap2D {
                    rect,
                    width: cols,
                    height: rows,
                    values,
                    ..
                } => {
                    if *cols > 0 && *rows > 0 && values.len() >= cols * rows {
                        let cell_w = (rect.width * w) / (*cols as f32);
                        let cell_h = (rect.height * h) / (*rows as f32);
                        for r in 0..*rows {
                            for c in 0..*cols {
                                let v = values[r * cols + c].clamp(0.0, 1.0);
                                if v <= 0.01 {
                                    continue;
                                }
                                let _ = writeln!(
                                    svg,
                                    r##"<rect x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}" fill="#38bdf8" fill-opacity="{v:.2}"/>"##,
                                    rect.x * w + c as f32 * cell_w,
                                    rect.y * h + r as f32 * cell_h,
                                    cell_w + 0.25,
                                    cell_h + 0.25
                                );
                            }
                        }
                    }
                }
                VizPrimitive::MeterBar {
                    rect,
                    vertical,
                    fill_norm,
                    rms_norm,
                    peak_hold_norm,
                    clipped,
                    role,
                } => {
                    let fill = fill_norm.clamp(0.0, 1.0);
                    let color = if *clipped {
                        VizRole::MeterClip.svg_color()
                    } else {
                        role.svg_color()
                    };
                    let (bx, by, bw, bh) = if *vertical {
                        let bh = rect.height * fill;
                        (rect.x, rect.y + rect.height - bh, rect.width, bh)
                    } else {
                        (rect.x, rect.y, rect.width * fill, rect.height)
                    };
                    let _ = writeln!(
                        svg,
                        r##"<rect x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}" fill="{color}"/>"##,
                        bx * w,
                        by * h,
                        bw * w,
                        bh * h
                    );
                    if let Some(rms) = rms_norm {
                        let r = rms.clamp(0.0, 1.0);
                        let (rx, ry, rw, rh) = if *vertical {
                            let rh = rect.height * r;
                            (rect.x, rect.y + rect.height - rh, rect.width, rh)
                        } else {
                            (rect.x, rect.y, rect.width * r, rect.height)
                        };
                        let _ = writeln!(
                            svg,
                            r##"<rect x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}" fill="#ffffff" fill-opacity="0.25"/>"##,
                            rx * w,
                            ry * h,
                            rw * w,
                            rh * h
                        );
                    }
                    if let Some(hold) = peak_hold_norm {
                        let p = hold.clamp(0.0, 1.0);
                        let (x1, y1, x2, y2) = if *vertical {
                            let y = rect.y + rect.height * (1.0 - p);
                            (rect.x, y, rect.x + rect.width, y)
                        } else {
                            let x = rect.x + rect.width * p;
                            (x, rect.y, x, rect.y + rect.height)
                        };
                        let _ = writeln!(
                            svg,
                            r##"<line x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}" stroke="{}" stroke-width="2"/>"##,
                            x1 * w,
                            y1 * h,
                            x2 * w,
                            y2 * h,
                            VizRole::PeakHold.svg_color()
                        );
                    }
                }
                VizPrimitive::MarkerLine {
                    horizontal,
                    pos,
                    role,
                    ..
                } => {
                    let (x1, y1, x2, y2) = if *horizontal {
                        (0.0, *pos * h, w, *pos * h)
                    } else {
                        (*pos * w, 0.0, *pos * w, h)
                    };
                    let _ = writeln!(
                        svg,
                        r##"<line x1="{x1:.2}" y1="{y1:.2}" x2="{x2:.2}" y2="{y2:.2}" stroke="{}" stroke-width="1.5" stroke-dasharray="4,3"/>"##,
                        role.svg_color()
                    );
                }
                VizPrimitive::RangeBand {
                    horizontal,
                    start,
                    end,
                    role,
                } => {
                    let (x, y, rw, rh) = if *horizontal {
                        (0.0, start.min(*end) * h, w, (end - start).abs() * h)
                    } else {
                        (start.min(*end) * w, 0.0, (end - start).abs() * w, h)
                    };
                    let _ = writeln!(
                        svg,
                        r##"<rect x="{x:.2}" y="{y:.2}" width="{rw:.2}" height="{rh:.2}" fill="{}" fill-opacity="0.16"/>"##,
                        role.svg_color()
                    );
                }
            }
        }
        svg.push_str("</svg>\n");
        svg
    }
}

impl VizRole {
    const fn svg_color(self) -> &'static str {
        match self {
            Self::GridMajor => "#4a5568",
            Self::GridMinor => "#2d3748",
            Self::AxisLabel => "#a0aec0",
            Self::PrimaryTrace => "#38bdf8",
            Self::SecondaryTrace => "#f472b6",
            Self::ReferenceTrace => "#facc15",
            Self::DeltaTrace => "#c084fc",
            Self::PeakHold => "#fb923c",
            Self::FillPrimary => "#38bdf8",
            Self::FillSecondary => "#f472b6",
            Self::MeterNominal => "#4ade80",
            Self::MeterWarning => "#facc15",
            Self::MeterClip => "#f87171",
            Self::MarkerPlayhead => "#ffffff",
            Self::MarkerLoop => "#60a5fa",
            Self::MarkerTrigger => "#facc15",
            Self::CorrelationPositive => "#4ade80",
            Self::CorrelationNegative => "#f87171",
        }
    }
}
