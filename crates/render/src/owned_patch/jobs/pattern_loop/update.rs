//! Applies document edits and overdub overlays while playing.
use super::*;

impl PatternLoopPlayback {
    /// Apply a project snapshot change mid-pass without resetting the clock when eligible.
    ///
    /// Verifies that `before` matches the active revision held by this player.
    /// Transactional on error: all fallible work precedes schedule installation, and any
    /// excess sounding voices are moved into `pending_seq_releases` without dropping them.
    pub fn apply_snapshot_update(
        &mut self,
        before: &ProjectSnapshot,
        after: &ProjectSnapshot,
    ) -> Result<PatternUpdateReport, JobError> {
        self.apply_update(before, after, InstrumentUpdates::Snapshot)
    }

    /// Update the sequencer when a separate live parameter lane owns the instrument.
    /// The host must have classified every intervening instrument edit and submitted
    /// eligible changes via set_parameter. Structural edits require a fresh player.
    pub fn apply_sequencer_update(
        &mut self,
        before: &ProjectSnapshot,
        after: &ProjectSnapshot,
    ) -> Result<PatternUpdateReport, JobError> {
        self.apply_update(before, after, InstrumentUpdates::LiveLane)
    }

    fn apply_update(
        &mut self,
        before: &ProjectSnapshot,
        after: &ProjectSnapshot,
        instrument_updates: InstrumentUpdates,
    ) -> Result<PatternUpdateReport, JobError> {
        if self.pending_replacement.is_some() {
            return Err(preparation(
                "Cannot apply snapshot update while structural replacement is in flight",
            ));
        }
        if before.revision() != self.snapshot.revision() {
            return Err(preparation(
                "Base snapshot revision does not match active pattern loop revision",
            ));
        }
        match classify_update(
            before,
            after,
            self.pattern,
            self.instrument,
            instrument_updates,
        ) {
            PatternUpdateClassification::EditorOnly => {
                self.snapshot = after.clone();
                Ok(PatternUpdateReport {
                    outcome: PatternUpdateOutcome::EditorOnlyNoOp,
                    deadlines: Vec::new(),
                    diagnostics: self.diagnostics.clone(),
                })
            }
            PatternUpdateClassification::RequiresRecompile { reason } => Ok(PatternUpdateReport {
                outcome: PatternUpdateOutcome::RequiresRecompile { reason },
                deadlines: Vec::new(),
                diagnostics: self.diagnostics.clone(),
            }),
            PatternUpdateClassification::PatternNotesChanged { length_changed } => {
                if length_changed && self.tracks_full_pattern {
                    return Ok(PatternUpdateReport {
                        outcome: PatternUpdateOutcome::RequiresRecompile {
                            reason: "playing pattern loop length changed",
                        },
                        deadlines: Vec::new(),
                        diagnostics: self.diagnostics.clone(),
                    });
                }
                let producer = self.clock.producer_position()?;
                let schedule = self.build_schedule(after, producer.pass, &self.overlays)?;
                let deadlines =
                    self.compute_added_note_deadlines(producer.pass, &schedule.intervals, false)?;
                self.snapshot = after.clone();
                self.pass_varying = pattern_is_pass_varying(after, self.pattern);
                self.prepared_pass = producer.pass;
                self.install_schedule(schedule);
                self.reconcile_sounding_after_schedule_change(producer.frame_in_pass)?;
                Ok(PatternUpdateReport {
                    outcome: PatternUpdateOutcome::AppliedMidPass,
                    deadlines,
                    diagnostics: self.diagnostics.clone(),
                })
            }
        }
    }

    /// Audition selected passes from a completed take using the same joins, trims
    /// and onset quantization as commit. Keep the caller's raw projection intact.
    /// Replace needs muting of authored notes and cannot use an additive overlay.
    pub fn preview_overdub(
        &mut self,
        id: OverlayTakeId,
        draft: &LoopCommitDraft,
        projection: &OwnedLoopNoteProjection,
        limits: RecordingLimits,
    ) -> Result<(LoopCommitPreview, OverlayUpdateReport), JobError> {
        if draft.base.revision() != self.snapshot.revision() || draft.pattern != self.pattern {
            return Err(preparation("Take target or base revision changed"));
        }
        if draft.mode != NoteCommitMode::Overdub || draft.recovery.is_some() {
            return Err(preparation(
                "Layered monitoring requires a complete overdub",
            ));
        }
        let preview = preview_loop_commit(draft, projection, limits).map_err(preparation)?;
        if preview.window.start() < self.clock.window().start()
            || preview.window.end() > self.clock.window().end()
        {
            return Err(preparation(
                "Take destination extends beyond playback window",
            ));
        }
        let notes = preview
            .inserted_notes
            .iter()
            .map(|note| OverlayNote {
                start: note.draft.start,
                duration: note.draft.duration,
                pitch: note.draft.pitch,
                velocity: note.draft.velocity,
            })
            .collect();
        let report = self.set_take_overlay(id, notes)?;
        Ok((preview, report))
    }

    /// Install or update a temporary take overlay layer (for live layered monitoring of
    /// selected recorded passes before commit). Transactional on error.
    pub fn set_take_overlay(
        &mut self,
        id: OverlayTakeId,
        notes: Vec<OverlayNote>,
    ) -> Result<OverlayUpdateReport, JobError> {
        if self.pending_replacement.is_some() {
            return Err(preparation(
                "Cannot update take overlay while structural replacement is in flight",
            ));
        }
        let mut candidate_overlays = self.overlays.clone();
        candidate_overlays.insert(id, notes);
        let producer = self.clock.producer_position()?;
        let schedule = self.build_schedule_preserving_overlay_continuity(
            &self.snapshot,
            producer.pass,
            &candidate_overlays,
        )?;
        let mut deadlines = Vec::new();
        for interval in &schedule.intervals {
            if interval.overlay_id == Some(id) {
                deadlines.push(self.clock.check_frame_deadline(interval.start_frame)?);
            }
        }
        self.overlays = candidate_overlays;
        self.prepared_pass = producer.pass;
        self.install_schedule(schedule);
        self.reconcile_sounding_after_schedule_change(producer.frame_in_pass)?;
        Ok(OverlayUpdateReport {
            deadlines,
            diagnostics: self.diagnostics.clone(),
        })
    }

    /// Remove a temporary take overlay layer without stopping playback. Transactional on error.
    pub fn clear_take_overlay(&mut self, id: OverlayTakeId) -> Result<(), JobError> {
        if self.pending_replacement.is_some() {
            return Err(preparation(
                "Cannot clear take overlay while structural replacement is in flight",
            ));
        }
        if !self.overlays.contains_key(&id) {
            return Ok(());
        }
        let mut candidate_overlays = self.overlays.clone();
        candidate_overlays.remove(&id);
        let producer = self.clock.producer_position()?;
        let schedule = self.build_schedule_preserving_overlay_continuity(
            &self.snapshot,
            producer.pass,
            &candidate_overlays,
        )?;
        self.overlays = candidate_overlays;
        self.prepared_pass = producer.pass;
        self.install_schedule(schedule);
        self.reconcile_sounding_after_schedule_change(producer.frame_in_pass)?;
        Ok(())
    }

    /// Atomically remove a temporary take overlay AND adopt the committed revision's pattern
    /// notes at the exact same producer frontier, preventing double playback or cut tails
    /// when a committed take replaces its preview overlay. Transactional on error.
    /// Instrument edits come through the live lane, as for [`Self::apply_sequencer_update`].
    pub fn commit_overlay_revision(
        &mut self,
        before: &ProjectSnapshot,
        after: &ProjectSnapshot,
        removed_overlay: OverlayTakeId,
    ) -> Result<PatternUpdateReport, JobError> {
        if self.pending_replacement.is_some() {
            return Err(preparation(
                "Cannot commit overlay revision while structural replacement is in flight",
            ));
        }
        if before.revision() != self.snapshot.revision() {
            return Err(preparation(
                "Base snapshot revision does not match active pattern loop revision",
            ));
        }
        match classify_update(
            before,
            after,
            self.pattern,
            self.instrument,
            InstrumentUpdates::LiveLane,
        ) {
            PatternUpdateClassification::RequiresRecompile { reason } => Ok(PatternUpdateReport {
                outcome: PatternUpdateOutcome::RequiresRecompile { reason },
                deadlines: Vec::new(),
                diagnostics: self.diagnostics.clone(),
            }),
            PatternUpdateClassification::EditorOnly => {
                let mut candidate_overlays = self.overlays.clone();
                candidate_overlays.remove(&removed_overlay);
                let producer = self.clock.producer_position()?;
                let schedule = self.build_schedule_preserving_overlay_continuity(
                    after,
                    producer.pass,
                    &candidate_overlays,
                )?;
                self.snapshot = after.clone();
                self.overlays = candidate_overlays;
                self.prepared_pass = producer.pass;
                self.install_schedule(schedule);
                self.reconcile_sounding_after_schedule_change(producer.frame_in_pass)?;
                Ok(PatternUpdateReport {
                    outcome: PatternUpdateOutcome::EditorOnlyNoOp,
                    deadlines: Vec::new(),
                    diagnostics: self.diagnostics.clone(),
                })
            }
            PatternUpdateClassification::PatternNotesChanged { length_changed } => {
                if length_changed && self.tracks_full_pattern {
                    return Ok(PatternUpdateReport {
                        outcome: PatternUpdateOutcome::RequiresRecompile {
                            reason: "playing pattern loop length changed",
                        },
                        deadlines: Vec::new(),
                        diagnostics: self.diagnostics.clone(),
                    });
                }
                let mut candidate_overlays = self.overlays.clone();
                candidate_overlays.remove(&removed_overlay);
                let producer = self.clock.producer_position()?;
                let schedule = self.build_schedule(after, producer.pass, &candidate_overlays)?;
                let deadlines =
                    self.compute_added_note_deadlines(producer.pass, &schedule.intervals, true)?;
                self.snapshot = after.clone();
                self.pass_varying = pattern_is_pass_varying(after, self.pattern);
                self.prepared_pass = producer.pass;
                self.overlays = candidate_overlays;
                self.install_schedule(schedule);
                self.reconcile_sounding_after_schedule_change(producer.frame_in_pass)?;
                Ok(PatternUpdateReport {
                    outcome: PatternUpdateOutcome::AppliedMidPass,
                    deadlines,
                    diagnostics: self.diagnostics.clone(),
                })
            }
        }
    }
}
