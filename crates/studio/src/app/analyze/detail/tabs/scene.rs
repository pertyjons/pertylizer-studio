use super::*;
pub(super) struct Scene {
    pub(super) kind: &'static str,
    pub(super) original: VizScene,
    pub(super) waveform: Option<(Arc<WaveformMipmap>, WaveformViewSpec)>,
    pub(super) time: Option<Timeline>,
    pub(super) cursor: Option<f64>,
    pub(super) range: Option<Range<usize>>,
    pub(super) anchor: Option<usize>,
    pub(super) delta: bool,
    pub(super) data: VizScene,
    pub(super) size: std::cell::Cell<Option<Size>>,
    pub(super) readout: Signal<String>,
    pub(super) interval: (f64, f64),
}
impl Component for Scene {
    fn inspect(&self) -> pert_ui::ComponentDetails {
        traces::details(&[&self.data])
    }
    fn take_children(&mut self) -> Vec<Element> {
        Vec::new()
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        if let Some(time) = &self.time {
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
            if let Some((mipmap, spec)) = &self.waveform {
                let mipmap = if delta {
                    time.audio.delta.as_ref().unwrap_or(mipmap)
                } else {
                    mipmap.as_ref()
                };
                let len = mipmap.total_frames();
                let first = ((lo * len as f64).floor() as usize).min(len - 1);
                let last = ((hi * len as f64).ceil() as usize).clamp(first + 1, len);
                let view = WaveformViewSpec {
                    start_frame: WaveformFrame::new(first),
                    end_frame: WaveformFrame::new(last),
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
                    let from = ((lo * *width as f64).floor() as usize).min(*width - 1);
                    let to = ((hi * *width as f64).ceil() as usize).clamp(from + 1, *width);
                    *values = values
                        .chunks(*width)
                        .flat_map(|row| row[from..to].iter().copied())
                        .collect();
                    *width = to - from;
                }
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
        let y = 1. - ((pos.y() - 26.) / (size.height() - 48.)).clamp(0., 1.);
        let t = self.interval.0 + f64::from(x) * (self.interval.1 - self.interval.0);
        if let Some(time) = &self.time {
            let at = time.audio.frame(t);
            match event.kind() {
                PointerKind::Scroll(delta) if self.anchor.is_none() => {
                    let (pan, zoom) = if cx.modifiers().primary() {
                        (0., (-f64::from(delta.y()) / 200.).clamp(-24., 24.).exp2())
                    } else {
                        (
                            f64::from(if delta.x() == 0. {
                                delta.y()
                            } else {
                                delta.x()
                            }),
                            1.,
                        )
                    };
                    return time.navigate(width, pos.x() - 8., pan, zoom);
                }
                PointerKind::Pinch(amount) if self.anchor.is_none() => {
                    return time.navigate(width, pos.x() - 8., 0., amount.get().into());
                }
                PointerKind::Press(PointerButton::Primary) => {
                    cx.capture_pointer()?;
                    self.anchor = Some(at);
                    time.link.set_cursor(Some(time.audio.seconds(at)))?;
                    return Ok(InputOutcome::Handled);
                }
                PointerKind::Release(PointerButton::Primary) if self.anchor.is_some() => {
                    cx.release_pointer();
                    if let Some(first) = self.anchor.take() {
                        time.range
                            .set((first != at).then_some(first.min(at)..first.max(at) + 1))?;
                    }
                    return Ok(InputOutcome::Handled);
                }
                PointerKind::Move if !event.is_refresh() => {
                    if let Some(first) = self.anchor {
                        time.range
                            .set_changed(Some(first.min(at)..first.max(at) + 1))?;
                    }
                    time.link.set_cursor(Some(time.audio.seconds(at)))?;
                }
                _ => return Ok(InputOutcome::Ignored),
            }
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
    fn cancel_input(&mut self, cx: &mut EventContext) {
        if self.anchor.take().is_some() {
            cx.release_pointer();
        }
    }
    fn arrange(&self, _: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        self.size.set(Some(size));
        Ok(())
    }
    fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
        let (width, height) = (p.size().width(), p.size().height());
        crate::app::analyze::display::paint_scene(p, &self.data, 0., height, true)?;
        if !matches!(self.kind, "interval-wave" | "waterfall") || width < 200. || height < 80. {
            return Ok(());
        }
        self.overlay(p, width - 16., height - 48.)?;
        // The first and last fifth keep clear of the edges.
        for at in 1..5_u8 {
            let part = f32::from(at) / 5.;
            let time = self.interval.0 + f64::from(part) * (self.interval.1 - self.interval.0);
            p.text(&format!("{time:.4} s"), None, pert_ui::TextStyle::Caption)?
                .paint(
                    p,
                    Point::new(8. + part * (width - 16.) - 16., height - 21.)?,
                    p.color(pert_ui::ColorRole::OnSurface),
                )?;
        }
        Ok(())
    }
}

impl Scene {
    fn overlay(&self, p: &mut Painter, width: f32, height: f32) -> Result<(), DrawError> {
        use pert_ui::ColorRole::{Error, OnSurface, Primary, Warning};
        let Some(time) = &self.time else {
            return Ok(());
        };
        let audio = &time.audio;
        let (start, end) = self.interval;
        let x = |t: f64| 8. + width * ((t - start) / (end - start)).clamp(0., 1.) as f32;
        if let Some(range) = &self.range {
            let left = x(audio.seconds(range.start));
            let right = x(audio.seconds(range.end));
            if right > left {
                p.fill_rect(
                    Rect::new(left, 26., right - left, height)?,
                    p.color(Primary).with_alpha(0.23)?,
                );
                for at in [left, right] {
                    p.fill_line(Rect::new(at, 26., 1., height)?, p.color(Primary));
                }
            }
        }
        if self.waveform.is_some() && !self.delta {
            let faults = &audio.faults;
            let mut first = faults.partition_point(|&(i, _)| audio.seconds(i) < start);
            while let Some(&(i, kind)) = faults.get(first) {
                let t = audio.seconds(i);
                if t >= end {
                    break;
                }
                let at = x(t);
                let role = if kind == Fault::Jump { Warning } else { Error };
                p.fill_line(Rect::new(at, 26., 2., height)?, p.color(role));
                // One mark per pixel even on sustained distortion.
                first += faults[first..].partition_point(|&(i, _)| x(audio.seconds(i)) < at + 1.);
            }
        }
        if let Some(t) = self.cursor.filter(|&t| t >= start && t <= end) {
            p.fill_line(Rect::new(x(t), 26., 1., height)?, p.color(OnSurface));
            if self.waveform.is_some() {
                let at = audio.frame(t);
                let mut text = audio.reading(at, self.delta);
                if !self.delta {
                    let i = audio.faults.partition_point(|&(frame, _)| frame < at);
                    for &(_, kind) in audio.faults[i..]
                        .iter()
                        .take_while(|&&(frame, _)| frame == at)
                    {
                        text.push_str(match kind {
                            Fault::Jump => " · Jump",
                            Fault::Clip => " · Clipping",
                        });
                    }
                }
                let label = p.text(&text, Some(width), pert_ui::TextStyle::Caption)?;
                p.fill_rect(
                    Rect::new(8., 1., width, 24.)?,
                    p.color(pert_ui::ColorRole::SurfaceContainer),
                );
                label.paint(p, Point::new(8., 2.)?, p.color(OnSurface))?;
            }
        }
        Ok(())
    }
}

impl Timeline {
    fn navigate(
        &self,
        width: f32,
        anchor: f32,
        pan: f64,
        zoom: f64,
    ) -> Result<InputOutcome, RuntimeError> {
        let map = self.link.window().get()?.map(width.into())?;
        let window = map.navigate(self.link.limits(), pan, zoom, anchor.into())?;
        self.link.set_window(window)?;
        Ok(InputOutcome::Handled)
    }
}
