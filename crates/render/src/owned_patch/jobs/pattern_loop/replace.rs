//! Swaps the running program for a newly compiled one.
use super::*;

/// Result of attempting to install a pre-compiled candidate on [`PatternLoopPlayback`].
pub enum PatternReplaceCompiledAttempt {
    /// Candidate queued for a seamless one-quantum crossfade.
    Queued,
    /// Player already has a structural replacement in flight; returns the candidate so the
    /// caller can retry on the next block without recompiling.
    Busy(Box<PreparedPatternLoopProgram>),
}

impl PatternLoopPlayback {
    /// Compile `snapshot` off-audio and queue a seamless one-quantum crossfade structural
    /// replacement without stopping playback, resetting the loop clock, dropping take
    /// overlays, or breaking live telemetry subscriptions.
    ///
    /// Strict last-valid-plan guarantee: any compile, parameter, or schedule error returns
    /// `Err` and leaves the currently playing session completely untouched.
    pub fn replace_running(
        &mut self,
        snapshot: &ProjectSnapshot,
        overrides: &BTreeMap<LiveParameterTarget, ParameterValue>,
    ) -> Result<ReplaceAttempt, JobError> {
        if self.faulted {
            return Err(rendering(
                "Pattern loop playback faulted; discard and re-prepare",
            ));
        }
        if self.pending_replacement.is_some() {
            return Ok(ReplaceAttempt::Busy);
        }
        let window = (!self.tracks_full_pattern).then_some(self.clock.window());
        let compiled = PreparedPatternLoopProgram::compile(
            snapshot,
            self.pattern,
            self.instrument,
            self.clock.rate(),
            self.anchor,
            window,
            self.controls,
        )?;
        match self.replace_running_compiled(compiled, overrides)? {
            PatternReplaceCompiledAttempt::Queued => Ok(ReplaceAttempt::Queued),
            PatternReplaceCompiledAttempt::Busy(_) => Ok(ReplaceAttempt::Busy),
        }
    }

    /// Queue a [`PreparedPatternLoopProgram`] (whose DSP graph was compiled off-audio) for a
    /// seamless one-quantum crossfade replacement. Prepares the successor stream, schedule, and
    /// observation handoff on this producer thread before queuing; any failure leaves the
    /// incumbent session untouched.
    pub fn replace_running_compiled(
        &mut self,
        compiled: Box<PreparedPatternLoopProgram>,
        overrides: &BTreeMap<LiveParameterTarget, ParameterValue>,
    ) -> Result<PatternReplaceCompiledAttempt, JobError> {
        if self.faulted {
            return Err(rendering(
                "Pattern loop playback faulted; discard and re-prepare",
            ));
        }
        if self.pending_replacement.is_some() {
            return Ok(PatternReplaceCompiledAttempt::Busy(compiled));
        }
        if compiled.rate != self.clock.rate() {
            return Err(preparation("Replacement sample rate mismatch"));
        }
        if compiled.pattern != self.pattern || compiled.instrument != self.instrument {
            return Err(preparation(
                "Replacement pattern or instrument does not match active playback session",
            ));
        }
        if compiled.anchor != self.anchor || compiled.controls != self.controls {
            return Err(preparation(
                "Replacement anchor or cutoff control policy does not match active playback session",
            ));
        }

        let PreparedPatternLoopProgram {
            snapshot,
            window,
            tracks_full_pattern,
            clock: compiled_clock,
            plan,
            target,
            host,
            limits,
            observation,
            range,
            transpose,
            tuning,
            voices,
            mut params,
            mut param_warning,
            controls,
            ..
        } = *compiled;

        // Carry existing live overrides into the successor, with explicit caller `overrides`
        // taking precedence on any shared target, and validate all surviving targets BEFORE
        // allocating stream resources or staging telemetry handoffs.
        let mut merged_overrides = self.active_overrides.clone();
        for (param_target, &value) in overrides {
            merged_overrides.insert(param_target.clone(), value);
        }
        let mut validated_overrides = Vec::new();
        let mut next_active_overrides = BTreeMap::new();
        for (param_target, value) in merged_overrides {
            if params.entry(&param_target).is_none() {
                continue;
            }
            let (_, param_value) = params.validate_value(&param_target, value)?;
            next_active_overrides.insert(param_target.clone(), param_value);
            validated_overrides.push((param_target, param_value));
        }

        // Preserve the existing LoopClock when tempo and window are identical so pass/frame
        // history stays completely unbroken; otherwise keep `compiled_clock` and retarget
        // lazily at fade start against the live `self.clock`.
        let cur_transport = &self.snapshot.document().data().transport;
        let next_transport = &snapshot.document().data().transport;
        let same_timeline = window == self.clock.window()
            && compiled_clock.loop_frames() == self.clock.loop_frames()
            && cur_transport.default_tempo == next_transport.default_tempo
            && cur_transport.tempo_changes == next_transport.tempo_changes;
        if !same_timeline && self.active_recording.is_some() {
            return Err(preparation(
                "Cannot change loop tempo or length while live recording is armed",
            ));
        }
        let pending_retarget_clock = (!same_timeline).then_some(compiled_clock);
        let schedule_clock = pending_retarget_clock.as_ref().unwrap_or(&self.clock);
        let producer = self.clock.producer_position()?;
        let schedule = compile_schedule(
            &ScheduleContext {
                pattern: self.pattern,
                clock: schedule_clock,
                limits: &limits,
                range,
                transpose,
                tuning: &tuning,
                sample_rate: plan.sample_rate(),
            },
            &snapshot,
            producer.pass,
            &self.overlays,
        )?;

        let (seq_source, monitor_source) = mint_loop_sources()?;
        let mut stream = LiveInputStream::prepare(
            plan.clone(),
            host,
            target,
            &[seq_source, monitor_source],
            LIVE_EVENT_QUOTA,
            HOST_BYTES,
        )
        .map_err(preparation)?;

        let mut planned_version = self.version;
        if !params.is_empty() {
            if let Err(error) = stream.prepare_parameters(params.slots(), HOST_BYTES) {
                if controls != CutoffControls::Available {
                    return Err(preparation(error));
                }
                params.clear();
                next_active_overrides.clear();
                param_warning = Some(format!("All live cutoffs unavailable after edit: {error}"));
            } else {
                for (param_target, param_value) in validated_overrides {
                    let Some(entry) = params.entry(&param_target) else {
                        continue;
                    };
                    let version = next_param_version(planned_version)?;
                    for &slot in &entry.slots {
                        let _superseded = stream
                            .update_parameter(slot, version, param_value)
                            .map_err(preparation)?;
                    }
                    planned_version = Some(version);
                }
            }
        }

        // ADR-0084: failed observation handoff never rejects an admitted sound replacement,
        // but we surface the refusal explicitly via `observation_warning()`.
        let mut obs_handoff = None;
        let mut obs_refused = false;
        let mut obs_warning = None;
        if let Some(observers) = self.observers.as_mut() {
            match observers.prepare_handoff(&self.plan, &plan, OBSERVATION_HANDOFF_BUDGET) {
                Ok(handoff) => {
                    obs_handoff = Some(handoff);
                }
                Err(error) => {
                    obs_refused = true;
                    obs_warning = Some(format!(
                        "Observation handoff refused on structural replacement: {error}"
                    ));
                }
            }
            if let Some(telemetry) = observers.telemetry_mut() {
                let _ = telemetry.take_retired_handoff();
                if !obs_refused {
                    match telemetry.prepare_handoff_mapped(
                        &self.plan,
                        &plan,
                        OBSERVATION_HANDOFF_BUDGET,
                        |old_slot| self.observation.remap_slot(old_slot, &observation),
                    ) {
                        Ok(handoff) => {
                            let _ = telemetry.stage_handoff(handoff);
                        }
                        Err(error) => {
                            let _ = telemetry.clear_staged_handoff();
                            obs_handoff = None;
                            obs_refused = true;
                            obs_warning = Some(format!(
                                "Telemetry handoff refused on structural replacement: {error}"
                            ));
                        }
                    }
                } else {
                    let _ = telemetry.clear_staged_handoff();
                }
            }
        }

        let quota_cap =
            usize::try_from(LIVE_EVENT_QUOTA.get()).map_err(|_| JobError::Limit("event quota"))?;
        let pass_varying = pattern_is_pass_varying(&snapshot, self.pattern);
        self.version = planned_version;
        self.pending_replacement = Some(PendingPatternReplacement {
            stream,
            plan,
            host,
            limits,
            observation,
            obs_handoff,
            obs_refused,
            obs_warning,
            snapshot,
            pending_retarget_clock,
            tracks_full_pattern,
            pass_varying,
            range,
            transpose,
            tuning,
            voices,
            params,
            param_warning,
            active_overrides: next_active_overrides,
            seq_source,
            monitor_source,
            seq_serial: EventSerial::default(),
            monitor_serial: EventSerial::default(),
            pending_outcomes: Vec::with_capacity(quota_cap),
            sounding_seq: Vec::new(),
            pending_seq_releases: Vec::new(),
            active_monitor: BTreeMap::new(),
            pending_monitor_releases: Vec::new(),
            schedule,
            prepared_pass: producer.pass,
            fading: false,
            fade_position: 0,
            // A stop has ended the notes of the incumbent. Only a seek starts them again.
            chased_on_fade_start: !(self.playing || self.chase_after_seek),
            chased_at: SampleTime::ZERO,
            next_frame_at: SampleTime::ZERO,
        });
        Ok(PatternReplaceCompiledAttempt::Queued)
    }

    pub(super) fn finish_replacement(
        &mut self,
        pending: PendingPatternReplacement,
    ) -> Result<(), JobError> {
        // Retire incumbent stream cleanly before installing successor state.
        let retire_result = self.cancel_incumbent_stream();
        if let Some(telemetry) = self.observers.as_mut().and_then(|o| o.telemetry_mut()) {
            let _ = telemetry.take_retired_handoff();
        }
        let PendingPatternReplacement {
            stream,
            plan,
            host,
            limits,
            observation,
            obs_warning,
            snapshot,
            tracks_full_pattern,
            pass_varying,
            range,
            transpose,
            tuning,
            voices,
            params,
            param_warning,
            active_overrides,
            seq_source,
            monitor_source,
            seq_serial,
            monitor_serial,
            pending_outcomes,
            sounding_seq,
            pending_seq_releases,
            active_monitor,
            pending_monitor_releases,
            schedule,
            prepared_pass,
            next_frame_at,
            ..
        } = pending;
        self.stream = stream;
        self.next_frame_at = next_frame_at;
        self.plan = plan;
        self.host = host;
        self.limits = limits;
        self.observation = observation;
        self.observation_warning = obs_warning;
        self.snapshot = snapshot;
        self.tracks_full_pattern = tracks_full_pattern;
        self.pass_varying = pass_varying;
        self.prepared_pass = prepared_pass;
        self.range = range;
        self.transpose = transpose;
        self.tuning = tuning;
        self.voices = voices;
        self.params = params;
        self.param_warning = param_warning;
        self.active_overrides = active_overrides;
        self.seq_source = seq_source;
        self.monitor_source = monitor_source;
        self.seq_serial = seq_serial;
        self.monitor_serial = monitor_serial;
        self.pending_outcomes = pending_outcomes;
        self.sounding_seq = sounding_seq;
        self.pending_seq_releases = pending_seq_releases;
        self.active_monitor = active_monitor;
        self.pending_monitor_releases = pending_monitor_releases;
        self.install_schedule(schedule);
        retire_result
    }
}
