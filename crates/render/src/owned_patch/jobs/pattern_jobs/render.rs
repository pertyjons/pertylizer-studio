//! Renders pattern audio and images.
use super::*;

pub(super) struct RenderedPatternPcm {
    pub(super) pcm: Vec<f32>,
    pub(super) rendered_frames: usize,
    pub(super) pcm_digest: OutputDigest,
    pub(super) playback_diagnostics: Vec<PatternPlaybackDiagnostic>,
    pub(super) render_event_diagnostic_count: usize,
}

pub(super) fn render_pattern_pcm_cancellable(
    context: &Context,
    snapshot: &ProjectSnapshot,
    pattern: PatternId,
    instrument: InstrumentId,
    sample_rate: DeviceSampleRate,
    max_frames: PatternJobFrameLimit,
    retain_diagnostics: bool,
) -> Result<RenderedPatternPcm, JobError> {
    context.progress(JobProgress {
        stage: JobStage::Preparation,
        unit: WorkUnit::Frames,
        completed: WorkCount::new(0),
        total: None,
    })?;
    context.checkpoint()?;

    let mut player =
        PatternLoopPlayback::prepare_pattern(snapshot, pattern, instrument, sample_rate)
            .map_err(preparation)?;
    let mut playback_diagnostics = Vec::new();
    let mut total_text_bytes = 0usize;
    if retain_diagnostics
        && let Err(err) = push_bounded_playback_diagnostics(
            &mut playback_diagnostics,
            &mut total_text_bytes,
            player.diagnostics(),
        )
    {
        let _ = player.interrupt();
        return Err(err);
    }

    let loop_frames = usize::try_from(player.clock().loop_frames().as_u64())
        .map_err(|_| JobError::Limit("pattern loop frame count"))?;
    let total_frames = loop_frames.min(max_frames.get());
    if total_frames == 0 {
        let _ = player.interrupt();
        return Err(JobError::Preparation(
            "pattern loop rendered zero frames".into(),
        ));
    }
    let sample_count = total_frames
        .checked_mul(2)
        .ok_or(JobError::Limit("pattern PCM sample count"))?;
    let mut pcm = Vec::new();
    pcm.try_reserve_exact(sample_count).map_err(preparation)?;
    pcm.resize(sample_count, 0.0_f32);

    context.progress(JobProgress {
        stage: JobStage::Rendering,
        unit: WorkUnit::Frames,
        completed: WorkCount::new(0),
        total: Some(WorkCount::new(total_frames)),
    })?;

    let mut hasher = Sha256::new();
    let mut completed = 0usize;
    let mut render_event_diagnostic_count = 0usize;
    while completed < total_frames {
        if let Err(err) = context.checkpoint() {
            let _ = player.interrupt();
            return Err(err);
        }
        let chunk = (total_frames - completed).min(RENDER_CHUNK_FRAMES);
        let slice = &mut pcm[completed * 2..(completed + chunk) * 2];
        let progress = match player.render(slice) {
            Ok(progress) => progress,
            Err(error) => {
                let _ = player.interrupt();
                return Err(JobError::Execution {
                    stage: JobStage::Rendering,
                    message: error.to_string(),
                });
            }
        };
        render_event_diagnostic_count =
            render_event_diagnostic_count.saturating_add(progress.event_diagnostics.len());
        if retain_diagnostics
            && !progress.pass_diagnostics.is_empty()
            && let Err(err) = push_bounded_playback_diagnostics(
                &mut playback_diagnostics,
                &mut total_text_bytes,
                &progress.pass_diagnostics,
            )
        {
            let _ = player.interrupt();
            return Err(err);
        }
        for &sample in slice.iter() {
            if !sample.is_finite() {
                let _ = player.interrupt();
                return Err(JobError::Execution {
                    stage: JobStage::Rendering,
                    message: "pattern renderer produced non-finite audio".into(),
                });
            }
            hasher.update(sample.to_le_bytes());
        }
        completed += chunk;
        if let Err(err) = context.progress(JobProgress {
            stage: JobStage::Rendering,
            unit: WorkUnit::Frames,
            completed: WorkCount::new(completed),
            total: Some(WorkCount::new(total_frames)),
        }) {
            let _ = player.interrupt();
            return Err(err);
        }
    }

    player.interrupt().map_err(|error| JobError::Execution {
        stage: JobStage::Rendering,
        message: error.to_string(),
    })?;

    Ok(RenderedPatternPcm {
        pcm,
        rendered_frames: total_frames,
        pcm_digest: OutputDigest::from_sha256(hasher.finalize().into()),
        playback_diagnostics,
        render_event_diagnostic_count,
    })
}

/// Render a deterministic, bounded 2D SVG scene from stereo interleaved PCM.
/// Shared between synchronous and asynchronous V2 service paths.
pub(crate) fn render_pattern_svg_from_pcm(
    pcm: &[f32],
    rendered_frames: usize,
    sample_rate: DeviceSampleRate,
    view: PatternVizView,
) -> Result<String, JobError> {
    let analysis_err = |error: Box<dyn std::fmt::Display>| JobError::Execution {
        stage: JobStage::Analysis,
        message: error.to_string(),
    };
    let mut scene = VizScene::new("Pattern Visualization");
    // Bound visualization density so every built-in view fits comfortably inside
    // `MAX_SVG_JOB_BYTES` and the `MCP-INV-003` 16 KiB reply custody ceiling.
    match view {
        PatternVizView::WaveformOverview => {
            let mipmap = WaveformMipmap::build(pcm, 2).map_err(|e| analysis_err(Box::new(e)))?;
            let target_buckets =
                WaveformBucketCount::new(48).map_err(|e| analysis_err(Box::new(e)))?;
            let spec = WaveformViewSpec {
                channel: WaveformChannel::new(0),
                start_frame: WaveformFrame::new(0),
                end_frame: WaveformFrame::new(rendered_frames),
                target_buckets,
                playhead_frame: None,
                loop_range: None,
            };
            build_waveform_overview_scene(&mipmap, &spec, &mut scene);
        }
        PatternVizView::Spectrum => {
            let mut analyzer = SpectrumAnalyzer::new(SpectrumConfig {
                fft_size: FftSize::N512,
                window: WindowFunction::Hann,
                ..SpectrumConfig::default_for(sample_rate)
            })
            .map_err(|e| analysis_err(Box::new(e)))?;
            analyzer.push_interleaved_stereo(pcm);
            analyzer.flush();
            build_spectrum_scene(&analyzer, None, &SpectrumViewSpec::default(), &mut scene);
        }
        PatternVizView::LevelMeter => {
            let mut meter = LevelMeterAnalyzer::new(LevelMeterConfig::default_for(sample_rate))
                .map_err(|e| analysis_err(Box::new(e)))?;
            meter.push_interleaved_stereo(pcm);
            let reading = meter.reading();
            build_level_meter_scene(&reading, &LevelMeterViewSpec::default(), &mut scene);
        }
        PatternVizView::Vectorscope => {
            let mut scope = VectorscopeAnalyzer::new(VectorscopeConfig {
                max_points: 128,
                ..VectorscopeConfig::default()
            })
            .map_err(|e| analysis_err(Box::new(e)))?;
            scope.push_interleaved_stereo(pcm);
            build_vectorscope_scene(&scope, &VectorscopeViewSpec::default(), &mut scene);
        }
        PatternVizView::Tuner => {
            let mut tuner = TunerAnalyzer::new(TunerConfig::default_for(sample_rate))
                .map_err(|e| analysis_err(Box::new(e)))?;
            tuner.push_interleaved_stereo(pcm);
            tuner.flush();
            build_tuner_scene(tuner.estimate(), &mut scene);
        }
    }
    let mut svg = scene.to_svg(640, 240);
    svg.shrink_to_fit();
    if svg.len() > MAX_SVG_JOB_BYTES || svg.capacity() > MAX_SVG_JOB_BYTES {
        return Err(JobError::Limit("pattern SVG exceeds bounded byte ceiling"));
    }
    Ok(svg)
}
