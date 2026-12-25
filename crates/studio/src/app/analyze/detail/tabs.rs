use super::*;
use pert_ui::{Tab, Tabs, component::*};
use pert_ui_extras::plot::*;

type SharedTime = std::rc::Rc<std::cell::RefCell<Option<PlotLink>>>;
struct Scene {
    kind: &'static str,
    original: VizScene,
    waveform: Option<(Arc<WaveformMipmap>, WaveformViewSpec)>,
    link: Option<PlotLink>,
    data: VizScene,
    size: std::cell::Cell<Option<Size>>,
    readout: Signal<String>,
    interval: (f64, f64),
}
impl Component for Scene {
    fn take_children(&mut self) -> Vec<Element> {
        Vec::new()
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        if let Some(link) = &self.link {
            let (a, b) = link.limits().bounds();
            let (start, end) = cx.read(&link.window())?.bounds();
            self.interval = (start, end);
            self.data = self.original.clone();
            let lo = ((start - a) / (b - a)) as f32;
            let hi = ((end - a) / (b - a)) as f32;
            if hi <= lo || (lo == 0. && hi == 1.) {
                return Ok(());
            }
            if let Some((mipmap, spec)) = &self.waveform {
                let len = mipmap.total_frames();
                let first = ((lo * len as f32).floor() as usize).min(len - 1);
                let last = ((hi * len as f32).ceil() as usize).clamp(first + 1, len);
                let view = WaveformViewSpec {
                    start_frame: WaveformFrame::new(first),
                    end_frame: WaveformFrame::new(last),
                    ..*spec
                };
                build_waveform_overview_scene(mipmap, &view, &mut self.data);
            }
            self.data.title = format!("{start:.4}–{end:.4} s · zoom");
            for primitive in &mut self.data.primitives {
                if let VizPrimitive::Heatmap2D { width, values, .. } = primitive
                    && *width > 0
                {
                    let from = ((lo * *width as f32).floor() as usize).min(*width - 1);
                    let to = ((hi * *width as f32).ceil() as usize).clamp(from + 1, *width);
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
        Ok(Size::new(440., 140.)?)
    }
    fn hit_test_foreground(&self, _: Point) -> bool {
        true
    }
    fn pointer_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        let (Some(size), Some(pos), PointerKind::Move) =
            (self.size.get(), cx.to_local(event.position()), event.kind())
        else {
            return Ok(InputOutcome::Ignored);
        };
        if size.width() <= 16. || size.height() <= 48. {
            return Ok(InputOutcome::Ignored);
        }
        let x = ((pos.x() - 8.) / (size.width() - 16.)).clamp(0., 1.);
        let y = 1. - ((pos.y() - 26.) / (size.height() - 48.)).clamp(0., 1.);
        let t = self.interval.0 + f64::from(x) * (self.interval.1 - self.interval.0);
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
        } else if self.kind == "interval-wave" {
            format!("{t:.3} s")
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
    fn arrange(&self, _: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        self.size.set(Some(size));
        Ok(())
    }
    fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
        super::super::display::paint_scene(p, &self.data, 0., p.size().height(), true)
    }
}

impl Inspector {
    pub(in crate::app::analyze) fn tabs(
        &self,
        overview: Element,
        icons: &crate::icons::Icons,
    ) -> Element {
        let mut tabs = vec![
            Tab::new("overview", "Overview", overview)
                .leading_icon(icons.analysis_overview.clone())
                .fixed(),
        ];
        let shared = SharedTime::default();
        for (key, title, icon) in [
            ("time", "Time", icons.waveform_time.clone()),
            ("spectrum", "Spectrum", icons.module("spectrum_analyzer")),
            ("spectrogram", "Spectrogram", icons.spectrogram.clone()),
            ("stereo", "Stereo & Levels", icons.goniometer.clone()),
        ] {
            let shared = shared.clone();
            let tab = Dynamic::new(self.report.read_only(), move |cx, report| {
                let error = |s: String| Label::new(s).key("detail-notice");
                match report.0.as_deref() {
                    None => error(
                        "Waiting for analysis · release the key or freeze a live signal".into(),
                    ),
                    Some(Err(e)) => error(e.clone()),
                    Some(Ok(details)) => details
                        .tab(cx, key, &shared)
                        .unwrap_or_else(|e| error(e.to_string())),
                }
            })
            .key(format!("analyze-{key}"));
            tabs.push(Tab::new(key, title, tab).leading_icon(icon).fixed());
        }
        Tabs::new(tabs).selected("overview").key("analysis-tabs")
    }
}
impl Details {
    fn tab(
        &self,
        ui: &impl pert_ui::StateOwner,
        key: &str,
        shared: &SharedTime,
    ) -> Result<Element, Error> {
        let readout = ui.signal(String::new());
        let link = {
            let mut slot = shared.borrow_mut();
            if slot
                .as_ref()
                .is_none_or(|link| link.limits().bounds() != self.interval)
            {
                *slot = Some(PlotLink::new(
                    ui,
                    PlotAxis::linear(self.interval.0, self.interval.1)?,
                ));
            }
            slot.clone().ok_or("Missing time link")?
        };
        let scene = |key: &'static str, s: &VizScene| {
            Element::new(
                key.to_owned(),
                Scene {
                    kind: key,
                    waveform: (key == "interval-wave").then(|| self.waveform.clone()),
                    original: s.clone(),
                    link: matches!(key, "interval-wave" | "waterfall").then(|| link.clone()),
                    data: s.clone(),
                    size: Default::default(),
                    readout: readout.clone(),
                    interval: self.interval,
                },
            )
            .with_grow(1)
        };
        let mut rows = Vec::new();
        match key {
            "time" => {
                rows.push(scene("interval-wave", &self.wave));
                for (id, name, values) in [
                    ("envelope", "RMS", &self.envelope),
                    ("attacks", "RMS rise", &self.attacks),
                ] {
                    let high = values.iter().map(|(_, y)| *y).fold(0.01_f64, f64::max);
                    let mut series =
                        PlotSeries::line(PlotSeriesId::new(), values.iter().copied())?.label(name);
                    if let Some(t) = self.release {
                        series = series.annotate(PlotAnnotation::at(t, 0.)?.label("Note off"))?;
                    }
                    rows.push(
                        Plot::new(&link, PlotAxis::linear(0., high * 1.1)?, [series])?
                            .legend(true)
                            .key(id)
                            .with_grow(1),
                    );
                }
                rows.push(
                    Label::new(format!("{} · seconds · Ctrl + wheel to zoom", self.pitch))
                        .key("pitch-readout"),
                );
            }
            "spectrum" => {
                rows.push(scene("mean-spectrum", &self.spectrum));
                rows.push(Label::new(self.pitch.clone()).key("harmonic-pitch"));
                rows.push(Label::new(self.bands.clone()).key("band-values"));
            }
            "spectrogram" => rows.push(scene("waterfall", &self.waterfall)),
            _ => {
                rows.push(scene("stereo-image", &self.stereo));
                rows.push(scene("level-bars", &self.levels));
                rows.push(Label::new(self.meters.clone()).key("loudness"));
            }
        }
        if key != "stereo" {
            rows.push(Label::new(readout.read_only()).key(format!("{key}-cursor")));
        }
        Ok(Column::new(rows).key(format!("detail-{key}")))
    }
}
