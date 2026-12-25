//! Reports about background jobs.
use super::*;

/// Closed family identifier carried on [`JobStatusSummary`] so [`ServiceRequest::ListJobs`],
/// failed reports, and cancelled reports always identify what kind of job each record owns
/// (`JOB-INV-012`, `JOB-INV-015`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKindSummary {
    PatternAnalysis,
    PatternSvg,
    ArrangementAnalysis,
    ArrangementWavExport,
}

/// Receipt returned immediately when a revision-pinned background job is admitted (`ADR-0028`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct JobSubmissionReceipt {
    pub document: DocumentHandle,
    pub job_id: JobId,
    pub pinned_revision: ProjectRevision,
    pub state: JobState,
    /// Surfaced non-fatal worker dispatch or status-read failure after admission (`GEMINI.md`).
    pub dispatch_warning: Option<String>,
}

/// Bounded status observation of a retained async job, explicitly labelling staleness against
/// the document's live revision (`JOB-INV-012`, `MCP-05`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct JobStatusSummary {
    pub document: DocumentHandle,
    pub job_id: JobId,
    pub kind: JobKindSummary,
    pub pinned_revision: ProjectRevision,
    pub current_revision: ProjectRevision,
    pub stale: bool,
    pub state: JobState,
    pub cancel_requested: bool,
    pub progress: Option<JobProgress>,
    pub joined: bool,
    pub token: Option<ResultToken>,
    pub diagnostic_count: EntityCount,
    pub first_diagnostic: Option<String>,
    /// Number of declared outputs with observed [`PublicationOutcome::Published`].
    pub published_count: EntityCount,
    /// Number of declared outputs with failed or uncertain publication or durability outcome.
    pub failed_or_unknown_publication_count: EntityCount,
    /// Number of job-owned temporary paths not known to be removed or uncreated.
    pub remaining_temporary_count: EntityCount,
    pub unresolved_custody: bool,
}

impl JobStatusSummary {
    pub(super) fn estimated_heap_bytes(&self) -> usize {
        self.first_diagnostic.as_ref().map_or(0, String::len)
    }
}

/// Bounded list of all retained async jobs visible under the caller's current grants (`JOB-INV-015`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct JobListReport {
    pub document: DocumentHandle,
    pub current_revision: ProjectRevision,
    pub jobs: Vec<JobStatusSummary>,
}

/// Bounded single diagnostic summary carried in a terminal job report (`JOB-INV-019`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct JobDiagnosticSummary {
    pub code: JobDiagnosticCode,
    pub stage: Option<JobStage>,
    pub message: String,
}

/// Bounded observed publication and durability fact for one declared destination (`JOB-INV-009/010`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct JobPublicationSummary {
    pub path: PathBuf,
    pub outcome: PublicationOutcome,
    pub prepared_digest: Option<OutputDigest>,
    pub prepared_bytes: Option<JobBytes>,
    pub durability: Option<PublicationDurability>,
}

impl JobPublicationSummary {
    pub(super) fn estimated_heap_bytes(&self) -> usize {
        let outcome_bytes = match &self.outcome {
            PublicationOutcome::Failed(msg) => msg.len(),
            PublicationOutcome::Prepared
            | PublicationOutcome::InFlight
            | PublicationOutcome::Published => 0,
        };
        let durability_bytes = match &self.durability {
            Some(PublicationDurability::Failed(msg)) => msg.len(),
            Some(PublicationDurability::InFlight | PublicationDurability::Synced) | None => 0,
        };
        self.path
            .as_os_str()
            .len()
            .saturating_add(outcome_bytes)
            .saturating_add(durability_bytes)
    }
}

/// Bounded observed temporary-file custody fact (`JOB-INV-009/010/016`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct JobTemporarySummary {
    pub path: PathBuf,
    pub outcome: TemporaryOutcome,
}

impl JobTemporarySummary {
    pub(super) fn estimated_heap_bytes(&self) -> usize {
        let outcome_bytes = match &self.outcome {
            TemporaryOutcome::CleanupFailed(msg) | TemporaryOutcome::CreationUnknown(msg) => {
                msg.len()
            }
            TemporaryOutcome::Owned | TemporaryOutcome::NotCreated | TemporaryOutcome::Removed => 0,
        };
        self.path.as_os_str().len().saturating_add(outcome_bytes)
    }
}

/// Closed bounded payload carried by [`JobResultReport`] (`JOB-INV-012`, `MCP-INV-003`).
/// Raw multi-megabyte PCM buffers are intentionally excluded from bounded service replies.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub enum JobResultPayload {
    ArrangementAnalysis {
        renderer: OfflineRenderer,
        mix: MixPolicy,
        sample_rate: DeviceSampleRate,
        requested_end: SongTick,
        rendered_frames: FrameCount,
        pcm_digest: OutputDigest,
        peak: SignalMagnitude,
        rms: SignalMagnitude,
        /// Deduplicated compiler qualifications (capped at [`MAX_SERVICE_JOB_QUALIFICATIONS`]).
        qualifications: Vec<Disposition>,
        /// Total raw compiler qualification entries emitted before deduplication/capping.
        total_qualifications: EntityCount,
        /// True when distinct compiler qualifications exceeded [`MAX_SERVICE_JOB_QUALIFICATIONS`].
        qualifications_truncated: bool,
    },
    ArrangementWavExport {
        renderer: OfflineRenderer,
        mix: MixPolicy,
        sample_rate: DeviceSampleRate,
        requested_end: SongTick,
        rendered_frames: FrameCount,
        pcm_digest: OutputDigest,
        wav_digest: OutputDigest,
        wav_bytes: JobBytes,
        path: PathBuf,
        /// Deduplicated compiler qualifications (capped at [`MAX_SERVICE_JOB_QUALIFICATIONS`]).
        qualifications: Vec<Disposition>,
        /// Total raw compiler qualification entries emitted before deduplication/capping.
        total_qualifications: EntityCount,
        /// True when distinct compiler qualifications exceeded [`MAX_SERVICE_JOB_QUALIFICATIONS`].
        qualifications_truncated: bool,
    },
    PatternAnalysis(PatternAudioMeasurement),
    PatternSvg(PatternSvgArtifact),
}

impl JobResultPayload {
    pub(super) fn estimated_heap_bytes(&self) -> usize {
        match self {
            Self::ArrangementAnalysis { qualifications, .. } => qualifications
                .len()
                .saturating_mul(size_of::<Disposition>()),
            Self::ArrangementWavExport {
                path,
                qualifications,
                ..
            } => path.as_os_str().len().saturating_add(
                qualifications
                    .len()
                    .saturating_mul(size_of::<Disposition>()),
            ),
            Self::PatternAnalysis(m) => pattern_measurement_heap_bytes(m),
            Self::PatternSvg(artifact) => artifact.svg.len(),
        }
    }
}

/// Terminal retained job report with explicit revision staleness labelling, bounded
/// diagnostics, publication/temporary custody facts, and optional typed payload
/// (`JOB-INV-009/010/012`, `MCP-05`).
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct JobResultReport {
    pub summary: JobStatusSummary,
    pub diagnostics: Vec<JobDiagnosticSummary>,
    pub publications: Vec<JobPublicationSummary>,
    pub temporaries: Vec<JobTemporarySummary>,
    pub payload: Option<JobResultPayload>,
}

/// Receipt returned when cooperative cancellation is requested on an admitted job (`JOB-INV-007`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct JobCancellationReceipt {
    pub job_id: JobId,
    pub outcome: JobCancelOutcome,
    pub summary: JobStatusSummary,
    /// Surfaced non-fatal follow-up dispatch or status-read failure after cancellation took effect.
    pub warning: Option<String>,
}

pub(super) const fn wav_result_reply_upper_bound(path_len: usize) -> usize {
    let fixed = size_of::<ServiceResponse>()
        .saturating_add(size_of::<JobResultReport>())
        .saturating_add(MAX_ERROR_MESSAGE_BYTES);
    let pub_entry = size_of::<JobPublicationSummary>()
        .saturating_add(path_len)
        .saturating_add(MAX_ERROR_MESSAGE_BYTES.saturating_mul(2));
    // Job-owned temporary lives in the same parent directory with a 59-byte generated name.
    let temp_entry = size_of::<JobTemporarySummary>()
        .saturating_add(path_len.saturating_add(64))
        .saturating_add(MAX_ERROR_MESSAGE_BYTES);
    let max_diags = MAX_SERVICE_JOB_DIAGNOSTICS
        .saturating_mul(size_of::<JobDiagnosticSummary>().saturating_add(MAX_ERROR_MESSAGE_BYTES));
    let max_payload = path_len
        .saturating_add(MAX_SERVICE_JOB_QUALIFICATIONS.saturating_mul(size_of::<Disposition>()));
    let max_body = if max_diags >= max_payload {
        max_diags
    } else {
        max_payload
    };
    fixed
        .saturating_add(pub_entry)
        .saturating_add(temp_entry)
        .saturating_add(max_body)
}

fn deduplicate_and_bound_qualifications(
    raw: &[Disposition],
) -> (Vec<Disposition>, EntityCount, bool) {
    let total = EntityCount::new(raw.len());
    let mut bounded = Vec::new();
    let mut truncated = false;
    for disp in raw {
        if bounded.contains(disp) {
            continue;
        }
        if bounded.len() >= MAX_SERVICE_JOB_QUALIFICATIONS {
            truncated = true;
            break;
        }
        bounded.push(disp.clone());
    }
    (bounded, total, truncated)
}

pub(super) fn summarize_observation(
    observation: &JobObservation,
    kind: JobKindSummary,
    current_revision: ProjectRevision,
) -> Result<JobStatusSummary, ServiceError> {
    let InputIdentity::Canonical(pinned_revision) = observation.input else {
        return Err(ServiceError::Execution(bounded_error_text(
            "unexpected non-canonical job in native service registry",
        )));
    };
    let published_count = observation
        .publications
        .iter()
        .filter(|p| p.outcome == PublicationOutcome::Published)
        .count();
    let failed_or_unknown_publication_count = observation
        .publications
        .iter()
        .filter(|p| {
            matches!(
                p.outcome,
                PublicationOutcome::Failed(_) | PublicationOutcome::InFlight
            ) || matches!(
                p.durability,
                Some(PublicationDurability::Failed(_) | PublicationDurability::InFlight)
            )
        })
        .count();
    let remaining_temporary_count = observation
        .temporaries
        .iter()
        .filter(|t| {
            !matches!(
                t.outcome,
                TemporaryOutcome::Removed | TemporaryOutcome::NotCreated
            )
        })
        .count();
    let unresolved_temporaries = observation.temporaries.iter().any(|t| {
        !matches!(
            t.outcome,
            TemporaryOutcome::Removed | TemporaryOutcome::NotCreated
        ) && !observation
            .resolutions
            .iter()
            .any(|res| res.temporary == t.path)
    });
    let unresolved_publications = observation
        .publications
        .iter()
        .any(|p| p.has_unknown_outcome())
        && !observation.publication_unknown_acknowledged;
    Ok(JobStatusSummary {
        document: DocumentHandle::from_revision(pinned_revision),
        job_id: observation.id,
        kind,
        pinned_revision,
        current_revision,
        stale: pinned_revision != current_revision,
        state: observation.state,
        cancel_requested: observation.cancel_requested,
        progress: observation.progress.clone(),
        joined: observation.joined,
        token: observation.token,
        diagnostic_count: EntityCount::new(observation.diagnostics.len()),
        first_diagnostic: observation
            .diagnostics
            .first()
            .map(|d| bounded_error_text(&d.message)),
        published_count: EntityCount::new(published_count),
        failed_or_unknown_publication_count: EntityCount::new(failed_or_unknown_publication_count),
        remaining_temporary_count: EntityCount::new(remaining_temporary_count),
        unresolved_custody: unresolved_temporaries || unresolved_publications,
    })
}

fn summarize_publications(observation: &JobObservation) -> Vec<JobPublicationSummary> {
    observation
        .publications
        .iter()
        .map(|fact| JobPublicationSummary {
            path: fact.path.clone(),
            outcome: match &fact.outcome {
                PublicationOutcome::Failed(msg) => {
                    PublicationOutcome::Failed(bounded_error_text(msg))
                }
                other => other.clone(),
            },
            prepared_digest: fact.prepared_digest,
            prepared_bytes: fact.prepared_bytes,
            durability: fact.durability.as_ref().map(|d| match d {
                PublicationDurability::Failed(msg) => {
                    PublicationDurability::Failed(bounded_error_text(msg))
                }
                other => other.clone(),
            }),
        })
        .collect()
}

fn summarize_temporaries(observation: &JobObservation) -> Vec<JobTemporarySummary> {
    observation
        .temporaries
        .iter()
        .map(|fact| JobTemporarySummary {
            path: fact.path.clone(),
            outcome: match &fact.outcome {
                TemporaryOutcome::CleanupFailed(msg) => {
                    TemporaryOutcome::CleanupFailed(bounded_error_text(msg))
                }
                TemporaryOutcome::CreationUnknown(msg) => {
                    TemporaryOutcome::CreationUnknown(bounded_error_text(msg))
                }
                other => other.clone(),
            },
        })
        .collect()
}

pub(super) fn build_job_result_report(
    jobs: &NativeJobs,
    job_id: JobId,
    current_revision: ProjectRevision,
    grants: ServiceGrants,
) -> Result<JobResultReport, ServiceError> {
    let (kind, requested_end) = authorize_job_access(jobs, job_id, current_revision, grants)?;
    let retained = jobs
        .result(job_id)
        .map_err(|err| map_job_error(err, current_revision, None))?;
    let summary = summarize_observation(&retained.observation, kind, current_revision)?;
    let publications = summarize_publications(&retained.observation);
    let temporaries = summarize_temporaries(&retained.observation);
    let diagnostics = retained
        .observation
        .diagnostics
        .iter()
        .take(MAX_SERVICE_JOB_DIAGNOSTICS)
        .map(|d| JobDiagnosticSummary {
            code: d.code,
            stage: d.stage,
            message: bounded_error_text(&d.message),
        })
        .collect();
    let payload = match retained.payload.as_deref() {
        None => None,
        Some(NativeJobResult::PatternAnalysis(res)) => {
            Some(JobResultPayload::PatternAnalysis(PatternAudioMeasurement {
                document: DocumentHandle::from_revision(res.revision),
                revision: res.revision,
                pattern: res.pattern,
                instrument: res.instrument,
                sample_rate: res.sample_rate,
                requested_frames: res.requested_frames,
                rendered_frames: res.rendered_frames,
                pcm_digest: res.pcm_digest,
                level: res.level,
                stereo: res.stereo,
                dominant_frequency: res.dominant_frequency,
                estimated_pitch: res.estimated_pitch,
                playback_diagnostics: res.playback_diagnostics.clone(),
                render_event_diagnostic_count: EntityCount::new(
                    res.render_event_diagnostic_count.get(),
                ),
            }))
        }
        Some(NativeJobResult::PatternSvg(res)) => {
            Some(JobResultPayload::PatternSvg(PatternSvgArtifact {
                document: DocumentHandle::from_revision(res.revision),
                revision: res.revision,
                pattern: res.pattern,
                instrument: res.instrument,
                sample_rate: res.sample_rate,
                view: res.view,
                requested_frames: res.requested_frames,
                rendered_frames: res.rendered_frames,
                pcm_digest: res.pcm_digest,
                svg: res.svg.clone(),
            }))
        }
        Some(NativeJobResult::Audio(audio)) => {
            let requested_end = requested_end.ok_or_else(|| {
                ServiceError::Execution(bounded_error_text(
                    "arrangement job missing captured source stop",
                ))
            })?;
            let (qualifications, total_qualifications, qualifications_truncated) =
                deduplicate_and_bound_qualifications(&audio.qualifications);
            match &audio.output {
                NativeJobOutput::Analysis { peak, rms } => {
                    Some(JobResultPayload::ArrangementAnalysis {
                        renderer: audio.renderer,
                        mix: audio.mix,
                        sample_rate: audio.shape.rate().as_device_rate(),
                        requested_end,
                        rendered_frames: FrameCount::new(audio.shape.frames().as_u64()),
                        pcm_digest: audio.digest,
                        peak: *peak,
                        rms: *rms,
                        qualifications,
                        total_qualifications,
                        qualifications_truncated,
                    })
                }
                NativeJobOutput::Export(wav) => {
                    let path = retained
                        .observation
                        .publications
                        .iter()
                        .find(|p| p.outcome == PublicationOutcome::Published)
                        .map(|p| p.path.clone())
                        .ok_or_else(|| {
                            ServiceError::Execution(bounded_error_text(
                                "WAV export result missing published destination path",
                            ))
                        })?;
                    Some(JobResultPayload::ArrangementWavExport {
                        renderer: audio.renderer,
                        mix: audio.mix,
                        sample_rate: audio.shape.rate().as_device_rate(),
                        requested_end,
                        rendered_frames: FrameCount::new(audio.shape.frames().as_u64()),
                        pcm_digest: audio.digest,
                        wav_digest: wav.digest,
                        wav_bytes: wav.bytes,
                        path,
                        qualifications,
                        total_qualifications,
                        qualifications_truncated,
                    })
                }
                NativeJobOutput::Render(_) => {
                    return Err(ServiceError::Execution(bounded_error_text(
                        "raw PCM render payloads are excluded from bounded service replies",
                    )));
                }
            }
        }
        Some(NativeJobResult::WaveConversion(_)) => {
            return Err(ServiceError::Execution(bounded_error_text(
                "wave conversion payloads are unsupported in service job replies",
            )));
        }
    };
    // Explicitly release our Arc<NativeJobResult> clone before returning so a subsequent
    // ForgetJob call sees no lingering external payload readers (`JOB-INV-016`).
    drop(retained);
    Ok(JobResultReport {
        summary,
        diagnostics,
        publications,
        temporaries,
        payload,
    })
}
