//! Source-rate preview on the existing cold playback worker.
use super::*;
use perty_core::units::DeviceSampleRate;
use perty_render::owned_patch::jobs::JobError;

pub(in crate::app) struct Preview {
    sample: SampleId,
    settings: SampleZoneSettings,
    pitch: MidiNote,
}

impl Editor {
    pub(super) fn listen(&self, preview: Preview) -> Result<(), Error> {
        if !self.playback.audio().get()? {
            return Err("Enable audio output to audition samples".into());
        }
        if !self.playback.sample(preview)? {
            return Err("Preview unavailable · check transport status".into());
        }
        Ok(())
    }
}

pub(super) fn words(pcm: &CanonicalAsset) -> Option<&[[u8; 4]]> {
    let shape = pcm.pcm_shape()?;
    let count = shape
        .frames()
        .as_u64()
        .checked_mul(u64::from(shape.channels().as_u32()))?;
    let length = usize::try_from(count).ok()?.checked_mul(4)?;
    Some(
        pcm.bytes()
            .get(pcm.bytes().len().checked_sub(length)?..)?
            .as_chunks::<4>()
            .0,
    )
}

impl Preview {
    pub(in crate::app) fn new(
        sample: SampleId,
        settings: SampleZoneSettings,
        pitch: MidiNote,
    ) -> Self {
        Self {
            sample,
            settings,
            pitch,
        }
    }

    pub(in crate::app) fn loop_region(&self) -> Option<SampleRegion> {
        self.settings.loop_region().map(SampleLoop::region)
    }

    pub(in crate::app) fn id(&self) -> SampleId {
        self.sample
    }

    #[cfg(test)]
    pub(super) fn frames<'a>(
        &self,
        snap: &'a ProjectSnapshot,
        rate: DeviceSampleRate,
    ) -> Result<impl Iterator<Item = [f32; 2]> + 'a, JobError> {
        Ok(self.positioned(snap, rate)?.map(|(_, pair)| pair))
    }

    pub(super) fn ratio(&self) -> f64 {
        let semitones = f64::from(self.pitch.as_u8()) - f64::from(self.settings.root_key().as_u8())
            + f64::from(self.settings.fine_tune().as_cents().as_f32()) / 100.;
        2_f64.powf(semitones / 12.)
    }
    pub(super) fn unclipped<'a>(
        &self,
        snap: &'a ProjectSnapshot,
        rate: DeviceSampleRate,
    ) -> Result<impl Iterator<Item = [f32; 2]> + 'a, JobError> {
        Ok(self.render(snap, rate)?.map(|(_, pair)| pair))
    }

    pub(in crate::app) fn positioned<'a>(
        &self,
        snap: &'a ProjectSnapshot,
        rate: DeviceSampleRate,
    ) -> Result<impl Iterator<Item = (SampleFrame, [f32; 2])> + 'a, JobError> {
        Ok(self
            .render(snap, rate)?
            .map(|(at, pair)| (at, pair.map(|x| x.clamp(-1., 1.)))))
    }

    fn render<'a>(
        &self,
        snap: &'a ProjectSnapshot,
        rate: DeviceSampleRate,
    ) -> Result<impl Iterator<Item = (SampleFrame, [f32; 2])> + 'a, JobError> {
        let sample = snap
            .document()
            .data()
            .sampling
            .samples()
            .iter()
            .find(|s| s.id() == self.sample)
            .ok_or(JobError::State)?;
        let pcm = asset(snap, sample).map_err(|_| JobError::State)?;
        let shape = pcm.pcm_shape().ok_or(JobError::State)?;
        let channels = usize::try_from(shape.channels().as_u32()).map_err(|_| JobError::State)?;
        if channels > 2 {
            return Err(JobError::Limit("Sample preview supports mono and stereo"));
        }
        let data = words(pcm).ok_or(JobError::State)?;
        let settings = self.settings;
        let region = settings.region();
        region
            .validate_source(shape.frames())
            .map_err(|_| JobError::State)?;
        let step = shape.rate().as_device_rate().as_f64() / rate.as_f64() * self.ratio();
        if !step.is_finite() || step <= 0. {
            return Err(JobError::Limit("Unsupported preview pitch"));
        }
        let frame = |f: SampleFrame| {
            u32::try_from(f.as_u64())
                .map(f64::from)
                .map_err(|_| JobError::Limit("Preview frame range"))
        };
        let mut cursor = frame(region.start())?;
        let end = frame(region.end())?;
        let repeat = if let Some(l) = settings.loop_region() {
            let checked = loops::checked(region, l)
                .map_err(|_| JobError::Limit("Invalid loop or crossfade"))?;
            Some((
                f64::from(checked.start().as_u32()),
                f64::from(checked.end().as_u32()),
                f64::from(checked.crossfade().as_u32()),
            ))
        } else {
            None
        };
        let gain = settings.gain().as_gain().as_f32();
        Ok(std::iter::from_fn(move || {
            if let Some((a, b, fade)) = repeat
                && cursor >= b
            {
                cursor = a + fade + (cursor - b) % (b - a - fade);
            }
            if cursor >= end {
                return None;
            }
            // The cursor is nonnegative and below the validated PCM frame count.
            let index = cursor.floor();
            let next = match repeat {
                Some((start, stop, fade)) if index + 1. >= stop => {
                    if fade > 0. {
                        index
                    } else {
                        start
                    }
                }
                _ => (index + 1.).min(end - 1.),
            };
            let fraction = (cursor - index) as f32;
            // Match the forward sampler kernel: the blended head is skipped on wrap.
            let blend = repeat.and_then(|(start, stop, fade)| {
                if fade == 0. || cursor < stop - fade {
                    return None;
                }
                let phase = ((cursor - (stop - fade)) / fade) as f32;
                let weight = 0.5 - 0.5 * (std::f32::consts::PI * phase).cos();
                Some((cursor - (stop - fade - start), weight))
            });
            let read = |channel| {
                let word = |frame: f64| {
                    data.get((frame as usize) * channels + channel)
                        .copied()
                        .map(f32::from_le_bytes)
                };
                let a = word(index)?;
                let b = word(next)?;
                let mut value = a + fraction * (b - a);
                if let Some((head, weight)) = blend {
                    let left = word(head.floor())?;
                    let right = word(head.floor() + 1.)?;
                    let partner = left + head.fract() as f32 * (right - left);
                    value = value * (1. - weight) + partner * weight;
                }
                Some(value * gain)
            };
            cursor += step;
            Some((
                SampleFrame::new(index as u64),
                [read(0)?, read(channels - 1)?],
            ))
        }))
    }
}
