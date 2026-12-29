//! Explicit cold collection of exclusively held orphan registry payloads.
use super::{
    ApplicationCore, AssetCollectionEntryCount, RetainedAssetByteCount, history::PreparationEpoch,
};
use crate::{
    assets::{AssetError, AssetId, AssetPayloadBytes},
    authoring::revision::{ExpectedRevision, RevisionError, SnapshotLifetime},
};

#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct AssetCollectionLimits {
    pub entries: AssetCollectionEntryCount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetCollectionStatus {
    CurrentDocument,
    RetainedHistory,
    CurrentAndHistory,
    PinnedOrphan,
    Candidate,
    DeferredCandidate,
    Reclaimed,
}
#[derive(Debug)]
#[must_use]
pub struct AssetCollectionEntry {
    id: AssetId,
    status: AssetCollectionStatus,
    payload: AssetPayloadBytes,
}
impl AssetCollectionEntry {
    pub const fn id(&self) -> AssetId {
        self.id
    }
    pub const fn status(&self) -> AssetCollectionStatus {
        self.status
    }
    pub const fn payload_bytes(&self) -> AssetPayloadBytes {
        self.payload
    }
}

/// A sealed dry-run; holds no document or asset pin that could perturb collection.
#[derive(Debug)]
#[must_use]
pub struct AssetCollectionPlan {
    lifetime: SnapshotLifetime,
    expected: ExpectedRevision,
    epoch: PreparationEpoch,
    entries: Vec<AssetCollectionEntry>,
}
impl AssetCollectionPlan {
    pub fn entries(&self) -> &[AssetCollectionEntry] {
        &self.entries
    }
    pub const fn expected_revision(&self) -> ExpectedRevision {
        self.expected
    }
}
#[derive(Debug)]
#[must_use]
pub struct AssetCollectionReport {
    entries: Vec<AssetCollectionEntry>,
    released: RetainedAssetByteCount,
    count: AssetCollectionEntryCount,
}
impl AssetCollectionReport {
    pub fn entries(&self) -> &[AssetCollectionEntry] {
        &self.entries
    }
    pub const fn released_bytes(&self) -> RetainedAssetByteCount {
        self.released
    }
    pub const fn released_count(&self) -> AssetCollectionEntryCount {
        self.count
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AssetCollectionError {
    #[error(transparent)]
    Revision(#[from] RevisionError),
    #[error(transparent)]
    Asset(#[from] AssetError),
    #[error("asset report exceeds its entry limit")]
    ReportLimit,
    #[error("asset collection plan predates history or registry reclamation")]
    StalePreparation,
    #[error("preparation epoch is exhausted; no asset was collected")]
    EpochExhausted,
}
#[derive(Debug)]
#[must_use]
pub enum AssetCollectionOutcome {
    Collected(AssetCollectionReport),
    Refused(AssetCollectionError),
    /// Unchanged plan, not a receiving-owner result.
    Foreign(AssetCollectionPlan),
}

impl ApplicationCore {
    pub fn prepare_asset_collection(
        &self,
        expected: ExpectedRevision,
        limits: AssetCollectionLimits,
    ) -> Result<AssetCollectionPlan, AssetCollectionError> {
        self.owner.check_expected(expected)?;
        let count = self.owner.admitted_assets().entry_count();
        if count > limits.entries.get() {
            return Err(AssetCollectionError::ReportLimit);
        }
        let mut entries = Vec::with_capacity(count);
        let current = self.snapshot();
        for asset in self.owner.admitted_assets().iter() {
            let id = asset.id();
            let live = current.assets().contains(id);
            let history = self.history.iter().any(|entry| {
                entry.before.assets().contains(id) || entry.after.assets().contains(id)
            });
            let status = match (live, history) {
                (true, true) => AssetCollectionStatus::CurrentAndHistory,
                (true, false) => AssetCollectionStatus::CurrentDocument,
                (false, true) => AssetCollectionStatus::RetainedHistory,
                (false, false) => {
                    if self
                        .owner
                        .admitted_assets()
                        .exclusive_payload_bytes(id)?
                        .is_some()
                    {
                        AssetCollectionStatus::Candidate
                    } else {
                        AssetCollectionStatus::PinnedOrphan
                    }
                }
            };
            entries.push(AssetCollectionEntry {
                id,
                status,
                payload: asset.payload_bytes()?,
            });
        }
        Ok(AssetCollectionPlan {
            lifetime: current.lifetime(),
            expected,
            epoch: self.preparation_epoch,
            entries,
        })
    }

    pub fn collect_assets(&mut self, mut plan: AssetCollectionPlan) -> AssetCollectionOutcome {
        if !plan.lifetime.matches(&self.snapshot()) {
            return AssetCollectionOutcome::Foreign(plan);
        }
        if let Err(error) = self.owner.check_expected(plan.expected) {
            return AssetCollectionOutcome::Refused(error.into());
        }
        if plan.epoch != self.preparation_epoch {
            return AssetCollectionOutcome::Refused(AssetCollectionError::StalePreparation);
        }
        let mut upper_bound = 0_u64;
        let mut eligible = false;
        for entry in &mut plan.entries {
            if entry.status == AssetCollectionStatus::Candidate {
                match self
                    .owner
                    .admitted_assets()
                    .exclusive_payload_bytes(entry.id)
                {
                    Ok(Some(payload)) => {
                        let Some(total) = upper_bound.checked_add(payload.as_u64()) else {
                            return AssetCollectionOutcome::Refused(
                                AssetError::LengthOverflow.into(),
                            );
                        };
                        upper_bound = total;
                        eligible = true;
                    }
                    Ok(None) => entry.status = AssetCollectionStatus::DeferredCandidate,
                    Err(error) => return AssetCollectionOutcome::Refused(error.into()),
                }
            }
        }
        let next_epoch = if eligible {
            let Some(epoch) = self.preparation_epoch.checked_next() else {
                return AssetCollectionOutcome::Refused(AssetCollectionError::EpochExhausted);
            };
            epoch
        } else {
            self.preparation_epoch
        };
        let mut released_bytes = 0_u64;
        let mut released_count = 0_usize;
        // All arithmetic/epoch failures precede this cold exclusive cut.
        // The selected sum is bounded by the checked upper_bound; each sorted,
        // unique registry entry can invoke the selector only once.
        self.owner.release_exclusive_assets(|id| {
            let Ok(index) = plan.entries.binary_search_by_key(&id, |entry| entry.id) else {
                return false;
            };
            let Some(entry) = plan.entries.get_mut(index) else {
                return false;
            };
            if entry.status != AssetCollectionStatus::Candidate {
                return false;
            }
            entry.status = AssetCollectionStatus::Reclaimed;
            released_bytes += entry.payload.as_u64();
            released_count += 1;
            true
        });
        for entry in &mut plan.entries {
            if entry.status == AssetCollectionStatus::Candidate {
                entry.status = AssetCollectionStatus::DeferredCandidate;
            }
        }
        if released_count != 0 {
            self.preparation_epoch = next_epoch;
        }
        AssetCollectionOutcome::Collected(AssetCollectionReport {
            entries: plan.entries,
            released: RetainedAssetByteCount::new(released_bytes),
            count: AssetCollectionEntryCount::new(released_count),
        })
    }
}

#[cfg(test)]
mod tests;
