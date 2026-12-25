//! Shared canonical document and budgets for recording witnesses.
#[path = "note_rack_fixture.rs"]
mod canonical;
use perty_project::{
    authoring::{
        application::ApplicationService, copy::*, operations::*, recording::*, revision::*,
    },
    automation::SongTick,
    notes::ClipTick,
};

pub fn service<P>(history: usize) -> ApplicationService<P> {
    let (candidate, assets) = canonical::fixture();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    ApplicationService::new(
        ApplicationCore::new(
            owner,
            ApplicationLimits {
                operations: OperationCount::new(8),
                document_bytes: DocumentByteCount::new(1_000_000),
                history_units: HistoryUnitCount::new(history),
                history_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
                restoration_bytes: perty_project::authoring::operations::HistoryByteCount::new(
                    1 << 30,
                ),
                retained_asset_bytes: RetainedAssetByteCount::new(1_000_000),
                preparation_bytes: PreparationByteCount::new(4_000_000),
                copy_entities: CopyEntityCount::new(4096),
                copy_choices: CopyChoiceCount::new(4096),
            },
        )
        .unwrap(),
    )
}
pub fn limits() -> RecordingLimits {
    RecordingLimits {
        rows: CaptureRowCount::new(2),
        total_bytes: RecordingBytes::new(16_000_000),
        projection_notes: RecordedNoteCount::new(64),
        projection_bytes: RecordingBytes::new(16384),
        receipt_bytes: RecordingBytes::new(32768),
        pinned_bytes: RecordingBytes::new(1_000_000),
        preparation_bytes: RecordingBytes::new(4_000_000),
    }
}
pub fn context(base: ProjectSnapshot, mode: NoteCommitMode) -> ArmContext {
    ArmContext {
        pattern: base.document().data().patterns[0].id,
        base,
        source: SourceInterval::new(SongTick::new(0), SongTick::new(960)).unwrap(),
        destination: NoteDestination {
            origin: ClipTick::new(0),
            evidence: MappingEvidence::ExplicitPatternOrigin,
        },
        mode,
        quantization: RecordingQuantization::Off,
    }
}
