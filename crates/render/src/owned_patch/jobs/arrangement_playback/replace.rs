//! Swaps the running program for a newly compiled one.
use super::*;

/// Result of an in-flight running plan replacement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplacementStatus {
    Installed,
    Refused,
}

/// Result of attempting to queue a running replacement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplaceAttempt {
    /// Candidate compiled and queued for the next quantum boundary fade.
    Queued,
    /// Session currently has an in-flight transport or replacement transition; retry later.
    Busy,
}

/// Result of attempting to install a pre-compiled candidate on [`ArrangementPlayback`].
pub enum ReplaceCompiledAttempt {
    /// Candidate queued for the next quantum boundary fade.
    Queued,
    /// Session currently has an in-flight transport or replacement transition; returns the
    /// compiled candidate so the caller can retry on the next block without recompiling.
    Busy(Box<PreparedArrangementProgram>),
}

pub(super) struct PendingReplacement {
    pub(super) candidate: Box<PreparedPlanReplacement>,
    meters: Option<meters::Prepared>,
    pub(super) fading: bool,
    pub(super) fade_remaining: usize,
    /// Position in the new plan, which starts where the fade does.
    pub(super) fade_musical_pos: u64,
    pub(super) plan: std::sync::Arc<CompiledPlan>,
    pub(super) clock: TempoMap,
    pub(super) end_tick: SongTick,
    pub(super) end_frame: FrameCount,
    pub(super) params: LiveParameterTable,
    pub(super) observation: ObservationMap,
    pub(super) lfos: GridLfos,
    pub(super) param_warning: Option<String>,
    /// Active overrides that must persist across future seeks/loops once installed.
    pub(super) active_overrides: BTreeMap<LiveParameterTarget, ActiveOverride>,
    /// Overrides to publish on the successor immediately upon installation.
    pub(super) deferred_overrides: BTreeMap<LiveParameterTarget, DeferredOverride>,
}

impl ArrangementPlayback {
    fn can_queue_replacement(&self) -> bool {
        if self.pending_replacement.is_some()
            || self.requested_seek.is_some()
            || self.control.has_outstanding()
            || self.finished
            || !matches!(self.control.snapshot().playback, PlaybackState::Playing(_))
        {
            return false;
        }
        // If draining the remaining carry frames to the replacement boundary would cross
        // the incumbent arrangement end, let the pass finish or wrap sample-accurately first.
        let carry = self
            .audio
            .clock()
            .as_u64()
            .saturating_add(u64::from(QUANTUM_FRAMES))
            .saturating_sub(self.audio_frames_pulled);
        let current_musical = if self.audio_frames_pulled >= self.active_origin_output {
            self.current_musical_frame(self.audio_frames_pulled)
        } else {
            0
        };
        current_musical.saturating_add(carry) < self.end_frame.as_u64()
    }

    /// Compile `snapshot` off-audio and queue a one-quantum crossfade replacement.
    /// If compilation, preparation, or override validation fails, returns `Err` and leaves
    /// the currently playing arrangement completely untouched (last-valid-plan).
    pub fn replace_running(
        &mut self,
        snapshot: &ProjectSnapshot,
        overrides: &BTreeMap<LiveParameterTarget, ParameterValue>,
    ) -> Result<ReplaceAttempt, JobError> {
        self.drain_completed()?;
        if !self.can_queue_replacement() {
            return Ok(ReplaceAttempt::Busy);
        }
        let compiled = PreparedArrangementProgram::compile(snapshot, self.rate)?;
        match self.replace_running_compiled(compiled, overrides)? {
            ReplaceCompiledAttempt::Queued => Ok(ReplaceAttempt::Queued),
            ReplaceCompiledAttempt::Busy(_) => Ok(ReplaceAttempt::Busy),
        }
    }

    /// Queue an already-compiled [`PreparedArrangementProgram`] for one-quantum crossfade
    /// replacement without performing any compilation on the calling audio-producer thread.
    pub fn replace_running_compiled(
        &mut self,
        compiled: Box<PreparedArrangementProgram>,
        overrides: &BTreeMap<LiveParameterTarget, ParameterValue>,
    ) -> Result<ReplaceCompiledAttempt, JobError> {
        self.drain_completed()?;
        if !self.can_queue_replacement() {
            return Ok(ReplaceCompiledAttempt::Busy(compiled));
        }
        if compiled.rate != self.rate {
            return Err(preparation("Replacement sample rate mismatch"));
        }
        let PreparedArrangementProgram {
            plan,
            stream,
            clock: new_clock,
            end_tick: new_end_tick,
            end_frame: new_end_frame,
            params: mut new_params,
            observation: new_observation,
            lfos: new_lfos,
            missing: mut param_warning,
            ..
        } = *compiled;
        let next_plan = std::sync::Arc::clone(&plan);

        // Validate overrides for targets that still exist before consuming a replacement credit.
        let mut validated_overrides = Vec::new();
        let mut next_active_overrides = BTreeMap::new();
        for (target, &value) in overrides {
            if new_params.entry(target).is_none() {
                // Target no longer exists in the structurally edited arrangement.
                continue;
            }
            let (_, param_value) = new_params.validate_value(target, value)?;
            next_active_overrides.insert(target.clone(), ActiveOverride::seeded(param_value));
            validated_overrides.push((target.clone(), param_value));
        }

        let at = SampleTime::new(align_up_quantum(self.audio.clock().as_u64())?);
        // The beat stays when the tempo changes.
        let reached = self.current_musical_frame(at.as_u64() + u64::from(QUANTUM_FRAMES));
        let start = self.position_in(&new_clock, PlanPosition::new(reached))?;
        let mut candidate = self
            .control
            .prepare_running_exact_replacement(
                plan,
                stream,
                RunningReplacementRequest {
                    profile: self.host,
                    transfer: self.transfers,
                    maximum_timeline_events: EventCount::limit(REPLACEMENT_TIMELINE_LIMIT)
                        .map_err(preparation)?,
                },
                |_| Some(RunningBoundary::at_position(at, start)),
            )
            .map_err(preparation)?;

        let carried = self.lfos.shared_with(&new_lfos);
        if let Err(error) = self.control.carry_lfos(&mut candidate, &carried) {
            return match self.control.cancel_replacement(candidate) {
                Ok(_receipt) => Err(preparation(error)),
                Err((_, kept)) => Err(preparation(format!(
                    "{error}. The replacement was not cancelled: {kept}"
                ))),
            };
        }

        let mut planned_version = self.version;
        let mut deferred_overrides = BTreeMap::new();
        if !new_params.is_empty() {
            if let Err(error) = candidate.prepare_parameters(new_params.slots(), PARAM_BUDGET) {
                new_params.clear();
                next_active_overrides.clear();
                param_warning = Some(format!(
                    "Live arrangement parameters unavailable after edit: {error}"
                ));
            } else {
                for (target, param_value) in validated_overrides {
                    let Some(entry) = new_params.entry(&target) else {
                        continue;
                    };
                    let version = match next_version(planned_version) {
                        Ok(version) => version,
                        Err(error) => {
                            let _ = self.control.cancel_replacement(candidate);
                            return Err(error);
                        }
                    };
                    match candidate.seed_parameters(&entry.slots, version, param_value) {
                        Ok(()) => {
                            planned_version = Some(version);
                        }
                        Err(LiveInputError::Capacity) => {
                            deferred_overrides
                                .insert(target, DeferredOverride::Unversioned(param_value));
                        }
                        Err(error) => {
                            let _ = self.control.cancel_replacement(candidate);
                            return Err(preparation(error));
                        }
                    }
                }
            }
        }

        if let Some(observers) = self.observers.as_mut() {
            let mut admission = ObservationAdmission::from(observers.prepare_retiring_handoff(
                &self.plan,
                &next_plan,
                OBSERVATION_HANDOFF_BUDGET,
            ));
            if let Some(telemetry) = observers.telemetry_mut() {
                let _ = telemetry.take_retired_handoff();
                match telemetry.prepare_handoff_mapped(
                    &self.plan,
                    &next_plan,
                    OBSERVATION_HANDOFF_BUDGET,
                    |old_slot| self.observation.remap_slot(old_slot, &new_observation),
                ) {
                    Ok(handoff) => {
                        let _ = telemetry.stage_handoff(handoff);
                    }
                    Err(error) => {
                        // ADR-0084: failed observation preparation never rejects an admitted sound
                        // replacement. Carry the refusal into installation so active subscriptions
                        // end cleanly while the sound edit proceeds.
                        let _ = telemetry.clear_staged_handoff();
                        admission = ObservationAdmission::Refused(error);
                    }
                }
            }
            if let Err(error) = candidate.attach_observation(admission) {
                let _ = self.control.cancel_replacement(candidate);
                return Err(preparation(error));
            }
        }

        self.version = planned_version;
        self.pending_replacement = Some(PendingReplacement {
            candidate,
            meters: self.meters.as_ref().map(|_| {
                meters::Meters::prepare(
                    &self.host,
                    &next_plan,
                    &new_observation,
                    self.telemetry_taps,
                )
            }),
            fading: false,
            fade_remaining: 0,
            fade_musical_pos: start.as_u64(),
            plan: next_plan,
            clock: new_clock,
            end_tick: new_end_tick,
            end_frame: new_end_frame,
            params: new_params,
            observation: new_observation,
            lfos: new_lfos,
            param_warning,
            active_overrides: next_active_overrides,
            deferred_overrides,
        });
        Ok(ReplaceCompiledAttempt::Queued)
    }

    pub(super) fn finish_replacement(
        &mut self,
        pending: PendingReplacement,
    ) -> Result<ReplacementStatus, JobError> {
        let PendingReplacement {
            meters,
            candidate,
            plan,
            clock,
            end_tick,
            end_frame,
            params,
            observation,
            lfos,
            param_warning,
            active_overrides,
            deferred_overrides,
            ..
        } = pending;
        if let Some(telemetry) = self.observers.as_mut().and_then(|o| o.telemetry_mut()) {
            let _ = telemetry.take_retired_handoff();
        }
        let receipt = self
            .control
            .collect_replacement(candidate)
            .map_err(|(_, error)| rendering(error))?;
        match receipt.outcome {
            PlanReplacementOutcome::Installed(snapshot) => {
                self.plan = plan;
                self.clock = clock;
                self.end_tick = end_tick;
                self.end_frame = end_frame;
                self.params = params;
                self.observation = observation;
                if let Some(prepared) = meters {
                    self.install_meters(prepared);
                }
                self.lfos = lfos;
                self.param_warning = param_warning;
                self.active_overrides = active_overrides;
                if let PlaybackState::Playing(anchor) = snapshot.playback {
                    self.active_origin_output = anchor.time().as_u64() + u64::from(QUANTUM_FRAMES);
                    self.active_start_frame = anchor.position().as_u64();
                    self.pending_jump = None;
                }
                for (target, deferred) in deferred_overrides {
                    let (version, value, advance_owner) = match deferred {
                        DeferredOverride::Versioned { version, value } => (version, value, false),
                        DeferredOverride::Unversioned(value) => {
                            (next_version(self.version)?, value, true)
                        }
                    };
                    let (slots, param_value) = self.params.validate_value(&target, value)?;
                    for &slot in slots {
                        let _superseded = self
                            .audio
                            .update_parameter(slot, version, param_value)
                            .map_err(rendering)?;
                    }
                    if advance_owner {
                        self.version = Some(version);
                    }
                }
                Ok(ReplacementStatus::Installed)
            }
            PlanReplacementOutcome::Refused(_) | PlanReplacementOutcome::Cancelled => {
                Ok(ReplacementStatus::Refused)
            }
            PlanReplacementOutcome::Interrupted(_) => Err(rendering(
                "Running plan replacement interrupted by render fault",
            )),
        }
    }
}
