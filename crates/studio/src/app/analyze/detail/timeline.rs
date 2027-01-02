//! Frame positions belong to the capture, even when inspecting a subrange.
use super::*;
use crate::components::toolbar;
use pert_ui_extras::plot::{PlotAxis, PlotLink};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Fault {
    Jump,
    Clip,
}

pub(super) struct Audio {
    pub(super) selection: Selection,
    pub(super) faults: Vec<(usize, Fault)>,
    pub(super) delta: Option<WaveformMipmap>,
    overview: Vec<WaveformBucket>,
    delta_overview: Option<Vec<WaveformBucket>>,
}

impl Selection {
    fn faults(&self, samples: &[[f32; 2]], readings: &readings::Readings) -> Vec<(usize, Fault)> {
        let mut faults = Vec::new();
        if self.clip.control() {
            return faults;
        }
        let threshold = LevelMeterConfig::default_for(self.clip.rate).clip_threshold;
        let mut clipped = false;
        for (index, pair) in samples.iter().enumerate() {
            let next = pair.iter().any(|x| x.abs() >= threshold);
            if next && !clipped {
                faults.push((self.bounds.start + index, Fault::Clip));
            }
            clipped = next;
        }
        for t in &readings.jumps {
            let index = (t * self.clip.rate.as_f64()).round() as usize;
            faults.push((self.bounds.start + index, Fault::Jump));
        }
        faults.sort_unstable_by_key(|item| item.0);
        faults
    }
}

impl Audio {
    pub(super) fn new(
        selection: &Selection,
        readings: &readings::Readings,
        wave: &WaveformMipmap,
        resolution: WaveformBucketCount,
    ) -> Result<Self, Error> {
        let samples = selection.samples()?;
        let faults = selection.faults(samples, readings);
        let delta = if let Some(a) = selection.against.as_deref()
            && selection.bounds == a.bounds
            && selection.aligned(a)
        {
            let mono: Vec<_> = samples
                .iter()
                .zip(a.samples()?)
                .map(|(&b, &a)| selection.channel.value(residual(b, a)))
                .collect();
            Some(WaveformMipmap::build(&mono, 1)?)
        } else {
            None
        };
        let overview = |wave: &WaveformMipmap| -> Result<_, Error> {
            let mut buckets = Vec::new();
            wave.query_range(
                0,
                0,
                wave.total_frames(),
                resolution.as_usize(),
                &mut buckets,
            )?;
            Ok(buckets)
        };
        Ok(Self {
            overview: overview(wave)?,
            delta_overview: delta.as_ref().map(overview).transpose()?,
            selection: selection.clone(),
            faults,
            delta,
        })
    }

    pub(super) fn overview(&self, delta: bool) -> &[WaveformBucket] {
        if delta && let Some(map) = &self.delta_overview {
            map
        } else {
            &self.overview
        }
    }

    pub(super) fn seconds(&self, frame: usize) -> f64 {
        frame as f64 / self.selection.clip.rate.as_f64()
    }

    pub(super) fn frame(&self, t: f64) -> usize {
        let bounds = &self.selection.bounds;
        ((t * self.selection.clip.rate.as_f64()).round() as usize)
            .clamp(bounds.start, bounds.end - 1)
    }

    pub(super) fn cursor_label(&self, at: usize, delta: bool) -> String {
        let s = &self.selection;
        let mut pair = s.clip.samples[at];
        if delta && let Some(a) = &s.against {
            pair = residual(pair, a.clip.samples[at]);
        }
        let value = s.channel.value(pair);
        let source = if delta { "B − A" } else { "B" };
        let mut text = format!(
            "{source} · {:.6} s · frame {at} · {:?} {value:+.6}",
            self.seconds(at),
            s.channel
        );
        if !delta {
            let i = self.faults.partition_point(|&(frame, _)| frame < at);
            for &(_, kind) in self.faults[i..]
                .iter()
                .take_while(|&&(frame, _)| frame == at)
            {
                text.push_str(match kind {
                    Fault::Jump => " · Jump",
                    Fault::Clip => " · Clipping",
                });
            }
        }
        text
    }

    pub(super) fn excerpt(
        &self,
        bounds: Range<usize>,
        source: Listen,
        repeat: bool,
    ) -> Option<Excerpt> {
        let s = &self.selection;
        if s.clip.control()
            || bounds.is_empty()
            || bounds.start < s.bounds.start
            || bounds.end > s.bounds.end
        {
            return None;
        }
        let reference = self.delta.as_ref().and(s.against.as_ref());
        let (clip, subtract) = match source {
            Listen::A => (reference?.clip.clone(), None),
            Listen::B => (s.clip.clone(), None),
            Listen::Delta => (s.clip.clone(), Some(reference?.clip.clone())),
        };
        Some(Excerpt {
            bounds,
            repeat,
            clip,
            subtract,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) enum Listen {
    A,
    B,
    Delta,
}

#[derive(Clone)]
pub(super) struct Timeline {
    pub(super) audio: Arc<Audio>,
    pub(super) link: PlotLink,
    pub(super) range: Signal<Option<Range<usize>>>,
    pub(super) delta: Signal<bool>,
    repeat: Signal<bool>,
}

impl Timeline {
    pub(super) fn new(ui: &impl pert_ui::StateOwner, audio: Arc<Audio>, limits: PlotAxis) -> Self {
        Self {
            audio,
            link: PlotLink::new(ui, limits),
            range: ui.signal(None),
            delta: ui.signal(false),
            repeat: ui.signal(false),
        }
    }

    pub(super) fn range_label(&self) -> Result<ReadSignal<String>, RuntimeError> {
        let audio = self.audio.clone();
        self.range.read_only().map(move |range| match range {
            None => "Drag to select".to_owned(),
            Some(r) => format!(
                "Frames {}–{} · {:.3} ms",
                r.start,
                r.end - 1,
                1000. * audio.seconds(r.len())
            ),
        })
    }

    fn jump(&self, forward: bool) -> Result<(), RuntimeError> {
        let audio = &self.audio;
        let faults = &audio.faults;
        let cursor = self.link.cursor().get()?.map(|t| audio.frame(t));
        let index = match cursor {
            Some(at) if forward => faults.partition_point(|&(i, _)| i <= at) % faults.len(),
            Some(at) => faults
                .partition_point(|&(i, _)| i < at)
                .checked_sub(1)
                .unwrap_or(faults.len() - 1),
            None if forward => 0,
            None => faults.len() - 1,
        };
        let at = audio.seconds(faults[index].0);
        let (lo, hi) = self.link.limits().bounds();
        let width = (hi - lo).min(0.1);
        let left = (at - width / 2.).max(lo).min((hi - width).max(lo));
        self.link
            .set_window(PlotAxis::linear(left, (left + width).min(hi))?)?;
        self.delta.set(false)?;
        self.link.set_cursor(Some(at))?;
        Ok(())
    }

    fn play(&self, player: &Player, source: Listen, label: &str) -> Result<(), RuntimeError> {
        let range = self
            .range
            .get()?
            .unwrap_or_else(|| self.audio.selection.bounds.clone());
        let Some(clip) = self.audio.excerpt(range, source, self.repeat.get()?) else {
            return player.notice.set("No matching audio interval".into());
        };
        let Some(controller) = player.controller.upgrade() else {
            return Ok(());
        };
        if !controller.audio().get()? {
            return player.notice.set("Enable audio output".into());
        }
        player.notice.set(if controller.capture(clip)? {
            Message::info(format!("{label} · selected interval"))
        } else {
            Message::error(format!(
                "Preview unavailable · {}",
                controller.status().get()?
            ))
        })
    }

    pub(super) fn tools(
        &self,
        ui: &impl pert_ui::StateOwner,
        player: &Player,
    ) -> Result<Element, RuntimeError> {
        let link = self.link.clone();
        let range = self.range.clone();
        let mut tools = toolbar::Tools::default().essential([toolbar::explained(
            "time-reset",
            Button::new("Reset", move |_| {
                link.set_window(link.limits())?;
                link.set_cursor(None)?;
                range.set(None)
            }),
            "Show the complete interval and clear the selection and cursor",
        )]);
        let fit = self.link.clone();
        let zoom = self.clone();
        tools = tools.group([
            toolbar::explained(
                "time-fit",
                Button::new("Fit", move |_| {
                    fit.set_window(fit.limits())?;
                    Ok(())
                }),
                "Show the whole interval and keep the selection (Home)",
            ),
            toolbar::explained(
                "time-zoom",
                Button::new("Zoom to selection", move |_| {
                    if let Some(range) = zoom.range.get()? {
                        zoom.link.set_window(PlotAxis::linear(
                            zoom.audio.seconds(range.start),
                            zoom.audio.seconds(range.end),
                        )?)?;
                    }
                    Ok(())
                })
                .enabled(self.range.read_only().map(Option::is_some)?),
                "Fill the view with the selected audio",
            ),
        ]);
        if !self.audio.faults.is_empty() {
            let mut items = Vec::new();
            for (key, name, forward) in [
                ("previous-fault", "‹ Fault", false),
                ("next-fault", "Fault ›", true),
            ] {
                let timeline = self.clone();
                items.push(toolbar::explained(
                    key,
                    Button::new(name, move |_| timeline.jump(forward)),
                    "Center on a jump (amber) or the start of clipping (red) in B",
                ));
            }
            tools = tools.group(items);
        }
        let compare = self.audio.delta.is_some();
        if compare {
            tools = tools.group([toolbar::explained(
                "show-residual",
                pert_ui::Toggle::new(self.delta.clone(), "Show B − A"),
                "Replace the waveform of B with its difference from A",
            )]);
        }
        if !self.audio.selection.clip.control() {
            let mut items = vec![toolbar::explained(
                "repeat-range",
                pert_ui::Toggle::new(self.repeat.clone(), "Loop"),
                "Repeat the next preview until stopped",
            )];
            for (key, label, source) in [
                ("range-a", "Play A", Listen::A),
                ("range-b", "Play B", Listen::B),
                ("range-delta", "Play B − A", Listen::Delta),
            ] {
                if !compare && !matches!(source, Listen::B) {
                    continue;
                }
                let timeline = self.clone();
                let player = player.clone();
                items.push(toolbar::explained(
                    key,
                    Button::new(label, move |_| timeline.play(&player, source, label)),
                    format!("{label} over the selection or the whole interval"),
                ));
            }
            tools = tools.group(items);
            let controller = player.controller.clone();
            tools = tools.essential([toolbar::explained(
                "stop-range",
                Button::new("Stop", move |_| {
                    if let Some(p) = controller.upgrade() {
                        p.stop()?;
                    }
                    Ok(())
                }),
                "Stop playback",
            )]);
        }
        tools.build(ui, "time-tools")
    }
}

#[derive(Clone)]
pub(super) struct Player {
    pub(super) controller: std::rc::Weak<crate::app::playback::Controller>,
    pub(super) notice: crate::console::EditorStatus,
}
