//! Shared canonical document and budgets for recording witnesses.
#[path = "note_rack_fixture.rs"]
mod canonical;
use perty_project::authoring::{
    application::ApplicationService, copy::*, operations::*, revision::*,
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
