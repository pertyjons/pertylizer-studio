//! Numbers for one interval. The view and the MCP host report the same ones.
use super::*;
use detail::Selection;

/// What silence is reported as.
pub(super) const FLOOR: f64 = -120.;
/// The time between two values when looking for onsets.
const BLOCK: f64 = 0.01;
/// How much an onset rises above the quietest of the last blocks.
const RISE: f64 = 6.;
/// The smallest jump worth reporting, about −34 dBFS.
const JUMP: f32 = 0.02;

pub(super) fn decibels(power: f64) -> f64 {
    (10. * power.max(1e-12).log10()).max(FLOOR)
}

fn power(samples: &[[f32; 2]], value: impl Fn(f64, f64) -> f64) -> f64 {
    let sum: f64 = samples
        .iter()
        .map(|&[l, r]| value(f64::from(l), f64::from(r)))
        .sum();
    sum / samples.len().max(1) as f64
}

/// RMS of left and right in blocks of equal length.
pub(super) fn curve(samples: &[[f32; 2]], block: usize) -> Vec<[f64; 2]> {
    samples
        .chunks(block.max(1))
        .map(|part| [power(part, |l, _| l * l), power(part, |_, r| r * r)].map(decibels))
        .collect()
}

pub(super) struct Readings {
    pub(super) seconds: f64,
    pub(super) level: LevelReading,
    pub(super) rms: [f64; 2],
    pub(super) offset: [f64; 2],
    pub(super) stereo: Option<Stereo>,
    /// Momentary, short-term and integrated, once their windows are full.
    pub(super) loudness: [Option<f32>; 3],
    /// Where the level starts to rise, in seconds from the start of the interval.
    pub(super) onsets: Vec<f64>,
    /// Isolated steps in the waveform, which are heard as clicks.
    pub(super) jumps: Vec<f64>,
    pub(super) invalid: usize,
    /// What a control signal does. None for audio.
    pub(super) control: Option<Control>,
}

/// The plain values of a control signal.
pub(super) struct Control {
    pub(super) low: f64,
    pub(super) high: f64,
    pub(super) mean: f64,
    pub(super) first: f64,
    pub(super) last: f64,
    /// Repetitions a second, once there are two that take equally long.
    pub(super) rate: Option<f64>,
}

/// Lowest, highest and mean value in blocks of equal length.
pub(super) fn values(samples: &[[f32; 2]], block: usize) -> Vec<[f64; 3]> {
    samples
        .chunks(block.max(1))
        .map(|part| {
            let (low, high) = range(part);
            [low, high, power(part, |l, _| l)]
        })
        .collect()
}

fn range(samples: &[[f32; 2]]) -> (f64, f64) {
    let (low, high) = samples.iter().fold(
        (f32::INFINITY, f32::NEG_INFINITY),
        |(low, high), &[l, _]| (low.min(l), high.max(l)),
    );
    (low.into(), high.into())
}

impl Control {
    pub(super) fn new(samples: &[[f32; 2]], rate: f64) -> Option<Self> {
        let (&[first, _], &[last, _]) = (samples.first()?, samples.last()?);
        let (low, high) = range(samples);
        Some(Self {
            low,
            high,
            mean: power(samples, |l, _| l),
            first: first.into(),
            last: last.into(),
            rate: repetitions(samples, low, high).map(|frames| rate / frames),
        })
    }

    pub(super) fn text(&self) -> String {
        format!(
            "Value {:.3} to {:.3} · mean {:.3} · starts at {:.3} · ends at {:.3}{}",
            self.low,
            self.high,
            self.mean,
            self.first,
            self.last,
            self.rate
                .map_or_else(String::new, |rate| format!(" · {rate:.2} Hz"))
        )
    }
}

/// The mean number of frames between two rises through the middle, if they are regular.
fn repetitions(samples: &[[f32; 2]], low: f64, high: f64) -> Option<f64> {
    let (middle, margin) = ((low + high) / 2., (high - low) / 10.);
    if margin <= 0. {
        return None;
    }
    let mut rises = Vec::new();
    // A signal that starts high has not been seen to rise.
    let mut below = false;
    for (at, &[value, _]) in samples.iter().enumerate() {
        let value = f64::from(value);
        if below && value > middle + margin {
            rises.push(at);
            below = false;
        } else if value < middle - margin {
            below = true;
        }
    }
    let gaps: Vec<_> = rises.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let mean = gaps.iter().sum::<f64>() / gaps.len() as f64;
    (gaps.len() > 1 && gaps.iter().all(|gap| (gap - mean).abs() < mean / 50.)).then_some(mean)
}

pub(super) struct Stereo {
    /// None when a side is silent.
    pub(super) correlation: Option<f64>,
    /// Left over right in dB.
    pub(super) balance: Option<f64>,
    /// Side over the sum of mid and side, from 0 to 1.
    pub(super) width: f64,
}

impl Readings {
    pub(super) fn new(selection: &Selection) -> Result<Self, Error> {
        let samples = selection.samples()?;
        let clip = &selection.clip;
        let rate = clip.rate.as_f64();
        let mut meter = LevelMeterAnalyzer::new(LevelMeterConfig::default_for(clip.rate))?;
        meter.push_interleaved_stereo(samples.as_flattened());
        let level = meter.reading();
        let full =
            |value: f32, seconds: f64| (samples.len() as f64 >= seconds * rate).then_some(value);
        let sides = [power(samples, |l, _| l * l), power(samples, |_, r| r * r)];
        let both = (sides[0] * sides[1]).sqrt();
        let mid = power(samples, |l, r| ((l + r) / 2.).powi(2)).sqrt();
        let side = power(samples, |l, r| ((l - r) / 2.).powi(2)).sqrt();
        Ok(Self {
            seconds: samples.len() as f64 / rate,
            rms: sides.map(decibels),
            offset: [power(samples, |l, _| l), power(samples, |_, r| r)],
            stereo: (!clip.mono && mid + side > 0.).then(|| Stereo {
                correlation: (both > 0.).then(|| power(samples, |l, r| l * r) / both),
                balance: (both > 0.).then(|| 10. * (sides[0] / sides[1]).log10()),
                width: side / (mid + side),
            }),
            loudness: [
                full(level.momentary_lufs, 0.4),
                full(level.short_term_lufs, 3.),
                full(level.integrated_lufs, 0.4),
            ],
            onsets: onsets(samples, rate),
            jumps: jumps(samples).iter().map(|&at| at as f64 / rate).collect(),
            invalid: (samples.as_flattened().iter())
                .filter(|value| !value.is_finite())
                .count(),
            control: (clip.control())
                .then(|| Control::new(samples, rate))
                .flatten(),
            level,
        })
    }

    pub(super) fn levels_text(&self) -> String {
        let r = &self.level;
        format!(
            "Peak {:.1} / {:.1} dBFS · true peak {:.1} / {:.1} dBTP · RMS {:.1} / {:.1} dBFS",
            r.peak_db[0],
            r.peak_db[1],
            r.true_peak_db[0],
            r.true_peak_db[1],
            self.rms[0],
            self.rms[1]
        )
    }

    pub(super) fn faults_text(&self) -> String {
        format!(
            "Clipped samples {} / {} · jumps {}{} · offset {:.4} / {:.4}",
            self.level.clip_count[0],
            self.level.clip_count[1],
            self.jumps.len(),
            self.jumps
                .first()
                .map_or_else(String::new, |at| format!(" from {at:.3} s")),
            self.offset[0],
            self.offset[1]
        )
    }

    pub(super) fn stereo_text(&self) -> String {
        let Some(stereo) = &self.stereo else {
            return "Stereo —".into();
        };
        let or_dash = |value: Option<f64>, unit: &str| {
            value.map_or_else(|| "—".into(), |v| format!("{v:.2}{unit}"))
        };
        format!(
            "Correlation {} · left over right {} · width {:.2}",
            or_dash(stereo.correlation, ""),
            or_dash(stereo.balance, " dB"),
            stereo.width
        )
    }

    pub(super) fn loudness_text(&self, mono: bool) -> String {
        let [momentary, short, integrated] = self
            .loudness
            .map(|value| value.map_or_else(|| "—".into(), |v| format!("{v:.1}")));
        format!(
            "{}LUFS · 400 ms {momentary} · 3 s {short} · integrated {integrated}",
            if mono { "Dual mono · " } else { "" }
        )
    }
}

fn onsets(samples: &[[f32; 2]], rate: f64) -> Vec<f64> {
    let block = ((rate * BLOCK) as usize).max(1);
    let levels: Vec<_> = samples
        .chunks(block)
        .map(|part| decibels(power(part, |l, r| l * l + r * r)))
        .collect();
    let mut found = Vec::new();
    let mut armed = true;
    for (at, &level) in levels.iter().enumerate().skip(1) {
        let before = levels[at.saturating_sub(5)..at]
            .iter()
            .copied()
            .fold(f64::INFINITY, f64::min);
        let rising = level > -60. && level >= before + RISE;
        if rising && armed {
            found.push((at * block) as f64 / rate);
        }
        armed = !rising;
    }
    found
}

/// Frames where the waveform steps far more than anywhere near them. A bright
/// waveform steps as far in every period and is not reported.
fn jumps(samples: &[[f32; 2]]) -> Vec<usize> {
    const WINDOW: usize = 1024;
    const NEAR: usize = 48;
    // One and a half periods at 20 Hz and 48 kHz on each side.
    const AROUND: usize = 3600;
    let steps: Vec<f32> = samples
        .windows(2)
        .map(|w| (w[1][0] - w[0][0]).abs().max((w[1][1] - w[0][1]).abs()))
        .collect();
    let highest = |part: &[f32]| part.iter().copied().fold(0., f32::max);
    let mut found: Vec<usize> = Vec::new();
    for (index, window) in steps.chunks(WINDOW).enumerate() {
        let Some((at, &value)) = window.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)) else {
            continue;
        };
        let at = index * WINDOW + at;
        if value < JUMP || found.last().is_some_and(|last| at - last < NEAR) {
            continue;
        }
        let before = &steps[at.saturating_sub(AROUND)..at.saturating_sub(NEAR)];
        let after = &steps[(at + NEAR).min(steps.len())..(at + AROUND).min(steps.len())];
        if value > 4. * highest(before).max(highest(after)) {
            found.push(at + 1);
        }
    }
    found
}

/// How B differs from the pinned capture A.
pub(super) struct Difference {
    pub(super) a: Readings,
    /// B minus A in dB.
    pub(super) rms: [f64; 2],
    pub(super) peak: [f64; 2],
    pub(super) loudness: Option<f64>,
    /// Whether B is a control signal. Levels say nothing if either is.
    pub(super) control: bool,
    /// None unless both captures start at the same place in the same material.
    pub(super) aligned: Option<Aligned>,
}

pub(super) struct Aligned {
    /// The length both have.
    pub(super) seconds: f64,
    pub(super) identical: bool,
    /// RMS of the sample by sample difference.
    pub(super) residual: [f64; 2],
    /// The largest difference between two samples, as a plain value.
    pub(super) largest: f64,
}

impl Selection {
    pub(super) fn samples(&self) -> Result<&[[f32; 2]], Error> {
        self.clip
            .samples
            .get(self.bounds.clone())
            .filter(|samples| !samples.is_empty())
            .ok_or_else(|| "The interval is empty".into())
    }

    /// Whether both show the same place in the song, or the same rendered note.
    pub(super) fn aligned(&self, other: &Self) -> bool {
        if self.clip.rate != other.clip.rate || self.bounds.start != other.bounds.start {
            return false;
        }
        if self.clip.control() != other.clip.control() {
            return false;
        }
        match (&self.clip.song, &other.clip.song) {
            (Some(a), Some(b)) => {
                let end = self.bounds.end.min(other.bounds.end);
                let until = |song: &Song| -> Vec<usize> {
                    (song.starts.iter().copied())
                        .filter(|&at| at < end)
                        .collect()
                };
                a.first == b.first && until(a) == until(b)
            }
            (None, None) => matches!(
                (&self.clip.receipt, &other.clip.receipt),
                (Some(a), Some(b)) if a.request == b.request
            ),
            _ => false,
        }
    }

    pub(super) fn difference(&self, readings: &Readings) -> Result<Option<Difference>, Error> {
        let Some(against) = &self.against else {
            return Ok(None);
        };
        let a = Readings::new(against)?;
        let change = |b: [f64; 2], a: [f64; 2]| [b[0] - a[0], b[1] - a[1]];
        let aligned = if self.aligned(against) {
            let (old, new) = (against.samples()?, self.samples()?);
            let shared = old.len().min(new.len());
            let rest: Vec<_> = (old.iter().zip(new))
                .map(|(a, b)| [b[0] - a[0], b[1] - a[1]])
                .collect();
            Some(Aligned {
                seconds: shared as f64 / self.clip.rate.as_f64(),
                identical: old == new,
                largest: (rest.as_flattened().iter())
                    .fold(0., |most: f64, value| most.max(f64::from(value.abs()))),
                residual: [power(&rest, |l, _| l * l), power(&rest, |_, r| r * r)].map(decibels),
            })
        } else {
            None
        };
        Ok(Some(Difference {
            rms: change(readings.rms, a.rms),
            peak: change(
                readings.level.peak_db.map(f64::from),
                a.level.peak_db.map(f64::from),
            ),
            loudness: (readings.loudness[2].zip(a.loudness[2])).map(|(b, a)| f64::from(b - a)),
            a,
            control: readings.control.is_some(),
            aligned,
        }))
    }
}

impl Difference {
    pub(super) fn text(&self) -> String {
        if self.a.control.is_some() != self.control {
            return "B − A · one is a control signal and the other is audio".into();
        }
        let place = match &self.aligned {
            Some(aligned) if aligned.identical => return "B − A · identical".into(),
            Some(aligned) if self.a.control.is_some() => {
                return format!("B − A · largest change {:.3}", aligned.largest);
            }
            Some(aligned) => format!(
                "difference signal {:.1} / {:.1} dBFS",
                aligned.residual[0], aligned.residual[1]
            ),
            None if self.control => return "B − A · not the same bars".into(),
            None => "not the same bars or note".into(),
        };
        format!(
            "B − A · RMS {:+.1} / {:+.1} dB · peak {:+.1} / {:+.1} dB · {place}",
            self.rms[0], self.rms[1], self.peak[0], self.peak[1]
        )
    }
}

#[cfg(test)]
pub(super) mod tests;
