//! Bars of the arrangement, rendered without an audio device.
use super::*;
use crate::app::phrase::BAR;
use perty_project::automation::SongTick;
use perty_render::owned_patch::jobs::ArrangementPreview;

/// The longest capture. It bounds the time that the plots take.
const SECONDS: u64 = 120;

/// Whole bars, counted from 1 as in the transport.
#[derive(Clone, Copy)]
pub(in crate::app::analyze) struct Bars {
    first: u32,
    count: u32,
    rate: DeviceSampleRate,
}

impl Bars {
    pub(super) fn parse(first: &str, count: &str, rate: DeviceSampleRate) -> Result<Self, Error> {
        let number = |name: &str, text: &str| -> Result<u32, Error> {
            text.trim()
                .parse()
                .ok()
                .filter(|n| (1..=9999).contains(n))
                .ok_or_else(|| format!("{name} must be 1–9999").into())
        };
        Ok(Self {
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
        let preview =
            ArrangementPreview::prepare(snapshot, self.rate, || cancel.load(Ordering::Acquire))?
                .ok_or("Cancelled")?;
        let all = preview.stereo();
        let mut starts = Vec::new();
        for bar in self.first - 1..self.first - 1 + self.count {
            let tick = SongTick::new(u64::from(bar) * BAR.as_u64());
            let frame = preview.frame(tick)?.as_usize().ok_or("Bar too late")?;
            if frame >= all.len() {
                break;
            }
            starts.push(frame);
        }
        let start = *starts
            .first()
            .ok_or_else(|| format!("The arrangement ends before bar {}", self.first))?;
        let last = self.first - 1 + u32::try_from(starts.len())?;
        let tick = SongTick::new(u64::from(last) * BAR.as_u64());
        let end = (preview.frame(tick)?.as_usize().ok_or("Bar too late")?).min(all.len());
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
            mono: false,
            receipt: None,
            label: format!(
                "Arrangement · bars {}–{last} · rev {}",
                self.first,
                snapshot.revision().ordinal().as_u64()
            ),
            rate: self.rate,
            samples: all[start..end].to_vec(),
            state: Phase::Render,
            source: None,
            missed: FrameCount::ZERO,
            truncated: false,
        }))
    }
}
