//! The loop that keeps the device supplied with rendered blocks.
use super::*;
use std::ops::ControlFlow;

pub(super) struct Stream<'a> {
    pub(super) press: &'a Arc<Press>,
    pub(super) ui: &'a UiSender<Report>,
    pub(super) repeat: &'a AtomicBool,
    pub(super) seek: &'a Mutex<Option<SongTick>>,
    /// The loop of the project, and the one that playback has.
    pub(super) region: &'a Mutex<Option<TransportLoop>>,
    pub(super) around: Option<TransportLoop>,
    pub(super) updates: &'a ArrangementUpdates,
    pub(super) ready: &'a Mutex<Option<CompiledCandidate>>,
    /// What the compiler compares an edit with.
    pub(super) playing: &'a Mutex<SettingsBase>,
    pub(super) playback: &'a mut ArrangementPlayback,
    pub(super) device: &'a mut Option<Device>,
    pub(super) notifications: PendingNotifications,
    pub(super) replacement: Replacement,
    pub(super) edits: Edits,
    pub(super) clock: Clock,
    pub(super) observation: Option<AnalysisClock>,
    pub(super) underruns: UnderrunMonitor,
    /// The seek that the rendered frames follow.
    pub(super) generation: SeekGeneration,
    /// An accepted seek that has not reached the output yet.
    pub(super) seeking: Option<SeekGeneration>,
    pub(super) next_meter: Instant,
    pub(super) period: Duration,
}

/// Takes a value without ever waiting for the thread that leaves it.
fn try_take<T>(slot: &Mutex<Option<T>>) -> Result<Option<T>, JobError> {
    match slot.try_lock() {
        Ok(mut slot) => Ok(slot.take()),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Poisoned(_)) => Err(JobError::Poisoned),
    }
}

impl Stream<'_> {
    pub(super) fn run(mut self) -> Result<(), JobError> {
        while !self.stopped() {
            if !self.notify() {
                break;
            }
            if !self.clock.ended() {
                // New settings wait for every live value that was sent, so they come first.
                self.take_replacement()?;
                self.take_edits()?;
                self.take_loop()?;
                self.take_seek()?;
            }
            let mut block = [0.0_f32; BLOCK * 2];
            let rendered = if self.clock.ended() {
                None
            } else {
                Some(self.render(&mut block)?)
            };
            self.clock.submit(rendered.map(|(position, _)| position))?;
            let heard = self.output(&block, rendered.map(|(_, elapsed)| elapsed))?;
            if let Some(clock) = &mut self.observation {
                let observed = if rendered.is_some() {
                    super::super::super::device::BLOCK_FRAMES
                } else {
                    FrameCount::ZERO
                };
                clock.advance(observed, self.clock.queued_audio(heard)?, false);
                self.replacement.observe(clock);
            }
            self.clock.advance(heard);
            if !self.notify() {
                break;
            }
            let now = Instant::now();
            if now >= self.next_meter || self.clock.ended() {
                self.clock.stage_meter(self.playback);
                self.next_meter = now + Duration::from_millis(50);
            }
            if self.notifications.updated.is_none()
                && let Some(event) = self.clock.meter(heard, self.generation)
            {
                match self.ui.send(self.report(event)) {
                    Ok(()) => self.clock.clear_meter(),
                    Err(SendError::Full(_)) => {} // Retry the same window.
                    Err(SendError::Closed(_)) => break,
                }
            }
            if self.finish(heard)?.is_break() || self.report_position().is_break() {
                break;
            }
        }
        Ok(())
    }

    fn stopped(&self) -> bool {
        self.press.stopped() || self.ui.is_closed()
    }

    fn report(&self, event: Event) -> Report {
        Report {
            press: self.press.clone(),
            event,
        }
    }

    /// Sends what waits for the UI. Returns false when the UI is gone.
    fn notify(&mut self) -> bool {
        if !self.clock.ended()
            && self.device.is_some()
            && let Some(report) = self.underruns.poll(Instant::now(), self.press.missed())
        {
            self.notifications.set_underrun(report);
        }
        self.notifications.try_flush(self.ui, self.press)
    }

    /// Drains live quantum-rate parameter previews and commits before rendering.
    fn take_edits(&mut self) -> Result<(), JobError> {
        let submit = self.press.controls.submit_arrangement(
            self.playback,
            &self.edits.installed,
            &mut self.edits.previews,
            &mut self.edits.in_flight,
        )?;
        if let Some(revision) = submit.rejected_commit {
            self.notifications.set_rejected(revision);
        }
        if submit.dismissed_preview {
            self.notifications.applied = true;
        }
        Ok(())
    }

    /// Takes in a compiled candidate, or the reason that there is none.
    fn arrive(&mut self, candidate: Option<CompiledCandidate>) {
        if let Some(candidate) = candidate
            && let Some(warning) = self.replacement.arrive(candidate, self.updates)
        {
            self.notifications.set_warning(warning);
        }
    }

    /// Picks up the latest compiled candidate and offers it to the renderer.
    fn take_replacement(&mut self) -> Result<(), JobError> {
        let candidate = try_take(self.ready)?;
        self.arrive(candidate);
        let mut settled = None;
        let warning = self.replacement.submit(self.updates, |compiled| {
            let previews = &self.edits.previews;
            match compiled {
                Compiled::Plan(program) => {
                    let attempt = self.playback.replace_running_compiled(program, previews)?;
                    Ok(match attempt {
                        ReplaceCompiledAttempt::Queued => Offer::Queued,
                        ReplaceCompiledAttempt::Busy(program) => {
                            Offer::Busy(Compiled::Plan(program))
                        }
                    })
                }
                Compiled::Settings(settings) => {
                    // These are taken at once, or not at all.
                    settled = Some(match self.playback.change_settings(*settings, previews)? {
                        SettingsAttempt::Taken => ReplacementStatus::Installed,
                        SettingsAttempt::Stale => ReplacementStatus::Refused,
                        SettingsAttempt::Busy(settings) => {
                            return Ok(Offer::Busy(Compiled::Settings(Box::new(settings))));
                        }
                    });
                    Ok(Offer::Queued)
                }
            }
        });
        if let Some(warning) = warning {
            self.notifications.set_warning(warning);
        }
        self.settle_replacement(settled)
    }

    fn settle_replacement(&mut self, status: Option<ReplacementStatus>) -> Result<(), JobError> {
        match status {
            Some(ReplacementStatus::Installed) => self.install()?,
            Some(ReplacementStatus::Refused) => {
                if let Some(warning) = self.replacement.refused(self.updates)? {
                    self.notifications.set_warning(warning);
                }
            }
            None => {}
        }
        Ok(())
    }

    fn take_loop(&mut self) -> Result<(), JobError> {
        let region = match self.region.try_lock() {
            Ok(region) => *region,
            Err(TryLockError::WouldBlock) => return Ok(()),
            Err(TryLockError::Poisoned(_)) => return Err(JobError::Poisoned),
        };
        if region != self.around {
            self.around = region;
            self.playback.set_loop(region);
        }
        Ok(())
    }

    fn take_seek(&mut self) -> Result<(), JobError> {
        let request = match self.seek.try_lock() {
            Ok(mut slot) => slot
                .take()
                .map(|tick| (tick, self.updates.seek_generation())),
            Err(TryLockError::WouldBlock) => None,
            Err(TryLockError::Poisoned(_)) => return Err(JobError::Poisoned),
        };
        let Some((target, generation)) = request else {
            return Ok(());
        };
        self.seeking = Some(generation);
        if target < self.playback.end_tick() {
            self.playback.seek(target)?;
            // A seek can take effect synchronously, even at the same output
            // origin as a wrap. Deferred jumps also reset when render applies them.
            if let Some(clock) = &self.observation {
                clock.discontinuity();
            }
            self.clock.report_soon(Instant::now());
        } else {
            // Nothing jumps, but the UI has cleared what it showed.
            self.playback.clear_mixer_levels();
        }
        self.settle_seek();
        Ok(())
    }

    /// Readings belong to a seek once its frames are rendered. A jump can wait for
    /// a plan swap, and the frames before it still describe the old position.
    fn settle_seek(&mut self) {
        if !self.playback.seek_pending()
            && let Some(generation) = self.seeking.take()
        {
            self.generation = generation;
            self.clock.clear_meter();
            self.next_meter = Instant::now();
        }
    }

    /// Renders one block and settles what the renderer has confirmed. Returns the
    /// block's position and how long it took to render.
    fn render(&mut self, block: &mut [f32; BLOCK * 2]) -> Result<(SongTick, Duration), JobError> {
        let origin = self.playback.observation_origin();
        let start = Instant::now();
        let progress = self
            .playback
            .render(block, self.repeat.load(Ordering::Acquire))?;
        let elapsed = start.elapsed();
        self.settle_seek();
        if origin != self.playback.observation_origin()
            && let Some(clock) = &self.observation
        {
            clock.discontinuity();
        }
        self.underruns.record_render(elapsed);
        self.press.load.record(elapsed, self.period);
        self.settle_replacement(progress.replacement)?;
        let confirmed = live_edit::confirm_arrangement(self.playback, &mut self.edits.in_flight);
        if let Some(committed) = confirmed.latest_committed {
            self.press.controls.record_committed(committed);
        }
        if let Some(latest) = confirmed.latest
            && self.press.controls.acknowledge(latest)?
        {
            self.notifications.applied = true;
        }
        if progress.finished {
            self.clock.end_with_next_block()?;
        }
        Ok((progress.position, elapsed))
    }

    /// Carries live edits over to the plan that has just been faded in.
    fn install(&mut self) -> Result<(), JobError> {
        self.clock.retire_meter();
        self.press.controls.supersede_confirmed();
        self.next_meter = Instant::now();
        *self.playing.lock().map_err(|_| JobError::Poisoned)? =
            self.playback.settings_base().clone();
        let Some(snapshot) = self.replacement.installed() else {
            return Ok(());
        };
        // Publish before device backpressure. The block loop retries on contention.
        if let Some(clock) = &self.observation {
            self.replacement.observe(clock);
        }
        if self
            .edits
            .install(&snapshot, &self.press.controls, self.playback)?
        {
            self.notifications.applied = true;
        }
        self.clock.report_soon(Instant::now());
        self.notifications.set_updated(Event::ArrangementUpdated(
            snapshot,
            self.playback.live_targets().cloned().collect(),
            self.playback.parameter_warning().map(str::to_owned),
        ));
        Ok(())
    }

    /// Hands a block to the device, or waits its duration without one. Returns the
    /// number of frames heard so far.
    fn output(
        &mut self,
        block: &[f32; BLOCK * 2],
        elapsed: Option<Duration>,
    ) -> Result<usize, JobError> {
        let Some(sink) = self.device else {
            return Ok(self.clock.pace());
        };
        if let Some(elapsed) = elapsed {
            sink.observe_block(elapsed, self.period, self.press.missed())?;
        }
        sink.publish(block)?;
        let queued = sink.queued()?.as_usize().ok_or(JobError::State)?;
        Ok(self.clock.heard(queued))
    }

    /// Reports installed plans and failed edits before the end. Nothing is played any
    /// more, so this may wait for the compiler's lock and for the UI.
    fn report_outcomes(&mut self) -> Result<ControlFlow<()>, JobError> {
        while !self.stopped() {
            let candidate = self.ready.lock().map_err(|_| JobError::Poisoned)?.take();
            self.arrive(candidate);
            if !self.notifications.has_outcome() {
                break;
            }
            if !self.notifications.try_flush(self.ui, self.press) {
                return Ok(ControlFlow::Break(()));
            }
            if self.notifications.has_outcome() {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    /// Closes the device and reports the end once everything has been heard.
    fn finish(&mut self, heard: usize) -> Result<ControlFlow<()>, JobError> {
        let margin = || {
            self.device
                .as_ref()
                .map_or(FrameCount::ZERO, Device::drain_margin)
                .as_usize()
                .ok_or(JobError::State)
        };
        if !self.clock.drained(heard, margin)? {
            return Ok(ControlFlow::Continue(()));
        }
        if let Some(sink) = self.device.take() {
            sink.finish()?;
        }
        if let Some(clock) = &self.observation {
            clock.finish();
        }
        if self.report_outcomes()?.is_break() {
            return Ok(ControlFlow::Break(()));
        }
        // The last frames end up in a window even if the UI was slow to take the
        // one before it.
        if let Some(event) = self.clock.meter(heard, self.generation)
            && !self.stopped()
        {
            // Refused only after a stop or without a UI, as checked below.
            let _delivered = send(self.ui, self.report(event));
        }
        // An edit can fail while either report waits for room.
        while !self.stopped() {
            if self.report_outcomes()?.is_break() {
                break;
            }
            match self.ui.send(self.report(Event::Finished)) {
                // A disconnected UI no longer needs the terminal report.
                Ok(()) | Err(SendError::Closed(_)) => break,
                Err(SendError::Full(_)) => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        Ok(ControlFlow::Break(()))
    }

    /// Shows the position being heard. A newer position replaces a missed one, so
    /// the audio producer never waits for paint.
    fn report_position(&mut self) -> ControlFlow<()> {
        let Some(position) = self.clock.due(Instant::now()) else {
            return ControlFlow::Continue(());
        };
        match self.ui.send(self.report(Event::Position(position))) {
            Ok(()) | Err(SendError::Full(_)) => {}
            Err(SendError::Closed(_)) => return ControlFlow::Break(()),
        }
        self.clock.reported(Instant::now());
        ControlFlow::Continue(())
    }
}
