//! Playback state shared with the UI signals.
use super::*;

pub(super) struct State {
    pub(super) current: RefCell<Option<Arc<Press>>>,
    pub(super) cancelled: RefCell<Option<(Arc<Press>, String)>>,
    pub(super) rejected:
        RefCell<BTreeMap<LiveParameterTarget, (pert_ui::parameter::EditToken, &'static str)>>,
    pub(super) rejection: crate::console::Status,
    pub(super) failed_key: RefCell<std::sync::Weak<Press>>,
    pub(super) physical: Cell<Option<(InstrumentId, MidiNote)>>,
    pub(super) hold: Signal<bool>,
    pub(super) audio: Signal<bool>,
    pub(super) repeat: Signal<bool>,
    pub(super) preview_loop: Signal<Option<(SampleId, SampleRegion)>>,
    pub(super) sample_head: Signal<Vec<(SampleId, SampleFrame)>>,
    pub(super) position: Signal<Option<SongTick>>,
    pub(super) meters: Signal<Option<Rc<MeterWindow>>>,
    pub(super) loop_at: Signal<Option<(PatternId, LoopPassIndex, ClipTick)>>,
    pub(super) status: crate::console::Status,
    pub(super) live: Signal<String>,
    /// The latest key played over a loop and where it fell.
    pub(super) heard: Signal<String>,
    pub(super) recent: Signal<Vec<super::super::keyboard::Recent>>,
    pub(super) take: Signal<Take>,
    /// The take that is being recorded.
    pub(super) recording: Signal<Option<Rc<Live>>>,
    /// The parts of a finished take to draw in its pattern.
    pub(super) kept: Signal<Kept>,
    pub(super) layer: RefCell<Option<(PatternId, sequence::Layer)>>,
    pub(super) metronome: Arc<AtomicBool>,
    pub(super) warning: crate::console::Status,
    pub(super) underrun: Signal<String>,
    /// Render times of the latest playback.
    pub(super) load: Signal<String>,
    /// Kept after its end, for those times only.
    pub(super) latest: RefCell<Option<Arc<Press>>>,
    pub(super) underrun_missing: Cell<FrameCount>,
    pub(super) underrun_detailed: Cell<bool>,
    pub(super) last_underrun_log: Cell<Option<(std::time::Instant, FrameCount)>>,
    pub(super) previous: Signal<String>,
    pub(super) waiting: Cell<Option<(live_edit::PublicationId, live_edit::Phase)>>,
    /// The arrangement compiles an edit that is not heard yet.
    pub(super) updating: Cell<bool>,
    /// A confirmation read while a plan was on its way, shown if it came after it.
    pub(super) deferred: RefCell<Option<live_edit::Publication>>,
    /// The project behind the running plan, once an edit has replaced the first one.
    pub(super) plan: Cell<Option<RevisionOrdinal>>,
    /// What the running plan itself warns about.
    pub(super) plan_warning: RefCell<String>,
    /// Set while the newest edit cannot play and `warning` says why.
    pub(super) refused: Cell<Option<RevisionOrdinal>>,
    pub(super) drafts: RefCell<BTreeMap<LiveParameterTarget, Draft>>,
    pub(super) rate: Cell<perty_core::units::DeviceSampleRate>,
    pub(super) available: RefCell<Option<BTreeSet<LiveParameterTarget>>>,
    pub(super) snapshot: RefCell<ProjectSnapshot>,
    /// What to say when the playback has followed to a revision.
    pub(super) following: RefCell<Option<(ProjectRevision, String)>>,
    pub(super) running_snapshot: RefCell<Option<ProjectSnapshot>>,
    pub(super) pending_committed: RefCell<VecDeque<(live_edit::PublicationId, ProjectSnapshot)>>,
    pub(super) arrangement_synced_ordinal: Cell<u64>,
    pub(super) settled: Cell<bool>,
}

impl State {
    pub(super) fn show_rejections(&self) -> Result<(), RuntimeError> {
        self.rejection.set(
            self.rejected
                .borrow()
                .iter()
                .map(|(target, (_, reason))| live_edit::format_rejection(target, reason))
                .collect::<Vec<_>>()
                .join(" · "),
        )
    }

    pub(super) fn apply_prepared_targets(
        &self,
        press: &Arc<Press>,
        rate: perty_core::units::DeviceSampleRate,
        targets: BTreeSet<LiveParameterTarget>,
    ) -> Result<(), RuntimeError> {
        self.rate.set(rate);
        // A gesture can begin while device negotiation or preparation is still running.
        let running = self.running_snapshot.borrow();
        let mut drafts = self.drafts.borrow_mut();
        drafts.retain(|target, draft| {
            if !targets.contains(target) {
                return false;
            }
            if target.cutoff_node().is_some() {
                let nyquist = rate.as_f32() / 2.0;
                draft.restore_value = draft
                    .restore_value
                    .filter(|val| val.as_f32() < nyquist)
                    .or_else(|| {
                        running
                            .as_ref()
                            .and_then(|snap| live_edit::read_target_value(snap, target))
                            .filter(|val| val.as_f32() < nyquist)
                    });
                if draft.edit.value.as_f32() >= nyquist {
                    self.rejected
                        .borrow_mut()
                        .insert(target.clone(), (draft.token.clone(), "At or above Nyquist"));
                    return false;
                }
            }
            draft.restore_value.is_some()
        });
        drop(running);
        self.rejected
            .borrow_mut()
            .retain(|target, _| targets.contains(target));
        drop(drafts);
        self.show_rejections()?;
        self.available.replace(Some(targets));
        self.hold_drafts(press)
    }

    /// Lets go of every dial whose value `after` changes.
    pub(super) fn settle_drafts(
        &self,
        before: &ProjectSnapshot,
        after: &ProjectSnapshot,
    ) -> Result<(), RuntimeError> {
        let same = |target: &LiveParameterTarget| {
            live_edit::read_target_value(before, target)
                == live_edit::read_target_value(after, target)
        };
        self.drafts.borrow_mut().retain(|target, draft| {
            draft.edit.revision = after.revision();
            same(target)
        });
        self.rejected.borrow_mut().retain(|target, _| same(target));
        self.show_rejections()
    }

    /// Plays on with the dials whose value `after` took, until its settings arrive. The end of
    /// the drag would put the old value back.
    pub(super) fn commit_drafts(
        &self,
        press: &Press,
        before: &ProjectSnapshot,
        after: &ProjectSnapshot,
    ) {
        if self.available.borrow().is_none() {
            return;
        }
        let nyquist = self.rate.get().as_f32() / 2.0;
        self.drafts.borrow_mut().retain(|target, _| {
            let value = live_edit::read_target_value(after, target);
            let Some(value) = value.filter(|value| {
                live_edit::read_target_value(before, target) != Some(*value)
                    && (target.cutoff_node().is_none() || value.as_f32() < nyquist)
            }) else {
                return true;
            };
            let edit = live_edit::Edit {
                phase: live_edit::Phase::Committed,
                revision: after.revision(),
                target: target.clone(),
                value,
            };
            // A draft that is not sent goes back when the drag ends.
            press.controls.publish(edit).is_err()
        });
    }

    /// Sends every dial that is held to a plan that does not have its value.
    pub(super) fn hold_drafts(&self, press: &Press) -> Result<(), RuntimeError> {
        if self.available.borrow().is_none() {
            return Ok(());
        }
        self.waiting.set(None);
        for draft in self.drafts.borrow().values() {
            let publication = press
                .controls
                .publish(draft.edit.clone())
                .map_err(pert_ui::ApplicationError::new)?;
            self.waiting
                .set(Some((publication.id, publication.edit.phase)));
        }
        Ok(())
    }

    pub(super) fn surface_live_underrun(&self, press: &Press) -> Result<(), RuntimeError> {
        let missing = press.missed();
        if missing == FrameCount::ZERO
            || self.underrun_detailed.get()
            || missing == self.underrun_missing.get()
        {
            return Ok(());
        }
        self.record_live_underrun(
            UnderrunReport {
                missing,
                active: None,
            },
            false,
        )
    }

    pub(super) fn record_live_underrun(
        &self,
        underrun: UnderrunReport,
        detailed: bool,
    ) -> Result<(), RuntimeError> {
        let message = format_underrun(underrun);
        self.underrun.set(message.clone())?;
        self.underrun_missing.set(underrun.missing);
        if detailed {
            self.underrun_detailed.set(true);
        }
        let should_log = match self.last_underrun_log.get() {
            None => true,
            Some((at, logged_missing)) => {
                underrun.missing > logged_missing
                    && at.elapsed() >= std::time::Duration::from_secs(2)
            }
        };
        if should_log {
            eprintln!("[studio] {message}");
            self.last_underrun_log
                .set(Some((std::time::Instant::now(), underrun.missing)));
        }
        Ok(())
    }

    pub(super) fn end_controls(&self) -> Result<(), RuntimeError> {
        self.sample_head.set(Vec::new())?;
        self.preview_loop.set(None)?;
        self.position.set(None)?;
        self.meters.set(None)?;
        self.loop_at.set(None)?;
        self.rejected.borrow_mut().clear();
        self.rejection.set(String::new())?;
        self.drafts.borrow_mut().clear();
        self.running_snapshot.take();
        self.following.take();
        self.pending_committed.borrow_mut().clear();
        self.previous.set(String::new())?;
        self.warning.set(String::new())?;
        self.heard.set(String::new())?;
        self.take.set(Take::default())?;
        self.recording.set(None)?;
        self.underrun.set(String::new())?;
        self.underrun_missing.set(FrameCount::ZERO);
        self.underrun_detailed.set(false);
        self.last_underrun_log.set(None);
        self.updating.set(false);
        self.refused.set(None);
        self.deferred.take();
        self.plan.set(None);
        self.plan_warning.take();
        // A committed edit is in the project and plays the next time.
        let preview = self
            .waiting
            .take()
            .is_some_and(|(_, phase)| phase != live_edit::Phase::Committed);
        self.live.set(if preview {
            "Preview cancelled".into()
        } else {
            String::new()
        })
    }

    // The mailbox is just a wake-up. Consume the cancelled gesture before
    // accepting any newer UI action, even if delivery is delayed.
    pub(super) fn finish_cancel(&self, preserve_toggle: bool) -> Result<(), RuntimeError> {
        if let Some((press, message)) = self.cancelled.take() {
            self.end_controls()?;
            if !matches!(press.source, Source::Sample(_) | Source::Capture(_)) {
                self.show_load(&press)?;
            }
            if !preserve_toggle && press.latch && !press.released() {
                self.hold.set(false)?;
            }
            self.status.set(press.diagnostic(message))?;
        }
        Ok(())
    }
}
