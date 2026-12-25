//! Carries edits to the worker and confirmations back.
use super::*;

/// Scoped to one press. Equal values within a gesture can be separate writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub(in crate::app::playback) struct PublicationId(u64);

#[derive(Clone, Debug)]
pub(in crate::app::playback) struct Publication {
    pub id: PublicationId,
    pub edit: Edit,
    /// Highest `Phase::Committed` publication ID covered by this publication (either itself
    /// when `Committed`, or a prior `Committed` edit coalesced on the same target).
    pub covered_committed: Option<PublicationId>,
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

#[derive(Default)]
pub(super) struct Pending {
    last: PublicationId,
    pub(super) entries: Vec<Publication>,
    cleared_overrides: Vec<LiveParameterTarget>,
}

#[derive(Default)]
pub(in crate::app::playback) struct Lane {
    pub(super) pending: Mutex<Pending>,
    pub(super) receipt: Mutex<Option<Publication>>,
    /// Highest confirmed `Phase::Committed` publication ID, tracked independently of the
    /// single-slot UI status receipt so newer previews can never hide a committed confirmation.
    pub(super) last_committed: AtomicU64,
    /// Highest rejected non-committed (`Preview`/`Restored`) publication ID so the UI can clear
    /// its matching `waiting` marker without disturbing newer gestures.
    pub(super) last_dismissed: AtomicU64,
}

pub(super) fn lane_error<T>(_: std::sync::PoisonError<T>) -> JobError {
    JobError::Execution {
        stage: JobStage::Rendering,
        message: "Preview parameter queue failed".into(),
    }
}

impl Lane {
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

    /// One wake-up covers every newer receipt until the UI takes it.
    pub fn acknowledge(&self, publication: Publication) -> Result<bool, JobError> {
        if let Some(committed) = publication.covered_committed {
            self.record_committed(committed);
        }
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
                if let Some(cid) = previous.covered_committed {
                    prior_committed =
                        Some(prior_committed.map_or(cid, |old: PublicationId| old.max(cid)));
                }
                false
            } else {
                true
            }
        });
        let covered_committed = if edit.phase == Phase::Committed {
            Some(id)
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
        pending.entries.retain(|previous| {
            previous.edit.target != target || previous.edit.phase == Phase::Committed
        });
        if !pending.cleared_overrides.contains(&target) {
            pending.cleared_overrides.push(target);
        }
        Ok(())
    }

    pub fn submit(
        &self,
        mut set: impl FnMut(&LiveParameterTarget, ParameterValue) -> Result<UpdateVersion, JobError>,
        batch: &mut Vec<(Publication, UpdateVersion)>,
    ) -> Result<(), JobError> {
        let changes = {
            let mut guard = self.pending.lock().map_err(lane_error)?;
            guard.cleared_overrides.clear();
            std::mem::take(&mut guard.entries)
        };
        batch.clear();
        for publication in changes {
            let version = set(&publication.edit.target, publication.edit.value)?;
            batch.push((publication, version));
        }
        Ok(())
    }

    /// Drain pending live edits onto a streaming `ArrangementPlayback`, tracking active
    /// uncommitted preview overrides (to survive concurrent structural replacements) and
    /// appending in-flight receipts to confirm once applied.
    ///
    /// When a `Phase::Restored` arrives from an older plan revision than `installed_snapshot`,
    /// the restore value is resolved from `installed_snapshot` so a stale UI cancel cannot
    /// overwrite a parameter changed by a newly installed replacement.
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
        let (changes, cleared) = match self.pending.try_lock() {
            Ok(mut guard) => (
                std::mem::take(&mut guard.entries),
                std::mem::take(&mut guard.cleared_overrides),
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
        let mut outcome = ArrangementSubmit::default();
        for mut publication in changes {
            if !playback.has_live_target(&publication.edit.target) {
                preview_overrides.remove(&publication.edit.target);
                if publication.edit.phase == Phase::Committed
                    || publication.covered_committed.is_some()
                {
                    outcome.rejected_commit = Some(publication.edit.revision);
                }
                if publication.edit.phase != Phase::Committed {
                    self.record_dismissed(publication.id);
                    outcome.dismissed_preview = true;
                }
                continue;
            }
            if publication.edit.phase == Phase::Restored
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
            match playback.set_parameter(&publication.edit.target, publication.edit.value) {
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
                    if publication.edit.phase == Phase::Committed
                        || publication.covered_committed.is_some()
                    {
                        outcome.rejected_commit = Some(publication.edit.revision);
                    }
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
    let latest_committed = batch.iter().filter_map(|(p, _)| p.covered_committed).max();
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
            if let Some(cid) = publication.covered_committed {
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
