use super::*;

fn window(clip: &Clip, position: Position, range: Option<std::ops::Range<usize>>) -> &[[f32; 2]] {
    let samples = &clip.samples[range.unwrap_or(0..clip.samples.len())];
    let span = samples.len().saturating_sub(2048);
    let offset = match position {
        Position::Start => 0,
        Position::Middle => span / 2,
        Position::End => span,
    };
    &samples[offset..(offset + 2048).min(samples.len())]
}

pub(super) fn spectrum(
    rate: DeviceSampleRate,
    data: &[[f32; 2]],
    channel: Channel,
) -> Result<SpectrumAnalyzer, Error> {
    let mut config = SpectrumConfig::default_for(rate);
    config.smoothing = SmoothingFactor::NONE;
    let mut analyzer = SpectrumAnalyzer::new(config)?;
    let mono: Vec<_> = data
        .iter()
        .map(|&[l, r]| match channel {
            Channel::Left => l,
            Channel::Right => r,
            Channel::Mid => (l + r) * 0.5,
            Channel::Side => (l - r) * 0.5,
        })
        .collect();
    analyzer.push_mono(&mono);
    if mono.len() < config.fft_size.as_usize() {
        analyzer.flush();
    }
    Ok(analyzer)
}

impl Clip {
    pub(super) fn channel(&self, selected: Channel) -> Channel {
        if self.mono { Channel::Mid } else { selected }
    }
}

pub(super) fn build(clip: Arc<Clip>, settings: &Settings) -> Result<View, Error> {
    let channel = clip.channel(settings.channel);
    let rate = clip.rate;
    let data = window(&clip, settings.position, settings.range.clone());
    let mut levels = LevelMeterAnalyzer::new(LevelMeterConfig::default_for(rate))?;
    levels.push_interleaved_stereo(data.as_flattened());
    let reading = levels.reading();
    let mut config = OscilloscopeConfig::default_for(rate);
    if settings.position != Position::End || data.len() <= config.window_frames {
        config.window_frames = data.len().max(2);
        config.trigger = TriggerMode::FreeRun;
    }
    let mut scope = OscilloscopeAnalyzer::new(config)?;
    scope.push_interleaved_stereo(data.as_flattened());
    if data.len() == 1 {
        scope.push_interleaved_stereo(&[0., 0.]);
    }
    let mut time = VizScene::new("");
    build_oscilloscope_scene(scope.frame(), &OscilloscopeViewSpec::default(), &mut time);
    let fft = spectrum(rate, data, channel)?;
    let reference = settings
        .reference
        .as_ref()
        .filter(|a| a.rate == rate && channel == settings.pinned_channel)
        .map(|a| {
            spectrum(
                rate,
                window(a, settings.pinned, settings.pinned_range.clone()),
                channel,
            )
            .map(|s| s.capture_reference())
        })
        .transpose()?;
    let mut freq = VizScene::new("");
    let delta = settings.delta && reference.is_some();
    let spec = SpectrumViewSpec {
        fill_under_curve: false,
        show_peak_hold: false,
        mode: if delta {
            SpectrumViewMode::Delta
        } else {
            SpectrumViewMode::Magnitude
        },
        ..Default::default()
    };
    build_spectrum_scene(&fft, reference.as_ref(), &spec, &mut freq);
    if !delta {
        freq.title = format!(
            "Spectrum · 2048 Hann · {} frames · {:?}",
            data.len(),
            channel
        );
    }
    if let Some(a) = reference.filter(|_| delta) {
        freq.primitives.retain(|p| {
            !matches!(
                p,
                VizPrimitive::Polyline {
                    role: VizRole::DeltaTrace,
                    ..
                }
            )
        });
        let mut points = Vec::new();
        for ((&hz, &b), &a) in fft
            .frequencies_hz()
            .iter()
            .zip(fft.magnitudes_db())
            .zip(&a.magnitudes_db)
        {
            let f = f64::from(hz);
            if f < spec.freq_scale.min_hz() || f > spec.freq_scale.max_hz() {
                continue;
            }
            if a.max(b) <= -110. {
                if points.len() > 1 {
                    freq.push(VizPrimitive::Polyline {
                        points: std::mem::take(&mut points),
                        role: VizRole::DeltaTrace,
                        stroke_width: 1.5,
                    });
                }
                points.clear();
            } else {
                points.push(VizPoint::new(
                    spec.freq_scale.hz_to_norm(f),
                    1. - spec.delta_scale.db_to_norm(f64::from(b - a)),
                ));
            }
        }
        if points.len() > 1 {
            freq.push(VizPrimitive::Polyline {
                points,
                role: VizRole::DeltaTrace,
                stroke_width: 1.5,
            });
        }
    }
    let reference = match &settings.reference {
        Some(_) if channel != settings.pinned_channel => {
            "A incompatible · different channel".into()
        }
        Some(a) if a.rate != rate => "A incompatible · different sample rate".into(),
        Some(a) => format!(
            "A · {} · {:?}{}",
            a.label,
            settings.pinned,
            if a.sample == clip.sample && a.source == clip.source {
                ""
            } else {
                " · source or key changed"
            }
        ),
        None => "No reference".into(),
    };
    let status = format!(
        "{} · {} · {} Hz · {:.2} s{}{}",
        if clip.state == Phase::Render {
            "Render".into()
        } else if settings.frozen.is_some() {
            "Freeze".into()
        } else {
            format!("{:?}", clip.state)
        },
        clip.label,
        rate.as_u32(),
        clip.samples.len() as f32 / rate.as_f32(),
        if clip.truncated { " · truncated" } else { "" },
        if clip.missed.as_u64() > 0 {
            format!(" · gap ({} lost)", clip.missed.as_u64())
        } else {
            String::new()
        }
    );
    let status = if let Some(range) = &settings.range {
        format!(
            "{:.3}–{:.3} s · {status}",
            range.start as f64 / rate.as_f64(),
            range.end as f64 / rate.as_f64()
        )
    } else {
        status
    };
    let shown = settings.range.clone().unwrap_or(0..clip.samples.len());
    let control = (clip.samples.get(shown))
        .filter(|_| clip.control())
        .and_then(|samples| readings::Control::new(samples, rate.as_f64()));
    let details = control.map_or_else(
        || {
            format!(
                "{:?} · {:?} · Peak {:.1} / {:.1} dBFS · RMS {:.1} / {:.1} dBFS · {reference}",
                settings.position,
                channel,
                reading.peak_db[0],
                reading.peak_db[1],
                reading.rms_db[0],
                reading.rms_db[1]
            )
        },
        |control| format!("{} · {reference}", control.text()),
    );
    Ok(View {
        status_target: None,
        position: settings.position,
        channel,
        inspection: detail::Selection::new(&clip, settings),
        reference: None,
        targets: Arc::default(),
        clip: Some(clip),

        scenes: vec![time, freq],
        status,
        details,
        against: detail::Selection::reference(settings),
        has_reference: settings
            .reference
            .as_ref()
            .is_some_and(|r| r.rate == rate && channel == settings.pinned_channel),
    })
}
