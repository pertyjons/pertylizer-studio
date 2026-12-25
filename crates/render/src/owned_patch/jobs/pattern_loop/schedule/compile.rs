//! Expands a pattern into timed edges.
use super::*;

pub(in super::super) struct ScheduleContext<'a> {
    pub(in super::super) pattern: PatternId,
    pub(in super::super) clock: &'a LoopClock,
    pub(in super::super) limits: &'a NativeLimits,
    pub(in super::super) range: KeyRange,
    pub(in super::super) transpose: Semitones,
    pub(in super::super) tuning: &'a perty_engine::tuning::PreparedTuning,
    pub(in super::super) sample_rate: SampleRate,
}

pub(in super::super) fn compile_overlay_only_schedule(
    clock: &LoopClock,
    range: KeyRange,
    transpose: Semitones,
    tuning: &perty_engine::tuning::PreparedTuning,
    overlays: &BTreeMap<OverlayTakeId, Vec<OverlayNote>>,
    pass_error: PatternPlaybackDiagnostic,
) -> Result<CompiledSchedule, JobError> {
    let mut intervals = Vec::new();
    let mut diagnostics = vec![pass_error];
    let mut tie_order = 0usize;
    append_overlay_intervals_with(
        clock,
        range,
        transpose,
        tuning,
        overlays,
        &mut intervals,
        &mut diagnostics,
        &mut tie_order,
    )?;
    Ok(finalize_schedule_with(clock, intervals, diagnostics))
}

pub(in super::super) fn compile_schedule(
    ctx: &ScheduleContext<'_>,
    snapshot: &ProjectSnapshot,
    pass: LoopPassIndex,
    overlays: &BTreeMap<OverlayTakeId, Vec<OverlayNote>>,
) -> Result<CompiledSchedule, JobError> {
    let mut intervals = Vec::new();
    let mut diagnostics = Vec::new();

    let window = ctx.clock.window();
    let mut tie_order = 0usize;

    let request = PatternSourceRequest::new(
        ctx.pattern,
        ctx.clock.anchor(),
        TransportPass::new(pass.as_u64()),
        window.start(),
        window.end(),
        window.end(),
    )
    .map_err(preparation)?;
    let prepared = snapshot
        .prepare_pattern_source(request, ctx.limits.source, ctx.limits.clock)
        .map_err(|error| note_refusal::pattern(snapshot, ctx.pattern, &error))?;

    for diag in prepared.diagnostics() {
        diagnostics.push(PatternPlaybackDiagnostic::ScriptDiagnostic(diag.clone()));
    }
    if prepared.script_rejections().get() > 0 {
        diagnostics.push(PatternPlaybackDiagnostic::ScriptRejections {
            count: prepared.script_rejections(),
        });
    }
    for rejection in prepared.stream_rejections() {
        let note = origin_note_id(rejection.occurrence().origin());
        diagnostics.push(PatternPlaybackDiagnostic::NoteStreamRejected {
            note,
            tick: rejection.onset(),
            boundary: rejection.boundary(),
        });
    }

    let mut reported_invalid_articulation: BTreeSet<(Option<NoteId>, ArticulationRejectionReason)> =
        BTreeSet::new();
    for disposition in prepared.dispositions() {
        match disposition {
            NoteIntervalDisposition::Suppressed(suppressed) => {
                let note = origin_note_id(suppressed.shaped_intent().occurrence().origin());
                match suppressed.reason() {
                    NoteIntervalSuppression::ZeroDuration => {
                        diagnostics.push(PatternPlaybackDiagnostic::ZeroDuration { note });
                    }
                    NoteIntervalSuppression::OutsideSelection => {
                        let onset = suppressed.shaped_intent().onset();
                        if let Ok(tick) = u64::try_from(onset.get()) {
                            diagnostics.push(PatternPlaybackDiagnostic::OutsideLoopWindow {
                                note,
                                start: ClipTick::new(tick),
                            });
                        } else {
                            diagnostics.push(PatternPlaybackDiagnostic::NoteStreamRejected {
                                note,
                                tick: onset,
                                boundary: NoteStreamBoundary::Output,
                            });
                        }
                    }
                }
            }
            NoteIntervalDisposition::Interval(interval) => {
                let note = origin_note_id(interval.occurrence().origin());
                let Some(velocity) =
                    MidiVelocityByte::from_note_velocity(interval.velocity().as_velocity())
                else {
                    diagnostics.push(PatternPlaybackDiagnostic::SilentVelocity { note });
                    continue;
                };
                let mapped = match mapped_key_for_note(
                    interval.pitch(),
                    ctx.range,
                    ctx.transpose,
                    ctx.tuning,
                    ctx.clock.rate(),
                    note,
                ) {
                    Ok(mapped) => mapped,
                    Err(diag) => {
                        diagnostics.push(diag);
                        continue;
                    }
                };
                let articulation =
                    match sources::build_note_articulation(interval, None, ctx.transpose) {
                        Ok(articulation) => {
                            if let Err(err) = PreparedVoiceArticulation::prepare(
                                articulation,
                                mapped,
                                Some(ctx.tuning),
                                ctx.sample_rate,
                            ) {
                                let reason =
                                    ArticulationRejectionReason::from_articulation_error(err);
                                if reported_invalid_articulation.insert((note, reason)) {
                                    diagnostics.push(
                                        PatternPlaybackDiagnostic::InvalidArticulation {
                                            note,
                                            reason,
                                        },
                                    );
                                }
                                continue;
                            }
                            articulation
                        }
                        Err(err) => {
                            let reason = ArticulationRejectionReason::from_mapping_error(&err);
                            if reported_invalid_articulation.insert((note, reason)) {
                                diagnostics.push(PatternPlaybackDiagnostic::InvalidArticulation {
                                    note,
                                    reason,
                                });
                            }
                            continue;
                        }
                    };
                let start_u64 = u64::try_from(interval.start().as_local_tick().get())
                    .map_err(|_| preparation("Prepared interval start lies outside u64"))?;
                let end_u64 = u64::try_from(interval.end().as_local_tick().get())
                    .map_err(|_| preparation("Prepared interval end lies outside u64"))?;
                let start_tick = ClipTick::new(start_u64);
                let end_tick = ClipTick::new(end_u64);
                match interval.release() {
                    NoteIntervalRelease::Natural => {}
                    NoteIntervalRelease::ReleaseBoundary => {
                        let authored_end = interval
                            .shaped_intent()
                            .duration()
                            .as_optional_span()
                            .map_or(end_tick, |span| {
                                ClipTick::new(start_u64.saturating_add(span.as_u64()))
                            });
                        diagnostics.push(PatternPlaybackDiagnostic::OverhangClippedAtLoopEnd {
                            note,
                            authored_end,
                            playback_end: end_tick,
                        });
                    }
                    NoteIntervalRelease::UntilBoundary => {
                        diagnostics.push(PatternPlaybackDiagnostic::ImplicitDurationUntilLoopEnd {
                            note,
                            end: end_tick,
                        });
                    }
                }
                let start_frame = ctx.clock.tick_to_frame(start_tick)?;
                let end_frame = ctx.clock.tick_to_frame(end_tick)?;
                if end_frame <= start_frame {
                    diagnostics.push(PatternPlaybackDiagnostic::CollapsedToZeroFrames {
                        note,
                        start: start_tick,
                        end: end_tick,
                    });
                    continue;
                }
                intervals.push(CompiledInterval {
                    occurrence: Some(interval.occurrence().clone()),
                    overlay_id: None,
                    mapped_key: mapped,
                    start_frame,
                    end_frame,
                    velocity,
                    articulation,
                    tie_order,
                });
                tie_order += 1;
            }
        }
    }

    append_overlay_intervals_with(
        ctx.clock,
        ctx.range,
        ctx.transpose,
        ctx.tuning,
        overlays,
        &mut intervals,
        &mut diagnostics,
        &mut tie_order,
    )?;
    Ok(finalize_schedule_with(ctx.clock, intervals, diagnostics))
}

#[allow(clippy::too_many_arguments)]
fn append_overlay_intervals_with(
    clock: &LoopClock,
    range: KeyRange,
    transpose: Semitones,
    tuning: &perty_engine::tuning::PreparedTuning,
    overlays: &BTreeMap<OverlayTakeId, Vec<OverlayNote>>,
    intervals: &mut Vec<CompiledInterval>,
    diagnostics: &mut Vec<PatternPlaybackDiagnostic>,
    tie_order: &mut usize,
) -> Result<(), JobError> {
    let window = clock.window();
    for (&overlay_id, overlay_notes) in overlays {
        for note in overlay_notes {
            let Some(velocity) = MidiVelocityByte::from_note_velocity(note.velocity) else {
                diagnostics.push(PatternPlaybackDiagnostic::SilentVelocity { note: None });
                continue;
            };
            if note.start < window.start() || note.start >= window.end() {
                diagnostics.push(PatternPlaybackDiagnostic::OutsideLoopWindow {
                    note: None,
                    start: note.start,
                });
                continue;
            }
            let mapped =
                match mapped_key_for_note(note.pitch, range, transpose, tuning, clock.rate(), None)
                {
                    Ok(mapped) => mapped,
                    Err(diag) => {
                        diagnostics.push(diag);
                        continue;
                    }
                };
            if note.duration.as_u64() == 0 {
                diagnostics.push(PatternPlaybackDiagnostic::ZeroDuration { note: None });
                continue;
            }
            let authored_end =
                ClipTick::new(note.start.as_u64().saturating_add(note.duration.as_u64()));
            let clamped_end = if authored_end > window.end() {
                diagnostics.push(PatternPlaybackDiagnostic::OverhangClippedAtLoopEnd {
                    note: None,
                    authored_end,
                    playback_end: window.end(),
                });
                window.end()
            } else {
                authored_end
            };
            let start_frame = clock.tick_to_frame(note.start)?;
            let end_frame = clock.tick_to_frame(clamped_end)?;
            if end_frame <= start_frame {
                diagnostics.push(PatternPlaybackDiagnostic::CollapsedToZeroFrames {
                    note: None,
                    start: note.start,
                    end: clamped_end,
                });
                continue;
            }
            intervals.push(CompiledInterval {
                occurrence: None,
                overlay_id: Some(overlay_id),
                mapped_key: mapped,
                start_frame,
                end_frame,
                velocity,
                articulation: NoteArticulation::NONE,
                tie_order: *tie_order,
            });
            *tie_order += 1;
        }
    }
    Ok(())
}

fn finalize_schedule_with(
    clock: &LoopClock,
    intervals: Vec<CompiledInterval>,
    mut diagnostics: Vec<PatternPlaybackDiagnostic>,
) -> CompiledSchedule {
    let loop_len = clock.loop_frames();
    let mut edges = Vec::new();
    let mut by_key: BTreeMap<MidiNote, Vec<(FrameCount, FrameCount)>> = BTreeMap::new();
    for interval in &intervals {
        by_key
            .entry(interval.mapped_key)
            .or_default()
            .push((interval.start_frame, interval.end_frame));
    }
    let quantum = FrameCount::new(u64::from(QUANTUM_FRAMES));
    for (pitch, mut spans) in by_key {
        spans.sort_by_key(|&(start, end)| (start, end));
        for pair in spans.windows(2) {
            let (_, prev_end) = pair[0];
            let (next_start, _) = pair[1];
            if next_start >= prev_end {
                let gap = FrameCount::new(next_start.as_u64() - prev_end.as_u64());
                if gap < quantum {
                    diagnostics.push(PatternPlaybackDiagnostic::RetriggerWithinQuantum {
                        pitch,
                        gap_frames: gap,
                        across_wrap: false,
                    });
                }
            }
        }
        if let (Some(&(first_start, _)), Some(&(_, last_end))) = (spans.first(), spans.last()) {
            let wrap_gap = FrameCount::new(
                loop_len
                    .as_u64()
                    .saturating_sub(last_end.as_u64())
                    .saturating_add(first_start.as_u64()),
            );
            if wrap_gap < quantum {
                diagnostics.push(PatternPlaybackDiagnostic::RetriggerWithinQuantum {
                    pitch,
                    gap_frames: wrap_gap,
                    across_wrap: true,
                });
            }
        }
    }

    for interval in &intervals {
        edges.push(ScheduledEdge {
            frame: interval.start_frame,
            is_note_on: true,
            mapped_key: interval.mapped_key,
            start_frame: interval.start_frame,
            end_frame: interval.end_frame,
            velocity: interval.velocity,
            articulation: interval.articulation,
            tie_order: interval.tie_order,
        });
        edges.push(ScheduledEdge {
            frame: interval.end_frame,
            is_note_on: false,
            mapped_key: interval.mapped_key,
            start_frame: interval.start_frame,
            end_frame: interval.end_frame,
            velocity: interval.velocity,
            articulation: NoteArticulation::NONE,
            tie_order: interval.tie_order,
        });
    }
    edges.sort_by_key(|edge| {
        let rank = if edge.is_note_on && edge.articulation.legato {
            0u8
        } else if !edge.is_note_on {
            1u8
        } else {
            2u8
        };
        (edge.frame, rank, edge.mapped_key, edge.tie_order)
    });
    CompiledSchedule {
        intervals,
        edges,
        diagnostics,
    }
}
