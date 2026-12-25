//! A single atomic instrument copy and selected-track rebind through central copy.
use super::*;
use crate::authoring::copy::{
    CopyByteCount, CopyLimits, CopyPolicies, EditorProjectIntentCopy, MasterBusCopy,
    RootProjectIntentCopy, TransportClockCopy,
};

/// Must be the sole operation in its atomic edit. The complete instrument owned
/// closure and its associated layouts receive fresh IDs. Shared external
/// resources retain their authored references. Only explicitly selected tracks
/// are rebound; their metadata, performance mix, sends and automation stay intact.
/// An empty track list deliberately creates an independent duplicate. Repeated
/// requests create further fresh copies rather than acting as retry keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkInstrument {
    pub source: InstrumentId,
    pub rebind_tracks: Vec<TrackId>,
}

pub(super) fn prepare(
    owner: &DocumentRevisionOwner,
    before: &ProjectSnapshot,
    request: &ForkInstrument,
    limits: ApplicationLimits,
    state: &mut OperationState,
) -> Result<ProjectCandidate, OperationDiagnostic> {
    let path = DiagnosticPath::Operation(OperationPosition::new(0));
    if !before
        .document()
        .data()
        .instruments
        .iter()
        .any(|instrument| instrument.id == request.source)
    {
        return Err(EditError::Missing(EntityIdentity::of(request.source)).at(path));
    }
    let mut selected = BTreeSet::new();
    for &track in &request.rebind_tracks {
        if !selected.insert(track) {
            return Err(EditError::Invalid("fork track selection contains a duplicate").at(path));
        }
        if !before.document().data().tracks.iter().any(|t|
            matches!(t, Track::Instrument(t) if t.id == track && t.instrument == Some(request.source))) {
            return Err(EditError::Missing(EntityIdentity::of(track)).at(path));
        }
    }
    let plan = owner
        .plan_instrument_copy(before.clone(), request.source)
        .map_err(|error| copy_diagnostic(&error))?;
    let instrument = plan
        .qualify_owned(request.source)
        .and_then(|source| plan.remap_owned(&source))
        .map_err(|error| diagnostic(DiagnosticCode::InternalFailure, path, error.to_string()))?;
    let bindings = plan
        .model_bindings()
        .map_err(|error| copy_diagnostic(&error))?;
    let prepared = owner
        .prepare_copy(
            &plan,
            &bindings,
            CopyPolicies {
                project: RootProjectIntentCopy::KeepDestination,
                master: MasterBusCopy::KeepDestination,
                clock: TransportClockCopy::KeepDestination,
                editor: EditorProjectIntentCopy::KeepDestination,
            },
            CopyLimits {
                selected_entities: limits.copy_entities,
                binding_choices: limits.copy_choices,
                captured_document_bytes: CopyByteCount::new(limits.preparation_bytes.as_u64()),
                prepared_document_bytes: CopyByteCount::new(
                    u64::try_from(limits.document_bytes.get()).unwrap_or(u64::MAX),
                ),
                referenced_asset_bytes: CopyByteCount::new(limits.retained_asset_bytes.as_u64()),
            },
        )
        .map_err(|error| copy_diagnostic(&error))?;
    // Count both captured documents plus the intermediate and final prepared
    // documents. This is logical preparation volume, not peak memory accounting.
    state.additional_preparation_bytes = u64::try_from(before.encoded_length())
        .ok()
        .and_then(|n| n.checked_add(u64::try_from(prepared.encoded_length()).ok()?))
        .ok_or_else(|| {
            diagnostic(
                DiagnosticCode::ResourceLimit,
                path,
                "fork preparation byte length overflow",
            )
        })?;
    let mut candidate = prepared.candidate().candidate();
    for track in &mut candidate.tracks {
        if let Track::Instrument(track) = track
            && selected.contains(&track.id)
        {
            track.instrument = Some(instrument);
            state.touched.insert(EditedEntity::Track(track.id));
        }
    }
    state
        .created
        .extend(plan.mappings().map(|(_, destination)| destination));
    let original_entities = audit::entities(before.document().data());
    state.touched.extend(
        audit::entities(&candidate)
            .difference(&original_entities)
            .copied(),
    );
    Ok(candidate)
}
fn copy_diagnostic(error: &crate::authoring::copy::CopyModelError) -> OperationDiagnostic {
    use crate::authoring::copy::{CopyIdentityError, CopyModelError};
    let code = match error {
        CopyModelError::Admission(_) => DiagnosticCode::ResourceLimit,
        CopyModelError::Plan(CopyIdentityError::Allocation(
            AllocationError::Exhausted | AllocationError::AbortedBatch,
        )) => DiagnosticCode::CounterExhausted,
        _ => DiagnosticCode::InternalFailure,
    };
    diagnostic(
        code,
        DiagnosticPath::Operation(OperationPosition::new(0)),
        error.to_string(),
    )
}
