//! Windowless V2 service operations: bounded cursor pagination, canonical symbolic &
//! Note Grid analysis, revision-pinned atomic edits, offline audio analysis, and
//! deterministic 2D SVG visualization (`ADR-0109`, `MCP-INV-002..003`).
mod edit;
mod job_report;
mod jobs;
mod page;
mod patterns;
mod report;
mod request;
mod response;
use edit::{check_revision, execute_history, finish_edit_result, map_admission_error};
pub use job_report::{
    JobCancellationReceipt, JobDiagnosticSummary, JobKindSummary, JobListReport,
    JobPublicationSummary, JobResultPayload, JobResultReport, JobStatusSummary,
    JobSubmissionReceipt, JobTemporarySummary,
};
use job_report::{build_job_result_report, summarize_observation, wav_result_reply_upper_bound};
use jobs::{
    authorize_job_access, finish_job_submission, map_job_error, poll_and_optionally_dispatch,
};
use page::paginate_ids;
pub use page::{EntityCount, IdPage, PageCursor};
use patterns::{
    execute_analyze_pattern, execute_analyze_pattern_audio, execute_render_pattern_svg,
};
use report::pattern_measurement_heap_bytes;
pub use report::{
    EditReceipt, PatternAnalysisReport, PatternAudioMeasurement, PatternSvgArtifact,
    ProjectOverview,
};
pub use request::ServiceRequest;
pub use response::ServiceResponse;

use super::{
    DocumentHandle, MAX_ERROR_MESSAGE_BYTES, MAX_SERVICE_JOB_DIAGNOSTICS,
    MAX_SERVICE_JOB_QUALIFICATIONS, PageSize, RenderFrameLimit, ServiceError, bounded_error_text,
    grants::ServiceGrants,
};
pub use crate::owned_patch::jobs::PatternVizView;
use crate::{
    analysis::{LevelReading, StereoMetrics},
    owned_patch::{
        Disposition, MixPolicy,
        jobs::{
            AudioJobKind, MAX_PATTERN_JOB_DIAGNOSTICS, MAX_SVG_JOB_BYTES, NativeJobOptions,
            NativeJobOutput, NativeJobResult, NativeJobs, OfflineRenderer, PatternAudioJobRequest,
            PatternJobFrameLimit, PatternSvgJobRequest, SignalMagnitude,
            admit_arrangement_analysis, admit_pattern_analysis, admit_pattern_svg, admit_wav,
            offline_export, pattern_jobs,
            pattern_loop::{PatternLoopPlayback, PatternLoopWindow, PatternPlaybackDiagnostic},
        },
    },
};
use perty_core::{DeviceSampleRate, Hertz};
use perty_engine::time::FrameCount;
use perty_project::{
    authoring::{
        application::{ApplicationOperationResult, ApplicationReservation, ApplicationService},
        jobs::{
            CancelOutcome as JobCancelOutcome, InputIdentity, JobBytes, JobDiagnosticCode,
            JobError, JobId, JobObservation, JobProgress, JobStage, JobState, OutputDigest,
            PublicationDurability, PublicationOutcome, ResultToken, TemporaryOutcome,
        },
        operations::{
            AtomicEdit, DiagnosticCode, HistoryDirection, OperationAdmissionError, OperationEffect,
            OperationOrigin, ProjectOperation,
        },
        revision::{ExpectedRevision, ProjectRevision, ProjectSnapshot},
        save::SavePath,
        symbolic::{
            AuthoredNoteCount, ChordCandidate, PatternSymbolicAnalysis, ScaleCandidate,
            SymbolicLimits, analyze_pattern,
        },
    },
    automation::SongTick,
    identity::{GraphId, InstrumentId, PatternId, PlacementId},
    note_grid::PitchClass,
    occurrence::TransportPass,
    pattern_source::PatternSourceRequest,
    timeline::Placement,
    transport::TempoBpm,
};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::PathBuf;

/// Maximum project edits permitted in one atomic batch (`MCP-INV-002`).
pub const MAX_BATCH_OPERATIONS: usize = 32;

/// Maximum authored notes inspected per symbolic pattern analysis call (`MCP-06` parity).
pub const MAX_SYMBOLIC_NOTES: usize = 4_096;

pub(crate) struct OwnerExecutionOutcome {
    pub outcome: Result<ServiceResponse, ServiceError>,
    pub committed: bool,
}

/// Execute an authorized [`ServiceRequest`] against the sole [`ApplicationService`] owner
/// and shared [`NativeJobs`] registry. Callers must have verified session liveness, grants,
/// and headless custody mode immediately before invoking this function (`MCP-INV-002`,
/// `MCP-INV-004`, `JOB-INV-001`).
pub(crate) fn execute_on_owner<P>(
    owner: &mut ApplicationService<P>,
    jobs: Option<&mut NativeJobs>,
    request: ServiceRequest,
    grants: ServiceGrants,
    max_reply_bytes: usize,
) -> OwnerExecutionOutcome {
    match request {
        ServiceRequest::ProjectOverview => {
            let read = owner.read();
            let snap = read.snapshot();
            let rev = snap.revision();
            let doc = snap.document().data();
            OwnerExecutionOutcome {
                outcome: Ok(ServiceResponse::ProjectOverview(ProjectOverview {
                    document: DocumentHandle::from_revision(rev),
                    revision: rev,
                    default_tempo: doc.transport.default_tempo,
                    tracks: EntityCount::new(doc.tracks.len()),
                    instruments: EntityCount::new(doc.instruments.len()),
                    patterns: EntityCount::new(doc.patterns.len()),
                    placements: EntityCount::new(doc.placements.len()),
                    note_graphs: EntityCount::new(doc.note_graphs.len()),
                    mod_grids: EntityCount::new(doc.mod_grids.len()),
                })),
                committed: false,
            }
        }
        ServiceRequest::ListPatterns {
            expected,
            cursor,
            page_size,
        } => {
            let read = owner.read();
            let snap = read.snapshot();
            let ids: Vec<PatternId> = snap
                .document()
                .data()
                .patterns
                .iter()
                .map(|p| p.id)
                .collect();
            OwnerExecutionOutcome {
                outcome: paginate_ids(snap, expected, cursor, page_size, &ids)
                    .map(ServiceResponse::Patterns),
                committed: false,
            }
        }
        ServiceRequest::ListInstruments {
            expected,
            cursor,
            page_size,
        } => {
            let read = owner.read();
            let snap = read.snapshot();
            let ids: Vec<InstrumentId> = snap
                .document()
                .data()
                .instruments
                .iter()
                .map(|i| i.id)
                .collect();
            OwnerExecutionOutcome {
                outcome: paginate_ids(snap, expected, cursor, page_size, &ids)
                    .map(ServiceResponse::Instruments),
                committed: false,
            }
        }
        ServiceRequest::ListNoteGrids {
            expected,
            cursor,
            page_size,
        } => {
            let read = owner.read();
            let snap = read.snapshot();
            let ids: Vec<GraphId> = snap
                .document()
                .data()
                .note_graphs
                .iter()
                .map(|g| g.id)
                .collect();
            OwnerExecutionOutcome {
                outcome: paginate_ids(snap, expected, cursor, page_size, &ids)
                    .map(ServiceResponse::NoteGrids),
                committed: false,
            }
        }
        ServiceRequest::ListPlacements {
            expected,
            cursor,
            page_size,
        } => {
            let read = owner.read();
            let snap = read.snapshot();
            let ids: Vec<PlacementId> = snap
                .document()
                .data()
                .placements
                .iter()
                .map(|p| match p {
                    Placement::Pattern(pat) => pat.id,
                    Placement::Automation(auto) => auto.id,
                })
                .collect();
            OwnerExecutionOutcome {
                outcome: paginate_ids(snap, expected, cursor, page_size, &ids)
                    .map(ServiceResponse::Placements),
                committed: false,
            }
        }
        ServiceRequest::AnalyzePattern { expected, pattern } => {
            let snap = owner.read().snapshot().clone();
            OwnerExecutionOutcome {
                outcome: execute_analyze_pattern(&snap, expected, pattern)
                    .map(ServiceResponse::PatternAnalysis),
                committed: false,
            }
        }
        ServiceRequest::InspectArrangement {
            expected,
            sample_rate,
        } => {
            let snap = owner.read().snapshot().clone();
            let outcome = check_revision(&snap, expected).and_then(|revision| {
                offline_export::inspect_arrangement(&snap, sample_rate)
                    .map_err(|e| ServiceError::Execution(bounded_error_text(e.to_string())))?;
                Ok(ServiceResponse::ArrangementInspected {
                    document: DocumentHandle::from_revision(revision),
                    revision,
                    sample_rate,
                })
            });
            OwnerExecutionOutcome {
                outcome,
                committed: false,
            }
        }
        ServiceRequest::AnalyzePatternAudio {
            expected,
            pattern,
            instrument,
            sample_rate,
            frames,
        } => {
            let snap = owner.read().snapshot().clone();
            OwnerExecutionOutcome {
                outcome: execute_analyze_pattern_audio(
                    &snap,
                    expected,
                    pattern,
                    instrument,
                    sample_rate,
                    frames,
                )
                .map(ServiceResponse::PatternAudioMeasurement),
                committed: false,
            }
        }
        ServiceRequest::RenderPatternSvg {
            expected,
            pattern,
            instrument,
            sample_rate,
            frames,
            view,
        } => {
            let snap = owner.read().snapshot().clone();
            OwnerExecutionOutcome {
                outcome: execute_render_pattern_svg(
                    &snap,
                    expected,
                    pattern,
                    instrument,
                    sample_rate,
                    frames,
                    view,
                )
                .map(ServiceResponse::PatternSvg),
                committed: false,
            }
        }
        ServiceRequest::SubmitPatternAnalysisJob {
            expected,
            pattern,
            instrument,
            sample_rate,
            frames,
        } => {
            let Some(jobs) = jobs else {
                return OwnerExecutionOutcome {
                    outcome: Err(ServiceError::UnsupportedOperation(
                        "background jobs are disabled on this host until qualified",
                    )),
                    committed: false,
                };
            };
            let current = owner.read().snapshot().revision();
            match poll_and_optionally_dispatch(jobs, current).and_then(|()| {
                let max_frames = PatternJobFrameLimit::new(frames.get())
                    .map_err(|err| map_job_error(err, current, Some(expected)))?;
                admit_pattern_analysis(
                    jobs,
                    owner,
                    expected,
                    PatternAudioJobRequest {
                        pattern,
                        instrument,
                        sample_rate,
                        max_frames,
                    },
                )
                .map_err(|err| map_job_error(err, current, Some(expected)))
            }) {
                Ok(job_id) => finish_job_submission(jobs, job_id, current),
                Err(err) => OwnerExecutionOutcome {
                    outcome: Err(err),
                    committed: false,
                },
            }
        }
        ServiceRequest::SubmitPatternSvgJob {
            expected,
            pattern,
            instrument,
            sample_rate,
            frames,
            view,
        } => {
            let Some(jobs) = jobs else {
                return OwnerExecutionOutcome {
                    outcome: Err(ServiceError::UnsupportedOperation(
                        "background jobs are disabled on this host until qualified",
                    )),
                    committed: false,
                };
            };
            let current = owner.read().snapshot().revision();
            match poll_and_optionally_dispatch(jobs, current).and_then(|()| {
                let max_frames = PatternJobFrameLimit::new(frames.get())
                    .map_err(|err| map_job_error(err, current, Some(expected)))?;
                admit_pattern_svg(
                    jobs,
                    owner,
                    expected,
                    PatternSvgJobRequest {
                        pattern,
                        instrument,
                        sample_rate,
                        max_frames,
                        view,
                    },
                )
                .map_err(|err| map_job_error(err, current, Some(expected)))
            }) {
                Ok(job_id) => finish_job_submission(jobs, job_id, current),
                Err(err) => OwnerExecutionOutcome {
                    outcome: Err(err),
                    committed: false,
                },
            }
        }
        ServiceRequest::SubmitArrangementAnalysisJob {
            expected,
            sample_rate,
            end,
        } => {
            let Some(jobs) = jobs else {
                return OwnerExecutionOutcome {
                    outcome: Err(ServiceError::UnsupportedOperation(
                        "background jobs are disabled on this host until qualified",
                    )),
                    committed: false,
                };
            };
            let current = owner.read().snapshot().revision();
            match poll_and_optionally_dispatch(jobs, current).and_then(|()| {
                admit_arrangement_analysis(jobs, owner, expected, sample_rate, end)
                    .map_err(|err| map_job_error(err, current, Some(expected)))
            }) {
                Ok(job_id) => finish_job_submission(jobs, job_id, current),
                Err(err) => OwnerExecutionOutcome {
                    outcome: Err(err),
                    committed: false,
                },
            }
        }
        ServiceRequest::SubmitArrangementWavJob {
            expected,
            destination,
            sample_rate,
            end,
        } => {
            let Some(jobs) = jobs else {
                return OwnerExecutionOutcome {
                    outcome: Err(ServiceError::UnsupportedOperation(
                        "background jobs are disabled on this host until qualified",
                    )),
                    committed: false,
                };
            };
            let current = owner.read().snapshot().revision();
            match poll_and_optionally_dispatch(jobs, current).and_then(|()| {
                let absolute = std::path::absolute(&destination)
                    .map_err(|err| ServiceError::Execution(bounded_error_text(err.to_string())))?;
                let save_path = SavePath::try_from(absolute)
                    .map_err(|err| ServiceError::Execution(bounded_error_text(err.to_string())))?;
                // Recheck terminal result size against the canonicalized destination path
                // BEFORE admission so symlink expansion cannot cause a later `ReplyTooLarge`
                // on `GetJobResult` (`JOB-INV-012`, `MCP-INV-003`).
                let parent = save_path
                    .as_path()
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(std::path::Path::new("."));
                let canonical_parent = std::fs::canonicalize(parent)
                    .map_err(|err| ServiceError::Execution(bounded_error_text(err.to_string())))?;
                let file_name =
                    save_path
                        .as_path()
                        .file_name()
                        .ok_or(ServiceError::InvalidRequest(
                            "WAV destination must include a file name",
                        ))?;
                let canonical_target = canonical_parent.join(file_name);
                let worst_result_bytes =
                    wav_result_reply_upper_bound(canonical_target.as_os_str().len());
                if worst_result_bytes > max_reply_bytes {
                    return Err(ServiceError::ReplyTooLarge {
                        bytes: worst_result_bytes,
                        limit: max_reply_bytes,
                    });
                }
                admit_wav(jobs, owner, expected, &save_path, sample_rate, end)
                    .map_err(|err| map_job_error(err, current, Some(expected)))
            }) {
                Ok(job_id) => finish_job_submission(jobs, job_id, current),
                Err(err) => OwnerExecutionOutcome {
                    outcome: Err(err),
                    committed: false,
                },
            }
        }
        ServiceRequest::ListJobs => {
            let Some(jobs) = jobs else {
                return OwnerExecutionOutcome {
                    outcome: Err(ServiceError::UnsupportedOperation(
                        "background jobs are disabled on this host until qualified",
                    )),
                    committed: false,
                };
            };
            let current = owner.read().snapshot().revision();
            let outcome = poll_and_optionally_dispatch(jobs, current)
                .and_then(|()| jobs.list().map_err(|err| map_job_error(err, current, None)))
                .and_then(|observations| {
                    let mut summaries = Vec::new();
                    for obs in &observations {
                        if let Ok((kind, _)) = authorize_job_access(jobs, obs.id, current, grants) {
                            summaries.push(summarize_observation(obs, kind, current)?);
                        }
                    }
                    Ok(ServiceResponse::Jobs(JobListReport {
                        document: DocumentHandle::from_revision(current),
                        current_revision: current,
                        jobs: summaries,
                    }))
                });
            OwnerExecutionOutcome {
                outcome,
                committed: false,
            }
        }
        ServiceRequest::GetJobStatus { job_id } => {
            let Some(jobs) = jobs else {
                return OwnerExecutionOutcome {
                    outcome: Err(ServiceError::UnsupportedOperation(
                        "background jobs are disabled on this host until qualified",
                    )),
                    committed: false,
                };
            };
            let current = owner.read().snapshot().revision();
            let outcome = poll_and_optionally_dispatch(jobs, current)
                .and_then(|()| authorize_job_access(jobs, job_id, current, grants))
                .and_then(|(kind, _)| {
                    let obs = jobs
                        .status(job_id)
                        .map_err(|err| map_job_error(err, current, None))?;
                    summarize_observation(&obs, kind, current)
                })
                .map(ServiceResponse::JobStatus);
            OwnerExecutionOutcome {
                outcome,
                committed: false,
            }
        }
        ServiceRequest::GetJobResult { job_id } => {
            let Some(jobs) = jobs else {
                return OwnerExecutionOutcome {
                    outcome: Err(ServiceError::UnsupportedOperation(
                        "background jobs are disabled on this host until qualified",
                    )),
                    committed: false,
                };
            };
            let current = owner.read().snapshot().revision();
            let outcome = poll_and_optionally_dispatch(jobs, current)
                .and_then(|()| build_job_result_report(jobs, job_id, current, grants))
                .map(|report| ServiceResponse::JobResult(Box::new(report)));
            OwnerExecutionOutcome {
                outcome,
                committed: false,
            }
        }
        ServiceRequest::CancelJob { job_id } => {
            let Some(jobs) = jobs else {
                return OwnerExecutionOutcome {
                    outcome: Err(ServiceError::UnsupportedOperation(
                        "background jobs are disabled on this host until qualified",
                    )),
                    committed: false,
                };
            };
            let current = owner.read().snapshot().revision();
            // Poll first, check authority, snapshot pre-cancel summary, then cancel BEFORE
            // dispatching so queued cancellation always wins against dispatch (`JOB-INV-007`,
            // `JOB-INV-021`). Once `jobs.cancel` succeeds, never drop the cancellation outcome.
            let pre_cancel = jobs
                .poll()
                .map_err(|err| map_job_error(err, current, None))
                .and_then(|()| authorize_job_access(jobs, job_id, current, grants))
                .and_then(|(kind, _)| {
                    let pre_obs = jobs
                        .status(job_id)
                        .map_err(|err| map_job_error(err, current, None))?;
                    let pre_summary = summarize_observation(&pre_obs, kind, current)?;
                    let cancel_outcome = jobs
                        .cancel(job_id)
                        .map_err(|err| map_job_error(err, current, None))?;
                    Ok((kind, pre_summary, cancel_outcome))
                });
            match pre_cancel {
                Ok((kind, mut fallback_summary, cancel_outcome)) => {
                    let mut warning = None;
                    if !jobs.is_closing()
                        && let Err(err) = jobs.dispatch()
                    {
                        warning = Some(bounded_error_text(err.to_string()));
                    }
                    let summary = match jobs.status(job_id) {
                        Ok(obs) => match summarize_observation(&obs, kind, current) {
                            Ok(summary) => summary,
                            Err(err) => {
                                if warning.is_none() {
                                    warning = Some(bounded_error_text(err.to_string()));
                                }
                                fallback_summary.cancel_requested = true;
                                fallback_summary
                            }
                        },
                        Err(err) => {
                            if warning.is_none() {
                                warning = Some(bounded_error_text(err.to_string()));
                            }
                            fallback_summary.cancel_requested = true;
                            fallback_summary
                        }
                    };
                    OwnerExecutionOutcome {
                        outcome: Ok(ServiceResponse::JobCancelled(JobCancellationReceipt {
                            job_id,
                            outcome: cancel_outcome,
                            summary,
                            warning,
                        })),
                        committed: cancel_outcome == JobCancelOutcome::Requested,
                    }
                }
                Err(err) => OwnerExecutionOutcome {
                    outcome: Err(err),
                    committed: false,
                },
            }
        }
        ServiceRequest::ForgetJob { token } => {
            let Some(jobs) = jobs else {
                return OwnerExecutionOutcome {
                    outcome: Err(ServiceError::UnsupportedOperation(
                        "background jobs are disabled on this host until qualified",
                    )),
                    committed: false,
                };
            };
            let current = owner.read().snapshot().revision();
            let outcome = poll_and_optionally_dispatch(jobs, current)
                .and_then(|()| authorize_job_access(jobs, token.job(), current, grants))
                .and_then(|_| {
                    jobs.forget(token)
                        .map_err(|err| map_job_error(err, current, None))
                })
                .map(|()| ServiceResponse::JobForgotten {
                    job_id: token.job(),
                });
            let committed = outcome.is_ok();
            OwnerExecutionOutcome { outcome, committed }
        }
        ServiceRequest::ExecuteEdit {
            expected,
            operation,
        } => {
            let before = match check_revision(owner.read().snapshot(), expected) {
                Ok(rev) => rev,
                Err(err) => {
                    return OwnerExecutionOutcome {
                        outcome: Err(err),
                        committed: false,
                    };
                }
            };
            let result = match owner.execute_with_origin(
                expected,
                AtomicEdit::single(operation),
                OperationOrigin::External,
            ) {
                Ok(result) => result,
                Err(err) => {
                    return OwnerExecutionOutcome {
                        outcome: Err(map_admission_error(err)),
                        committed: false,
                    };
                }
            };
            let after = owner.read().snapshot().revision();
            finish_edit_result(before, expected, after, result, 1)
        }
        ServiceRequest::ExecuteBatch {
            expected,
            operations,
        } => {
            let before = match check_revision(owner.read().snapshot(), expected) {
                Ok(rev) => rev,
                Err(err) => {
                    return OwnerExecutionOutcome {
                        outcome: Err(err),
                        committed: false,
                    };
                }
            };
            let count = operations.len();
            let result = match owner.execute_with_origin(
                expected,
                AtomicEdit::new(operations),
                OperationOrigin::External,
            ) {
                Ok(result) => result,
                Err(err) => {
                    return OwnerExecutionOutcome {
                        outcome: Err(map_admission_error(err)),
                        committed: false,
                    };
                }
            };
            let after = owner.read().snapshot().revision();
            finish_edit_result(before, expected, after, result, count)
        }
        ServiceRequest::Undo { expected } => {
            execute_history(owner, expected, HistoryDirection::Undo, grants)
        }
        ServiceRequest::Redo { expected } => {
            execute_history(owner, expected, HistoryDirection::Redo, grants)
        }
    }
}
