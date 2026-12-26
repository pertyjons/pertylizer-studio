//! Numbers for a client that cannot look at the plots.
use super::*;
use serde_json::{Value, json};

/// The most steps in a level curve.
pub(crate) const STEPS: usize = 400;
/// What silence is reported as.
const FLOOR: f64 = -120.;

/// The audio that Analyze shows, held apart from what it shows next.
#[derive(Clone)]
pub(crate) struct Interval {
    clip: Arc<Clip>,
    bounds: std::ops::Range<usize>,
    frozen: bool,
}

impl Editor {
    /// The shown capture, or the part of it that is inspected. None before any audio.
    pub(in crate::app) fn interval(&self) -> Result<Option<Interval>, RuntimeError> {
        let Frame(view) = self.frame.get()?;
        let Some(clip) = view.clip.clone() else {
            return Ok(None);
        };
        let selected = view.inspection.as_ref().map(|s| s.bounds.clone());
        Ok(Some(Interval {
            bounds: selected.clone().unwrap_or(0..clip.samples.len()),
            frozen: selected.is_some(),
            clip,
        }))
    }
}

fn decibels(power: f64) -> f64 {
    let db = 10. * power.max(1e-12).log10();
    (db.max(FLOOR) * 100.).round() / 100.
}

impl Interval {
    fn samples(&self) -> Result<&[[f32; 2]], Error> {
        self.clip
            .samples
            .get(self.bounds.clone())
            .filter(|samples| !samples.is_empty())
            .ok_or_else(|| "The interval is empty".into())
    }

    /// Levels in dB, with a curve of at most `steps` equally long parts.
    pub(crate) fn measure(&self, steps: usize) -> Result<Value, Error> {
        let samples = self.samples()?;
        let rate = self.clip.rate.as_f64();
        let count = samples.len() as f64;
        let mut meter = LevelMeterAnalyzer::new(LevelMeterConfig::default_for(self.clip.rate))?;
        meter.push_interleaved_stereo(samples.as_flattened());
        let levels = meter.reading();

        let part = samples.len().div_ceil(steps.clamp(1, STEPS));
        let mut curve = [Vec::new(), Vec::new()];
        for part in samples.chunks(part) {
            for (side, curve) in curve.iter_mut().enumerate() {
                let sum: f64 = part.iter().map(|s| f64::from(s[side]).powi(2)).sum();
                curve.push(decibels(sum / part.len() as f64));
            }
        }
        let sum = |value: fn(f64, f64) -> f64| -> f64 {
            (samples.iter())
                .map(|&[l, r]| value(f64::from(l), f64::from(r)))
                .sum::<f64>()
        };
        let power = [sum(|l, _| l * l), sum(|_, r| r * r)];
        let offset = [sum(|l, _| l), sum(|_, r| r)].map(|sum| sum / count);
        let both = (power[0] * power[1]).sqrt();
        let stereo = (!self.clip.mono && both > 0.).then(|| {
            json!({
                "correlation": sum(|l, r| l * r) / both,
                "left_over_right_db": 10. * (power[0] / power[1]).log10(),
            })
        });
        // Loudness has no value before its window is full.
        let loudness = |value: f32, seconds: f64| (count >= seconds * rate).then_some(value);
        Ok(json!({
            "source": self.clip.label.chars().take(200).collect::<String>(),
            "state": format!("{:?}", self.clip.state).to_lowercase(),
            "frozen": self.frozen,
            "sample_rate": self.clip.rate.as_u32(),
            "start_seconds": self.bounds.start as f64 / rate,
            "seconds": count / rate,
            "lost_frames": self.clip.missed.as_u64(),
            "earlier_audio_dropped": self.clip.truncated,
            "invalid_samples": samples.as_flattened().iter().filter(|v| !v.is_finite()).count(),
            "peak_dbfs": levels.peak_db,
            "true_peak_dbtp": levels.true_peak_db,
            "clipped_samples": levels.clip_count,
            "rms_dbfs": power.map(|power| decibels(power / count)),
            "offset": offset,
            "stereo": stereo,
            "lufs": {
                "momentary": loudness(levels.momentary_lufs, 0.4),
                "short_term": loudness(levels.short_term_lufs, 3.),
                "integrated": loudness(levels.integrated_lufs, 0.4),
            },
            "curve": {
                "step_seconds": part as f64 / rate,
                "left_rms_dbfs": curve[0],
                "right_rms_dbfs": curve[1],
            },
        }))
    }

    /// The bytes that [`Self::wav`] gives, to refuse a long capture before encoding it.
    pub(crate) fn wav_bytes(&self) -> usize {
        self.bounds.len().saturating_mul(size_of::<[f32; 2]>())
    }

    pub(crate) fn wav(&self) -> Result<Vec<u8>, Error> {
        let mut file = std::io::Cursor::new(Vec::new());
        perty_render::owned_patch::jobs::wav::write_preview(
            &mut file,
            self.clip.rate,
            self.samples()?,
        )?;
        Ok(file.into_inner())
    }
}

#[cfg(test)]
mod tests;
