//! Loop suggestions stay in the fields until the user applies them.
use super::*;
use crate::components::status::Message;
use fields::RangeFields;
use perty_engine::sample::{LoopRegion, PlaybackRegion, SampleFrame as EngineFrame};

pub(super) fn checked(region: SampleRegion, repeat: SampleLoop) -> Result<LoopRegion, Error> {
    let frame = |f: SampleFrame| u32::try_from(f.as_u64()).map(EngineFrame::new);
    let play = PlaybackRegion::new(frame(region.start())?, frame(region.end())?)?;
    let bounds = repeat.region();
    Ok(
        LoopRegion::new(frame(bounds.start())?, frame(bounds.end())?, play)?.with_crossfade(
            EngineFrame::new(u32::try_from(repeat.crossfade().as_u64())?),
        )?,
    )
}

#[derive(Clone)]
pub(super) struct LoopFields {
    pub(super) bounds: RangeFields,
    pub(super) fade: Signal<String>,
}

impl LoopFields {
    pub(super) fn new(
        ui: &Runtime,
        rows: &mut Vec<Element>,
        current: Option<SampleLoop>,
        region: SampleRegion,
    ) -> Self {
        let bounds = current.map_or(region, SampleLoop::region);
        let start = fields::field(
            ui,
            rows,
            "start",
            "Loop start · frame",
            bounds.start().as_u64(),
        );
        let end = fields::field(
            ui,
            rows,
            "end",
            "Loop end · exclusive",
            bounds.end().as_u64(),
        );
        let fade = fields::field(
            ui,
            rows,
            "loop-fade",
            "Crossfade · frames",
            current.map_or(0, |l| l.crossfade().as_u64()),
        );
        rows.push(Label::new("Ping-pong loops ignore the crossfade.").key("fade-hint"));
        Self {
            bounds: RangeFields { start, end },
            fade,
        }
    }

    pub(super) fn read(&self, region: SampleRegion) -> Result<SampleLoop, Error> {
        self.validate(region, self.bounds.read()?)
    }

    fn validate(&self, region: SampleRegion, bounds: SampleRegion) -> Result<SampleLoop, Error> {
        let repeat = SampleLoop::new(bounds, SampleFrameLength::new(self.fade.get()?.parse()?));
        let _validated = checked(region, repeat)?;
        Ok(repeat)
    }
}

fn source(snap: &ProjectSnapshot, id: SampleId) -> Result<&CanonicalAsset, Error> {
    let sample = snap
        .document()
        .data()
        .sampling
        .samples()
        .iter()
        .find(|s| s.id() == id)
        .ok_or("Missing sample")?;
    asset(snap, sample)
}

impl Editor {
    pub(super) fn snap_button(self: &Rc<Self>, sample: SampleId, range: RangeFields) -> Element {
        self.button(
            "snap-zero",
            "Snap range to zero",
            "Move both range edges inward to nearby zero crossings",
            move |e, snap| {
                let result = Search::Snap.find(source(snap, sample)?, range.read()?)?;
                range.show(result)?;
                e.status.set(Message::info(format!(
                    "Range snapped · {}–{}",
                    result.start().as_u64(),
                    result.end().as_u64()
                )))?;
                Ok(())
            },
        )
    }

    pub(super) fn loop_tools(
        self: &Rc<Self>,
        rows: &mut Vec<Element>,
        sample: SampleId,
        range: RangeFields,
        fields: LoopFields,
        enabled: Option<Signal<bool>>,
    ) {
        let input = range.clone();
        let zone = enabled.is_some();
        let target = fields.clone();
        rows.push(self.button(
            "find-loop",
            "Find loop",
            "Compare zero crossings across all channels and fill in the loop fields",
            move |e, snap| {
                let pcm = source(snap, sample)?;
                let mut span = input.read()?;
                span.validate_source(pcm.pcm_shape().ok_or("Missing PCM")?.frames())?;
                if !zone
                    && let Some(crop) = snap
                        .document()
                        .data()
                        .sampling
                        .samples()
                        .iter()
                        .find(|s| s.id() == sample)
                        .and_then(|s| s.defaults().crop())
                {
                    span = SampleRegion::new(
                        span.start().max(crop.start()),
                        span.end().min(crop.end()),
                    )
                    .map_err(|_| "Select audio inside the sample's playback range")?;
                }
                let result = Search::Loop.find(pcm, span)?;
                let _validated = target.validate(span, result)?;
                target.bounds.show(result)?;
                if let Some(toggle) = &enabled {
                    toggle.set(true)?;
                }
                e.status.set(Message::info(format!(
                    "Loop suggested · {}–{} · apply to save",
                    result.start().as_u64(),
                    result.end().as_u64()
                )))?;
                Ok(())
            },
        ));
        rows.push(self.button(
            "try-loop",
            "Audition loop",
            "Hear only the proposed loop and crossfade at source pitch and unity gain",
            move |e, snap| {
                let selected = snap
                    .document()
                    .data()
                    .sampling
                    .samples()
                    .iter()
                    .find(|s| s.id() == sample)
                    .ok_or("Missing sample")?;
                let shape = asset(snap, selected)?.pcm_shape().ok_or("Missing PCM")?;
                let play = if zone {
                    range.read()?
                } else {
                    library::settings(selected.defaults(), shape)?.region()
                };
                play.validate_source(shape.frames())?;
                let repeat = fields.read(play)?;
                let settings = library::settings(
                    SampleDefaults::new(None, Some(repeat.region()), Some(repeat))?,
                    shape,
                )?;
                e.listen(Preview::new(sample, settings, settings.root_key()))
            },
        ));
    }
}

#[derive(Clone, Copy)]
pub(super) enum Search {
    Snap,
    Loop,
}

impl Search {
    pub(super) fn find(
        self,
        pcm: &CanonicalAsset,
        range: SampleRegion,
    ) -> Result<SampleRegion, Error> {
        let shape = pcm.pcm_shape().ok_or("Missing PCM")?;
        let channels = usize::try_from(shape.channels().as_u32())?;
        range.validate_source(shape.frames())?;
        let words = audio::words(pcm).ok_or("Missing PCM")?;
        let base = usize::try_from(range.start().as_u64())?;
        let frames = usize::try_from(range.length().as_u64())?;
        let value = |frame: usize, ch: usize| {
            f64::from(f32::from_le_bytes(words[(base + frame) * channels + ch]))
        };
        // A silent or phase-inverted channel must not mask a crossing on another.
        let crossing = |i: usize| {
            let at = base + i;
            at > 0
                && at < words.len() / channels
                && (0..channels).any(|ch| {
                    let a = f64::from(f32::from_le_bytes(words[(at - 1) * channels + ch]));
                    let b = value(i, ch);
                    (a < 0. && b >= 0.) || (a > 0. && b <= 0.)
                })
        };
        let result = |a: usize, b: usize| -> Result<SampleRegion, Error> {
            let at = |i: usize| {
                u64::try_from(i).map(|offset| SampleFrame::new(range.start().as_u64() + offset))
            };
            Ok(SampleRegion::new(at(a)?, at(b)?)?)
        };
        if matches!(self, Self::Snap) {
            let limit = usize::try_from(shape.rate().as_device_rate().as_u32() / 50)?.max(1);
            let edge = limit.min(frames / 2);
            let quiet = |i| (0..channels).all(|ch| value(i, ch) == 0.);
            let a = if quiet(0) || crossing(0) {
                0
            } else {
                (1..=edge)
                    .find(|&i| crossing(i))
                    .ok_or("No start crossing within 20 ms")?
            };
            let b = if quiet(frames - 1) || crossing(frames) {
                frames
            } else {
                (frames - edge..frames)
                    .rev()
                    .find(|&i| crossing(i))
                    .ok_or("No end crossing within 20 ms")?
            };
            return result(a, b);
        }
        // Match the preceding waveform at both cuts. Limit work for long recordings.
        const WINDOW: usize = 16;
        let span = (frames / 3).min(65536);
        let starts = (WINDOW..span).filter(|&i| crossing(i)).take(32);
        let ends: Vec<_> = (frames - span..frames)
            .rev()
            .filter(|&i| crossing(i))
            .take(32)
            .collect();
        let mut best = None;
        for a in starts {
            for &b in &ends {
                let mut score = 0.;
                for ch in 0..channels {
                    for j in 0..=WINDOW {
                        score += (value(a - j, ch) - value(b - j, ch)).powi(2);
                    }
                }
                if best.is_none_or(|(cost, _, _)| score < cost) {
                    best = Some((score, a, b));
                }
            }
        }
        let (_, a, b) = best.ok_or(
            "No loop found · select a longer sustained sound with crossings near both ends",
        )?;
        result(a, b)
    }
}
