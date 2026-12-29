//! Resolve a loop projection into a commit preview.
use super::*;

/// Explicit synthetic closure provenance recorded when a carry-out note is trimmed
/// to the end of its last contiguous selected pass without fabricating pedal state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CarryOutTrimClosure {
    SyntheticSelectionEnd,
}

/// Explicit transformation record for a carry-out note trimmed to the selected passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct LoopCarryOutTrim {
    pub occurrence: RecordedOccurrence,
    pub start_pass: RecordedPassId,
    pub trimmed_at_pass: RecordedPassId,
    pub trimmed_end: SongTick,
    pub closure: CarryOutTrimClosure,
}

/// Explicit closure provenance surfaced for every previewed loop note so synthetic
/// capture closures (e.g., from Stop/Panic) and explicit carry-out trims stay visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewLoopNoteEnding {
    KeyRelease,
    SyntheticCaptureClosure {
        key_held: bool,
        pedal_held: Option<bool>,
    },
    TrimmedCarryOut(CarryOutTrimClosure),
}

/// One resolved note produced by joining contiguous selected passes.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PreviewLoopNote {
    pub occurrence: RecordedOccurrence,
    pub start_pass: RecordedPassId,
    pub end_pass: RecordedPassId,
    pub draft: RecordedNoteDraft,
    pub ending: PreviewLoopNoteEnding,
    pub trimmed_carry_out: bool,
    pub overhangs_window: bool,
    pub onset_error: NativeFrameError,
    pub release_error: NativeFrameError,
}

/// Complete, side-effect-free preview of committing selected loop passes to a pattern.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct LoopCommitPreview {
    pub window: NoteCommitWindow,
    pub mode: NoteCommitMode,
    pub replaced_notes: Vec<NoteId>,
    pub inserted_notes: Vec<PreviewLoopNote>,
    pub carry_out_trims: Vec<LoopCarryOutTrim>,
}

/// Preview committing the passes selected in `draft` from `projection` against `draft.base`.
///
/// Joins contiguous selected passes by `RecordedOccurrence` into one note (never duplicating
/// attacks), refuses isolated carry-ins, enforces `draft.carry_out` on carry-outs, applies
/// quantization once to joined onsets while preserving unrolled duration, and reports exact
/// replaced notes, trims, and window overhangs without mutating the document.
pub fn preview_loop_commit(
    draft: &LoopCommitDraft,
    projection: &OwnedLoopNoteProjection,
    limits: RecordingLimits,
) -> Result<LoopCommitPreview, RecordingError> {
    let window = draft.validate_window()?;
    if projection.controllers {
        return Err(RecordingError::Intent(
            "the take has pedal or controller data that notes cannot express",
        ));
    }

    let working_per_segment = size_of::<(usize, PreviewLoopNote)>()
        .checked_add(size_of::<(usize, LoopCarryOutTrim)>())
        .and_then(|n| n.checked_add(size_of::<PreviewLoopNote>()))
        .and_then(|n| n.checked_add(size_of::<RecordedNoteDraft>()));
    let estimated_bytes = projection_owned_bytes(projection).and_then(|n| {
        let seg_work = projection
            .segments
            .len()
            .checked_mul(working_per_segment?)?;
        let pass_work = projection
            .passes
            .len()
            .checked_mul(size_of::<(RecordedPassId, usize)>())?;
        n.checked_add(u64::try_from(seg_work.checked_add(pass_work)?).ok()?)
    });
    if projection.segments.len() > limits.projection_notes.get()
        || estimated_bytes.is_none_or(|n| n > limits.projection_bytes.as_u64())
    {
        return Err(RecordingError::Capacity("loop projection and note drafts"));
    }

    // Build pass order map (pass ID -> sequential position in capture).
    let mut pass_positions: BTreeMap<RecordedPassId, usize> = BTreeMap::new();
    for (pos, &pass_id) in projection.passes.iter().enumerate() {
        if pass_positions.insert(pass_id, pos).is_some() {
            return Err(RecordingError::Intent(
                "loop projection contains duplicate pass ID",
            ));
        }
    }

    // Validate selected pass IDs exist in the captured pass sequence.
    let mut selected_positions: BTreeSet<usize> = BTreeSet::new();
    for &pass_id in draft.passes.as_slice() {
        let Some(&pos) = pass_positions.get(&pass_id) else {
            return Err(RecordingError::Intent(
                "selected pass does not exist in loop projection",
            ));
        };
        selected_positions.insert(pos);
    }

    // Validate segments and group by performed occurrence.
    let mut by_occurrence: BTreeMap<RecordedOccurrence, Vec<(usize, &ProjectedLoopSegment)>> =
        BTreeMap::new();
    let mut seen_pass_occurrence: BTreeSet<(usize, RecordedOccurrence)> = BTreeSet::new();

    for segment in &projection.segments {
        let Some(&pos) = pass_positions.get(&segment.pass) else {
            return Err(RecordingError::Projection {
                occurrence: segment.occurrence,
                reason: "segment references pass absent from loop projection",
            });
        };
        if !seen_pass_occurrence.insert((pos, segment.occurrence)) {
            return Err(RecordingError::Projection {
                occurrence: segment.occurrence,
                reason: "duplicate performed occurrence within pass",
            });
        }
        if segment.start < draft.source.start()
            || segment.start >= draft.source.end()
            || segment.end <= segment.start
            || segment.end > draft.source.end()
        {
            return Err(RecordingError::Projection {
                occurrence: segment.occurrence,
                reason: "projected loop segment is outside the selected source or has no duration",
            });
        }
        if !segment.attack && segment.start != draft.source.start() {
            return Err(RecordingError::Projection {
                occurrence: segment.occurrence,
                reason: "carry-in segment must begin at loop start",
            });
        }
        if segment.continues {
            if segment.ending != LoopSegmentEnding::LoopContinuation
                || segment.end != draft.source.end()
            {
                return Err(RecordingError::Projection {
                    occurrence: segment.occurrence,
                    reason: "continuing segment must end at loop end with LoopContinuation",
                });
            }
        } else if segment.ending == LoopSegmentEnding::LoopContinuation {
            return Err(RecordingError::Projection {
                occurrence: segment.occurrence,
                reason: "non-continuing segment cannot declare LoopContinuation ending",
            });
        }
        by_occurrence
            .entry(segment.occurrence)
            .or_default()
            .push((pos, segment));
    }

    let mut resolved: Vec<(usize, PreviewLoopNote)> = Vec::new();
    resolved
        .try_reserve_exact(projection.segments.len())
        .map_err(|_| RecordingError::Capacity("loop preview note allocation"))?;
    let mut carry_out_trims: Vec<(usize, LoopCarryOutTrim)> = Vec::new();

    for (_, mut chain) in by_occurrence {
        chain.sort_by_key(|(pos, _)| *pos);

        // Verify structural chain integrity across the full captured take.
        for pair in chain.windows(2) {
            let (prev_pos, prev) = pair[0];
            let (next_pos, next) = pair[1];
            if next_pos != prev_pos + 1 || !prev.continues || next.attack {
                return Err(RecordingError::Projection {
                    occurrence: next.occurrence,
                    reason: "non-contiguous or malformed occurrence chain in loop projection",
                });
            }
            if next.pitch != prev.pitch || next.velocity != prev.velocity {
                return Err(RecordingError::Projection {
                    occurrence: next.occurrence,
                    reason: "continuation segment changed pitch or velocity",
                });
            }
        }
        if let Some(&(last_pos, last_seg)) = chain.last()
            && last_seg.continues
            && last_pos + 1 < projection.passes.len()
        {
            return Err(RecordingError::Projection {
                occurrence: last_seg.occurrence,
                reason: "continuing segment is missing its following pass segment",
            });
        }

        // Collect selected segments for this occurrence in pass order and split into contiguous runs.
        let selected_chain: Vec<(usize, &ProjectedLoopSegment)> = chain
            .into_iter()
            .filter(|(pos, _)| selected_positions.contains(pos))
            .collect();
        if selected_chain.is_empty() {
            continue;
        }

        let mut run_start = 0;
        while run_start < selected_chain.len() {
            let mut run_end = run_start + 1;
            while run_end < selected_chain.len()
                && selected_chain[run_end].0 == selected_chain[run_end - 1].0 + 1
            {
                run_end += 1;
            }
            let run = &selected_chain[run_start..run_end];
            let (first_pos, first) = run[0];
            let (_, last) = run[run.len() - 1];

            // Isolated carry-in check (TAKE-INV-003): cannot invent an onset without the onset pass.
            if !first.attack {
                return Err(RecordingError::Projection {
                    occurrence: first.occurrence,
                    reason: "isolated carry-in segment requires its onset pass",
                });
            }

            // Sum unrolled duration across all contiguous selected segments.
            let mut total_duration: u64 = 0;
            for &(_, seg) in run {
                let seg_len = seg.end.as_u64() - seg.start.as_u64();
                total_duration =
                    total_duration
                        .checked_add(seg_len)
                        .ok_or(RecordingError::Projection {
                            occurrence: first.occurrence,
                            reason: "unrolled loop note duration overflows",
                        })?;
            }
            if total_duration == 0 {
                return Err(RecordingError::Projection {
                    occurrence: first.occurrence,
                    reason: "projected note has zero duration",
                });
            }

            // Carry-out check (TAKE-INV-003): if `last.continues` is true, its continuation pass
            // was not selected (otherwise it would be part of this contiguous run).
            let (trimmed_carry_out, ending) = if last.continues {
                match draft.carry_out {
                    CarryOutPolicy::Refuse => {
                        return Err(RecordingError::Projection {
                            occurrence: first.occurrence,
                            reason: "carry-out note requires explicit trim policy or continuation pass",
                        });
                    }
                    CarryOutPolicy::TrimToSelection => {
                        carry_out_trims.push((
                            first_pos,
                            LoopCarryOutTrim {
                                occurrence: first.occurrence,
                                start_pass: first.pass,
                                trimmed_at_pass: last.pass,
                                trimmed_end: last.end,
                                closure: CarryOutTrimClosure::SyntheticSelectionEnd,
                            },
                        ));
                        (
                            true,
                            PreviewLoopNoteEnding::TrimmedCarryOut(
                                CarryOutTrimClosure::SyntheticSelectionEnd,
                            ),
                        )
                    }
                }
            } else {
                let ending = match last.ending {
                    LoopSegmentEnding::KeyRelease => PreviewLoopNoteEnding::KeyRelease,
                    LoopSegmentEnding::SyntheticClosure {
                        key_held,
                        pedal_held,
                    } => PreviewLoopNoteEnding::SyntheticCaptureClosure {
                        key_held,
                        pedal_held,
                    },
                    LoopSegmentEnding::LoopContinuation => {
                        return Err(RecordingError::Projection {
                            occurrence: first.occurrence,
                            reason: "non-continuing segment cannot declare LoopContinuation ending",
                        });
                    }
                };
                (false, ending)
            };

            // Quantize onset ONCE on the joined note; preserve unrolled duration (TAKE-INV-004).
            // Per TAKE-INV-004, an onset that snaps outside the half-open target interval
            // `[source.start, source.end)` (including snapping to `source.end`) refuses rather
            // than silently deleting, truncating, or moving the note back into range.
            let snapped = quantize(first.start.as_u64(), draft.quantization).map_err(|_| {
                RecordingError::Projection {
                    occurrence: first.occurrence,
                    reason: "quantized onset overflows",
                }
            })?;
            if snapped < draft.source.start().as_u64() || snapped >= draft.source.end().as_u64() {
                return Err(RecordingError::Projection {
                    occurrence: first.occurrence,
                    reason: "quantized onset is outside the selected source interval",
                });
            }
            let relative = snapped - draft.source.start().as_u64();
            let local = draft
                .destination
                .origin
                .as_u64()
                .checked_add(relative)
                .ok_or(RecordingError::Projection {
                    occurrence: first.occurrence,
                    reason: "mapped onset overflows",
                })?;
            let overhangs_window = local
                .checked_add(total_duration)
                .is_none_or(|end| end > window.end().as_u64());

            resolved.push((
                first_pos,
                PreviewLoopNote {
                    occurrence: first.occurrence,
                    start_pass: first.pass,
                    end_pass: last.pass,
                    draft: RecordedNoteDraft {
                        start: ClipTick::new(local),
                        duration: TickSpan::new(total_duration),
                        pitch: first.pitch,
                        velocity: first.velocity,
                    },
                    ending,
                    trimmed_carry_out,
                    overhangs_window,
                    onset_error: first.onset_error,
                    release_error: last.release_error,
                },
            ));

            run_start = run_end;
        }
    }

    // Canonical deterministic ordering across passes, ticks, pitches, and occurrences.
    resolved.sort_by_key(|(pass_pos, note)| {
        (
            *pass_pos,
            note.draft.start,
            note.draft.pitch,
            note.occurrence,
        )
    });
    carry_out_trims.sort_by_key(|(pass_pos, trim)| (*pass_pos, trim.occurrence));

    let mut inserted_notes: Vec<PreviewLoopNote> = Vec::new();
    inserted_notes
        .try_reserve_exact(resolved.len())
        .map_err(|_| RecordingError::Capacity("loop preview output allocation"))?;
    for (_, note) in resolved {
        inserted_notes.push(note);
    }
    let mut trims_out: Vec<LoopCarryOutTrim> = Vec::new();
    trims_out
        .try_reserve_exact(carry_out_trims.len())
        .map_err(|_| RecordingError::Capacity("loop trim output allocation"))?;
    for (_, trim) in carry_out_trims {
        trims_out.push(trim);
    }
    let carry_out_trims = trims_out;

    let replaced_notes = if draft.mode == NoteCommitMode::Replace {
        draft
            .base
            .document()
            .data()
            .patterns
            .iter()
            .find(|p| p.id == draft.pattern)
            .map(|pattern| {
                pattern
                    .notes
                    .iter()
                    .filter(|n| n.start >= window.start() && n.start < window.end())
                    .map(|n| n.id)
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    Ok(LoopCommitPreview {
        window,
        mode: draft.mode,
        replaced_notes,
        inserted_notes,
        carry_out_trims,
    })
}
