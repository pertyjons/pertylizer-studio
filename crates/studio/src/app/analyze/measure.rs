//! The readings as JSON, for the export and for a client that cannot see the plots.
use super::*;
use detail::{Selection, metrics};
use readings::{Control, Difference, FLOOR, Readings};
use serde_json::{Value, json};

/// The most steps in a level curve. Two curves fit in one MCP reply.
pub(crate) const STEPS: usize = 200;
/// The most onsets or jumps that are listed. The count covers all.
const LISTED: usize = 48;

/// The audio that Analyze shows, held apart from what it shows next.
#[cfg(target_os = "linux")]
#[derive(Clone)]
pub(crate) struct Interval {
    selection: Selection,
    frozen: bool,
}

#[cfg(target_os = "linux")]
impl Editor {
    /// The shown capture, or the part of it that is inspected. None before any audio.
    pub(in crate::app) fn interval(&self) -> Result<Option<Interval>, RuntimeError> {
        let Frame(view) = self.frame.get()?;
        let Some(clip) = view.clip.clone() else {
            return Ok(None);
        };
        let inspected = view.inspection.clone();
        Ok(Some(Interval {
            frozen: inspected.is_some(),
            selection: inspected.unwrap_or_else(|| Selection {
                channel: clip.channel(view.channel),
                bounds: 0..clip.samples.len(),
                clip,
                against: view.against.clone(),
            }),
        }))
    }
}

#[cfg(target_os = "linux")]
impl Interval {
    pub(crate) fn has_reference(&self) -> bool {
        self.selection.against.is_some()
    }

    /// Levels in dB, with a curve of at most `steps` equally long parts.
    pub(crate) fn measure(&self, steps: usize, compare: bool) -> Result<Value, Error> {
        let mut report = self.selection.report(steps, compare)?;
        report["frozen"] = json!(self.frozen);
        Ok(report)
    }

    /// The bytes that [`Self::wav`] gives, to refuse a long capture before encoding it.
    pub(crate) fn wav_bytes(&self) -> usize {
        let frames = self.selection.bounds.len();
        frames.saturating_mul(size_of::<[f32; 2]>())
    }

    pub(crate) fn wav(&self) -> Result<Vec<u8>, Error> {
        let mut file = std::io::Cursor::new(Vec::new());
        perty_render::owned_patch::jobs::wav::write(
            &mut file,
            self.selection.clip.rate,
            self.selection.samples()?,
            || true,
        )?;
        Ok(file.into_inner())
    }
}

fn fine(value: f64) -> f64 {
    (value * 10_000.).round() / 10_000.
}

fn values(control: &Control) -> Value {
    json!({
        "low": fine(control.low),
        "high": fine(control.high),
        "mean": fine(control.mean),
        "first": fine(control.first),
        "last": fine(control.last),
        "repeats_hz": control.rate.map(short),
    })
}

fn short(value: f64) -> f64 {
    (value * 100.).round() / 100.
}

fn listed(times: &[f64]) -> Value {
    let first: Vec<_> = (times.iter().take(LISTED))
        .map(|at| (at * 1000.).round() / 1000.)
        .collect();
    json!({"count": times.len(), "seconds": first})
}

impl Selection {
    /// What was captured, and where.
    fn heading(&self) -> Value {
        let clip = &self.clip;
        let rate = clip.rate.as_f64();
        let song = clip.song.as_ref().map(|song| {
            let starts: Vec<_> = (song.first..)
                .zip(&song.starts)
                .filter(|(_, at)| self.bounds.contains(at))
                .take(LISTED)
                .map(|(bar, &at)| json!([bar, short((at - self.bounds.start) as f64 / rate)]))
                .collect();
            json!({"bar_and_seconds": starts})
        });
        json!({
            "source": clip.label.chars().take(200).collect::<String>(),
            "state": format!("{:?}", clip.state).to_lowercase(),
            "sample_rate": clip.rate.as_u32(),
            "start_seconds": self.bounds.start as f64 / rate,
            "song": song,
            "lost_frames": clip.missed.as_u64(),
            "earlier_audio_dropped": clip.truncated,
        })
    }

    /// Plain values, because levels in dB say nothing about a control signal.
    fn control_report(
        &self,
        control: &Control,
        readings: &Readings,
        block: usize,
        compare: bool,
    ) -> Result<Value, Error> {
        let samples = self.samples()?;
        let mut report = self.heading();
        let curve = readings::values(samples, block);
        let column = |at: usize| -> Vec<f64> { curve.iter().map(|v| fine(v[at])).collect() };
        merge(
            &mut report,
            json!({
                "seconds": readings.seconds,
                "invalid_samples": readings.invalid,
                "control": values(control),
                "curve": {
                    "step_seconds": block as f64 / self.clip.rate.as_f64(),
                    "low": column(0),
                    "high": column(1),
                    "mean": column(2),
                },
            }),
        );
        if compare
            && let Some(against) = &self.against
            && let Some(difference) = self.difference(readings)?
        {
            let mut a = json!({
                "source": against.clip.label.chars().take(200).collect::<String>(),
            });
            a["control"] = difference.a.control.as_ref().map_or(Value::Null, values);
            report["reference"] = a;
            report["change_from_reference"] = json!({
                "same_place": difference.aligned.as_ref().map(|aligned| json!({
                    "seconds": aligned.seconds,
                    "identical": aligned.identical,
                    "largest_change": fine(aligned.largest),
                })),
            });
        }
        Ok(report)
    }

    pub(super) fn report(&self, steps: usize, compare: bool) -> Result<Value, Error> {
        let samples = self.samples()?;
        let clip = &self.clip;
        let rate = clip.rate.as_f64();
        let readings = Readings::new(self)?;
        let block = samples.len().div_ceil(steps.clamp(1, STEPS));
        let curve = readings::curve(samples, block);
        let side = |side: usize| -> Vec<f64> { curve.iter().map(|at| short(at[side])).collect() };
        if let Some(control) = &readings.control {
            return self.control_report(control, &readings, block, compare);
        }
        let (tone, _) = metrics::spectral(&self.mixed(self.channel)?, clip.rate)?;
        let mut report = self.heading();
        let audio = json!({
            "onsets": listed(&readings.onsets),
            "tone": {
                "channel": format!("{:?}", self.channel).to_lowercase(),
                "pitch": tone.pitch.as_ref().map(|pitch| json!({
                    "note": pitch.note,
                    "hz": short(pitch.hertz),
                    "confidence": short(pitch.confidence),
                })),
                "octaves_from_31_hz_db": tone.bands.map(|band| band.map(short)),
                "centroid_hz": tone.centroid.map(short),
                "harmonic_distortion_percent": tone.distortion.map(|ratio| short(100. * ratio)),
                "peaks_hz_db": tone.peaks.iter()
                    .map(|&(hz, db)| [short(hz), short(db)])
                    .collect::<Vec<_>>(),
            },
            "curve": {
                "step_seconds": block as f64 / rate,
                "left_rms_dbfs": side(0),
                "right_rms_dbfs": side(1),
            },
        });
        merge(&mut report, audio);
        merge(&mut report, levels(&readings));
        if compare
            && let Some(against) = &self.against
            && let Some(difference) = self.difference(&readings)?
        {
            if let Some(control) = &difference.a.control {
                report["reference"] = json!({
                    "source": against.clip.label.chars().take(200).collect::<String>(),
                    "control": values(control),
                });
                report["change_from_reference"] = json!({"same_place": null});
                return Ok(report);
            }
            let (old, _) = metrics::spectral(&against.mixed(against.channel)?, clip.rate)?;
            let mut change = compared(&difference);
            if against.channel == self.channel && against.clip.rate == clip.rate {
                let bands: Vec<_> = (tone.bands.iter().zip(old.bands))
                    .map(|(b, a)| {
                        (b.is_some() || a.is_some()).then(|| {
                            short(b.unwrap_or(FLOOR).max(FLOOR) - a.unwrap_or(FLOOR).max(FLOOR))
                        })
                    })
                    .collect();
                change["octaves_from_31_hz_db"] = json!(bands);
            }
            if difference.aligned.is_some() {
                let old = readings::curve(against.samples()?, block);
                // The last step can be shorter in one of them.
                let whole = against.samples()?.len().min(samples.len()).div_ceil(block);
                let side = |side: usize| -> Vec<f64> {
                    (curve.iter().zip(&old).take(whole))
                        .map(|(b, a)| short(b[side] - a[side]))
                        .collect()
                };
                change["curve"] = json!({"left_rms_db": side(0), "right_rms_db": side(1)});
            }
            let mut a = levels(&difference.a);
            a["source"] = json!(against.clip.label.chars().take(200).collect::<String>());
            report["reference"] = a;
            report["change_from_reference"] = change;
        }
        Ok(report)
    }
}

fn merge(into: &mut Value, from: Value) {
    if let (Value::Object(into), Value::Object(from)) = (into, from) {
        into.extend(from);
    }
}

fn levels(readings: &Readings) -> Value {
    let level = &readings.level;
    let pair = |values: [f32; 2]| values.map(|value| short(value.into()));
    json!({
        "seconds": readings.seconds,
        "peak_dbfs": pair(level.peak_db),
        "true_peak_dbtp": pair(level.true_peak_db),
        "rms_dbfs": readings.rms.map(short),
        "clipped_samples": level.clip_count,
        "invalid_samples": readings.invalid,
        "jumps": listed(&readings.jumps),
        "offset": readings.offset,
        "stereo": readings.stereo.as_ref().map(|stereo| json!({
            "correlation": stereo.correlation.map(short),
            "left_over_right_db": stereo.balance.map(short),
            "width": short(stereo.width),
        })),
        "lufs": {
            "momentary": readings.loudness[0].map(|v| short(v.into())),
            "short_term": readings.loudness[1].map(|v| short(v.into())),
            "integrated": readings.loudness[2].map(|v| short(v.into())),
        },
    })
}

fn compared(difference: &Difference) -> Value {
    json!({
        "rms_db": difference.rms.map(short),
        "peak_db": difference.peak.map(short),
        "integrated_lufs": difference.loudness.map(short),
        "same_place": difference.aligned.as_ref().map(|aligned| json!({
            "seconds": aligned.seconds,
            "identical": aligned.identical,
            "difference_signal_rms_dbfs": aligned.residual.map(short),
        })),
    })
}

#[cfg(test)]
mod tests;
