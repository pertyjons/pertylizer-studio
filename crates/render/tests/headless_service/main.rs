//! Conformance tests for the canonical windowless V2 service facade and single-client
//! local delivery host (`ADR-0109`, `plans/v2/specs/spec-mcp-delivery.md`, `MCP-INV-001..004`).

mod effects;
mod execution;
mod limits;
mod session;

use perty_core::{DeviceSampleRate, MidiNote};
use perty_project::{
    archive::{self, ArchiveLimits, DecodedArchive},
    authoring::{
        application::ApplicationService,
        copy::{CopyChoiceCount, CopyEntityCount},
        operations::{
            ApplicationCore, ApplicationLimits, AtomicEdit, DeleteEntity, DocumentByteCount,
            HistoryByteCount, HistoryUnitCount, MusicalEdit, NoteDraft, OperationCount,
            OperationEffect, OperationOrigin, PatternDraft, PatternTarget, PreparationByteCount,
            ProjectOperation, RetainedAssetByteCount,
        },
        revision::{OpenInstanceCount, OpenInstanceRegistry},
    },
    identity::{InstrumentId, NoteId, PatternId, SampleId},
    notes::{ClipTick, NoteVelocity, TickSpan},
    patterns::ClipLength,
    sampling::UnitValue,
};
use perty_render::service::{
    CancelOutcome, EffectGrants, HeadlessCustodyMode, HostDeliveryLimits, LocalServiceHost,
    MAX_BATCH_OPERATIONS, MAX_FIFO_SLOTS, MAX_REPLY_BYTES, MAX_REQUEST_BYTES, MAX_STALL_EXPIRY_MS,
    MIN_REPLY_BYTES, MonotonicInstant, PageSize, PatternVizView, RenderFrameLimit, ReplyByteBudget,
    RequestByteBudget, RequestId, RouteGrants, ServiceError, ServiceGrants, ServiceRequest,
    ServiceResponse, SlotCapacity, StallTimeout, SubmitOutcome,
};

fn open_reference_service() -> (ApplicationService<()>, PatternId, InstrumentId) {
    let source = include_bytes!("../../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut std::io::Cursor::new(source), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("native project");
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
            duration: Some(TickSpan::new(120)),
            pitch: MidiNote::new(pitch).unwrap(),
            velocity: NoteVelocity::new(UnitValue::try_from(0.8).unwrap()),
            legato: false,
            glide: None,
            expression: None,
            ornament: None,
            note_graph: None,
        },
    }
}

fn full_test_grants() -> ServiceGrants {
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

fn deliver_next<P>(
    host: &mut LocalServiceHost<P>,
    session: perty_render::service::SessionHandle,
    now_ms: u64,
) -> perty_render::service::DeliveredReply {
    let front_id = host
        .peek_next_reply(session)
        .unwrap()
        .expect("expected pending reply")
        .request_id;
    host.ack_reply_delivered(session, front_id, MonotonicInstant::from_millis(now_ms))
        .unwrap()
}
