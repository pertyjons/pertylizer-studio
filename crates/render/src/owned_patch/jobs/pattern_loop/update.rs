//! Applies document edits and overdub overlays while playing.
use super::*;

enum NoteUpdate {
    Same,
    Changed { length_changed: bool },
}

impl PatternLoopPlayback {
    /// The project whose settings sound.
    pub fn settings_revision(&self) -> ProjectRevision {
        self.settings.revision()
    }

    /// Exchanges what differs in settings and says what is left to do for the notes, or
    /// why the edit needs another program.
    fn follow_settings(
        &mut self,
        before: &ProjectSnapshot,
        after: &ProjectSnapshot,
    ) -> Result<NoteUpdate, String> {
        use PatternUpdateClassification::{EditorOnly, PatternNotesChanged, RequiresRecompile};
        let notes = match classify_pattern_update(before, after, self.pattern, self.instrument) {
            RequiresRecompile { reason } => return Err(reason.to_owned()),
            EditorOnly => NoteUpdate::Same,
            PatternNotesChanged { length_changed } => NoteUpdate::Changed { length_changed },
        };
        // Also when the settings are the same: this ends a value that a dial left behind.
        self.settings
            .change(&mut self.stream, after)
            .map_err(|error| error.to_string())?;
        Ok(notes)
    }

    /// Apply a project snapshot change mid-pass without resetting the clock when eligible.
    ///
    /// The settings of the instrument and the master are exchanged under the notes that
    /// sound, also when the new notes are refused. A dial that is held must be sent again
    /// after that.
    ///
    /// Verifies that `before` matches the active revision held by this player.
    /// Transactional on error: all fallible work precedes schedule installation, and any
    /// excess sounding voices are moved into `pending_seq_releases` without dropping them.
    pub fn apply_snapshot_update(
        &mut self,
        before: &ProjectSnapshot,
        after: &ProjectSnapshot,
    ) -> Result<PatternUpdateReport, JobError> {
        if before.revision() != self.snapshot.revision() {
            return Err(preparation(
                "Base snapshot revision does not match active pattern loop revision",
            ));
        }
        match self.follow_settings(before, after) {
            Ok(NoteUpdate::Same) => {
                self.snapshot = after.clone();
                Ok(PatternUpdateReport {
                    outcome: PatternUpdateOutcome::EditorOnlyNoOp,
                    deadlines: Vec::new(),
                    diagnostics: self.diagnostics.clone(),
                })
            }
            Err(reason) => Ok(PatternUpdateReport {
                outcome: PatternUpdateOutcome::RequiresRecompile { reason },
                deadlines: Vec::new(),
                diagnostics: self.diagnostics.clone(),
            }),
            Ok(NoteUpdate::Changed { length_changed }) => {
                if length_changed {
                    return Ok(PatternUpdateReport {
                        outcome: PatternUpdateOutcome::RequiresRecompile {
                            reason: "playing pattern loop length changed".into(),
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

    /// Install or update a temporary take overlay layer (for live layered monitoring of
    /// selected recorded passes before commit). Transactional on error.
    pub fn set_take_overlay(
        &mut self,
        id: OverlayTakeId,
        notes: Vec<OverlayNote>,
    ) -> Result<OverlayUpdateReport, JobError> {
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
    pub fn commit_overlay_revision(
        &mut self,
        before: &ProjectSnapshot,
        after: &ProjectSnapshot,
        removed_overlay: OverlayTakeId,
    ) -> Result<PatternUpdateReport, JobError> {
        if before.revision() != self.snapshot.revision() {
            return Err(preparation(
                "Base snapshot revision does not match active pattern loop revision",
            ));
        }
        match self.follow_settings(before, after) {
            Err(reason) => Ok(PatternUpdateReport {
                outcome: PatternUpdateOutcome::RequiresRecompile { reason },
                deadlines: Vec::new(),
                diagnostics: self.diagnostics.clone(),
            }),
            Ok(NoteUpdate::Same) => {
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
            Ok(NoteUpdate::Changed { length_changed }) => {
                if length_changed {
                    return Ok(PatternUpdateReport {
                        outcome: PatternUpdateOutcome::RequiresRecompile {
                            reason: "playing pattern loop length changed".into(),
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
