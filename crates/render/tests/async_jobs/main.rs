//! Integration and conformance tests for revision-pinned asynchronous render, WAV export,
//! audio analysis, and 2D SVG visualization jobs on [`LocalServiceHost`] and [`NativeJobs`]
//! (`ADR-0028`, `JOB-INV-001..021`, `MCP-05`, `MCP-INV-001..004`).

mod authorization;
mod budgets;
mod images;
mod lifecycle;
mod revisions;

use perty_core::{DeviceSampleRate, MidiNote};
use perty_project::{
    archive::{self, ArchiveLimits, DecodedArchive},
    authoring::{
        application::ApplicationService,
        copy::{CopyChoiceCount, CopyEntityCount},
        jobs::{
            CancelOutcome as JobCancelOutcome, CloseResult, JobCount, JobId, JobState,
            PublicationOutcome,
        },
        operations::{
            ApplicationCore, ApplicationLimits, ClipSource, DocumentByteCount, HistoryByteCount,
            HistoryUnitCount, NoteDraft, OperationCount, PatternDraft, PatternTarget, PlaceClip,
            PreparationByteCount, ProjectOperation, RetainedAssetByteCount, TrackTarget,
        },
        revision::{OpenInstanceCount, OpenInstanceRegistry},
        save::SavePath,
    },
    automation::SongTick,
    identity::{InstrumentId, PatternId},
    notes::{ClipTick, NoteVelocity, TickSpan},
    patterns::ClipLength,
    sampling::UnitValue,
    timeline::{LoopMode, Placement},
};
use perty_render::{
    owned_patch::{
        MixPolicy,
        jobs::{
            NativeJobOutput, NativeJobResult, OfflineRenderer, PatternAudioJobRequest,
            PatternJobFrameLimit, admit_pattern_analysis, admit_wav,
        },
    },
    service::{
        EffectGrants, HeadlessCustodyMode, HostDeliveryLimits, JobKindSummary, JobResultPayload,
        JobResultReport, JobStatusSummary, LocalServiceHost, MAX_ERROR_MESSAGE_BYTES,
        MAX_REPLY_BYTES, MAX_SERVICE_JOB_QUALIFICATIONS, MIN_REPLY_BYTES, MonotonicInstant,
        PatternVizView, RenderFrameLimit, ReplyByteBudget, RouteGrants, ServiceError,
        ServiceGrants, ServiceJobLimits, ServiceRequest, ServiceResponse, SessionHandle,
        SubmitOutcome, TRUNCATED_TEXT_SUFFIX, bound_diagnostic_text,
    },
};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

struct TestTempDir(PathBuf);

impl TestTempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(1);
        let serial = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "pertylizer-async-jobs-{label}-{}-{serial}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestTempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open_reference_service() -> (ApplicationService<()>, PatternId, InstrumentId) {
    let source = include_bytes!("../../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut std::io::Cursor::new(source), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("expected native project archive");
    };
    let candidate = document.into_candidate();
    let pattern_id = candidate.patterns[0].id;
    let instrument_id = candidate.instruments[0].id;
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    let service = ApplicationService::new(
        ApplicationCore::new(
            owner,
            ApplicationLimits {
                operations: OperationCount::new(64),
                document_bytes: DocumentByteCount::new(10_000_000),
                history_units: HistoryUnitCount::new(64),
                history_bytes: HistoryByteCount::new(1 << 28),
                restoration_bytes: HistoryByteCount::new(1 << 28),
                retained_asset_bytes: RetainedAssetByteCount::new(10_000_000),
                preparation_bytes: PreparationByteCount::new(10_000_000),
                copy_entities: CopyEntityCount::new(4096),
                copy_choices: CopyChoiceCount::new(4096),
            },
        )
        .unwrap(),
    );
    (service, pattern_id, instrument_id)
}

fn note_op(pattern: PatternId, start: u64, pitch: u8) -> ProjectOperation {
    ProjectOperation::AddNote {
        pattern: PatternTarget::Existing(pattern),
        draft: NoteDraft {
            start: ClipTick::new(start),
            duration: Some(TickSpan::new(240)),
            pitch: MidiNote::new(pitch).unwrap(),
            velocity: NoteVelocity::new(UnitValue::try_from(0.85).unwrap()),
            legato: false,
            glide: None,
            expression: None,
            ornament: None,
            note_graph: None,
        },
    }
}

fn full_job_grants() -> ServiceGrants {
    ServiceGrants {
        routes: RouteGrants {
            discover: true,
            read: true,
            analyze: true,
            direct_edit: true,
            batch_edit: true,
            render_offline: true,
            visualize: true,
            jobs: true,
        },
        effects: EffectGrants {
            edit_notes: true,
            edit_patterns: true,
            edit_grids: true,
            edit_arrangement: true,
            edit_instruments: true,
            edit_tracks: true,
            edit_editor: true,
            undo_redo: true,
            measure_audio: true,
            render_svg: true,
            read_job_results: true,
            manage_jobs: true,
            export_wav: true,
        },
    }
}

fn jobs_enabled_limits(custody: HeadlessCustodyMode) -> HostDeliveryLimits {
    HostDeliveryLimits {
        custody,
        job_limits: Some(ServiceJobLimits::DEFAULT),
        ..HostDeliveryLimits::default()
    }
}

fn send_request<P>(
    host: &mut LocalServiceHost<P>,
    session: SessionHandle,
    request: ServiceRequest,
    now_ms: u64,
) -> Result<ServiceResponse, ServiceError> {
    let SubmitOutcome::Admitted { request_id } = host.submit(session, request).unwrap() else {
        panic!("expected direct FIFO admission");
    };
    assert_eq!(host.dispatch_next().unwrap(), Some(request_id));
    let reply = host
        .ack_reply_delivered(session, request_id, MonotonicInstant::from_millis(now_ms))
        .unwrap();
    if let Ok(ref resp) = reply.outcome {
        assert!(
            resp.estimated_bytes() <= host.limits().max_reply_bytes.get(),
            "reply exceeded custody ceiling: {} bytes",
            resp.estimated_bytes()
        );
        assert!(resp.estimated_bytes() <= MAX_REPLY_BYTES);
    }
    reply.outcome
}

fn wait_for_job_joined<P>(
    host: &mut LocalServiceHost<P>,
    session: SessionHandle,
    job_id: JobId,
) -> JobStatusSummary {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut tick = 100u64;
    loop {
        let resp = send_request(host, session, ServiceRequest::GetJobStatus { job_id }, tick)
            .expect("status query should succeed");
        let ServiceResponse::JobStatus(summary) = resp else {
            panic!("expected JobStatus response");
        };
        if summary.joined {
            return summary;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for job {job_id:?} to join (last state: {:?})",
            summary.state
        );
        std::thread::sleep(Duration::from_millis(5));
        tick += 5;
    }
}
