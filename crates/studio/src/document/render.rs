//! Studio retains the render capture and its output journal across document changes.
use super::*;
use crate::console::Level;
use perty_core::DeviceSampleRate;
use perty_project::{
    authoring::jobs::{
        CancelOutcome, JobBytes, JobCount, JobError, JobId, JobLimits, JobObservation, JobState,
        WorkCount,
    },
    authoring::revision::ProjectRevision,
    automation::SongTick,
};
use perty_render::owned_patch::jobs::{NativeJobs, admit_wav};

/// Two hours at 48 kHz. The song is held in memory until it is written.
const EXPORT_FRAMES: WorkCount = WorkCount::new(2 * 60 * 60 * 48_000);

impl Document {
    pub fn render_wav(
        &self,
        destination: &Path,
        expected: ExpectedRevision,
        rate: DeviceSampleRate,
        end: SongTick,
    ) -> Result<JobId, Error> {
        let path = SavePath::try_from(std::path::absolute(destination)?)?;
        let mut files = self.workspace.files.borrow_mut();
        let lease = files.reserve_job_export(&self.id, path)?;
        let mut retained = self.workspace.renders.borrow_mut();
        if retained.is_none() {
            *retained = Some(NativeJobs::new(
                JobLimits {
                    records: JobCount::new(1),
                    queued: JobCount::new(1),
                    workers: JobCount::new(1),
                    captured_bytes: JobBytes::new(512 << 20),
                    result_bytes: JobBytes::new(3 << 30),
                    items_per_job: WorkCount::new(1),
                    frames_per_job: EXPORT_FRAMES,
                    artifacts_per_job: JobCount::new(1),
                    path_bytes: JobBytes::new(4096),
                },
                &[],
            )?);
        }
        let jobs = retained.as_mut().ok_or("WAV job registry unavailable")?;
        let id = admit_wav(
            jobs,
            files.application(&self.id)?,
            expected,
            &lease,
            rate,
            end,
        )
        .map_err(|error| -> Error {
            match error {
                JobError::Limit("aggregate work") => {
                    "The song is too long to export. The longest is two hours at 48 kHz".into()
                }
                error => error.into(),
            }
        })?;
        self.workspace.render_output.replace(Some(lease));
        jobs.dispatch()?;
        Ok(id)
    }
}
impl Workspace {
    pub fn set_feedback(&self, feedback: crate::console::Status) {
        self.feedback.replace(Some(feedback));
    }
    pub fn can_quit(&self) -> Result<bool, Error> {
        if self.open_take.get() {
            if let Some(signal) = &*self.feedback.borrow() {
                signal.set("Apply or discard the recorded take before quitting".into())?;
            }
            return Ok(false);
        }
        let mut retained = self.renders.borrow_mut();
        let Some(jobs) = retained.as_mut() else {
            return Ok(true);
        };
        jobs.poll()?;
        if !jobs.list()?.is_empty() {
            if let Some(signal) = &*self.feedback.borrow() {
                signal.set(
                    "A WAV export is not finished. See File → WAV export job before quitting."
                        .into(),
                )?;
            }
            return Ok(false);
        }
        // The window can still stay open, so the exporter must keep taking jobs.
        Ok(true)
    }
    pub fn render_status(&self) -> Result<JobObservation, Error> {
        let mut retained = self.renders.borrow_mut();
        let jobs = retained.as_mut().ok_or("No WAV export is running")?;
        jobs.poll()?;
        jobs.list()?
            .pop()
            .ok_or_else(|| "No WAV export is running".into())
    }
    pub fn cancel_render(&self, current: ProjectRevision) -> Result<String, Error> {
        let observation = self.render_status()?;
        let mut retained = self.renders.borrow_mut();
        let jobs = retained.as_mut().ok_or("No WAV export is running")?;
        Ok(match jobs.cancel(observation.id)? {
            CancelOutcome::Requested => "Cancelling the WAV export",
            CancelOutcome::TooLate => "Too late to cancel. The WAV file is being written",
            CancelOutcome::AlreadyTerminal => {
                let (_, message) = outcome(&observation, current);
                return Ok(format!("The WAV export has already ended · {message}"));
            }
        }
        .into())
    }
    pub fn resolve_render(&self) -> Result<String, Error> {
        use perty_project::authoring::jobs::{CustodyDisposition, Resolution, TemporaryOutcome};
        let observation = self.render_status()?;
        let token = observation.token.ok_or("WAV job still running")?;
        let pending = observation
            .temporaries
            .iter()
            .filter(|temp| {
                !matches!(
                    temp.outcome,
                    TemporaryOutcome::Removed | TemporaryOutcome::NotCreated
                ) && !observation
                    .resolutions
                    .iter()
                    .any(|entry| entry.temporary == temp.path)
            })
            .map(|temp| Resolution {
                temporary: temp.path.clone(),
                disposition: CustodyDisposition::Removed,
            })
            .collect();
        let unknown = observation
            .publications
            .iter()
            .any(|output| output.has_unknown_outcome());
        let mut retained = self.renders.borrow_mut();
        let jobs = retained.as_mut().ok_or("No WAV export is running")?;
        let _resolution = jobs.resolve(token, pending, unknown)?;
        Ok("Recorded acknowledgement. A remaining temporary file must be removed before its custody can be released.".into())
    }
    pub fn render_report(&self) -> Result<String, Error> {
        let observation = self.render_status()?;
        let mut message = describe(&observation);
        if observation.joined {
            let retained = self.renders.borrow();
            let result = retained
                .as_ref()
                .ok_or("No WAV export is running")?
                .result(observation.id)?;
            if let Some(payload) = result.payload
                && let perty_render::owned_patch::jobs::NativeJobResult::Audio(audio) =
                    payload.as_ref()
            {
                message.push_str(&format!(
                    " · renderer {:?} · rate {} Hz · qualifications {:?}",
                    audio.renderer,
                    audio.shape.rate().as_device_rate().as_u32(),
                    audio.qualifications
                ));
            }
        }
        Ok(message)
    }
    /// The state of the export in words, or that there is none.
    pub fn render_summary(&self, current: ProjectRevision) -> Result<String, Error> {
        if !self.has_render()? {
            return Ok("No WAV export is running".into());
        }
        Ok(outcome(&self.render_status()?, current).1)
    }
    pub fn has_render(&self) -> Result<bool, Error> {
        match &*self.renders.borrow() {
            Some(jobs) => Ok(!jobs.list()?.is_empty()),
            None => Ok(false),
        }
    }
    /// The outcome of an export that has ended, which is then released so that the next
    /// can start. A job with files that need the user stays until they resolve it.
    pub fn settle_render(
        &self,
        current: ProjectRevision,
    ) -> Result<Option<(Level, String)>, Error> {
        let observation = self.render_status()?;
        let Some(token) = observation.token.filter(|_| observation.joined) else {
            return Ok(None);
        };
        let (mut level, mut message) = outcome(&observation, current);
        let mut retained = self.renders.borrow_mut();
        let jobs = retained.as_mut().ok_or("No WAV export is running")?;
        if let Some(payload) = jobs.result(observation.id)?.payload
            && let perty_render::owned_patch::jobs::NativeJobResult::Audio(audio) = payload.as_ref()
            && let Some(missing) = audio.missing()
        {
            if level == Level::Info {
                level = Level::Warning;
            }
            message.push_str(&format!(" · {missing}"));
        }
        match jobs.forget(token) {
            Ok(()) => {
                self.render_output.take();
                Ok(Some((level, message)))
            }
            Err(JobError::NotReady) => Ok(Some((
                Level::Warning,
                format!("{message} · Files may be left behind. See File → WAV export job"),
            ))),
            Err(error) => Err(error.into()),
        }
    }
    /// Releases an export that has ended, and says what it came to.
    pub fn forget_render(&self, current: ProjectRevision) -> Result<String, Error> {
        let observation = self.render_status()?;
        let token = observation.token.ok_or("WAV job still running")?;
        let mut retained = self.renders.borrow_mut();
        let jobs = retained.as_mut().ok_or("No WAV export is running")?;
        jobs.forget(token)?;
        self.render_output.take();
        let (_, message) = outcome(&observation, current);
        Ok(format!("{message} · Released the export"))
    }
}
/// What an export has come to. If it wrote a file, this tells when the file is of another
/// project or revision than `current`.
fn outcome(observation: &JobObservation, current: ProjectRevision) -> (Level, String) {
    use perty_project::authoring::jobs::PublicationOutcome;
    let (level, mut message) = summary(observation);
    let wrote =
        (observation.publications.iter()).any(|fact| fact.outcome == PublicationOutcome::Published);
    if wrote && observation.input.instance() != current.instance() {
        message.push_str(" · It is of the project that was open when the export started");
    } else if wrote && observation.input != current {
        message.push_str(" · The project has changed since the export started");
    }
    (level, message)
}
/// What an export has come to, for the status bar.
fn summary(observation: &JobObservation) -> (Level, String) {
    use perty_project::authoring::jobs::{JobStage, PublicationDurability, PublicationOutcome};
    let published = observation
        .publications
        .iter()
        .find(|fact| fact.outcome == PublicationOutcome::Published);
    match (observation.state, published) {
        (JobState::Succeeded, Some(fact)) => {
            let path = fact.path.display();
            match &fact.durability {
                Some(PublicationDurability::Synced) => (Level::Info, format!("Exported {path}")),
                Some(PublicationDurability::Failed(error)) => (
                    Level::Warning,
                    format!("Exported {path}. Directory sync failed ({error}). Check the file"),
                ),
                Some(PublicationDurability::InFlight) | None => (
                    Level::Warning,
                    format!("Exported {path}. Directory sync is unconfirmed. Check the file"),
                ),
            }
        }
        (JobState::Succeeded, None) => (Level::Warning, "WAV export wrote no file".into()),
        (JobState::Failed | JobState::Cancelled, fact) => {
            let mut message = if observation.state == JobState::Failed {
                let reasons: Vec<_> = observation
                    .diagnostics
                    .iter()
                    .map(|diagnostic| diagnostic.message.as_str())
                    .collect();
                format!("WAV export failed: {}", reasons.join(" · "))
            } else {
                "WAV export cancelled".into()
            };
            if let Some(fact) = fact {
                message.push_str(&format!(" · {} was written", fact.path.display()));
            }
            let level = if observation.state == JobState::Failed {
                Level::Error
            } else {
                Level::Info
            };
            (level, message)
        }
        (JobState::Queued, _) => (Level::Info, "WAV export is waiting to start".into()),
        (JobState::Running | JobState::Discarding | JobState::Publishing, _) => {
            let share = observation.progress.as_ref().and_then(|progress| {
                let total = progress.total?.get();
                (progress.stage == JobStage::Rendering)
                    .then(|| progress.completed.get().saturating_mul(100))?
                    .checked_div(total)
            });
            let message = match share {
                Some(percent) => format!("Exporting WAV · {percent}%"),
                None => "Exporting WAV…".into(),
            };
            (Level::Info, message)
        }
    }
}
pub(crate) fn describe(observation: &JobObservation) -> String {
    use perty_project::authoring::jobs::{PublicationDurability, PublicationOutcome};
    let mut label = format!("WAV {:?}", observation.state);
    if matches!(observation.state, JobState::Failed | JobState::Cancelled) {
        for fact in &observation.publications {
            if fact.outcome == PublicationOutcome::Published {
                let sync = match &fact.durability {
                    Some(PublicationDurability::Synced) => "synced",
                    Some(PublicationDurability::Failed(_)) => "sync failed",
                    _ => "sync unconfirmed",
                };
                label.push_str(&format!(" · Published {} ({sync})", fact.path.display()));
            }
        }
    }
    format!(
        "{label} · {:?} · progress {:?} · diagnostics {:?} · outputs {:?} · temporary files {:?}",
        observation.input,
        observation.progress,
        observation.diagnostics,
        observation.publications,
        observation.temporaries
    )
}

#[cfg(test)]
mod tests;
