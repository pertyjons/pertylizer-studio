use super::*;
use crate::components::status::Message;
use perty_core::units::DeviceSampleRate;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, PartialEq)]
pub(in crate::app) enum Source {
    Raw(SampleId),
    Zone(SampleMapId, SampleZoneId, MidiNote),
}
pub(in crate::app) struct Capture {
    pub loop_range: Option<(
        perty_engine::time::FrameCount,
        perty_engine::time::FrameCount,
    )>,
    pub label: String,
    pub mono: bool,
    pub frames: Vec<[f32; 2]>,
    pub rate: DeviceSampleRate,
    pub truncated: bool,
}
impl Source {
    fn resolve(self, snap: &ProjectSnapshot) -> Result<Selection, Error> {
        let bank = &snap.document().data().sampling;
        Ok(match self {
            Self::Raw(id) => {
                if !bank.samples().iter().any(|s| s.id() == id) {
                    return Err("Sample removed".into());
                }
                Selection {
                    sample: Some(id),
                    ..Default::default()
                }
            }
            Self::Zone(map, zone, _) => {
                let z = bank
                    .maps()
                    .iter()
                    .find(|m| m.id() == map)
                    .and_then(|m| m.zones().iter().find(|z| z.id() == zone))
                    .ok_or("Zone removed")?;
                Selection {
                    mapping: true,
                    empty_hit: false,
                    map: Some(map),
                    zone: Some(zone),
                    sample: Some(z.sample()),
                }
            }
        })
    }

    pub(in crate::app) fn capture(
        self,
        snap: &ProjectSnapshot,
        cancel: &AtomicBool,
    ) -> Result<Capture, Error> {
        let bank = &snap.document().data().sampling;
        let selection = self.resolve(snap)?;
        let sample = bank
            .samples()
            .iter()
            .find(|s| Some(s.id()) == selection.sample)
            .ok_or("Missing sample")?;
        let pcm = asset(snap, sample)?;
        let shape = pcm.pcm_shape().ok_or("Missing PCM")?;
        let rate = shape.rate().as_device_rate();
        let channels = usize::try_from(shape.channels().as_u32())?;
        if !(1..=2).contains(&channels) {
            return Err("Select mono or stereo PCM".into());
        }
        let mut loop_range = None;
        let (label, mut frames): (String, Box<dyn Iterator<Item = [f32; 2]> + '_>) = match self {
            Self::Raw(id) => {
                let words = audio::words(pcm).ok_or("Missing PCM")?;
                (
                    format!("Raw sample {} · {}", id.as_u64(), sample.name()),
                    Box::new(words.chunks(channels).map(move |v| {
                        [
                            f32::from_le_bytes(v[0]),
                            f32::from_le_bytes(v[channels - 1]),
                        ]
                    })),
                )
            }
            Self::Zone(map, zone, pitch) => {
                let z = bank
                    .maps()
                    .iter()
                    .find(|m| m.id() == map)
                    .and_then(|m| m.zones().iter().find(|z| z.id() == zone))
                    .ok_or("Zone removed")?;
                let preview = Preview::new(z.sample(), z.settings(), pitch);
                loop_range = z.settings().loop_region().map(|l| {
                    let relative = |at: SampleFrame| {
                        let offset = at.as_u64() - z.settings().region().start().as_u64();
                        perty_engine::time::FrameCount::new(
                            (offset as f64 / preview.ratio()).ceil() as u64,
                        )
                    };
                    (relative(l.region().start()), relative(l.region().end()))
                });
                let repeat = z
                    .settings()
                    .loop_region()
                    .map(|l| {
                        format!(
                            " · loop {}–{} source frames",
                            l.region().start().as_u64(),
                            l.region().end().as_u64()
                        )
                    })
                    .unwrap_or_default();
                (
                    format!(
                        "Map {} · Zone {} · {} · MIDI {}{repeat}",
                        map.as_u64(),
                        zone.as_u64(),
                        sample.name(),
                        pitch.as_u8()
                    ),
                    Box::new(preview.unclipped(snap, rate)?),
                )
            }
        };
        let mut data = Vec::new();
        for pair in frames.by_ref().take(usize::try_from(rate.as_u32())? * 20) {
            if cancel.load(Ordering::Acquire) {
                return Err("Cancelled".into());
            }
            data.push(pair);
        }
        if data.is_empty() {
            return Err("Empty capture".into());
        }
        Ok(Capture {
            loop_range,
            label,
            mono: channels == 1,
            frames: data,
            rate,
            truncated: frames.next().is_some(),
        })
    }
}
impl Editor {
    pub(in crate::app) fn reveal(
        self: &Rc<Self>,
        cx: &mut EventContext,
        source: Source,
    ) -> Result<(), RuntimeError> {
        match source.resolve(&self.owner.borrow().core.snapshot()) {
            Ok(next) => self.navigate(cx, next),
            Err(e) => self.status.set(Message::error(e)),
        }
    }
    pub(super) fn analyze(
        self: &Rc<Self>,
        label: &str,
        help: &'static str,
        source: impl Fn() -> Result<Source, Error> + 'static,
    ) -> Element {
        let weak = Rc::downgrade(self);
        let mut open = self.nav.open(super::super::workspace::Editor::Preview(
            super::super::preview::Workspace::Analyze,
        ));
        let icon = self.nav.icons.audio_analyze.clone();
        toolbar::action(
            "inspect-sample-source",
            icon,
            label,
            help,
            true,
            move |cx| {
                let Some(editor) = weak.upgrade() else {
                    return Ok(());
                };
                let source = match source() {
                    Ok(s) => s,
                    Err(e) => return editor.status.set(Message::error(e)),
                };
                let snapshot = editor.owner.borrow().core.snapshot();
                if editor.playback.analyze.sample(snapshot, source)? {
                    open(cx)
                } else {
                    editor.status.set("Capture queue busy".into())
                }
            },
        )
    }
}
