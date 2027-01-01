use super::*;
use pert_ui::{Tab, Tabs, component::*};
use pert_ui_extras::plot::*;
use timeline::{Fault, Player, Timeline};

pub(super) type SharedTime = std::rc::Rc<std::cell::RefCell<Option<Timeline>>>;
/// The lowest level that the RMS plot shows, in dBFS.
const LOW: f64 = -80.;
mod scene;
use scene::Scene;
impl Inspector {
    pub(in crate::app::analyze) fn tabs(
        &self,
        overview: Element,
        icons: &crate::icons::Icons,
        session: &crate::app::Session,
        notice: &Signal<Message>,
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
            let player = Player {
                controller: std::rc::Rc::downgrade(&session.audition),
                notice: notice.clone(),
            };
            let tab = Dynamic::new(self.report.read_only(), move |cx, report| {
                let error = |s: String| Label::new(s).key("detail-notice");
                match report.0.as_deref() {
                    None => error(
                        "Waiting for analysis · release the key or freeze a live signal".into(),
                    ),
                    Some(Err(e)) => error(e.clone()),
                    Some(Ok(details)) => details
                        .tab(cx, key, &shared, &player)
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
        player: &Player,
    ) -> Result<Element, Error> {
        let readout = ui.signal(String::new());
        let time = {
            let mut slot = shared.borrow_mut();
            if slot
                .as_ref()
                .is_none_or(|t| !Arc::ptr_eq(&t.audio, &self.timeline))
            {
                *slot = Some(Timeline::new(
                    ui,
                    self.timeline.clone(),
                    PlotAxis::linear(self.interval.0, self.interval.1)?,
                ));
            }
            slot.clone().ok_or("Missing time link")?
        };
        let link = time.link.clone();
        let scene = |key: &'static str, s: &VizScene| {
            Element::new(
                key.to_owned(),
                Scene {
                    kind: key,
                    waveform: (key == "interval-wave").then(|| self.waveform.clone()),
                    original: s.clone(),
                    time: matches!(key, "interval-wave" | "waterfall").then(|| time.clone()),
                    range: None,
                    cursor: None,
                    drag: None,
                    delta: false,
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
                rows.push(time.tools(ui, player)?);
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
                        Label::new(time.range.read_only().map({
                            let audio = time.audio.clone();
                            move |range| {
                                range.as_ref().map_or_else(
                                    || "Drag to select".to_owned(),
                                    |r| {
                                        format!(
                                            "Frames {}–{} · {:.3} ms",
                                            r.start,
                                            r.end - 1,
                                            1000. * audio.seconds(r.len())
                                        )
                                    },
                                )
                            }
                        })?)
                        .key("time-cursor"),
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
