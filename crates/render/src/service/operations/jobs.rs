//! Authorizes, submits and polls background jobs.
use super::*;

pub(super) fn map_job_error(
    error: JobError,
    current: ProjectRevision,
    expected: Option<ExpectedRevision>,
) -> ServiceError {
    match (error, expected) {
        (JobError::Revision, Some(expected)) => ServiceError::StaleRevision {
            expected,
            actual: current,
        },
        (other, _) => ServiceError::Execution(bounded_error_text(other.to_string())),
    }
}

/// Verify that `grants` authorizes observing, retrieving, cancelling, or releasing the job
/// family represented by `options` (`MCP-INV-002`, `JOB-INV-021`), returning its closed
/// [`JobKindSummary`].
fn authorize_job_options(
    options: &NativeJobOptions,
    grants: ServiceGrants,
) -> Result<JobKindSummary, ServiceError> {
    match options {
        NativeJobOptions::PatternAnalysis(_) => {
            if grants.effects.measure_audio {
                Ok(JobKindSummary::PatternAnalysis)
            } else {
                Err(ServiceError::Denied(
                    "measure_audio effect grant required for pattern analysis job",
                ))
            }
        }
        NativeJobOptions::PatternSvg(_) => {
            if grants.routes.visualize && grants.effects.render_svg {
                Ok(JobKindSummary::PatternSvg)
            } else {
                Err(ServiceError::Denied(
                    "visualize route and render_svg effect grants required for SVG job",
                ))
            }
        }
        NativeJobOptions::Audio(audio) => match audio.kind() {
            AudioJobKind::Analyze => {
                if grants.effects.measure_audio {
                    Ok(JobKindSummary::ArrangementAnalysis)
                } else {
                    Err(ServiceError::Denied(
                        "measure_audio effect grant required for arrangement analysis job",
                    ))
                }
            }
            AudioJobKind::ExportWav | AudioJobKind::ExportNewWav => {
                if grants.effects.export_wav {
                    Ok(JobKindSummary::ArrangementWavExport)
                } else {
                    Err(ServiceError::Denied(
                        "export_wav effect grant required for WAV export job",
                    ))
                }
            }
            AudioJobKind::Render => Err(ServiceError::UnsupportedOperation(
                "raw PCM render jobs are unsupported in bounded service sessions",
            )),
        },
        NativeJobOptions::WaveConversion(_) => Err(ServiceError::UnsupportedOperation(
            "wave conversion jobs are unsupported in bounded service sessions",
        )),
    }
}

/// Check domain family authorization for `job_id` and immediately drop the captured `Arc`
/// handles so subsequent `forget` operations never see lingering readers (`JOB-INV-016/021`).
pub(super) fn authorize_job_access(
    jobs: &NativeJobs,
    job_id: JobId,
    current_revision: ProjectRevision,
    grants: ServiceGrants,
) -> Result<(JobKindSummary, Option<SongTick>), ServiceError> {
    let captured = jobs
        .captured(job_id)
        .map_err(|err| map_job_error(err, current_revision, None))?;
    let kind = authorize_job_options(&captured.options, grants)?;
    let requested_end = match captured.options.as_ref() {
        NativeJobOptions::Audio(audio) => Some(audio.source_stop()),
        _ => None,
    };
    drop(captured);
    Ok((kind, requested_end))
}

pub(super) fn poll_and_optionally_dispatch(
    jobs: &mut NativeJobs,
    current_revision: ProjectRevision,
) -> Result<(), ServiceError> {
    if jobs.is_closing() {
        jobs.poll()
            .map_err(|err| map_job_error(err, current_revision, None))
    } else {
        jobs.dispatch()
            .map_err(|err| map_job_error(err, current_revision, None))
    }
}

/// Complete a job submission after admission has already committed `job_id`.
/// Never drops the admitted `JobId` if post-admit `dispatch()` or `status()` fails (`GEMINI.md`).
pub(super) fn finish_job_submission(
    jobs: &mut NativeJobs,
    job_id: JobId,
    pinned_revision: ProjectRevision,
) -> OwnerExecutionOutcome {
    let mut warning = None;
    if let Err(err) = jobs.dispatch() {
        warning = Some(bounded_error_text(err.to_string()));
    }
    let state = match jobs.status(job_id) {
        Ok(obs) => obs.state,
        Err(err) => {
            if warning.is_none() {
                warning = Some(bounded_error_text(err.to_string()));
            }
            JobState::Queued
        }
    };
    OwnerExecutionOutcome {
        outcome: Ok(ServiceResponse::JobSubmitted(JobSubmissionReceipt {
            document: DocumentHandle::from_revision(pinned_revision),
            job_id,
            pinned_revision,
            state,
            dispatch_warning: warning,
        })),
        committed: true,
    }
}
