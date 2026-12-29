use super::*;
use pert_ui::{Tab, Tabs, component::*};
use pert_ui_extras::plot::*;

pub(super) type SharedTime = std::rc::Rc<std::cell::RefCell<Option<PlotLink>>>;
/// The lowest level that the RMS plot shows, in dBFS.
const LOW: f64 = -80.;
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
    fn inspect(&self) -> pert_ui::ComponentDetails {
        traces::details(&[&self.data])
    }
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
        let (width, height) = (p.size().width(), p.size().height());
        super::super::display::paint_scene(p, &self.data, 0., height, true)?;
        if !matches!(self.kind, "interval-wave" | "waterfall") || width < 200. || height < 80. {
            return Ok(());
        }
        // The first and last fifth keep clear of the edges.
        for at in 1..5_u8 {
            let part = f32::from(at) / 5.;
            let time = self.interval.0 + f64::from(part) * (self.interval.1 - self.interval.0);
            p.text(&format!("{time:.2} s"), None, pert_ui::TextStyle::Caption)?
                .paint(
                    p,
                    Point::new(8. + part * (width - 16.) - 16., height - 21.)?,
                    p.color(pert_ui::ColorRole::OnSurface),
                )?;
        }
        Ok(())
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
/// Points along the bottom of the level plot, each with its own label.
fn marked(name: &str, bottom: f64, marks: &[(f64, String)]) -> Result<PlotSeries, Error> {
    let points = marks.iter().map(|&(t, _)| [(t, bottom)]);
    let mut series = PlotSeries::line_runs(PlotSeriesId::new(), points)?
        .style(PlotStyle::default().role(pert_ui::ColorRole::OnSurface))
        .label(name);
    for (t, text) in marks.iter().filter(|(_, text)| !text.is_empty()) {
        series = series.annotate(
            PlotAnnotation::at(*t, bottom)?
                .label(text.clone())
                .value(""),
        )?;
    }
    Ok(series)
}
impl Details {
    /// The lowest and highest value on the level plot.
    fn span(&self) -> (f64, f64) {
        if self.readings.control.is_none() {
            return (LOW, 0.);
        }
        let shown = self.envelope.iter().chain(&self.reference);
        let (low, high) = shown.fold((0_f64, 1_f64), |(low, high), &(_, value)| {
            (low.min(value), high.max(value))
        });
        // Most signals stay within 0 to 1 or −1 to 1.
        (if low < 0. { low.min(-1.) } else { 0. }, high)
    }

    pub(super) fn tab(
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
                let series = PlotSeries::line(PlotSeriesId::new(), self.envelope.iter().copied())?
                    .label(if self.readings.control.is_some() {
                        "Value"
                    } else {
                        "RMS · dBFS"
                    });
                let mut level = vec![series];
                let (bottom, top) = self.span();
                if !self.reference.is_empty() {
                    level.push(
                        PlotSeries::line(PlotSeriesId::new(), self.reference.iter().copied())?
                            .style(PlotStyle::default().role(pert_ui::ColorRole::Secondary))
                            .label(if self.readings.control.is_some() {
                                "Value of A"
                            } else {
                                "RMS of A"
                            }),
                    );
                }
                let bars = (self.bars.len() <= 16).then_some(&self.bars);
                let bars = (bars.into_iter().flatten())
                    .map(|&(bar, t)| (t, format!("Bar {bar}")))
                    .collect();
                let release = self.release.map(|t| (t, String::new()));
                for (name, marks) in [("Bars", bars), ("Note off", Vec::from_iter(release))] {
                    if !marks.is_empty() {
                        level.push(marked(name, bottom, &marks)?);
                    }
                }
                rows.push(
                    Plot::new(&link, PlotAxis::linear(bottom, top)?, level)?
                        .legend(true)
                        .key("envelope")
                        .with_label(if self.readings.control.is_some() {
                            "Value over time"
                        } else {
                            "Level over time"
                        })
                        .with_grow(1),
                );
                if let Some(difference) = &self.difference {
                    rows.push(Label::new(difference.text()).key("difference-values"));
                }
                rows.push(
                    pert_ui::Row::new([
                        Label::new(match &self.readings.control {
                            Some(control) => control.text(),
                            None => format!(
                                "{} · onsets {} · seconds · Ctrl + wheel to zoom",
                                self.pitch,
                                self.readings.onsets.len()
                            ),
                        })
                        .key("pitch-readout"),
                        Label::new(readout.read_only()).key("time-cursor"),
                    ])
                    .gap(12)
                    .key("time-readouts"),
                );
            }
            "spectrum" => {
                rows.push(scene("mean-spectrum", &self.spectrum));
                rows.push(Label::new(self.pitch.clone()).key("harmonic-pitch"));
                rows.push(Label::new(self.bands.clone()).key("band-values"));
            }
            "spectrogram" => rows.push(scene("waterfall", &self.waterfall)),
            _ => {
                let mut plots = vec![
                    scene("stereo-image", &self.stereo),
                    scene("level-bars", &self.levels),
                ];
                plots.extend(self.balance.plot(&link)?);
                rows.push(
                    pert_ui::Row::new(plots)
                        .align(pert_ui::Align::Stretch)
                        .key("stereo-plots")
                        .with_grow(1),
                );
                if let Some(control) = &self.readings.control {
                    rows.push(Label::new(control.text()).key("control-values"));
                } else {
                    rows.push(Label::new(self.readings.stereo_text()).key("stereo-values"));
                    rows.push(Label::new(self.readings.levels_text()).key("level-values"));
                    rows.push(Label::new(self.readings.faults_text()).key("fault-values"));
                    rows.push(Label::new(self.readings.loudness_text(self.mono)).key("loudness"));
                }
            }
        }
        if !matches!(key, "stereo" | "time") {
            rows.push(Label::new(readout.read_only()).key(format!("{key}-cursor")));
        }
        Ok(Column::new(rows)
            .align(pert_ui::Align::Stretch)
            .key(format!("detail-{key}")))
    }
}
