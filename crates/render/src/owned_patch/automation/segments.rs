//! Expands lanes into sampled segments.
use super::*;

fn effective_clip_span(
    start: SongTick,
    clip_len: u64,
    placed_span: u64,
    loop_mode: LoopMode,
    stop_tick: Option<SongTick>,
) -> u64 {
    let mut max_offset = match loop_mode {
        LoopMode::Clip => placed_span.min(clip_len),
        LoopMode::Repeat => placed_span,
    };
    if let Some(stop) = stop_tick {
        if start.as_u64() >= stop.as_u64() {
            return 0;
        }
        max_offset = max_offset.min(stop.as_u64() - start.as_u64());
    }
    max_offset
}

#[derive(Clone, Copy)]
pub(super) struct AutomationSegment {
    /// Original unclipped segment start tick (curve evaluation domain start).
    pub(super) orig_start_tick: SongTick,
    /// Original unclipped segment end tick (curve evaluation domain end).
    pub(super) orig_end_tick: SongTick,
    /// Clipped emission end tick (`<= orig_end_tick`), bounded by cycle/stop limits.
    pub(super) emit_end_tick: SongTick,
    pub(super) start_val: f32,
    pub(super) end_val: f32,
    pub(super) curve: AutomationCurve,
    /// Emit an explicit event at `emit_end_tick` (for clipped mid-segment endpoints).
    pub(super) emit_end: bool,
}

#[derive(Clone, Copy)]
pub(super) struct ExpandedLane {
    pub(super) slot_start: usize,
    pub(super) slot_len: usize,
    pub(super) seg_start: usize,
    pub(super) seg_len: usize,
    pub(super) phase_bucket: u64,
}

#[derive(Clone, Copy)]
pub(super) struct ClipWindow {
    pub(super) start: SongTick,
    pub(super) clip_len: u64,
    pub(super) placed_span: u64,
    pub(super) loop_mode: LoopMode,
    pub(super) stop_tick: Option<SongTick>,
}

pub(super) fn expand_absolute_segments(
    points: &[AutomationPoint],
    out: &mut Vec<AutomationSegment>,
    limit: ExactNoteEventCount,
) -> Result<usize> {
    let start_len = out.len();
    for (idx, pt) in points.iter().enumerate() {
        let start_val = pt.value.as_normalized().as_f32();
        let seg = if let Some(next) = points.get(idx + 1) {
            AutomationSegment {
                orig_start_tick: pt.at,
                orig_end_tick: next.at,
                emit_end_tick: next.at,
                start_val,
                end_val: next.value.as_normalized().as_f32(),
                curve: pt.curve,
                emit_end: false,
            }
        } else {
            AutomationSegment {
                orig_start_tick: pt.at,
                orig_end_tick: pt.at,
                emit_end_tick: pt.at,
                start_val,
                end_val: start_val,
                curve: AutomationCurve::Step,
                emit_end: false,
            }
        };
        push(out, seg, limit)?;
    }
    Ok(out.len() - start_len)
}

pub(super) fn expand_clip_segments(
    lane: &ClipLane,
    window: ClipWindow,
    out: &mut Vec<AutomationSegment>,
    limit: ExactNoteEventCount,
) -> Result<usize> {
    let ClipWindow {
        start,
        clip_len,
        placed_span,
        loop_mode,
        stop_tick,
    } = window;
    if lane.points.is_empty() || placed_span == 0 || clip_len == 0 {
        return Ok(0);
    }
    let max_offset = effective_clip_span(start, clip_len, placed_span, loop_mode, stop_tick);
    if max_offset == 0 {
        return Ok(0);
    }
    if lane
        .points
        .first()
        .is_some_and(|first| first.at.as_u64() > clip_len)
    {
        // No repeat reaches a point, so a long placement need not be walked.
        return Ok(0);
    }
    let start_len = out.len();
    let mut cycle_start = 0_u64;
    while cycle_start < max_offset {
        let cycle_limit = (max_offset - cycle_start).min(clip_len);
        let cycle_base = start
            .as_u64()
            .checked_add(cycle_start)
            .ok_or(Fault::Overflow("automation clip tick"))?;
        for (idx, pt) in lane.points.iter().enumerate() {
            let local = pt.at.as_u64();
            if local > cycle_limit {
                break;
            }
            let abs_start = cycle_base
                .checked_add(local)
                .ok_or(Fault::Overflow("automation clip tick"))?;
            let start_val = pt.value.as_normalized().as_f32();
            if local == cycle_limit {
                // Retain the exact boundary point as a Step endpoint so the incoming segment
                // completes its ramp without interpolating across a loop cycle boundary.
                push(
                    out,
                    AutomationSegment {
                        orig_start_tick: SongTick::new(abs_start),
                        orig_end_tick: SongTick::new(abs_start),
                        emit_end_tick: SongTick::new(abs_start),
                        start_val,
                        end_val: start_val,
                        curve: AutomationCurve::Step,
                        emit_end: false,
                    },
                    limit,
                )?;
                break;
            }
            match lane.points.get(idx + 1) {
                None => {
                    // Last point in the cycle holds flat until the cycle boundary; never ramp
                    // across the boundary into the next repeated cycle's first point.
                    push(
                        out,
                        AutomationSegment {
                            orig_start_tick: SongTick::new(abs_start),
                            orig_end_tick: SongTick::new(abs_start),
                            emit_end_tick: SongTick::new(abs_start),
                            start_val,
                            end_val: start_val,
                            curve: AutomationCurve::Step,
                            emit_end: false,
                        },
                        limit,
                    )?;
                }
                Some(next) if next.at.as_u64() > cycle_limit => {
                    // Preserve original unclipped segment extent so nonlinear curves (S-curve,
                    // exponential) keep identical prefix values when truncated.
                    let orig_end = cycle_base
                        .checked_add(next.at.as_u64())
                        .ok_or(Fault::Overflow("automation clip end tick"))?;
                    let emit_end = cycle_base
                        .checked_add(cycle_limit)
                        .ok_or(Fault::Overflow("automation clip end tick"))?;
                    push(
                        out,
                        AutomationSegment {
                            orig_start_tick: SongTick::new(abs_start),
                            orig_end_tick: SongTick::new(orig_end),
                            emit_end_tick: SongTick::new(emit_end),
                            start_val,
                            end_val: next.value.as_normalized().as_f32(),
                            curve: pt.curve,
                            emit_end: true,
                        },
                        limit,
                    )?;
                    break;
                }
                Some(next) => {
                    let abs_end = cycle_base
                        .checked_add(next.at.as_u64())
                        .ok_or(Fault::Overflow("automation clip end tick"))?;
                    push(
                        out,
                        AutomationSegment {
                            orig_start_tick: SongTick::new(abs_start),
                            orig_end_tick: SongTick::new(abs_end),
                            emit_end_tick: SongTick::new(abs_end),
                            start_val,
                            end_val: next.value.as_normalized().as_f32(),
                            curve: pt.curve,
                            emit_end: false,
                        },
                        limit,
                    )?;
                }
            }
        }
        if matches!(loop_mode, LoopMode::Clip) {
            break;
        }
        cycle_start = cycle_start
            .checked_add(clip_len)
            .ok_or(Fault::Overflow("automation loop cycle"))?;
    }
    Ok(out.len() - start_len)
}

pub(super) fn first_staggered_sample(p0: u64, step_frames: u64, phase_frames: u64) -> Option<u64> {
    let rem = p0 % step_frames;
    let delta = if phase_frames > rem {
        phase_frames - rem
    } else {
        (step_frames - rem).checked_add(phase_frames)?
    };
    p0.checked_add(delta)
}

pub(super) fn staggered_sample_count(
    p0: u64,
    end: u64,
    step_frames: u64,
    phase_frames: u64,
) -> u64 {
    let Some(first) = first_staggered_sample(p0, step_frames, phase_frames) else {
        return 0;
    };
    if first >= end {
        return 0;
    }
    ((end - 1 - first) / step_frames) + 1
}

/// A short looping clip can give any number of segments, so their count is limited.
fn push(
    out: &mut Vec<AutomationSegment>,
    segment: AutomationSegment,
    limit: ExactNoteEventCount,
) -> Result<()> {
    if out.len() >= limit.get() {
        return Err(Fault::AutomationEvents { limit });
    }
    out.push(segment);
    Ok(())
}
