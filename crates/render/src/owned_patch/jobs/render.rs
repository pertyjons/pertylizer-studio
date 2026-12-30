//! Renders an arrangement offline.
use super::*;
mod tap;

fn start_exact(
    program: &NativeProgram,
    host: HostProfile,
    transfers: SessionTransferLimits,
) -> std::result::Result<(SessionControl, SessionAudio), JobError> {
    let (mut control, mut audio) = SessionControl::prepare_exact(
        std::sync::Arc::clone(program.shared_plan()),
        program.notes().stream().clone(),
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

/// What one pass of the arrangement gave.
pub(super) struct Rendered {
    pub(super) samples: Vec<f32>,
    /// What it plays without, or none when everything plays.
    pub(super) missing: Option<String>,
}

/// Renders the arrangement, or one signal of it, to stereo. Calls `keep_going` with the
/// percent that is done, and returns `None` when it answers no.
pub(super) fn render(
    snapshot: &ProjectSnapshot,
    host: HostProfile,
    options: &RenderRequest,
    target: Option<&ObservationTarget>,
    keep_going: impl Fn(u8) -> bool,
) -> std::result::Result<Option<Rendered>, JobError> {
    let count = usize::try_from(options.frames.as_u64())
        .ok()
        .and_then(|frames| frames.checked_mul(2))
        .ok_or(JobError::Limit("offline samples"))?;
    let placements = selected_sources(snapshot, options)?;
    if !keep_going(0) {
        return Ok(None);
    }
    let program = compile(snapshot, &placements, host, options.limits, options.mix)
        .map_err(|fault| grid_refusal::compilation(snapshot, &fault))?;
    if !keep_going(0) {
        return Ok(None);
    }
    let (_control, mut audio) = start_exact(&program, host, options.transfers)?;
    let mut tap = target
        .map(|target| tap::Tap::prepare(snapshot, &program, &host, target))
        .transpose()?;
    let mut samples = Vec::new();
    samples.try_reserve_exact(count).map_err(preparation)?;
    let mut buffer = [0.; 512];
    while samples.len() < count {
        let percent = u8::try_from(samples.len().saturating_mul(100) / count).unwrap_or(100);
        if !keep_going(percent) {
            return Ok(None);
        }
        let n = (count - samples.len()).min(buffer.len());
        match &mut tap {
            Some(tap) => tap.render(&mut audio, &mut buffer[..n])?,
            None => render_block(&mut audio, &mut buffer[..n])?,
        }
        samples.extend_from_slice(&buffer[..n]);
    }
    Ok(Some(Rendered {
        samples,
        missing: missing(program.dispositions()),
    }))
}
