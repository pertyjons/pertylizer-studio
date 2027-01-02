//! Bars of the arrangement, rendered without an audio device.
use super::*;
use perty_project::{
    document::{ProjectCandidate, Track},
    timeline::Placement,
};
use perty_render::owned_patch::jobs::{ArrangementPreview, mod_grid_signals};

/// The longest capture. It bounds the time that the plots take.
const SECONDS: u64 = 120;

/// What to capture: the arrangement's output, or one signal in it.
pub(super) type Source = Option<ObservationTarget>;

/// Whether an instrument has a pattern in the arrangement, which leaves out the others.
pub(super) fn placed(data: &ProjectCandidate, instrument: InstrumentId) -> bool {
    let plays = |id| {
        data.tracks.iter().any(|track| {
            matches!(track, Track::Instrument(track)
                if track.id == id && track.instrument == Some(instrument))
        })
    };
    let mut placements = data.placements.iter();
    placements.any(|at| matches!(at, Placement::Pattern(at) if plays(at.track)))
}

/// The signals of the arrangement that can be rendered, with their names.
pub(super) fn sources(snapshot: &ProjectSnapshot) -> Vec<(ObservationTarget, String)> {
    let data = snapshot.document().data();
    let channels = data
        .instruments
        .iter()
        .filter(|i| placed(data, i.id))
        .map(|instrument| {
            let channel = instrument.channel.id;
            (
                ObservationTarget::InstrumentChannel { channel },
                format!("Channel · {}", instrument.name),
            )
        });
    let returns = data.returns.iter().map(|bus| {
        (
            ObservationTarget::ReturnBus { bus: bus.id },
            format!("Return · {}", bus.metadata.name),
        )
    });
    channels
        .chain(returns)
        .chain(mod_grid_signals(snapshot))
        .collect()
}

/// Whole bars, counted from 1 as in the transport.
#[derive(Clone)]
pub(in crate::app::analyze) struct Bars {
    source: Source,
    first: u32,
    count: u32,
    rate: DeviceSampleRate,
}

impl Bars {
    pub(super) fn parse(
        first: &str,
        count: &str,
        source: Source,
        rate: DeviceSampleRate,
    ) -> Result<Self, Error> {
        let number = |name: &str, text: &str| -> Result<u32, Error> {
            text.trim()
                .parse()
                .ok()
                .filter(|n| (1..=9999).contains(n))
                .ok_or_else(|| format!("{name} must be 1–9999").into())
        };
        Ok(Self {
            source,
            first: number("From bar", first)?,
            count: number("Bars", count)?,
            rate,
        })
    }

    pub(super) fn render(
        self,
        snapshot: &ProjectSnapshot,
        cancel: &AtomicBool,
    ) -> Result<Arc<Clip>, Error> {
        let cancelled = || cancel.load(Ordering::Acquire);
        let (preview, name) = match &self.source {
            None => (
                ArrangementPreview::prepare(snapshot, self.rate, cancelled)?,
                String::new(),
            ),
            Some(target) => {
                let name = sources(snapshot)
                    .into_iter()
                    .find_map(|(known, name)| (known == *target).then_some(name))
                    .ok_or("The source to render was removed")?;
                (
                    ArrangementPreview::prepare_at(snapshot, self.rate, target, cancelled)?,
                    format!("{name} · "),
                )
            }
        };
        let preview = preview.ok_or("Cancelled")?;
        let all = preview.stereo();
        let bars = snapshot.document().data().transport.bars();
        let begins = |bar: u32| bars.bar(u64::from(bar)).start;
        let mut starts = Vec::new();
        for bar in self.first - 1..self.first - 1 + self.count {
            let frame = preview
                .frame(begins(bar))?
                .as_usize()
                .ok_or("Bar too late")?;
            if frame >= all.len() {
                break;
            }
            starts.push(frame);
        }
        let start = *starts
            .first()
            .ok_or_else(|| format!("The arrangement ends before bar {}", self.first))?;
        let last = self.first - 1 + u32::try_from(starts.len())?;
        let end = (preview
            .frame(begins(last))?
            .as_usize()
            .ok_or("Bar too late")?)
        .min(all.len());
        if (end - start) as u64 > SECONDS * u64::from(self.rate.as_u32()) {
            return Err(format!("Select at most {SECONDS} seconds").into());
        }
        Ok(Arc::new(Clip {
            song: Some(Song {
                first: self.first,
                starts: starts.iter().map(|at| at - start).collect(),
            }),
            sample: None,
            loop_range: None,
            sample_revision: Some(snapshot.revision()),
            mono: self.source.as_ref().is_some_and(is_control),
            receipt: None,
            label: format!(
                "Arrangement · {name}bars {}–{last} · rev {}",
                self.first,
                snapshot.revision().ordinal().as_u64()
            ),
            rate: self.rate,
            samples: all[start..end].to_vec(),
            state: Phase::Render,
            source: self.source.map(|target| SourceId {
                capture: None,
                target,
                key: None,
            }),
            missed: FrameCount::ZERO,
            truncated: false,
        }))
    }
}
