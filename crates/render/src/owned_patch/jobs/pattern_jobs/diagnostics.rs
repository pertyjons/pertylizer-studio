//! Bounds the playback diagnostics kept in a result.
use super::*;

/// Exact heap byte capacity owned by one [`PatternPlaybackDiagnostic`] (`JOB-INV-019`).
/// Exhaustively matched so adding a new heap-bearing variant cannot bypass accounting.
pub(crate) fn playback_diagnostic_heap_capacity(diag: &PatternPlaybackDiagnostic) -> usize {
    match diag {
        PatternPlaybackDiagnostic::ScriptDiagnostic(d) => d.diagnostic.message.capacity(),
        PatternPlaybackDiagnostic::PassPreparationFailed { message, .. } => message.capacity(),
        PatternPlaybackDiagnostic::SilentVelocity { .. }
        | PatternPlaybackDiagnostic::ZeroDuration { .. }
        | PatternPlaybackDiagnostic::CollapsedToZeroFrames { .. }
        | PatternPlaybackDiagnostic::ImplicitDurationUntilLoopEnd { .. }
        | PatternPlaybackDiagnostic::OutsideLoopWindow { .. }
        | PatternPlaybackDiagnostic::KeyOutsideInstrumentRange { .. }
        | PatternPlaybackDiagnostic::TransposedKeyOutOfRange { .. }
        | PatternPlaybackDiagnostic::PitchReachesNyquist { .. }
        | PatternPlaybackDiagnostic::OverhangClippedAtLoopEnd { .. }
        | PatternPlaybackDiagnostic::RetriggerWithinQuantum { .. }
        | PatternPlaybackDiagnostic::NoteStreamRejected { .. }
        | PatternPlaybackDiagnostic::ScriptRejections { .. }
        | PatternPlaybackDiagnostic::InvalidArticulation { .. } => 0,
    }
}

/// Exact UTF-8 text byte length owned by one [`PatternPlaybackDiagnostic`] (`MCP-INV-003`).
pub(crate) fn playback_diagnostic_text_len(diag: &PatternPlaybackDiagnostic) -> usize {
    match diag {
        PatternPlaybackDiagnostic::ScriptDiagnostic(d) => d.diagnostic.message.len(),
        PatternPlaybackDiagnostic::PassPreparationFailed { message, .. } => message.len(),
        PatternPlaybackDiagnostic::SilentVelocity { .. }
        | PatternPlaybackDiagnostic::ZeroDuration { .. }
        | PatternPlaybackDiagnostic::CollapsedToZeroFrames { .. }
        | PatternPlaybackDiagnostic::ImplicitDurationUntilLoopEnd { .. }
        | PatternPlaybackDiagnostic::OutsideLoopWindow { .. }
        | PatternPlaybackDiagnostic::KeyOutsideInstrumentRange { .. }
        | PatternPlaybackDiagnostic::TransposedKeyOutOfRange { .. }
        | PatternPlaybackDiagnostic::PitchReachesNyquist { .. }
        | PatternPlaybackDiagnostic::OverhangClippedAtLoopEnd { .. }
        | PatternPlaybackDiagnostic::RetriggerWithinQuantum { .. }
        | PatternPlaybackDiagnostic::NoteStreamRejected { .. }
        | PatternPlaybackDiagnostic::ScriptRejections { .. }
        | PatternPlaybackDiagnostic::InvalidArticulation { .. } => 0,
    }
}

fn shrink_diagnostic_strings(diag: &mut PatternPlaybackDiagnostic) {
    match diag {
        PatternPlaybackDiagnostic::ScriptDiagnostic(d) => d.diagnostic.message.shrink_to_fit(),
        PatternPlaybackDiagnostic::PassPreparationFailed { message, .. } => message.shrink_to_fit(),
        PatternPlaybackDiagnostic::SilentVelocity { .. }
        | PatternPlaybackDiagnostic::ZeroDuration { .. }
        | PatternPlaybackDiagnostic::CollapsedToZeroFrames { .. }
        | PatternPlaybackDiagnostic::ImplicitDurationUntilLoopEnd { .. }
        | PatternPlaybackDiagnostic::OutsideLoopWindow { .. }
        | PatternPlaybackDiagnostic::KeyOutsideInstrumentRange { .. }
        | PatternPlaybackDiagnostic::TransposedKeyOutOfRange { .. }
        | PatternPlaybackDiagnostic::PitchReachesNyquist { .. }
        | PatternPlaybackDiagnostic::OverhangClippedAtLoopEnd { .. }
        | PatternPlaybackDiagnostic::RetriggerWithinQuantum { .. }
        | PatternPlaybackDiagnostic::NoteStreamRejected { .. }
        | PatternPlaybackDiagnostic::ScriptRejections { .. }
        | PatternPlaybackDiagnostic::InvalidArticulation { .. } => {}
    }
}

pub(super) fn push_bounded_playback_diagnostics(
    dst: &mut Vec<PatternPlaybackDiagnostic>,
    total_text_bytes: &mut usize,
    incoming: &[PatternPlaybackDiagnostic],
) -> Result<(), JobError> {
    let needed = dst
        .len()
        .checked_add(incoming.len())
        .ok_or(JobError::Limit("pattern playback diagnostics"))?;
    if needed > MAX_PATTERN_JOB_DIAGNOSTICS {
        return Err(JobError::Limit("pattern playback diagnostics"));
    }
    if dst.capacity() < needed {
        dst.try_reserve_exact(incoming.len()).map_err(preparation)?;
        if dst.capacity() > MAX_PATTERN_JOB_DIAGNOSTICS {
            return Err(JobError::Limit("pattern playback diagnostics"));
        }
    }
    for diag in incoming {
        let mut owned = diag.clone();
        shrink_diagnostic_strings(&mut owned);
        *total_text_bytes = total_text_bytes
            .checked_add(playback_diagnostic_heap_capacity(&owned))
            .ok_or(JobError::Limit("pattern playback diagnostic text bytes"))?;
        if *total_text_bytes > MAX_PATTERN_JOB_DIAGNOSTIC_TEXT_BYTES {
            return Err(JobError::Limit("pattern playback diagnostic text bytes"));
        }
        dst.push(owned);
    }
    Ok(())
}
