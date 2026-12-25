//! Requests, their effects and reply budgets.
use super::*;

/// Closed inventory of windowless V2 service requests (`MCP-INV-002..003`).
/// UI-only actions are absent by construction on a music-only host.
#[derive(Debug, Clone, PartialEq)]
pub enum ServiceRequest {
    ProjectOverview,
    ListPatterns {
        expected: ExpectedRevision,
        cursor: Option<PageCursor<PatternId>>,
        page_size: PageSize,
    },
    ListInstruments {
        expected: ExpectedRevision,
        cursor: Option<PageCursor<InstrumentId>>,
        page_size: PageSize,
    },
    ListNoteGrids {
        expected: ExpectedRevision,
        cursor: Option<PageCursor<GraphId>>,
        page_size: PageSize,
    },
    ListPlacements {
        expected: ExpectedRevision,
        cursor: Option<PageCursor<PlacementId>>,
        page_size: PageSize,
    },
    AnalyzePattern {
        expected: ExpectedRevision,
        pattern: PatternId,
    },
    InspectArrangement {
        expected: ExpectedRevision,
        sample_rate: DeviceSampleRate,
    },
    AnalyzePatternAudio {
        expected: ExpectedRevision,
        pattern: PatternId,
        instrument: InstrumentId,
        sample_rate: DeviceSampleRate,
        frames: RenderFrameLimit,
    },
    RenderPatternSvg {
        expected: ExpectedRevision,
        pattern: PatternId,
        instrument: InstrumentId,
        sample_rate: DeviceSampleRate,
        frames: RenderFrameLimit,
        view: PatternVizView,
    },
    SubmitPatternAnalysisJob {
        expected: ExpectedRevision,
        pattern: PatternId,
        instrument: InstrumentId,
        sample_rate: DeviceSampleRate,
        frames: RenderFrameLimit,
    },
    SubmitPatternSvgJob {
        expected: ExpectedRevision,
        pattern: PatternId,
        instrument: InstrumentId,
        sample_rate: DeviceSampleRate,
        frames: RenderFrameLimit,
        view: PatternVizView,
    },
    SubmitArrangementAnalysisJob {
        expected: ExpectedRevision,
        sample_rate: DeviceSampleRate,
        end: SongTick,
    },
    SubmitArrangementWavJob {
        expected: ExpectedRevision,
        destination: PathBuf,
        sample_rate: DeviceSampleRate,
        end: SongTick,
    },
    ListJobs,
    GetJobStatus {
        job_id: JobId,
    },
    GetJobResult {
        job_id: JobId,
    },
    CancelJob {
        job_id: JobId,
    },
    ForgetJob {
        token: ResultToken,
    },
    ExecuteEdit {
        expected: ExpectedRevision,
        operation: ProjectOperation,
    },
    ExecuteBatch {
        expected: ExpectedRevision,
        operations: Vec<ProjectOperation>,
    },
    Undo {
        expected: ExpectedRevision,
    },
    Redo {
        expected: ExpectedRevision,
    },
}

/// Zero-allocation writer that counts bytes up to `limit` and short-circuits immediately
/// on overflow so arbitrarily large nested `String`/`Vec` payloads are rejected in O(limit)
/// time without retaining or allocating them (`MCP-INV-003`).
struct BoundedByteCounter {
    count: usize,
    limit: usize,
}

impl std::fmt::Write for BoundedByteCounter {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.count = self.count.saturating_add(s.len());
        if self.count > self.limit {
            Err(std::fmt::Error)
        } else {
            Ok(())
        }
    }
}

impl ServiceRequest {
    /// Whether this request mutates the owner's document or history.
    pub const fn is_mutating(&self) -> bool {
        matches!(
            self,
            Self::ExecuteEdit { .. }
                | Self::ExecuteBatch { .. }
                | Self::Undo { .. }
                | Self::Redo { .. }
        )
    }

    /// Whether this request touches the host's async job registry.
    pub const fn is_job_request(&self) -> bool {
        matches!(
            self,
            Self::SubmitPatternAnalysisJob { .. }
                | Self::SubmitPatternSvgJob { .. }
                | Self::SubmitArrangementAnalysisJob { .. }
                | Self::SubmitArrangementWavJob { .. }
                | Self::ListJobs
                | Self::GetJobStatus { .. }
                | Self::GetJobResult { .. }
                | Self::CancelJob { .. }
                | Self::ForgetJob { .. }
        )
    }

    /// Whether executing this request produces irreversible document, worker, filesystem, or
    /// custody side effects whose receipt MUST be known to fit in the reply budget beforehand
    /// (`MCP-INV-003`).
    pub const fn has_side_effects(&self) -> bool {
        self.is_mutating()
            || matches!(
                self,
                Self::SubmitPatternAnalysisJob { .. }
                    | Self::SubmitPatternSvgJob { .. }
                    | Self::SubmitArrangementAnalysisJob { .. }
                    | Self::SubmitArrangementWavJob { .. }
                    | Self::CancelJob { .. }
                    | Self::ForgetJob { .. }
            )
    }

    /// Worst-case reply byte size for a side-effectful receipt (`MCP-INV-003`). Checked BEFORE
    /// running side effects so a committed edit, spawned worker, export, or forget never fails
    /// after execution with `ReplyTooLarge`.
    pub const fn worst_case_reply_bytes(&self) -> usize {
        let base = size_of::<ServiceResponse>();
        match self {
            Self::ExecuteEdit { .. }
            | Self::ExecuteBatch { .. }
            | Self::Undo { .. }
            | Self::Redo { .. }
            | Self::SubmitPatternAnalysisJob { .. }
            | Self::SubmitPatternSvgJob { .. }
            | Self::SubmitArrangementAnalysisJob { .. }
            | Self::SubmitArrangementWavJob { .. } => base.saturating_add(MAX_ERROR_MESSAGE_BYTES),
            Self::CancelJob { .. } => {
                base.saturating_add(MAX_ERROR_MESSAGE_BYTES.saturating_mul(2))
            }
            Self::ForgetJob { .. } => base,
            _ => base,
        }
    }

    /// Worst-case byte size of the later [`ServiceRequest::GetJobResult`] reply for any job
    /// submission (`JOB-INV-012`, `MCP-INV-003`). Checked BEFORE admission so an admitted job
    /// can never finish with a terminal report that fails `GetJobResult` with `ReplyTooLarge`.
    pub fn worst_case_result_reply_bytes(&self) -> usize {
        let fixed = size_of::<ServiceResponse>()
            .saturating_add(size_of::<JobResultReport>())
            .saturating_add(MAX_ERROR_MESSAGE_BYTES);
        let max_diags = MAX_SERVICE_JOB_DIAGNOSTICS.saturating_mul(
            size_of::<JobDiagnosticSummary>().saturating_add(MAX_ERROR_MESSAGE_BYTES),
        );
        match self {
            Self::SubmitPatternAnalysisJob { .. } => {
                let max_payload = MAX_PATTERN_JOB_DIAGNOSTICS
                    .saturating_mul(size_of::<PatternPlaybackDiagnostic>())
                    .saturating_add(pattern_jobs::MAX_PATTERN_JOB_DIAGNOSTIC_TEXT_BYTES);
                fixed.saturating_add(max_diags.max(max_payload))
            }
            Self::SubmitPatternSvgJob { .. } => {
                fixed.saturating_add(max_diags.max(MAX_SVG_JOB_BYTES))
            }
            Self::SubmitArrangementAnalysisJob { .. } => {
                let max_payload =
                    MAX_SERVICE_JOB_QUALIFICATIONS.saturating_mul(size_of::<Disposition>());
                fixed.saturating_add(max_diags.max(max_payload))
            }
            Self::SubmitArrangementWavJob { destination, .. } => {
                let path_len = std::path::absolute(destination).map_or_else(
                    |_| destination.as_os_str().len(),
                    |abs| abs.as_os_str().len(),
                );
                wav_result_reply_upper_bound(path_len)
            }
            _ => 0,
        }
    }

    /// Whether this request requires [`crate::service::HeadlessCustodyMode::QualifiedMutable`]
    /// (document mutations OR filesystem output export under `MCP-INV-002`).
    pub const fn requires_qualified_custody(&self) -> bool {
        self.is_mutating() || matches!(self, Self::SubmitArrangementWavJob { .. })
    }

    /// Enforce `limit` across inline storage AND all nested owned heap allocations in
    /// O(`limit`) time with zero heap allocation (`MCP-INV-003`).
    pub fn check_within_bytes(&self, limit: usize) -> Result<usize, ServiceError> {
        let base = size_of::<Self>();
        if base > limit {
            return Err(ServiceError::RequestTooLarge { bytes: base, limit });
        }
        let mut counter = BoundedByteCounter { count: base, limit };
        if write!(&mut counter, "{self:?}").is_err() {
            return Err(ServiceError::RequestTooLarge {
                bytes: counter.count,
                limit,
            });
        }
        Ok(counter.count)
    }

    /// Verify both route AND effect grants for this request (`MCP-INV-002`).
    /// For batches, verifies `direct_edit`, `batch_edit`, `1..=MAX_BATCH_OPERATIONS`
    /// cardinality, and EVERY member's effect before any execution.
    pub(crate) fn authorize(&self, grants: ServiceGrants) -> Result<(), ServiceError> {
        match self {
            Self::ProjectOverview => {
                if !grants.routes.discover {
                    return Err(ServiceError::Denied("discover route grant required"));
                }
            }
            Self::ListPatterns { .. }
            | Self::ListInstruments { .. }
            | Self::ListNoteGrids { .. }
            | Self::ListPlacements { .. } => {
                if !grants.routes.discover || !grants.routes.read {
                    return Err(ServiceError::Denied(
                        "discover and read route grants required",
                    ));
                }
            }
            Self::AnalyzePattern { .. } => {
                if !grants.routes.analyze {
                    return Err(ServiceError::Denied("analyze route grant required"));
                }
            }
            Self::InspectArrangement { .. } => {
                if !grants.routes.read || !grants.routes.render_offline {
                    return Err(ServiceError::Denied(
                        "read and render_offline route grants required",
                    ));
                }
            }
            Self::AnalyzePatternAudio { .. } => {
                if !grants.routes.render_offline || !grants.effects.measure_audio {
                    return Err(ServiceError::Denied(
                        "render_offline route and measure_audio effect grants required",
                    ));
                }
            }
            Self::RenderPatternSvg { .. } => {
                if !grants.routes.render_offline
                    || !grants.routes.visualize
                    || !grants.effects.render_svg
                {
                    return Err(ServiceError::Denied(
                        "render_offline, visualize routes and render_svg effect grants required",
                    ));
                }
            }
            Self::SubmitPatternAnalysisJob { .. } | Self::SubmitArrangementAnalysisJob { .. } => {
                if !grants.routes.jobs
                    || !grants.routes.render_offline
                    || !grants.effects.measure_audio
                {
                    return Err(ServiceError::Denied(
                        "jobs, render_offline routes and measure_audio effect grants required",
                    ));
                }
            }
            Self::SubmitPatternSvgJob { .. } => {
                if !grants.routes.jobs
                    || !grants.routes.render_offline
                    || !grants.routes.visualize
                    || !grants.effects.render_svg
                {
                    return Err(ServiceError::Denied(
                        "jobs, render_offline, visualize routes and render_svg effect grants required",
                    ));
                }
            }
            Self::SubmitArrangementWavJob { .. } => {
                if !grants.routes.jobs
                    || !grants.routes.render_offline
                    || !grants.effects.export_wav
                {
                    return Err(ServiceError::Denied(
                        "jobs, render_offline routes and export_wav effect grants required",
                    ));
                }
            }
            Self::ListJobs | Self::GetJobStatus { .. } => {
                if !grants.routes.jobs {
                    return Err(ServiceError::Denied("jobs route grant required"));
                }
            }
            Self::GetJobResult { .. } => {
                if !grants.routes.jobs || !grants.effects.read_job_results {
                    return Err(ServiceError::Denied(
                        "jobs route and read_job_results effect grants required",
                    ));
                }
            }
            Self::CancelJob { .. } | Self::ForgetJob { .. } => {
                if !grants.routes.jobs || !grants.effects.manage_jobs {
                    return Err(ServiceError::Denied(
                        "jobs route and manage_jobs effect grants required",
                    ));
                }
            }
            Self::ExecuteEdit { operation, .. } => {
                if !grants.routes.direct_edit {
                    return Err(ServiceError::Denied("direct_edit route grant required"));
                }
                grants.check_operation(operation)?;
            }
            Self::ExecuteBatch { operations, .. } => {
                if !grants.routes.direct_edit || !grants.routes.batch_edit {
                    return Err(ServiceError::Denied(
                        "direct_edit and batch_edit route grants required",
                    ));
                }
                if operations.is_empty() || operations.len() > MAX_BATCH_OPERATIONS {
                    return Err(ServiceError::InvalidRequest(
                        "atomic batch must contain 1..=32 operations",
                    ));
                }
                for op in operations {
                    grants.check_operation(op)?;
                }
            }
            Self::Undo { .. } | Self::Redo { .. } => {
                if !grants.routes.direct_edit || !grants.effects.undo_redo {
                    return Err(ServiceError::Denied(
                        "direct_edit route and undo_redo effect grants required",
                    ));
                }
            }
        }
        Ok(())
    }
}
