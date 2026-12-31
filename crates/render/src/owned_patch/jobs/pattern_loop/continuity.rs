//! Keeps sounding notes consistent when the schedule changes.
use super::*;

impl PatternLoopPlayback {
    pub(super) fn install_schedule(&mut self, schedule: CompiledSchedule) {
        self.intervals = schedule.intervals;
        self.edges = schedule.edges;
        self.diagnostics = schedule.diagnostics;
    }

    pub(super) fn compute_added_note_deadlines(
        &self,
        pass: LoopPassIndex,
        new_intervals: &[CompiledInterval],
        check_adopted_overlay: bool,
    ) -> Result<Vec<RenderDeadlineCheck>, JobError> {
        // When a pass-varying edit lands right after a wrap before `render` rebuilds the
        // new pass, build the baseline from `self.snapshot` at the SAME `pass` so pass-to-pass
        // random/script differences never masquerade as edit-added onsets. If the old snapshot
        // fails to prepare on `pass`, fall back to an empty baseline so repairing edits succeed.
        let same_pass_baseline = if self.pass_varying && self.prepared_pass != pass {
            Some(
                self.build_schedule(&self.snapshot, pass, &BTreeMap::new())
                    .map(|schedule| schedule.intervals)
                    .unwrap_or_default(),
            )
        } else {
            None
        };
        let baseline_intervals = same_pass_baseline.as_deref().unwrap_or(&self.intervals);
        #[derive(PartialEq, Eq, PartialOrd, Ord)]
        struct OnsetKey<'a> {
            identity: Option<(NoteOrigin, &'a [perty_project::occurrence::EmissionStep])>,
            mapped_key: MidiNote,
            start_frame: FrameCount,
            velocity: MidiVelocityByte,
            articulation: ArticulationKey,
        }
        // Key by pass-independent logical identity `(origin, path)` so non-pass-varying hot
        // edits on later passes never treat unchanged notes as newly added just because
        // `LogicalNoteOccurrence::transport_pass` advanced across wraps.
        let mut old_onsets: BTreeMap<OnsetKey<'_>, usize> = BTreeMap::new();
        for interval in baseline_intervals {
            if interval.overlay_id.is_some() {
                continue;
            }
            let identity = interval
                .occurrence
                .as_ref()
                .map(|occ| (occ.origin(), occ.path()));
            *old_onsets
                .entry(OnsetKey {
                    identity,
                    mapped_key: interval.mapped_key,
                    start_frame: interval.start_frame,
                    velocity: interval.velocity,
                    articulation: ArticulationKey::from_articulation(interval.articulation),
                })
                .or_insert(0) += 1;
        }
        let mut adoptable: BTreeMap<(MidiNote, FrameCount, FrameCount), usize> = BTreeMap::new();
        if check_adopted_overlay {
            for active in &self.sounding_seq {
                *adoptable
                    .entry((active.mapped_key, active.start_frame, active.end_frame))
                    .or_insert(0) += 1;
            }
        }
        let producer = self.clock.producer_position()?;
        let mut deadlines = Vec::new();
        for interval in new_intervals {
            if interval.overlay_id.is_some() {
                continue;
            }
            let identity = interval
                .occurrence
                .as_ref()
                .map(|occ| (occ.origin(), occ.path()));
            let onset_key = OnsetKey {
                identity,
                mapped_key: interval.mapped_key,
                start_frame: interval.start_frame,
                velocity: interval.velocity,
                articulation: ArticulationKey::from_articulation(interval.articulation),
            };
            if let Some(count) = old_onsets.get_mut(&onset_key)
                && *count > 0
            {
                *count -= 1;
                continue;
            }
            if check_adopted_overlay
                && let Some(count) = adoptable.get_mut(&(
                    interval.mapped_key,
                    interval.start_frame,
                    interval.end_frame,
                ))
                && *count > 0
            {
                *count -= 1;
                deadlines.push(RenderDeadlineCheck::AdoptedFromOverlay {
                    pass: producer.pass,
                    onset_frame: interval.start_frame,
                });
                continue;
            }
            deadlines.push(self.clock.check_frame_deadline(interval.start_frame)?);
        }
        Ok(deadlines)
    }

    pub(super) fn reconcile_sounding_after_schedule_change(
        &mut self,
        producer_frame: FrameCount,
    ) -> Result<(), JobError> {
        let mut desired: BTreeMap<(MidiNote, FrameCount, FrameCount), usize> = BTreeMap::new();
        for interval in &self.intervals {
            // The release of a note that ends at this very frame is queued with the next block.
            if interval.start_frame < producer_frame && interval.end_frame >= producer_frame {
                *desired
                    .entry((
                        interval.mapped_key,
                        interval.start_frame,
                        interval.end_frame,
                    ))
                    .or_insert(0) += 1;
            }
        }
        let mut retained = Vec::with_capacity(self.sounding_seq.len());
        for active in self.sounding_seq.drain(..) {
            let key = (active.mapped_key, active.start_frame, active.end_frame);
            if let Some(count) = desired.get_mut(&key)
                && *count > 0
            {
                *count -= 1;
                retained.push(active);
            } else {
                // Without its onset the note is never heard. Else it ends now.
                let mut played = true;
                self.stream.withdraw_onset(active.onset_id, |id| {
                    played = false;
                    self.pending_outcomes.retain(|event| event.id != id);
                });
                if played {
                    self.pending_seq_releases.push(active);
                }
            }
        }
        self.sounding_seq = retained;
        self.flush_pending_releases(self.stream.clock())
    }

    pub(super) fn build_schedule_preserving_overlay_continuity(
        &self,
        snapshot: &ProjectSnapshot,
        pass: LoopPassIndex,
        overlays: &BTreeMap<OverlayTakeId, Vec<OverlayNote>>,
    ) -> Result<CompiledSchedule, JobError> {
        match self.build_schedule(snapshot, pass, overlays) {
            Ok(schedule) => Ok(schedule),
            Err(error) => self.build_overlay_only_schedule(
                overlays,
                PatternPlaybackDiagnostic::PassPreparationFailed {
                    pass,
                    message: error.to_string(),
                },
            ),
        }
    }

    pub(super) fn build_overlay_only_schedule(
        &self,
        overlays: &BTreeMap<OverlayTakeId, Vec<OverlayNote>>,
        pass_error: PatternPlaybackDiagnostic,
    ) -> Result<CompiledSchedule, JobError> {
        compile_overlay_only_schedule(
            &self.clock,
            self.range,
            self.transpose,
            &self.tuning,
            overlays,
            pass_error,
        )
    }

    pub(super) fn build_schedule(
        &self,
        snapshot: &ProjectSnapshot,
        pass: LoopPassIndex,
        overlays: &BTreeMap<OverlayTakeId, Vec<OverlayNote>>,
    ) -> Result<CompiledSchedule, JobError> {
        compile_schedule(
            &ScheduleContext {
                pattern: self.pattern,
                clock: &self.clock,
                limits: &self.limits,
                range: self.range,
                transpose: self.transpose,
                tuning: &self.tuning,
                sample_rate: self.plan().sample_rate(),
            },
            snapshot,
            pass,
            overlays,
        )
    }
}
