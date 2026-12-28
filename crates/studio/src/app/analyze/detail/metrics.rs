use super::*;

impl Selection {
    pub(super) fn inspect(&self) -> Result<Details, Error> {
        let clip = &self.clip;
        let rate = clip.rate;
        let fs = rate.as_f64();
        let data = self.samples()?;
        let mono = self.mixed(self.channel)?;
        let start = self.bounds.start as f64 / fs;
        let end = self.bounds.end as f64 / fs;
        let release = clip
            .receipt
            .map(|r| r.request.release().as_u64() as f64 / fs)
            .filter(|&t| t >= start && t < end);
        let mut wave = VizScene::new("");
        let spec = WaveformViewSpec {
            channel: WaveformChannel::LEFT,
            start_frame: WaveformFrame::ZERO,
            end_frame: WaveformFrame::new(data.len()),
            target_buckets: WaveformBucketCount::new(768)?,
            playhead_frame: release
                .map(|t| WaveformFrame::new(((t - start) * fs).round() as usize)),
            loop_range: clip.loop_range.and_then(|(a, b)| {
                let local = |v: FrameCount| {
                    v.as_usize()
                        .map(|at| WaveformFrame::new(at.saturating_sub(self.bounds.start)))
                };
                Some((local(a)?, local(b)?))
            }),
        };
        let mipmap = Arc::new(WaveformMipmap::build(&mono, 1)?);
        build_waveform_overview_scene(&mipmap, &spec, &mut wave);
        wave.title = format!("{:?} · {start:.3}–{end:.3} s", self.channel);
        let block = envelope_block(mono.len(), fs);
        let level = if clip.control() { mean } else { loudness };
        let envelope = envelope_of(&mono, block, start, fs, level);
        let reference = match self.against.as_deref().filter(|a| self.aligned(a)) {
            Some(a) => {
                let mono = a.mixed(self.channel)?;
                let shared = mono.len().min(data.len());
                envelope_of(&mono[..shared], block, start, fs, level)
            }
            None => Vec::new(),
        };
        let bars = clip.song.as_ref().map_or_else(Vec::new, |song| {
            (song.first..)
                .zip(&song.starts)
                .map(|(bar, &at)| (bar, at as f64 / fs))
                .filter(|&(_, t)| t >= start && t < end)
                .collect()
        });
        let (tone, spectrum) = spectral(&mono, rate)?;
        let waterfall = heatmap(&mono, rate)?;
        let mut scope = VectorscopeAnalyzer::new(VectorscopeConfig::default())?;
        scope.push_interleaved_stereo(data.as_flattened());
        let mut stereo = VizScene::new("");
        build_vectorscope_scene(&scope, &VectorscopeViewSpec::default(), &mut stereo);
        stereo.title = if clip.mono {
            "Mono · stereo metrics unavailable".into()
        } else {
            format!("Last {} frames", data.len().min(2048))
        };
        if clip.mono {
            stereo.primitives.clear();
        }
        let readings = readings::Readings::new(self)?;
        let difference = self.difference(&readings)?;
        let mut levels = VizScene::new("");
        build_level_meter_scene(&readings.level, &LevelMeterViewSpec::default(), &mut levels);
        if readings.control.is_some() {
            levels.title = "Control signal · no levels".into();
            levels.primitives.clear();
        }
        Ok(Details {
            waveform: (mipmap, spec),
            wave,
            waterfall,
            stereo,
            levels,
            spectrum,
            envelope,
            reference,
            balance: balance::Balance::new(self, block)?,
            bars,
            interval: (start, end),
            release,
            pitch: if readings.control.is_some() {
                "Control signal".into()
            } else {
                tone.pitch_text()
            },
            bands: tone.bands_text(),
            readings,
            difference,
            mono: clip.mono,
        })
    }
}

impl Selection {
    /// One lane of the interval, as the spectrum sees it.
    pub(in crate::app::analyze) fn mixed(&self, channel: Channel) -> Result<Vec<f32>, Error> {
        Ok(self
            .samples()?
            .iter()
            .map(|&[l, r]| match channel {
                Channel::Left => l,
                Channel::Right => r,
                Channel::Mid => (l + r) * 0.5,
                Channel::Side => (l - r) * 0.5,
            })
            .collect())
    }
}

/// At most 512 levels. A level spans a period at 50 Hz, except in short captures.
fn envelope_block(frames: usize, rate: f64) -> usize {
    let period = (rate / 50.) as usize;
    frames
        .div_ceil(512)
        .max(period.min(frames.div_ceil(50)))
        .max(1)
}

fn mean(part: &[f32]) -> f64 {
    part.iter().map(|&x| f64::from(x)).sum::<f64>() / part.len() as f64
}

fn loudness(part: &[f32]) -> f64 {
    let power = part.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>();
    readings::decibels(power / part.len() as f64)
}

fn envelope_of(
    mono: &[f32],
    block: usize,
    start: f64,
    rate: f64,
    value: fn(&[f32]) -> f64,
) -> Vec<(f64, f64)> {
    mono.chunks(block)
        .enumerate()
        .map(|(i, part)| (start + (i * block) as f64 / rate, value(part)))
        .collect()
}

/// What the spectrum says about a sound.
pub(in crate::app::analyze) struct Tone {
    /// From the loudest tenth of a second, when it has a clear pitch.
    pub(in crate::app::analyze) pitch: Option<Pitch>,
    /// Mean level in the octaves from 31 Hz to 16 kHz.
    pub(in crate::app::analyze) bands: [Option<f64>; 10],
    pub(in crate::app::analyze) centroid: Option<f64>,
    /// Harmonics 2 to 10 over the fundamental, as a ratio.
    pub(in crate::app::analyze) distortion: Option<f64>,
    /// The highest peaks of the mean spectrum, as frequency and level.
    pub(in crate::app::analyze) peaks: Vec<(f64, f64)>,
}

pub(in crate::app::analyze) struct Pitch {
    pub(in crate::app::analyze) note: String,
    pub(in crate::app::analyze) hertz: f64,
    pub(in crate::app::analyze) confidence: f64,
}

impl Tone {
    fn pitch_text(&self) -> String {
        self.pitch.as_ref().map_or_else(
            || "Pitch —".to_owned(),
            |p| {
                format!(
                    "{} · {:.1} Hz · {:.0}% confidence",
                    p.note,
                    p.hertz,
                    100. * p.confidence
                )
            },
        )
    }
    fn bands_text(&self) -> String {
        let bands = self
            .bands
            .map(|band| band.map_or_else(|| "—".into(), |db| format!("{db:.0}")));
        format!("Octaves 31 Hz–16 kHz · dB · {}", bands.join(" / "))
    }
}

/// The highest local maxima, loudest first.
fn peaks(levels: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut found: Vec<_> = levels
        .windows(3)
        .filter(|w| w[1].1 > -90. && w[1].1 > w[0].1 && w[1].1 >= w[2].1)
        .map(|w| {
            // A parabola through the three levels finds the top between bins.
            let bend = w[0].1 - 2. * w[1].1 + w[2].1;
            let shift = if bend < 0. {
                (w[0].1 - w[2].1) / (2. * bend)
            } else {
                0.
            };
            let step = w[2].0 - w[1].0;
            (
                w[1].0 + shift * step,
                w[1].1 - (w[0].1 - w[2].1) * shift / 4.,
            )
        })
        .collect();
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    found.truncate(12);
    found
}

fn heatmap(data: &[f32], rate: DeviceSampleRate) -> Result<VizScene, Error> {
    // Reduce contiguous groups of STFT columns to their maxima for a bounded paint cost.
    let mut scene = VizScene::new("Select at least 1024 frames");
    if data.len() < 1024 {
        return Ok(scene);
    }
    let mut config = SpectrogramConfig::default_for(rate);
    config.hop_size = 512;
    config.history_slices = 128;
    let mut analyzer = SpectrogramAnalyzer::new(config)?;
    let stride = (1 + (data.len() - 1024) / 512).div_ceil(128);
    let mut columns = Vec::new();
    for block in data.chunks(512 * 128) {
        let before = analyzer.slices_written();
        analyzer.push_mono(block);
        let n = usize::try_from(analyzer.slices_written() - before)?;
        if n == 0 {
            continue;
        }
        let mut part = VizScene::new("");
        build_spectrogram_scene(&analyzer, &SpectrogramViewSpec::default(), &mut part);
        for primitive in part.primitives {
            if let VizPrimitive::Heatmap2D {
                width,
                height,
                values,
                ..
            } = primitive
            {
                for col in width - n..width {
                    let index = (usize::try_from(before)? + col - (width - n)) / stride;
                    if index == columns.len() {
                        columns.push(vec![0_f32; height]);
                    }
                    for (i, v) in columns[index].iter_mut().enumerate() {
                        *v = v.max(values[i * width + col]);
                    }
                }
            }
        }
    }
    scene = part_without_image(&analyzer);
    let width = columns.len();
    let height = columns
        .first()
        .ok_or("Insufficient spectrogram data")?
        .len();
    let mut values = Vec::with_capacity(width * height);
    for row in 0..height {
        for col in &columns {
            values.push(col[row]);
        }
    }
    scene.primitives.insert(
        0,
        VizPrimitive::Heatmap2D {
            rect: VizRect::UNIT,
            width,
            height,
            revision: 0,
            values,
        },
    );
    scene.title = format!(
        "Hann · 1024 frames · {:.3} s · log Hz",
        data.len() as f64 / rate.as_f64()
    );
    Ok(scene)
}

fn part_without_image(analyzer: &SpectrogramAnalyzer) -> VizScene {
    let mut part = VizScene::new("");
    build_spectrogram_scene(analyzer, &SpectrogramViewSpec::default(), &mut part);
    part.primitives
        .retain(|p| !matches!(p, VizPrimitive::Heatmap2D { .. }));
    part
}

pub(in crate::app::analyze) fn spectral(
    data: &[f32],
    rate: DeviceSampleRate,
) -> Result<(Tone, VizScene), Error> {
    // Select the strongest sustained window for YIN, including short attacks before silence.
    let width = (rate.as_u32() as usize / 10).max(2048);
    let loudest = data
        .chunks(width)
        .max_by(|a, b| {
            let energy = |d: &[f32]| d.iter().map(|x| x * x).sum::<f32>();
            energy(a).total_cmp(&energy(b))
        })
        .ok_or("No audio")?;
    let mut tuning = TunerConfig::default_for(rate);
    tuning.max_frequency =
        perty_core::Hertz::new(tuning.max_frequency.as_f32().min(rate.as_f32() * 0.45))?;
    let mut tuner = TunerAnalyzer::new(tuning)?;
    tuner.push_mono(loudest);
    tuner.flush();
    let pitch = tuner.estimate().filter(|p| p.confidence >= 0.8);
    let mut config = SpectrumConfig::default_for(rate);
    config.smoothing = SmoothingFactor::NONE;
    config.peak_decay_db_per_sec = 0.;
    let n = config.fft_size.as_usize();
    // Four overlapping Hann windows per period give constant squared weight.
    // Include all windows touching the selection, with silence outside it.
    let hop = n / 4;
    config.hop_size = hop;
    let mut fft = SpectrumAnalyzer::new(config)?;
    let mut power = vec![0.; n / 2 + 1];
    let padding = vec![0.; n - hop];
    fft.push_mono(&padding);
    let count = data.len() as f64 / hop as f64;
    for chunk in data.chunks(hop).chain(padding.chunks(hop)) {
        fft.push_mono(chunk);
        if chunk.len() < hop {
            fft.push_mono(&padding[..hop - chunk.len()]);
        }
        for (sum, &db) in power.iter_mut().zip(fft.magnitudes_db()) {
            if db > -110. {
                *sum += 10_f64.powf(f64::from(db) / 10.);
            }
        }
    }
    let mut spectrum = VizScene::new("");
    let spec = SpectrumViewSpec {
        show_peak_hold: true,
        fill_under_curve: false,
        ..Default::default()
    };
    build_spectrum_scene(&fft, None, &spec, &mut spectrum);
    spectrum.primitives.retain(|p| {
        !matches!(
            p,
            VizPrimitive::Polyline {
                role: VizRole::PrimaryTrace,
                ..
            }
        )
    });
    let mut points = Vec::new();
    let mut levels = Vec::new();
    let mut weight = 0.;
    let mut total = 0.;
    let mut octaves = [0_f64; 10];
    for (&hz, p) in fft.frequencies_hz().iter().zip(&power) {
        let f = f64::from(hz);
        if f < spec.freq_scale.min_hz() || f > spec.freq_scale.max_hz() {
            continue;
        }
        weight += f * p;
        total += p;
        let band = (f / 31.25).log2().round().clamp(0., 9.) as usize;
        octaves[band] += p;
        let db = 10. * (p / count).max(1e-12).log10();
        levels.push((f, db));
        points.push(VizPoint::new(
            spec.freq_scale.hz_to_norm(f),
            1. - spec.db_scale.db_to_norm(db),
        ));
    }
    spectrum.push(VizPrimitive::Polyline {
        points,
        role: VizRole::PrimaryTrace,
        stroke_width: 1.5,
    });
    let centroid = (total > 0.).then_some(weight / total);
    let distortion = pitch.and_then(|p| {
        let bin = f64::from(p.frequency.as_f32()) * n as f64 / rate.as_f64();
        if bin < 5. || bin * 2. + 2. >= power.len() as f64 {
            return None;
        }
        let harmonic = |i: u32| {
            let at = (bin * f64::from(i)).round() as usize;
            power.get(at - 2..=at + 2).map(|p| p.iter().sum::<f64>())
        };
        let fundamental = harmonic(1)?;
        if fundamental < total * 0.001 || fundamental == 0. {
            return None;
        }
        let harmonics = (2..=10).map_while(harmonic).sum::<f64>();
        Some((harmonics / fundamental).sqrt())
    });
    let shown = |value: Option<f64>, text: fn(f64) -> String| value.map_or("—".into(), text);
    spectrum.title = format!(
        "Mean power + peak hold · centroid {} · H2–10 THD ≈ {}",
        shown(centroid, |hz| format!("{hz:.0} Hz")),
        shown(distortion, |ratio| format!("{:.2}%", 100. * ratio))
    );
    let tone = Tone {
        pitch: pitch.map(|p| Pitch {
            note: p.note_name(),
            hertz: p.frequency.as_f32().into(),
            confidence: p.confidence.into(),
        }),
        bands: octaves.map(|p| (p > 0.).then(|| 10. * (p / (count * 1.5)).log10())),
        centroid,
        distortion,
        peaks: peaks(&levels),
    };
    Ok((tone, spectrum))
}
