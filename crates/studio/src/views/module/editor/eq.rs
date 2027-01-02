//! Interactive 6-band parametric EQ frequency-response preview and band-handle editor.
//!
//! Computes the exact transfer curve from `perty_core::eq::response_db` so the displayed
//! response matches the audio engine.
use super::{Commit, Fields, Slot, graph};
use pert_ui::component::*;
use pert_ui::{ChoiceId, GeometryError};
use perty_core::effects::EqShape;
use perty_core::eq::{EQ_BANDS, EqBandSpec, response_db};
use perty_project::authoring::revision::ExpectedRevision;
use std::cell::Cell;

pub(super) const HELP: &str = "Drag a band handle horizontally for frequency and vertically for \
gain (or Q on cuts and notches). Hold Shift for fine adjustment.";

const MIN_HZ: f64 = 20.0;
const MAX_HZ: f64 = 20_000.0;
const MAX_DB: f64 = 24.0;
const MIN_Q: f64 = 0.1;
const MAX_Q: f64 = 18.0;
const CURVE_SAMPLE_RATE: f64 = 48_000.0;
const CURVE_SAMPLES: usize = 96;
const HEIGHT: f32 = 128.0;
const MOVE_THRESHOLD_PX: f32 = 0.5;
const GRID_FREQS: [f64; 8] = [
    50.0, 100.0, 200.0, 500.0, 1_000.0, 2_000.0, 5_000.0, 10_000.0,
];

struct BandSlots {
    enabled: Slot<bool>,
    shape: Slot<ChoiceId>,
    frequency: Slot<f32>,
    gain: Slot<f32>,
    q: Slot<f32>,
}

#[derive(Clone, Copy, Debug)]
struct Snapshot {
    bands: [EqBandSpec; EQ_BANDS],
    output_trim: f64,
}

/// Pure `f64` drag state preserving untouched axes and out-of-plot authored bounds.
struct Drag {
    band: usize,
    start: Point,
    last: Point,
    log_freq: f64,
    vertical: f64,
    freq_bounds: (f64, f64),
    vertical_bounds: (f64, f64),
    moved_x: bool,
    moved_y: bool,
    origin: Snapshot,
    current: Snapshot,
    revision: ExpectedRevision,
}

pub(super) struct EqCurve {
    bands: Vec<BandSlots>,
    output_trim: Slot<f32>,
    commit: Commit,
    columns: usize,
    snapshot: Option<Snapshot>,
    size: Cell<Size>,
    hovered: Option<usize>,
    drag: Option<Drag>,
    tip: pert_ui::DragTooltip,
}

fn parse_shape(id: &ChoiceId) -> EqShape {
    serde_json::from_str(id.as_str()).unwrap_or(EqShape::Bell)
}

const fn shape_uses_gain(shape: EqShape) -> bool {
    matches!(
        shape,
        EqShape::LowShelf | EqShape::Bell | EqShape::HighShelf
    )
}

fn log_bounds() -> (f64, f64) {
    (MIN_HZ.ln(), MAX_HZ.ln())
}

fn freq_to_x(freq: f64, plot: Rect) -> f32 {
    let (log_min, log_max) = log_bounds();
    let t = ((freq.clamp(MIN_HZ, MAX_HZ).ln() - log_min) / (log_max - log_min)).clamp(0.0, 1.0);
    plot.x() + plot.width() * t as f32
}

fn db_to_y(db: f64, plot: Rect) -> f32 {
    let t = (0.5 - db / (2.0 * MAX_DB)).clamp(0.0, 1.0);
    plot.y() + plot.height() * t as f32
}

fn format_freq(hz: f64) -> String {
    if hz >= 1000.0 {
        format!("{:.2} kHz", hz / 1000.0)
    } else {
        format!("{hz:.0} Hz")
    }
}

/// Sample frequencies: uniform log grid plus every enabled band's center (and narrow flanks
/// for high-Q bands) so narrow notches and peaks are never missed between grid points.
fn sample_frequencies(bands: &[EqBandSpec; EQ_BANDS]) -> Vec<f64> {
    let (log_min, log_max) = log_bounds();
    let mut freqs = Vec::with_capacity(CURVE_SAMPLES + 1 + EQ_BANDS * 5);
    for step in 0..=CURVE_SAMPLES {
        let t = step as f64 / CURVE_SAMPLES as f64;
        freqs.push((log_min + t * (log_max - log_min)).exp());
    }
    for band in bands {
        if !band.enabled {
            continue;
        }
        let fc = band.frequency_hz;
        if (MIN_HZ..=MAX_HZ).contains(&fc) {
            freqs.push(fc);
            if band.q > 1.5 {
                let half_bw = 0.5 / band.q;
                for factor in [
                    1.0 - half_bw,
                    1.0 - 0.35 * half_bw,
                    1.0 + 0.35 * half_bw,
                    1.0 + half_bw,
                ] {
                    let f = fc * factor;
                    if (MIN_HZ..=MAX_HZ).contains(&f) {
                        freqs.push(f);
                    }
                }
            }
        }
    }
    freqs.sort_by(f64::total_cmp);
    freqs.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    freqs
}

impl EqCurve {
    pub fn new(
        fields: &Fields<'_>,
        commit: Commit,
        columns: usize,
        ui: &pert_ui::Runtime,
    ) -> Option<Self> {
        let bands: Vec<BandSlots> = (0..EQ_BANDS)
            .map(|i| {
                Some(BandSlots {
                    enabled: fields.switch(&format!("bands/{i}/enabled"))?,
                    shape: fields.choice(&format!("bands/{i}/shape"))?,
                    frequency: fields.number(&format!("bands/{i}/frequency"))?,
                    gain: fields.number(&format!("bands/{i}/gain"))?,
                    q: fields.number(&format!("bands/{i}/q"))?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            bands,
            output_trim: fields.number("output_trim")?,
            commit,
            columns,
            snapshot: None,
            size: Cell::new(Size::ZERO),
            hovered: None,
            drag: None,
            tip: pert_ui::DragTooltip::new(ui),
        })
    }

    fn shown(&self) -> Option<Snapshot> {
        self.drag
            .as_ref()
            .map(|drag| drag.current)
            .or(self.snapshot)
    }

    fn handles(&self, snap: Snapshot, plot: Rect) -> Result<[Point; EQ_BANDS], GeometryError> {
        let mut points = [Point::ZERO; EQ_BANDS];
        for (dst, band) in points.iter_mut().zip(snap.bands) {
            let x = freq_to_x(band.frequency_hz, plot);
            let db = if band.enabled && shape_uses_gain(band.shape) {
                band.gain_db
            } else {
                0.0
            };
            *dst = Point::new(x, db_to_y(db, plot))?;
        }
        Ok(points)
    }

    fn readout(band_idx: usize, snap: Snapshot) -> String {
        let band = snap.bands[band_idx];
        let state = if band.enabled { "" } else { " (off)" };
        let freq = format_freq(band.frequency_hz);
        if shape_uses_gain(band.shape) {
            format!(
                "B{} {}{state} · {freq} · {:+.1} dB · Q {:.2}",
                band_idx + 1,
                band.shape.name(),
                band.gain_db,
                band.q
            )
        } else {
            format!(
                "B{} {}{state} · {freq} · Q {:.2}",
                band_idx + 1,
                band.shape.name(),
                band.q
            )
        }
    }

    fn finish(&mut self) -> Result<(), RuntimeError> {
        let Some(drag) = self.drag.take() else {
            return Ok(());
        };
        if !drag.moved_x && !drag.moved_y {
            return Ok(());
        }
        let i = drag.band;
        let before = drag.origin.bands[i];
        let after = drag.current.bands[i];
        let mut changes = Vec::new();
        if after.enabled != before.enabled {
            changes.push(self.bands[i].enabled.write(&after.enabled)?);
        }
        if drag.moved_x
            && (after.frequency_hz as f32).to_bits() != (before.frequency_hz as f32).to_bits()
        {
            changes.push(
                self.bands[i]
                    .frequency
                    .write(&(after.frequency_hz as f32))?,
            );
        }
        if drag.moved_y {
            if (after.gain_db as f32).to_bits() != (before.gain_db as f32).to_bits() {
                changes.push(self.bands[i].gain.write(&(after.gain_db as f32))?);
            }
            if (after.q as f32).to_bits() != (before.q as f32).to_bits() {
                changes.push(self.bands[i].q.write(&(after.q as f32))?);
            }
        }
        self.commit.send(changes, drag.revision)
    }
}

impl Component for EqCurve {
    fn take_children(&mut self) -> Vec<Element> {
        vec![self.tip.panel()]
    }

    fn child_surface(&self, key: &str) -> Option<SurfaceKind> {
        (key == "drag-tip").then_some(SurfaceKind::Tooltip)
    }

    fn child_visible(&self, _: &str) -> bool {
        self.tip.is_visible()
    }

    fn dismiss_surface(
        &mut self,
        cx: &mut EventContext,
        why: SurfaceDismissal,
    ) -> Result<(), RuntimeError> {
        if why == SurfaceDismissal::Escape {
            self.cancel_input(cx);
        } else {
            self.tip.dismiss(cx);
        }
        Ok(())
    }

    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let mut bands = [EqBandSpec {
            enabled: false,
            shape: EqShape::Bell,
            frequency_hz: 1000.0,
            gain_db: 0.0,
            q: std::f64::consts::FRAC_1_SQRT_2,
        }; EQ_BANDS];
        for (dst, slot) in bands.iter_mut().zip(&self.bands) {
            *dst = EqBandSpec {
                enabled: slot.enabled.read(cx)?,
                shape: parse_shape(&slot.shape.read(cx)?),
                frequency_hz: f64::from(slot.frequency.read(cx)?),
                gain_db: f64::from(slot.gain.read(cx)?),
                q: f64::from(slot.q.read(cx)?),
            };
        }
        let output_trim = f64::from(self.output_trim.read(cx)?);
        self.snapshot = Some(Snapshot { bands, output_trim });
        Ok(())
    }

    fn measure(&self, cx: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        let width = super::width(cx, self.columns);
        Ok(Size::new(width, HEIGHT)?)
    }

    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        self.size.set(size);
        self.tip.arrange(cx, 0, size)
    }

    fn paint(&self, painter: &mut Painter) -> Result<(), DrawError> {
        let size = painter.size();
        let surface = painter.color(ColorRole::SurfaceContainer);
        let outline = painter.color(ColorRole::Outline);
        painter.draw_shape(
            Rect::from_size(size),
            Shape::rounded(Length::new(painter.metric(MetricRole::CornerRadius))?),
            ShapeStyle::fill(surface).with_border(
                Length::new(painter.metric(MetricRole::BorderWidth))?,
                outline,
            ),
        )?;
        let plot = graph::area(size)?;
        let grid = outline.with_alpha(0.3)?;
        for &hz in &GRID_FREQS {
            let x = freq_to_x(hz, plot);
            painter.fill_line(Rect::new(x, plot.y(), 1.0, plot.height())?, grid);
        }
        for db in [-12.0, 0.0, 12.0] {
            let y = db_to_y(db, plot);
            let alpha = if db == 0.0 { 0.55 } else { 0.3 };
            painter.fill_line(
                Rect::new(plot.x(), y, plot.width(), 1.0)?,
                outline.with_alpha(alpha)?,
            );
        }
        let Some(snap) = self.shown() else {
            return Ok(());
        };
        let freqs = sample_frequencies(&snap.bands);
        let mut points = Vec::with_capacity(freqs.len());
        for hz in freqs {
            let db = response_db(&snap.bands, snap.output_trim, hz, CURVE_SAMPLE_RATE);
            points.push(Point::new(freq_to_x(hz, plot), db_to_y(db, plot))?);
        }
        let accent = painter.color(ColorRole::Primary);
        let muted = painter.color(ColorRole::Muted);
        let zero_y = db_to_y(0.0, plot);
        graph::curve(painter, &points, zero_y, accent)?;

        let dragged = self.drag.as_ref().map(|d| d.band);
        let active = dragged.or(self.hovered);
        for (idx, center) in self.handles(snap, plot)?.into_iter().enumerate() {
            let color = if snap.bands[idx].enabled {
                accent
            } else {
                muted
            };
            graph::handle(
                painter,
                center,
                color,
                active == Some(idx),
                dragged == Some(idx),
            )?;
        }
        if self.drag.is_none()
            && let Some(idx) = active
        {
            let text = Self::readout(idx, snap);
            graph::caption(painter, &text, Point::new(4.0, 2.0)?, ColorRole::OnSurface)?;
        } else {
            let trim_caption = if snap.output_trim.abs() > 0.05 {
                format!("20 Hz–20 kHz · Out {:+.1} dB", snap.output_trim)
            } else {
                "20 Hz–20 kHz · ±24 dB".to_owned()
            };
            graph::caption(
                painter,
                &trim_caption,
                Point::new(size.width(), 2.0)?,
                ColorRole::Muted,
            )?;
        }
        Ok(())
    }

    fn pointer_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        if event.kind() == PointerKind::Leave {
            if self.hovered.take().is_some() {
                cx.invalidate(Invalidation::Paint);
            }
            return Ok(InputOutcome::Ignored);
        }
        let Some(at) = cx.to_local(event.position()) else {
            return Ok(InputOutcome::Ignored);
        };
        let plot = graph::area(self.size.get())?;
        match event.kind() {
            PointerKind::Press(PointerButton::Primary) => {
                let Some(snap) = self.snapshot else {
                    return Ok(InputOutcome::Ignored);
                };
                let handles = self.handles(snap, plot)?;
                let Some(band) = graph::nearest(&handles, at) else {
                    return Ok(InputOutcome::Ignored);
                };
                cx.capture_pointer()?;
                let spec = snap.bands[band];
                let freq = spec.frequency_hz.max(1.0);
                let freq_bounds = (MIN_HZ.min(freq), MAX_HZ.max(freq));
                let (vertical, vertical_bounds) = if shape_uses_gain(spec.shape) {
                    (
                        spec.gain_db,
                        ((-MAX_DB).min(spec.gain_db), MAX_DB.max(spec.gain_db)),
                    )
                } else {
                    let q = spec.q.max(0.05);
                    (q.ln(), (MIN_Q.min(q).ln(), MAX_Q.max(q).ln()))
                };
                self.drag = Some(Drag {
                    band,
                    start: at,
                    last: at,
                    log_freq: freq.ln(),
                    vertical,
                    freq_bounds: (freq_bounds.0.ln(), freq_bounds.1.ln()),
                    vertical_bounds,
                    moved_x: false,
                    moved_y: false,
                    origin: snap,
                    current: snap,
                    revision: self.commit.revision(),
                });
            }
            PointerKind::Move | PointerKind::Release(PointerButton::Primary)
                if let Some(mut drag) = self.drag.take() =>
            {
                let dx = at.x() - drag.last.x();
                let dy = at.y() - drag.last.y();
                drag.last = at;
                if (at.x() - drag.start.x()).abs() >= MOVE_THRESHOLD_PX {
                    drag.moved_x = true;
                }
                if (at.y() - drag.start.y()).abs() >= MOVE_THRESHOLD_PX {
                    drag.moved_y = true;
                }
                let fine = if cx.modifiers().shift { 0.1 } else { 1.0 };
                let spec = &mut drag.current.bands[drag.band];
                if drag.moved_x || drag.moved_y {
                    spec.enabled = true;
                }
                if drag.moved_x && dx != 0.0 {
                    let (log_min, log_max) = log_bounds();
                    let log_per_px = (log_max - log_min) / f64::from(plot.width().max(1.0));
                    drag.log_freq = (drag.log_freq + f64::from(dx) * log_per_px * fine)
                        .clamp(drag.freq_bounds.0, drag.freq_bounds.1);
                    spec.frequency_hz = drag.log_freq.exp();
                }
                if drag.moved_y && dy != 0.0 {
                    if shape_uses_gain(spec.shape) {
                        let db_per_px = -(2.0 * MAX_DB) / f64::from(plot.height().max(1.0));
                        drag.vertical = (drag.vertical + f64::from(dy) * db_per_px * fine)
                            .clamp(drag.vertical_bounds.0, drag.vertical_bounds.1);
                        spec.gain_db = drag.vertical;
                    } else {
                        let q_per_px =
                            -(MAX_Q.ln() - MIN_Q.ln()) / f64::from(plot.height().max(1.0));
                        drag.vertical = (drag.vertical + f64::from(dy) * q_per_px * fine)
                            .clamp(drag.vertical_bounds.0, drag.vertical_bounds.1);
                        spec.q = drag.vertical.exp();
                    }
                }
                self.drag = Some(drag);
                if event.kind() == PointerKind::Release(PointerButton::Primary) {
                    self.tip.finish(cx);
                    self.finish()?;
                }
            }
            PointerKind::Move if let Some(snap) = self.snapshot => {
                let handles = self.handles(snap, plot)?;
                let hovered = graph::nearest(&handles, at);
                if hovered == self.hovered {
                    return Ok(InputOutcome::Ignored);
                }
                self.hovered = hovered;
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        if let Some(drag) = &self.drag {
            self.tip
                .show(cx, Point::ZERO, Self::readout(drag.band, drag.current))?;
        }
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }

    fn cancel_input(&mut self, cx: &mut EventContext) {
        self.tip.finish(cx);
        self.drag = None;
        self.hovered = None;
        self.tip.reset();
        cx.release_pointer();
        cx.invalidate(Invalidation::Paint);
    }

    fn inspect(&self) -> ComponentDetails {
        let snap = self.shown();
        let value = snap.map(|snap| {
            let active = snap.bands.iter().filter(|b| b.enabled).count();
            format!("{active} active bands, output {:+.1} dB", snap.output_trim)
        });
        let handles = snap
            .and_then(|snap| {
                graph::area(self.size.get())
                    .ok()
                    .and_then(|plot| self.handles(snap, plot).ok())
            })
            .map(|pts| super::points(&pts))
            .unwrap_or_default();
        super::details("Parametric EQ curve", HELP, value, &[("handles", handles)])
    }
}
