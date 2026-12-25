//! Keeps one recorded loop take beside the document until it is applied or discarded.
use super::*;
use perty_files::native_project::{NativeServiceError, RetainedLoop};
use perty_project::authoring::recording::{
    AttemptCapability, LoopCommitDraft, LoopNoteArmContext, LoopSourceProgress, NativeLoopSource,
    OwnedLoopNoteProjection, RecordingError, ResultBinding,
};

/// How an attempt to add a take ended. Both retain what a repeat needs.
pub(crate) enum TakeCommit {
    /// The notes are in the project as one undo step.
    Applied { warning: Option<String> },
    /// Nothing changed. The take is kept, and a retry can name a new revision.
    Refused(ResultBinding),
}

impl Document {
    pub fn arm_take(
        &self,
        arm: LoopNoteArmContext,
        source: Box<dyn NativeLoopSource>,
    ) -> Result<AttemptCapability, Error> {
        let mut files = self.workspace.files.borrow_mut();
        let attempt = files.arm_loop(&self.id, arm, source, recording_limits()?)?;
        self.workspace.open_take.set(true);
        Ok(attempt)
    }

    pub fn poll_take(&self, attempt: &AttemptCapability) -> Result<LoopSourceProgress, Error> {
        let mut files = self.workspace.files.borrow_mut();
        Ok(files.poll_loop(&self.id, attempt.capture())?)
    }

    pub fn project_take(
        &self,
        attempt: &AttemptCapability,
    ) -> Result<OwnedLoopNoteProjection, Error> {
        let mut files = self.workspace.files.borrow_mut();
        Ok(files.project_loop(&self.id, attempt.capture())?)
    }

    pub fn retry_take(
        &self,
        refused: &ResultBinding,
        draft: LoopCommitDraft,
    ) -> Result<AttemptCapability, Error> {
        let mut files = self.workspace.files.borrow_mut();
        Ok(files.retry_loop(&self.id, refused, draft)?)
    }

    pub fn commit_take(
        &mut self,
        attempt: &AttemptCapability,
        draft: LoopCommitDraft,
    ) -> Result<TakeCommit, Error> {
        let target = snapshot_budget()?;
        let (binding, applied, notices) = {
            let mut files = self.workspace.files.borrow_mut();
            let reply = files.commit_loop(&self.id, attempt, draft)?;
            let applied = reply.result.effect() == OperationEffect::Complete;
            let notices = [
                reply.scheduling_failure.map(ToString::to_string),
                reply
                    .quality_observation_failure
                    .map(|problem| format!("{problem:?}")),
            ];
            (reply.binding, applied, notices)
        };
        // Both a retry and a discard need the result to be acknowledged first.
        let acknowledged = {
            let mut files = self.workspace.files.borrow_mut();
            files.acknowledge_loop_result(&self.id, &binding)
        };
        if !applied {
            acknowledged?;
            return Ok(TakeCommit::Refused(binding));
        }
        // The notes are committed. From here on a problem is a warning, not a failure.
        let mut warnings: Vec<String> = notices.into_iter().flatten().collect();
        let settled = acknowledged
            .map_err(Error::from)
            .and_then(|()| self.discard_take());
        if let Err(error) = settled {
            warnings.push(format!("Could not release the take: {error}"));
        }
        if self.refresh()? {
            self.report_saved_state();
        }
        if let Err(error) = reclaim(self, target) {
            warnings.push(format!("Could not reclaim undo history: {error}"));
        }
        Ok(TakeCommit::Applied {
            warning: (!warnings.is_empty()).then(|| warnings.join(" · ")),
        })
    }

    /// Releases a finished take. A take that is still recording is kept.
    pub fn discard_take(&self) -> Result<(), Error> {
        let mut files = self.workspace.files.borrow_mut();
        let receipt = files.retained_loop(&self.id)?.ok_or("No take to discard")?;
        files.acknowledge_loop_quality(&self.id, &receipt)?;
        files.dispose_loop(&self.id, &receipt)?;
        self.workspace.open_take.set(false);
        Ok(())
    }

    /// A take is only in memory, so closing must not lose it unasked.
    pub(super) fn check_take(&self) -> Result<(), Error> {
        let retained: Result<Option<RetainedLoop>, NativeServiceError> =
            self.workspace.files.borrow_mut().retained_loop(&self.id);
        match retained {
            Ok(None) => Ok(()),
            Ok(Some(_)) => Err("Apply or discard the recorded take first".into()),
            Err(NativeServiceError::Recording(RecordingError::ObservationUnavailable)) => {
                Err("The recorded take cannot be read. Discard it first".into())
            }
            Err(error) => Err(error.into()),
        }
    }
}
