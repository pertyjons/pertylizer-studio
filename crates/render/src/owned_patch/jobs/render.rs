//! Renders an arrangement offline.
use super::*;

pub(super) fn start_exact(
    program: &NativeProgram,
    host: HostProfile,
    transfers: SessionTransferLimits,
) -> std::result::Result<(SessionControl, SessionAudio), JobError> {
    let (mut control, mut audio) = SessionControl::prepare_exact(
        std::sync::Arc::clone(program.shared_plan()),
        program.notes().stream().try_copy().map_err(preparation)?,
        host,
        transfers,
    )
    .map_err(preparation)?;
    audio
        .enqueue(
            control
                .prepare_play(SampleTime::ZERO)
                .map_err(preparation)?,
        )
        .map_err(|(_, error)| preparation(error))?;
    Ok((control, audio))
}

pub(super) fn render_block(
    audio: &mut SessionAudio,
    block: &mut [f32],
) -> std::result::Result<(), JobError> {
    let frames = block.len() / 2;
    block.fill(f32::NAN);
    audio
        .render(
            AudioBlockMut::new(block, frames, ChannelLayout::Stereo).map_err(|error| {
                JobError::Execution {
                    stage: JobStage::Rendering,
                    message: error.to_string(),
                }
            })?,
        )
        .map_err(|error| JobError::Execution {
            stage: JobStage::Rendering,
            message: error.to_string(),
        })?;
    for sample in block.iter().copied() {
        if !sample.is_finite() {
            return Err(JobError::Execution {
                stage: JobStage::Rendering,
                message: "offline renderer produced non-finite audio".into(),
            });
        }
    }
    Ok(())
}

pub(super) fn run_audio(
    context: &Context,
    options: &NativeJobRequest,
    host: HostProfile,
) -> std::result::Result<NativeAudioResult, JobError> {
    let capture = context.capture()?;
    let JobCapture::Canonical(snapshot) = capture.as_ref() else {
        return Err(JobError::State);
    };
    context.progress(JobProgress {
        stage: JobStage::Preparation,
        unit: WorkUnit::Frames,
        completed: WorkCount::new(0),
        total: Some(WorkCount::new(
            usize::try_from(options.shape.frames().as_u64())
                .map_err(|_| JobError::Limit("offline frame address"))?,
        )),
    })?;
    let requests = selected_sources(snapshot, options)?;
    context.checkpoint()?;
    let program = compile(snapshot, &requests, host, options.limits, options.mix)
        .map_err(|fault| note_refusal::arrangement(snapshot, &fault))?;
    if program.dispositions().len() > options.qualifications.get() {
        return Err(JobError::Limit("native result qualifications"));
    }
    let mut qualifications = Vec::new();
    qualifications
        .try_reserve_exact(program.dispositions().len())
        .map_err(preparation)?;
    if qualifications.capacity() > options.qualifications.get() {
        return Err(JobError::Limit("native result qualifications"));
    }
    qualifications.extend_from_slice(program.dispositions());
    let stop = program
        .notes()
        .projection()
        .tempo_map()
        .position_of(perty_engine::tempo::MusicalTick::new(
            options.source_stop.as_u64(),
        ))
        .map_err(preparation)?;
    if stop.as_u64() < options.shape.frames().as_u64() {
        return Err(JobError::Preparation(
            "offline source stop does not cover requested render".into(),
        ));
    }
    context.checkpoint()?;
    let (control, mut audio) = start_exact(&program, host, options.transfers)?;
    let total = usize::try_from(options.shape.frames().as_u64())
        .map_err(|_| JobError::Limit("offline frame address"))?;
    let mut samples = Vec::new();
    if matches!(
        options.kind,
        AudioJobKind::Render | AudioJobKind::ExportWav | AudioJobKind::ExportNewWav
    ) {
        samples
            .try_reserve_exact(
                total
                    .checked_mul(2)
                    .ok_or(JobError::Limit("offline samples"))?,
            )
            .map_err(preparation)?;
    }
    let mut hash = Sha256::new();
    let mut peak = 0_f64;
    let mut squares = 0_f64;
    let mut sample_count = 0_f64;
    let mut completed = 0;
    let mut buffer = [0_f32; 512];
    context.progress(JobProgress {
        stage: JobStage::Rendering,
        unit: WorkUnit::Frames,
        completed: WorkCount::new(0),
        total: Some(WorkCount::new(total)),
    })?;
    let block_limit = usize::try_from(host.capabilities().maximum_block_size().as_u64())
        .map_err(|_| JobError::Limit("offline block size"))?
        .min(buffer.len() / 2);
    while completed < total {
        context.checkpoint()?;
        let frames = (total - completed).min(block_limit);
        let block = &mut buffer[..frames * 2];
        render_block(&mut audio, block)?;
        for sample in block.iter().copied() {
            hash.update(sample.to_le_bytes());
            let sample = f64::from(sample);
            peak = peak.max(sample.abs());
            squares += sample * sample;
            sample_count += 1.0;
        }
        if matches!(
            options.kind,
            AudioJobKind::Render | AudioJobKind::ExportWav | AudioJobKind::ExportNewWav
        ) {
            samples.extend_from_slice(block);
        }
        completed += frames;
        context.progress(JobProgress {
            stage: JobStage::Rendering,
            unit: WorkUnit::Frames,
            completed: WorkCount::new(completed),
            total: Some(WorkCount::new(total)),
        })?;
        #[cfg(test)]
        if completed == frames && matches!(options.probe, NativeJobProbe::PauseAfterFirstBlock) {
            tests::pause_after_first_block();
        }
    }
    // Cold owners retire outside every DSP call. The registry owns the captured
    // canonical assets independently of this child stream's fresh engine epoch.
    drop(audio);
    drop(control);
    context.checkpoint()?;
    if matches!(options.kind, AudioJobKind::Analyze) {
        context.progress(JobProgress {
            stage: JobStage::Analysis,
            unit: WorkUnit::Frames,
            completed: WorkCount::new(total),
            total: Some(WorkCount::new(total)),
        })?;
    }
    let output = match options.kind {
        AudioJobKind::Render => NativeJobOutput::Render(samples),
        AudioJobKind::ExportWav | AudioJobKind::ExportNewWav => {
            NativeJobOutput::Export(wav::publish(
                context,
                options.shape,
                &samples,
                matches!(options.kind, AudioJobKind::ExportNewWav),
            )?)
        }
        AudioJobKind::Analyze => NativeJobOutput::Analysis {
            peak: SignalMagnitude::new(peak)?,
            rms: SignalMagnitude::new(libm::sqrt(squares / sample_count))?,
        },
    };
    Ok(NativeAudioResult {
        revision: snapshot.revision(),
        renderer: OfflineRenderer::NativeExact,
        shape: options.shape,
        mix: options.mix,
        digest: OutputDigest::from_sha256(hash.finalize().into()),
        qualifications,
        output,
    })
}
