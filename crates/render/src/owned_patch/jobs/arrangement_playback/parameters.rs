//! Live values and overrides of automated parameters.
use super::*;

pub(super) enum DeferredOverride {
    /// Override from `replace_running` that could not fit quantum 1; allocates a monotonic
    /// version when published right after installation.
    Unversioned(ParameterValue),
    /// Intervening live edit accepted via `set_parameter` while the replacement was queued
    /// (before fade start); keeps the exact `UpdateVersion` returned to the caller.
    Versioned {
        version: UpdateVersion,
        value: ParameterValue,
    },
}

#[derive(Clone, Copy)]
pub(super) struct ActiveOverride {
    pub(super) value: ParameterValue,
    /// Latest version returned to the caller by `set_parameter`, distinct from internal
    /// replay versions published during seek/loop wrap.
    pub(super) caller_version: Option<UpdateVersion>,
    /// Prior caller version already confirmed or superseded, so `applied_parameter` never
    /// exposes an unrequested internal replay version.
    pub(super) prev_caller_version: Option<UpdateVersion>,
}

impl ActiveOverride {
    pub(super) const fn seeded(value: ParameterValue) -> Self {
        Self {
            value,
            caller_version: None,
            prev_caller_version: None,
        }
    }

    fn record_caller(
        existing: Option<Self>,
        value: ParameterValue,
        version: UpdateVersion,
        already_confirmed: Option<UpdateVersion>,
    ) -> Self {
        let prev = existing.and_then(|prior| {
            prior
                .caller_version
                .filter(|v| already_confirmed.is_some_and(|raw| raw >= *v))
                .or(prior.prev_caller_version)
        });
        Self {
            value,
            caller_version: Some(version),
            prev_caller_version: prev,
        }
    }
}

pub(super) fn next_version(current: Option<UpdateVersion>) -> Result<UpdateVersion, JobError> {
    let next = current
        .map_or(0, UpdateVersion::as_u64)
        .checked_add(1)
        .ok_or(JobError::Limit("arrangement parameter version"))?;
    UpdateVersion::new(next).map_err(rendering)
}

impl ArrangementPlayback {
    pub fn parameter_warning(&self) -> Option<&str> {
        self.param_warning.as_deref()
    }

    fn active_params(&self) -> &LiveParameterTable {
        match &self.pending_replacement {
            Some(pending) if pending.fading => &pending.params,
            _ => &self.params,
        }
    }

    pub fn live_targets(&self) -> impl Iterator<Item = &LiveParameterTarget> {
        self.active_params().targets()
    }

    pub fn has_live_target(&self, target: &LiveParameterTarget) -> bool {
        self.active_params().entry(target).is_some()
    }

    fn raw_applied_parameter(&self, target: &LiveParameterTarget) -> Option<UpdateVersion> {
        let entry = self.active_params().entry(target)?;
        let mut earliest: Option<UpdateVersion> = None;
        for &slot in &entry.slots {
            let applied = self.audio.applied_parameter(slot)?;
            earliest = Some(match earliest {
                Some(current) => current.min(applied),
                None => applied,
            });
        }
        earliest
    }

    /// Publish a live quantum-rate parameter edit without recompiling the arrangement.
    /// Edits made while a running replacement is queued or fading are preserved across
    /// installation with strictly monotonic acknowledgement versions.
    pub fn set_parameter(
        &mut self,
        target: &LiveParameterTarget,
        value: ParameterValue,
    ) -> Result<UpdateVersion, JobError> {
        let already_confirmed = self.raw_applied_parameter(target);
        if let Some(pending) = self.pending_replacement.as_mut() {
            if pending.fading {
                let (slots, param_value) = pending.params.validate_value(target, value)?;
                let version = next_version(self.version)?;
                for &slot in slots {
                    let _superseded = self
                        .audio
                        .update_parameter(slot, version, param_value)
                        .map_err(rendering)?;
                }
                self.version = Some(version);
                let existing = pending.active_overrides.get(target).copied();
                pending.active_overrides.insert(
                    target.clone(),
                    ActiveOverride::record_caller(
                        existing,
                        param_value,
                        version,
                        already_confirmed,
                    ),
                );
                pending.deferred_overrides.remove(target);
                return Ok(version);
            }
            let (incumbent_slots, incumbent_value) = self.params.validate_value(target, value)?;
            // Reject edits whose target was removed by the queued replacement (or whose
            // successor parameter table could not be prepared) instead of returning a
            // version that can neither affect audio nor confirm after swap.
            let (_, next_value) = pending.params.validate_value(target, value)?;
            let version = next_version(self.version)?;
            for &slot in incumbent_slots {
                let _superseded = self
                    .audio
                    .update_parameter(slot, version, incumbent_value)
                    .map_err(rendering)?;
            }
            self.version = Some(version);
            let existing_incumbent = self.active_overrides.get(target).copied();
            self.active_overrides.insert(
                target.clone(),
                ActiveOverride::record_caller(
                    existing_incumbent,
                    incumbent_value,
                    version,
                    already_confirmed,
                ),
            );
            let existing_pending = pending.active_overrides.get(target).copied();
            pending.active_overrides.insert(
                target.clone(),
                ActiveOverride::record_caller(
                    existing_pending,
                    next_value,
                    version,
                    already_confirmed,
                ),
            );
            pending.deferred_overrides.insert(
                target.clone(),
                DeferredOverride::Versioned {
                    version,
                    value: next_value,
                },
            );
            return Ok(version);
        }

        let (slots, param_value) = self.params.validate_value(target, value)?;
        let version = next_version(self.version)?;
        for &slot in slots {
            let _superseded = self
                .audio
                .update_parameter(slot, version, param_value)
                .map_err(rendering)?;
        }
        self.version = Some(version);
        let existing = self.active_overrides.get(target).copied();
        self.active_overrides.insert(
            target.clone(),
            ActiveOverride::record_caller(existing, param_value, version, already_confirmed),
        );
        Ok(version)
    }

    /// Returns `Some(version)` when every slot belonging to `target` has confirmed application.
    pub fn applied_parameter(&self, target: &LiveParameterTarget) -> Option<UpdateVersion> {
        let raw_applied = self.raw_applied_parameter(target)?;
        if let Some(pending) = &self.pending_replacement {
            if !pending.fading
                && let Some(DeferredOverride::Versioned { version, .. }) =
                    pending.deferred_overrides.get(target)
                && raw_applied >= *version
            {
                return self
                    .active_overrides
                    .get(target)
                    .and_then(|entry| entry.prev_caller_version);
            }
            if pending.fading {
                return match pending.active_overrides.get(target) {
                    Some(entry) if entry.caller_version.is_some() => {
                        if entry.caller_version.is_some_and(|v| raw_applied >= v) {
                            entry.caller_version
                        } else {
                            entry.prev_caller_version.filter(|p| raw_applied >= *p)
                        }
                    }
                    _ => Some(raw_applied),
                };
            }
        }
        match self.active_overrides.get(target) {
            Some(entry) if entry.caller_version.is_some() => {
                if entry.caller_version.is_some_and(|v| raw_applied >= v) {
                    entry.caller_version
                } else {
                    entry.prev_caller_version.filter(|p| raw_applied >= *p)
                }
            }
            _ => Some(raw_applied),
        }
    }

    /// Apply active live overrides to a prepared `Play` activation before enqueueing it:
    /// 1) Updates the activation's `catch_up` entries in place (zero extra `Session` share,
    ///    so overrides take effect on quantum 1 even on full-share arrangements).
    /// 2) Republishes already-applied overrides on the live parameter lane so any compiled
    ///    timeline event at the activation boundary is still overridden, while leaving any
    ///    already-pending caller edit untouched so its `UpdateVersion` can still confirm.
    pub(super) fn apply_overrides_to_play_command(
        &mut self,
        cmd: &mut PreparedSessionCommand,
    ) -> Result<(), JobError> {
        if self.active_overrides.is_empty() {
            return Ok(());
        }
        let overrides: Vec<(LiveParameterTarget, ParameterValue)> = self
            .active_overrides
            .iter()
            .map(|(target, entry)| (target.clone(), entry.value))
            .collect();
        for (target, value) in overrides {
            if self.params.entry(&target).is_none() {
                continue;
            }
            let (slots, param_value) = self.params.validate_value(&target, value)?;
            for &slot in slots {
                let _ = self
                    .control
                    .override_command_catch_up(cmd, slot, param_value)
                    .map_err(rendering)?;
            }
            let already_pending = slots.iter().all(|&slot| {
                matches!(
                    self.audio.parameter_status(slot),
                    Some(UpdateStatus::Pending(_))
                )
            });
            if !already_pending {
                let version = next_version(self.version)?;
                for &slot in slots {
                    let _superseded = self
                        .audio
                        .update_parameter(slot, version, param_value)
                        .map_err(rendering)?;
                }
                self.version = Some(version);
            }
        }
        Ok(())
    }
}
