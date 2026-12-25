//! Analyzes and draws patterns.
use super::*;

struct SyncRenderedPatternPcm {
    pcm: Vec<f32>,
    rendered_frames: usize,
    pcm_digest: OutputDigest,
    playback_diagnostics: Vec<PatternPlaybackDiagnostic>,
    render_event_diagnostic_count: usize,
}

fn render_pattern_pcm(
    snapshot: &ProjectSnapshot,
    pattern: PatternId,
    instrument: InstrumentId,
    sample_rate: DeviceSampleRate,
    max_frames: RenderFrameLimit,
) -> Result<SyncRenderedPatternPcm, ServiceError> {
    let mut player =
        PatternLoopPlayback::prepare_pattern(snapshot, pattern, instrument, sample_rate)
            .map_err(|err| ServiceError::Execution(bounded_error_text(err.to_string())))?;
    let mut diagnostics = player.diagnostics().to_vec();
    let loop_frames = usize::try_from(player.clock().loop_frames().as_u64()).map_err(|_| {
        ServiceError::Execution(bounded_error_text("pattern loop frame count exceeds usize"))
    })?;
    let frames = loop_frames.min(max_frames.get());
    let mut pcm = vec![0.0f32; frames * 2];
    let mut offset = 0usize;
    let block_frames = 512usize;
    let mut event_diag_count = 0usize;
    while offset < frames {
        let chunk = (frames - offset).min(block_frames);
        let slice = &mut pcm[offset * 2..(offset + chunk) * 2];
        let progress = player
            .render(slice)
            .map_err(|err| ServiceError::Execution(bounded_error_text(err.to_string())))?;
        event_diag_count = event_diag_count.saturating_add(progress.event_diagnostics.len());
        diagnostics.extend(progress.pass_diagnostics);
        offset += chunk;
    }
    player
        .interrupt()
        .map_err(|err| ServiceError::Execution(bounded_error_text(err.to_string())))?;
    let mut hasher = Sha256::new();
    for sample in &pcm {
        hasher.update(sample.to_le_bytes());
    }
    let digest = OutputDigest::from_sha256(hasher.finalize().into());
    Ok(SyncRenderedPatternPcm {
        pcm,
        rendered_frames: frames,
        pcm_digest: digest,
        playback_diagnostics: diagnostics,
        render_event_diagnostic_count: event_diag_count,
    })
}

pub(super) fn execute_analyze_pattern(
    snapshot: &ProjectSnapshot,
    expected: ExpectedRevision,
    pattern: PatternId,
) -> Result<PatternAnalysisReport, ServiceError> {
    let revision = check_revision(snapshot, expected)?;
    let symbolic = analyze_pattern(
        snapshot,
        pattern,
        SymbolicLimits {
            notes: AuthoredNoteCount::new(MAX_SYMBOLIC_NOTES),
        },
    )
    .map_err(|err| ServiceError::Execution(bounded_error_text(err.to_string())))?;
    let doc = snapshot.document().data();
    let pat = doc
        .patterns
        .iter()
        .find(|p| p.id == pattern)
        .ok_or_else(|| ServiceError::Execution(bounded_error_text("unknown pattern")))?;
    let window = PatternLoopWindow::full_pattern(pat.length);
    let (source_limits, clock_limits) = offline_export::pattern_source_limits()
        .map_err(|e| ServiceError::Execution(bounded_error_text(e.to_string())))?;
    let req = PatternSourceRequest::new(
        pattern,
        SongTick::new(0),
        TransportPass::new(0),
        window.start(),
        window.end(),
        window.end(),
    )
    .map_err(|e| ServiceError::Execution(bounded_error_text(e.to_string())))?;
    let prepared = snapshot
        .prepare_pattern_source(req, source_limits, clock_limits)
        .map_err(|e| ServiceError::Execution(bounded_error_text(e.to_string())))?;
    let mut realized_interval_count = 0usize;
    let mut suppressed_count = 0usize;
    for disp in prepared.dispositions() {
        match disp {
            perty_project::note_intervals::NoteIntervalDisposition::Interval(_) => {
                realized_interval_count += 1;
            }
            perty_project::note_intervals::NoteIntervalDisposition::Suppressed(_) => {
                suppressed_count += 1;
            }
        }
    }
    Ok(PatternAnalysisReport {
        document: DocumentHandle::from_revision(revision),
        revision,
        pattern,
        symbolic,
        realized_interval_count: EntityCount::new(realized_interval_count),
        suppressed_count: EntityCount::new(suppressed_count),
        stream_rejection_count: EntityCount::new(prepared.stream_rejections().len()),
        script_rejection_count: EntityCount::new(prepared.script_rejections().get()),
        script_diagnostic_count: EntityCount::new(prepared.diagnostics().len()),
    })
}

pub(super) fn execute_analyze_pattern_audio(
    snapshot: &ProjectSnapshot,
    expected: ExpectedRevision,
    pattern: PatternId,
    instrument: InstrumentId,
    sample_rate: DeviceSampleRate,
    frames: RenderFrameLimit,
) -> Result<PatternAudioMeasurement, ServiceError> {
    let revision = check_revision(snapshot, expected)?;
    let rendered = render_pattern_pcm(snapshot, pattern, instrument, sample_rate, frames)?;
    let measurements = pattern_jobs::measure_pattern_pcm(&rendered.pcm, sample_rate)
        .map_err(|e| ServiceError::Execution(bounded_error_text(e.to_string())))?;
    let requested_frames = FrameCount::new(u64::try_from(frames.get()).map_err(|_| {
        ServiceError::Execution(bounded_error_text("requested frame count overflow"))
    })?);
    let rendered_frames =
        FrameCount::new(u64::try_from(rendered.rendered_frames).map_err(|_| {
            ServiceError::Execution(bounded_error_text("rendered frame count overflow"))
        })?);

    Ok(PatternAudioMeasurement {
        document: DocumentHandle::from_revision(revision),
        revision,
        pattern,
        instrument,
        sample_rate,
        requested_frames,
        rendered_frames,
        pcm_digest: rendered.pcm_digest,
        level: measurements.level,
        stereo: measurements.stereo,
        dominant_frequency: measurements.dominant_frequency,
        estimated_pitch: measurements.estimated_pitch,
        playback_diagnostics: rendered.playback_diagnostics,
        render_event_diagnostic_count: EntityCount::new(rendered.render_event_diagnostic_count),
    })
}

pub(super) fn execute_render_pattern_svg(
    snapshot: &ProjectSnapshot,
    expected: ExpectedRevision,
    pattern: PatternId,
    instrument: InstrumentId,
    sample_rate: DeviceSampleRate,
    frames: RenderFrameLimit,
    view: PatternVizView,
) -> Result<PatternSvgArtifact, ServiceError> {
    let revision = check_revision(snapshot, expected)?;
    let rendered = render_pattern_pcm(snapshot, pattern, instrument, sample_rate, frames)?;
    let svg = pattern_jobs::render_pattern_svg_from_pcm(
        &rendered.pcm,
        rendered.rendered_frames,
        sample_rate,
        view,
    )
    .map_err(|e| ServiceError::Execution(bounded_error_text(e.to_string())))?;
    let requested_frames = FrameCount::new(u64::try_from(frames.get()).map_err(|_| {
        ServiceError::Execution(bounded_error_text("requested frame count overflow"))
    })?);
    let rendered_frames =
        FrameCount::new(u64::try_from(rendered.rendered_frames).map_err(|_| {
            ServiceError::Execution(bounded_error_text("rendered frame count overflow"))
        })?);
    Ok(PatternSvgArtifact {
        document: DocumentHandle::from_revision(revision),
        revision,
        pattern,
        instrument,
        sample_rate,
        view,
        requested_frames,
        rendered_frames,
        pcm_digest: rendered.pcm_digest,
        svg,
    })
}
