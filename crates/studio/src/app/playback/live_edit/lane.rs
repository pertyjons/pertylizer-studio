//! Carries edits to the worker and confirmations back.
use super::*;

/// Scoped to one press. Equal values within a gesture can be separate writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub(in crate::app::playback) struct PublicationId(u64);

/// A committed edit, which may have been coalesced with a later gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::playback) struct Commit {
    pub id: PublicationId,
    pub revision: ProjectRevision,
}

#[derive(Clone, Debug)]
pub(in crate::app::playback) struct Publication {
    pub id: PublicationId,
    pub edit: Edit,
    /// Newest `Phase::Committed` publication covered by this publication (either itself
    /// when `Committed`, or a prior `Committed` edit coalesced on the same target).
    pub covered_committed: Option<Commit>,
}

pub(in crate::app::playback) struct Confirmed {
    pub latest: Option<Publication>,
    pub latest_committed: Option<PublicationId>,
}

#[derive(Default)]
pub(in crate::app::playback) struct ArrangementSubmit {
    pub rejected_commit: Option<ProjectRevision>,
    pub dismissed_preview: bool,
}

impl ArrangementSubmit {
    /// Keeps the newest commit that was refused. A gesture on top of it can carry
    /// another revision, so the commit names its own.
    fn reject(&mut self, publication: &Publication) {
        let refused = publication.covered_committed.map(|commit| commit.revision);
        self.rejected_commit = [self.rejected_commit, refused]
            .into_iter()
            .flatten()
            .max_by_key(|revision| revision.ordinal());
    }
}

#[derive(Default)]
pub(super) struct Pending {
    last: PublicationId,
    pub(super) entries: Vec<Publication>,
    cleared_overrides: Vec<LiveParameterTarget>,
    /// A commit under a gesture that was dropped before the worker took it in.
    dropped: Option<Commit>,
}

#[derive(Default)]
pub(in crate::app::playback) struct Lane {
    pub(super) pending: Mutex<Pending>,
    /// The newest project whose settings a held key plays on with.
    settings: Mutex<Option<ProjectSnapshot>>,
    pub(super) receipt: Mutex<Option<Publication>>,
    /// Highest confirmed `Phase::Committed` publication ID, tracked independently of the
    /// single-slot UI status receipt so newer previews can never hide a committed confirmation.
    pub(super) last_committed: AtomicU64,
    /// Highest rejected non-committed (`Preview`/`Restored`) publication ID so the UI can clear
    /// its matching `waiting` marker without disturbing newer gestures.
    pub(super) last_dismissed: AtomicU64,
    /// Highest confirmed publication ID of any phase.
    confirmed: AtomicU64,
    /// The value of `confirmed` when a plan was last installed.
    superseded: AtomicU64,
}

pub(super) fn lane_error<T>(_: std::sync::PoisonError<T>) -> JobError {
    JobError::Execution {
        stage: JobStage::Rendering,
        message: "Preview parameter queue failed".into(),
    }
}

impl Lane {
    pub fn change_settings(&self, snapshot: ProjectSnapshot) -> Result<(), JobError> {
        *self.settings.lock().map_err(lane_error)? = Some(snapshot);
        Ok(())
    }

    pub fn take_settings(&self) -> Result<Option<ProjectSnapshot>, JobError> {
        Ok(self.settings.lock().map_err(lane_error)?.take())
    }

    pub fn record_committed(&self, id: PublicationId) {
        self.last_committed.fetch_max(id.0, Ordering::AcqRel);
    }

    pub fn last_committed(&self) -> PublicationId {
        PublicationId(self.last_committed.load(Ordering::Acquire))
    }

    pub fn record_dismissed(&self, id: PublicationId) {
        self.last_dismissed.fetch_max(id.0, Ordering::AcqRel);
    }

    pub fn last_dismissed(&self) -> PublicationId {
        PublicationId(self.last_dismissed.load(Ordering::Acquire))
    }

    /// Notes at an installation which confirmations came before it.
    pub fn supersede_confirmed(&self) {
        let confirmed = self.confirmed.load(Ordering::Acquire);
        self.superseded.fetch_max(confirmed, Ordering::AcqRel);
    }

    pub fn superseded(&self) -> PublicationId {
        PublicationId(self.superseded.load(Ordering::Acquire))
    }

    /// One wake-up covers every newer receipt until the UI takes it.
    pub fn acknowledge(&self, publication: Publication) -> Result<bool, JobError> {
        if let Some(committed) = publication.covered_committed {
            self.record_committed(committed.id);
        }
        self.confirmed.fetch_max(publication.id.0, Ordering::AcqRel);
        Ok(self
            .receipt
            .lock()
            .map_err(lane_error)?
            .replace(publication)
            .is_none())
    }

    pub fn take_receipt(&self) -> Result<Option<Publication>, JobError> {
        Ok(self.receipt.lock().map_err(lane_error)?.take())
    }

    pub fn publish(&self, edit: Edit) -> Result<Publication, JobError> {
        // Bound by the live parameter set, independent of drag length.
        // A drag can publish many values at the same project revision.
        // Keep the most recent publication last even across different targets.
        let mut pending = self.pending.lock().map_err(lane_error)?;
        let id = PublicationId(
            pending
                .last
                .0
                .checked_add(1)
                .ok_or(JobError::Limit("parameter publications"))?,
        );
        pending.last = id;
        let mut prior_committed = None;
        pending.entries.retain(|previous| {
            if previous.edit.target == edit.target {
                prior_committed = [prior_committed, previous.covered_committed]
                    .into_iter()
                    .flatten()
                    .max_by_key(|commit: &Commit| commit.id);
                false
            } else {
                true
            }
        });
        let covered_committed = if edit.phase == Phase::Committed {
            Some(Commit {
                id,
                revision: edit.revision,
            })
        } else {
            prior_committed
        };
        let publication = Publication {
            id,
            edit,
            covered_committed,
        };
        pending
            .cleared_overrides
            .retain(|previous| previous != &publication.edit.target);
        pending.entries.push(publication.clone());
        Ok(publication)
    }

    /// Clear any pending preview entry and cached arrangement preview override for `target`
    /// when a drag ends without a valid restore value for the running plan.
    pub fn clear_override(&self, target: LiveParameterTarget) -> Result<(), JobError> {
        let mut pending = self.pending.lock().map_err(lane_error)?;
        let Pending {
            entries, dropped, ..
        } = &mut *pending;
        entries.retain(|previous| {
            let keep = previous.edit.target != target || previous.edit.phase == Phase::Committed;
            if !keep {
                *dropped = [*dropped, previous.covered_committed]
                    .into_iter()
                    .flatten()
                    .max_by_key(|commit| commit.id);
            }
            keep
        });
        if !pending.cleared_overrides.contains(&target) {
            pending.cleared_overrides.push(target);
        }
        Ok(())
    }

    /// Takes the dials that were moved. Take them before the newest project, so that none
    /// is newer than the settings it is put on.
    pub fn take(&self) -> Result<Vec<Publication>, JobError> {
        let mut guard = self.pending.lock().map_err(lane_error)?;
        guard.cleared_overrides.clear();
        Ok(std::mem::take(&mut guard.entries))
    }

    /// Puts the dials on the settings of `sounding`. That project holds what was sent before
    /// it, and a dial that is still held was sent again.
    pub fn submit(
        changes: Vec<Publication>,
        sounding: ProjectRevision,
        mut set: impl FnMut(&Edit) -> Result<UpdateVersion, JobError>,
        batch: &mut Vec<(Publication, UpdateVersion)>,
    ) -> Result<(), JobError> {
        batch.clear();
        for publication in changes {
            if publication.edit.revision.ordinal() < sounding.ordinal() {
                continue;
            }
            let version = set(&publication.edit)?;
            batch.push((publication, version));
        }
        Ok(())
    }

    /// Drain pending live edits onto a streaming `ArrangementPlayback`, tracking active
    /// uncommitted preview overrides (to survive concurrent structural replacements) and
    /// appending in-flight receipts to confirm once applied.
    ///
    /// When a `Phase::Restored` or `Phase::Committed` arrives from an older revision than
    /// `installed_snapshot`, its value is resolved from `installed_snapshot`, so that it cannot
    /// overwrite a parameter changed by newly installed settings or a new plan.
    ///
    /// Returns the revision of a rejected `Phase::Committed` edit (if any) so the caller can
    /// desynchronize the live lane and trigger a full background replacement instead of silently
    /// diverging from the authored document.
    pub fn submit_arrangement(
        &self,
        playback: &mut ArrangementPlayback,
        installed_snapshot: &ProjectSnapshot,
        preview_overrides: &mut BTreeMap<LiveParameterTarget, ParameterValue>,
        in_flight: &mut Vec<(Publication, UpdateVersion)>,
    ) -> Result<ArrangementSubmit, JobError> {
        let (changes, cleared, dropped) = match self.pending.try_lock() {
            Ok(mut guard) => (
                std::mem::take(&mut guard.entries),
                std::mem::take(&mut guard.cleared_overrides),
                guard.dropped.take(),
            ),
            Err(std::sync::TryLockError::WouldBlock) => return Ok(ArrangementSubmit::default()),
            Err(std::sync::TryLockError::Poisoned(_)) => {
                return Err(JobError::Execution {
                    stage: JobStage::Rendering,
                    message: "Preview parameter queue failed".into(),
                });
            }
        };
        for target in cleared {
            preview_overrides.remove(&target);
        }
        let installed_ordinal = installed_snapshot.revision().ordinal().as_u64();
        // A dropped commit never reached the renderer, so the project is compiled.
        let mut outcome = ArrangementSubmit {
            rejected_commit: dropped.map(|commit| commit.revision),
            ..Default::default()
        };
        for mut publication in changes {
            if !playback.has_live_target(&publication.edit.target) {
                preview_overrides.remove(&publication.edit.target);
                outcome.reject(&publication);
                if publication.edit.phase != Phase::Committed {
                    self.record_dismissed(publication.id);
                    outcome.dismissed_preview = true;
                }
                continue;
            }
            if publication.edit.phase != Phase::Preview
                && publication.edit.revision.ordinal().as_u64() < installed_ordinal
            {
                let Some(fresh_value) =
                    read_target_value(installed_snapshot, &publication.edit.target)
                else {
                    preview_overrides.remove(&publication.edit.target);
                    self.record_dismissed(publication.id);
                    outcome.dismissed_preview = true;
                    continue;
                };
                publication.edit.value = fresh_value;
                publication.edit.revision = installed_snapshot.revision();
            }
            let Edit {
                target,
                value,
                revision,
                ..
            } = &publication.edit;
            // The settings of a commit that plays already have its value.
            let plays = publication.edit.phase == Phase::Committed
                && revision.ordinal().as_u64() <= installed_ordinal;
            let dial = if plays {
                Dial::LetGo
            } else {
                publication.edit.dial()
            };
            match playback.set_parameter(target, *value, dial) {
                Ok(version) => {
                    match publication.edit.phase {
                        Phase::Preview => {
                            preview_overrides
                                .insert(publication.edit.target.clone(), publication.edit.value);
                        }
                        Phase::Restored | Phase::Committed => {
                            preview_overrides.remove(&publication.edit.target);
                        }
                    }
                    in_flight.retain(|(prior, _)| prior.edit.target != publication.edit.target);
                    in_flight.push((publication, version));
                }
                Err(JobError::Execution { .. }) => {
                    // Rejecting an out-of-domain preview/restore or a target dropped by a
                    // queued structural replacement must never tear down arrangement playback,
                    // while a rejected committed edit signals the UI to re-sync via replacement.
                    preview_overrides.remove(&publication.edit.target);
                    outcome.reject(&publication);
                    if publication.edit.phase != Phase::Committed {
                        self.record_dismissed(publication.id);
                        outcome.dismissed_preview = true;
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Ok(outcome)
    }
}

/// Each 256-frame render crosses four 64-frame control boundaries. Confirm every
/// submitted slot before acknowledging the latest UI publication.
pub(in crate::app::playback) fn applied(
    applied: impl Fn(&LiveParameterTarget) -> Option<UpdateVersion>,
    batch: &[(Publication, UpdateVersion)],
) -> Result<Confirmed, JobError> {
    if batch
        .iter()
        .any(|(publication, version)| applied(&publication.edit.target) != Some(*version))
    {
        return Err(JobError::Execution {
            stage: JobStage::Rendering,
            message: "Renderer did not confirm the submitted parameter version".into(),
        });
    }
    let latest_committed = batch
        .iter()
        .filter_map(|(p, _)| p.covered_committed.map(|commit| commit.id))
        .max();
    Ok(Confirmed {
        latest: batch.last().map(|(publication, _)| publication.clone()),
        latest_committed,
    })
}

/// Drain any confirmed publications from `in_flight` on `ArrangementPlayback`, returning
/// both the newest confirmed publication (for UI status) and the highest confirmed
/// `Phase::Committed` publication ID (tracked independently of previews).
pub(in crate::app::playback) fn confirm_arrangement(
    playback: &ArrangementPlayback,
    in_flight: &mut Vec<(Publication, UpdateVersion)>,
) -> Confirmed {
    let mut latest = None;
    let mut latest_committed: Option<PublicationId> = None;
    in_flight.retain(|(publication, version)| {
        if playback.applied_parameter(&publication.edit.target) == Some(*version) {
            if let Some(Commit { id: cid, .. }) = publication.covered_committed {
                latest_committed = Some(latest_committed.map_or(cid, |prev| prev.max(cid)));
            }
            latest = Some(publication.clone());
            false
        } else {
            true
        }
    });
    Confirmed {
        latest,
        latest_committed,
    }
}
