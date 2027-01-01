mod navigation;
mod paint;
use super::*;
use crate::components::interval::MAP_HEIGHT;

struct Scene {
    kind: &'static str,
    original: VizScene,
    waveform: Option<(Arc<WaveformMipmap>, WaveformViewSpec)>,
    time: Option<Timeline>,
    cursor: Option<f64>,
    range: Option<Range<usize>>,
    drag: Option<navigation::Drag>,
    delta: bool,
    data: VizScene,
    size: std::cell::Cell<Option<Size>>,
    readout: Signal<String>,
    interval: (f64, f64),
}

impl Details {
    pub(super) fn scene(
        &self,
        kind: &'static str,
        data: &VizScene,
        time: &Timeline,
        readout: &Signal<String>,
    ) -> Element {
        Element::new(
            kind.to_owned(),
            Scene {
                kind,
                waveform: (kind == "interval-wave").then(|| self.waveform.clone()),
                original: data.clone(),
                time: matches!(kind, "interval-wave" | "waterfall").then(|| time.clone()),
                range: None,
                cursor: None,
                drag: None,
                delta: false,
                data: data.clone(),
                size: Default::default(),
                readout: readout.clone(),
                interval: self.interval,
            },
        )
        .with_grow(1)
    }
}

impl Scene {
    fn map_height(&self, height: f32) -> f32 {
        if self.time.is_some() && height >= 80. + MAP_HEIGHT {
            MAP_HEIGHT
        } else {
            0.
        }
    }
}

impl Component for Scene {
    fn inspect(&self) -> pert_ui::ComponentDetails {
        traces::details(&[&self.data])
    }
    fn take_children(&mut self) -> Vec<Element> {
        Vec::new()
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let Some(time) = &self.time else {
            return Ok(());
        };
        let link = &time.link;
        self.cursor = cx.read(&link.cursor())?;
        self.range = cx.read(&time.range.read_only())?;
        let delta = cx.read(&time.delta.read_only())? && self.waveform.is_some();
        let (a, b) = link.limits().bounds();
        let (start, end) = cx.read(&link.window())?.bounds();
        if self.interval == (start, end) && self.delta == delta {
            return Ok(());
        }
        self.delta = delta;
        self.interval = (start, end);
        self.data = self.original.clone();
        let lo = (start - a) / (b - a);
        let hi = (end - a) / (b - a);
        if hi <= lo || (!delta && lo == 0. && hi == 1.) {
            return Ok(());
        }
        // Both the waveform and the heatmap cover the same fractions of the capture.
        let visible = |len: usize| {
            let first = ((lo * len as f64).floor() as usize).min(len - 1);
            let last = ((hi * len as f64).ceil() as usize).clamp(first + 1, len);
            first..last
        };
        if let Some((mipmap, spec)) = &self.waveform {
            let mipmap = if delta {
                time.audio.delta.as_ref().unwrap_or(mipmap)
            } else {
                mipmap.as_ref()
            };
            let frames = visible(mipmap.total_frames());
            let view = WaveformViewSpec {
                start_frame: WaveformFrame::new(frames.start),
                end_frame: WaveformFrame::new(frames.end),
                ..*spec
            };
            build_waveform_overview_scene(mipmap, &view, &mut self.data);
        }
        let name = if delta {
            "B − A"
        } else if self.waveform.is_some() {
            "B"
        } else {
            "Spectrogram"
        };
        self.data.title = format!("{name} · {start:.6}–{end:.6} s");
        for primitive in &mut self.data.primitives {
            if let VizPrimitive::Heatmap2D { width, values, .. } = primitive
                && *width > 0
            {
                let columns = visible(*width);
                *values = values
                    .chunks(*width)
                    .flat_map(|row| row[columns.clone()].iter().copied())
                    .collect();
                *width = columns.len();
            }
        }
        Ok(())
    }
    fn measure(&self, _: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        // The waveform shares its tab with a plot that asks for more.
        let height = if self.kind == "interval-wave" {
            215.
        } else {
            140.
        };
        // These share a row with the balance over time.
        let width = if matches!(self.kind, "stereo-image" | "level-bars") {
            220.
        } else {
            440.
        };
        Ok(Size::new(width, height)?)
    }
    fn hit_test_foreground(&self, _: Point) -> bool {
        true
    }
    fn pointer_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        let (Some(size), Some(pos)) = (self.size.get(), cx.to_local(event.position())) else {
            return Ok(InputOutcome::Ignored);
        };
        if size.width() <= 16. || size.height() <= 48. {
            return Ok(InputOutcome::Ignored);
        }
        let width = size.width() - 16.;
        let x = ((pos.x() - 8.) / width).clamp(0., 1.);
        let top = self.map_height(size.height());
        let y = 1. - ((pos.y() - top - 26.) / (size.height() - top - 48.)).clamp(0., 1.);
        let t = self.interval.0 + f64::from(x) * (self.interval.1 - self.interval.0);
        if self.time_input(cx, event, pos, size, t)? {
            return Ok(InputOutcome::Handled);
        }
        if event.kind() != PointerKind::Move {
            return Ok(InputOutcome::Ignored);
        }
        let text = if self.kind == "waterfall" {
            if !self
                .data
                .primitives
                .iter()
                .any(|p| matches!(p, VizPrimitive::Heatmap2D { .. }))
            {
                return Ok(InputOutcome::Ignored);
            }
            format!(
                "≈ {t:.3} s · {:.1} Hz",
                SpectrogramViewSpec::default().freq_scale.norm_to_hz(y)
            )
        } else if self.kind == "mean-spectrum" {
            let spec = SpectrumViewSpec::default();
            format!(
                "Cursor · {:.1} Hz · {:.1} dB",
                spec.freq_scale.norm_to_hz(x),
                spec.db_scale.norm_to_db(y)
            )
        } else {
            return Ok(InputOutcome::Ignored);
        };
        self.readout.set(text)?;
        Ok(InputOutcome::Ignored)
    }
    fn focusable(&self) -> bool {
        self.time.is_some()
    }
    fn cursor(&self, at: Point) -> Option<CursorIcon> {
        self.time_cursor(at)
    }
    fn keyboard_event(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        keyboard: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        self.time_key(cx, event, keyboard)
    }
    fn cancel_input(&mut self, cx: &mut EventContext) {
        if let Err(error) = self.restore(cx) {
            eprintln!("Cannot restore analysis view: {error}");
        }
    }
    fn arrange(&self, _: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        self.size.set(Some(size));
        Ok(())
    }
    fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
        let (width, height) = (p.size().width(), p.size().height());
        let top = self.map_height(height);
        crate::app::analyze::display::paint_scene(p, &self.data, top, height - top, true)?;
        if let Some(time) = &self.time
            && width >= 100.
            && height >= 80.
        {
            self.overlay(p, time, width - 16., height - top - 48., top)?;
        }
        Ok(())
    }
}
