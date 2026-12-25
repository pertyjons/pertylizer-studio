//! Responses and their size.
use super::*;

/// Closed inventory of bounded replies produced by [`ServiceRequest`].
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub enum ServiceResponse {
    ProjectOverview(ProjectOverview),
    Patterns(IdPage<PatternId>),
    Instruments(IdPage<InstrumentId>),
    NoteGrids(IdPage<GraphId>),
    Placements(IdPage<PlacementId>),
    PatternAnalysis(PatternAnalysisReport),
    ArrangementInspected {
        document: DocumentHandle,
        revision: ProjectRevision,
        sample_rate: DeviceSampleRate,
    },
    PatternAudioMeasurement(PatternAudioMeasurement),
    PatternSvg(PatternSvgArtifact),
    JobSubmitted(JobSubmissionReceipt),
    Jobs(JobListReport),
    JobStatus(JobStatusSummary),
    JobResult(Box<JobResultReport>),
    JobCancelled(JobCancellationReceipt),
    JobForgotten {
        job_id: JobId,
    },
    Edited(EditReceipt),
}

impl ServiceResponse {
    /// Estimate the retained reply footprint (inline + owned heap allocations) for
    /// `MCP-INV-003` reply custody checks.
    pub fn estimated_bytes(&self) -> usize {
        let base = size_of::<Self>();
        match self {
            Self::ProjectOverview(_) | Self::ArrangementInspected { .. } => base,
            Self::Edited(receipt) => base.saturating_add(
                receipt
                    .runtime_scheduling_warning
                    .as_ref()
                    .map_or(0, String::len),
            ),
            Self::Patterns(page) => {
                base.saturating_add(page.items.len().saturating_mul(size_of::<PatternId>()))
            }
            Self::Instruments(page) => {
                base.saturating_add(page.items.len().saturating_mul(size_of::<InstrumentId>()))
            }
            Self::NoteGrids(page) => {
                base.saturating_add(page.items.len().saturating_mul(size_of::<GraphId>()))
            }
            Self::Placements(page) => {
                base.saturating_add(page.items.len().saturating_mul(size_of::<PlacementId>()))
            }
            Self::PatternAnalysis(report) => base
                .saturating_add(
                    report
                        .symbolic
                        .pitch_classes()
                        .len()
                        .saturating_mul(size_of::<PitchClass>()),
                )
                .saturating_add(
                    report
                        .symbolic
                        .chord_candidates()
                        .len()
                        .saturating_mul(size_of::<ChordCandidate>()),
                )
                .saturating_add(
                    report
                        .symbolic
                        .scale_candidates()
                        .len()
                        .saturating_mul(size_of::<ScaleCandidate>()),
                ),
            Self::PatternAudioMeasurement(m) => {
                base.saturating_add(pattern_measurement_heap_bytes(m))
            }
            Self::PatternSvg(artifact) => base.saturating_add(artifact.svg.len()),
            Self::JobSubmitted(receipt) => {
                base.saturating_add(receipt.dispatch_warning.as_ref().map_or(0, String::len))
            }
            Self::JobForgotten { .. } => base,
            Self::JobStatus(summary) => base.saturating_add(summary.estimated_heap_bytes()),
            Self::JobCancelled(receipt) => base
                .saturating_add(receipt.summary.estimated_heap_bytes())
                .saturating_add(receipt.warning.as_ref().map_or(0, String::len)),
            Self::Jobs(report) => report.jobs.iter().fold(
                base.saturating_add(
                    report
                        .jobs
                        .len()
                        .saturating_mul(size_of::<JobStatusSummary>()),
                ),
                |acc, item| acc.saturating_add(item.estimated_heap_bytes()),
            ),
            Self::JobResult(report) => {
                let diags = report.diagnostics.iter().fold(
                    report
                        .diagnostics
                        .len()
                        .saturating_mul(size_of::<JobDiagnosticSummary>()),
                    |acc, diag| acc.saturating_add(diag.message.len()),
                );
                let pubs = report.publications.iter().fold(
                    report
                        .publications
                        .len()
                        .saturating_mul(size_of::<JobPublicationSummary>()),
                    |acc, p| acc.saturating_add(p.estimated_heap_bytes()),
                );
                let temps = report.temporaries.iter().fold(
                    report
                        .temporaries
                        .len()
                        .saturating_mul(size_of::<JobTemporarySummary>()),
                    |acc, t| acc.saturating_add(t.estimated_heap_bytes()),
                );
                let payload = report
                    .payload
                    .as_ref()
                    .map_or(0, JobResultPayload::estimated_heap_bytes);
                base.saturating_add(size_of::<JobResultReport>())
                    .saturating_add(report.summary.estimated_heap_bytes())
                    .saturating_add(diags)
                    .saturating_add(pubs)
                    .saturating_add(temps)
                    .saturating_add(payload)
            }
        }
    }
}
