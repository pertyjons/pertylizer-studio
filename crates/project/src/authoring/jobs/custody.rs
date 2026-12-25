//! Resolve and forget retained job results.
use super::*;

impl<L: JobMaterial, O: JobMaterial, R: JobMaterial> JobRegistry<L, O, R> {
    /// Append exact owner disposition after the worker has really been joined.
    pub fn resolve(
        &mut self,
        token: ResultToken,
        resolutions: Vec<Resolution>,
        acknowledge_unknown_publication: bool,
    ) -> Result<ResultToken, JobError> {
        let record = Arc::clone(&self.entry(token.job)?.record);
        let (observation, artifact_limit, path_limit) = {
            let r = record.lock().map_err(|_| JobError::Poisoned)?;
            if r.observation.token != Some(token) {
                return Err(JobError::StaleAcknowledgement);
            }
            if !r.observation.joined {
                return Err(JobError::NotReady);
            }
            (r.observation.clone(), r.artifact_limit, r.path_limit)
        };
        if observation
            .resolutions
            .len()
            .checked_add(resolutions.len())
            .is_none_or(|n| n > artifact_limit.get())
        {
            return Err(JobError::Limit("resolutions"));
        }
        let mut paths = std::collections::BTreeSet::new();
        for fact in &resolutions {
            if !paths.insert(&fact.temporary)
                || observation
                    .resolutions
                    .iter()
                    .any(|v| v.temporary == fact.temporary)
            {
                return Err(JobError::State);
            }
            let temp = observation
                .temporaries
                .iter()
                .find(|t| t.path == fact.temporary)
                .ok_or(JobError::State)?;
            let presence = match &fact.disposition {
                CustodyDisposition::Removed => Some(Presence::KnownAbsent),
                CustodyDisposition::Transferred {
                    owner,
                    presence,
                    acknowledged_outcome,
                } => {
                    if owner.as_str().is_empty()
                        || owner.as_str().len() > path_limit.get()
                        || *acknowledged_outcome != temp.outcome
                    {
                        return Err(JobError::State);
                    }
                    Some(*presence)
                }
                CustodyDisposition::Abandoned {
                    presence,
                    acknowledged_outcome,
                } => {
                    if *acknowledged_outcome != temp.outcome {
                        return Err(JobError::State);
                    }
                    Some(*presence)
                }
            };
            // The worker is already joined; perform inspection outside its
            // cold record lock, then compare the exact token again before append.
            if matches!(
                presence,
                Some(Presence::KnownAbsent | Presence::KnownPresent)
            ) {
                let exists = match std::fs::symlink_metadata(&fact.temporary) {
                    Ok(_) => true,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
                    Err(error) => return Err(error.into()),
                };
                match (presence, exists) {
                    (Some(Presence::KnownAbsent), true) => return Err(JobError::NotReady),
                    (Some(Presence::KnownPresent), false) => return Err(JobError::State),
                    _ => {}
                }
            }
        }
        let mut r = record.lock().map_err(|_| JobError::Poisoned)?;
        if r.observation.token != Some(token) {
            return Err(JobError::StaleAcknowledgement);
        }
        let has_unknown = r
            .observation
            .publications
            .iter()
            .any(PublicationFact::has_unknown_outcome);
        if acknowledge_unknown_publication && !has_unknown {
            return Err(JobError::State);
        }
        if resolutions.is_empty()
            && (!acknowledge_unknown_publication || r.observation.publication_unknown_acknowledged)
        {
            return Ok(token);
        }
        r.resolution = r
            .resolution
            .next()
            .ok_or(JobError::Limit("resolution ordinal"))?;
        r.observation.resolutions.extend(resolutions);
        r.observation.publication_unknown_acknowledged |= acknowledge_unknown_publication;
        terminal_token(&mut r);
        Ok(ResultToken {
            job: token.job,
            resolution: r.resolution,
        })
    }
    /// Presenting the exact token explicitly acknowledges the immutable terminal
    /// result and latest resolution, then releases that resolved record atomically.
    pub fn forget(&mut self, token: ResultToken) -> Result<(), JobError> {
        {
            let mut r = self
                .entry(token.job)?
                .record
                .lock()
                .map_err(|_| JobError::Poisoned)?;
            if r.observation.token != Some(token) {
                return Err(JobError::StaleAcknowledgement);
            }
            if !r.observation.joined || !r.observation.state.is_terminal() {
                return Err(JobError::NotReady);
            }
            // Exported payload/capture handles are custody too. Keep the row
            // and its byte charges until all such readers have released them.
            // get_mut atomically excludes both strong and weak readers. Separate
            // count loads would race a weak upgrade on another host thread.
            if Arc::get_mut(&mut r.capture).is_none()
                || Arc::get_mut(&mut r.options).is_none()
                || r.result
                    .as_mut()
                    .is_some_and(|value| Arc::get_mut(value).is_none())
            {
                return Err(JobError::NotReady);
            }
            let unresolved = r.observation.temporaries.iter().any(|t| {
                !matches!(
                    t.outcome,
                    TemporaryOutcome::Removed | TemporaryOutcome::NotCreated
                ) && !r
                    .observation
                    .resolutions
                    .iter()
                    .any(|v| v.temporary == t.path)
            });
            let unknown = r
                .observation
                .publications
                .iter()
                .any(PublicationFact::has_unknown_outcome);
            if unresolved || (unknown && !r.observation.publication_unknown_acknowledged) {
                return Err(JobError::NotReady);
            }
        }
        let entry = self
            .entries
            .remove(&token.job)
            .ok_or(JobError::AlreadyReleased)?;
        let r = entry.record.lock().map_err(|_| JobError::Poisoned)?;
        self.captured = JobBytes::new(
            self.captured
                .get()
                .checked_sub(r.capture_bytes.get())
                .ok_or(JobError::State)?,
        );
        self.results = JobBytes::new(
            self.results
                .get()
                .checked_sub(r.result_bytes.get())
                .ok_or(JobError::State)?,
        );
        Ok(())
    }
}
pub(super) fn terminal_token<L, O, R>(r: &mut Record<L, O, R>) {
    r.observation.token = Some(ResultToken {
        job: r.observation.id,
        resolution: r.resolution,
    });
}
