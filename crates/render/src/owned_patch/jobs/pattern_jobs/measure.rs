//! Measures rendered audio.
use super::*;

/// Shared multi-analyzer measurements computed over stereo interleaved PCM.
pub(crate) struct PatternPcmMeasurements {
    pub level: LevelReading,
    pub stereo: StereoMetrics,
    pub dominant_frequency: Option<Hertz>,
    pub estimated_pitch: Option<Hertz>,
}

/// Analyze rendered interleaved stereo PCM with bounded level, stereo, spectrum, and tuner
/// analyzers. Shared between synchronous and asynchronous V2 service paths.
pub(crate) fn measure_pattern_pcm(
    pcm: &[f32],
    sample_rate: DeviceSampleRate,
) -> Result<PatternPcmMeasurements, JobError> {
    measure_pattern_pcm_with_progress(pcm, sample_rate, None)
}

pub(super) fn measure_pattern_pcm_with_progress(
    pcm: &[f32],
    sample_rate: DeviceSampleRate,
    context: Option<&Context>,
) -> Result<PatternPcmMeasurements, JobError> {
    let analysis_err = |error: Box<dyn std::fmt::Display>| JobError::Execution {
        stage: JobStage::Analysis,
        message: error.to_string(),
    };
    let report = |step: usize| -> Result<(), JobError> {
        if let Some(ctx) = context {
            ctx.checkpoint()?;
            ctx.progress(JobProgress {
                stage: JobStage::Analysis,
                unit: WorkUnit::Items,
                completed: WorkCount::new(step),
                total: Some(WorkCount::new(PATTERN_ANALYSIS_STEPS)),
            })?;
        }
        Ok(())
    };

    report(0)?;

    let mut level_meter = LevelMeterAnalyzer::new(LevelMeterConfig::default_for(sample_rate))
        .map_err(|e| analysis_err(Box::new(e)))?;
    level_meter.push_interleaved_stereo(pcm);
    let level = level_meter.reading();
    report(1)?;

    let mut vectorscope = VectorscopeAnalyzer::new(VectorscopeConfig::default())
        .map_err(|e| analysis_err(Box::new(e)))?;
    vectorscope.push_interleaved_stereo(pcm);
    let stereo = vectorscope.metrics();
    report(2)?;

    let mut spectrum = SpectrumAnalyzer::new(SpectrumConfig {
        fft_size: FftSize::N2048,
        window: WindowFunction::Hann,
        ..SpectrumConfig::default_for(sample_rate)
    })
    .map_err(|e| analysis_err(Box::new(e)))?;
    spectrum.push_interleaved_stereo(pcm);
    spectrum.flush();
    let freqs = spectrum.frequencies_hz();
    let mags = spectrum.magnitudes_db();
    let dominant_frequency = mags
        .iter()
        .enumerate()
        .skip(1)
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .and_then(|(bin, &db)| {
            (db > -90.0)
                .then(|| freqs.get(bin).copied())
                .flatten()
                .and_then(|hz| Hertz::new(hz).ok())
        });
    report(3)?;

    let mut tuner = TunerAnalyzer::new(TunerConfig::default_for(sample_rate))
        .map_err(|e| analysis_err(Box::new(e)))?;
    tuner.push_interleaved_stereo(pcm);
    tuner.flush();
    let estimated_pitch = tuner.estimate().map(|est| est.frequency);
    report(4)?;

    Ok(PatternPcmMeasurements {
        level,
        stereo,
        dominant_frequency,
        estimated_pitch,
    })
}
