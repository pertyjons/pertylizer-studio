//! Compiling, playing and exporting the arrangement.
mod error;
pub use error::{JobError, JobStage};
mod grid_refusal;
pub(super) use grid_refusal::compilation as explain;
mod expression;
mod handover;
mod options;
mod velocity;
pub use expression::{Controllers, MidiExpression};
pub use velocity::MidiVelocityByte;
mod render;
use super::*;
use options::{NativeHostSettings, RenderRequest};
use render::render;
pub mod wav;
use perty_core::units::DeviceSampleRate;
use perty_engine::{
    host::session::transfer::{SessionAudio, SessionControl, SessionTransferLimits},
    render::AudioBlockMut,
    sample::selection::SelectionLimits,
    time::{FrameCount, SampleTime},
};
use perty_project::{
    assets::PcmShape,
    automation::SongTick,
    identity::PlacementId,
    occurrence::{PlacementPass, TransportPass},
    timeline::Placement,
};
use std::collections::BTreeSet;

fn preparation(error: impl std::fmt::Display) -> JobError {
    JobError::Preparation(error.to_string())
}
/// Where one pass of a clip ends in the song, or none when the clip has no such pass.
fn pass_end(
    snapshot: &ProjectSnapshot,
    placement: PlacementId,
    pass: PlacementPass,
) -> std::result::Result<Option<i128>, JobError> {
    match snapshot.document().placement_clock_binding(placement, pass) {
        Ok(binding) if binding.local_end().get() > 0 => Ok(Some(
            binding
                .song_tick(binding.local_end())
                .map_err(preparation)?
                .as_i128(),
        )),
        Err(perty_project::note_placement_clock::PlacementNoteClockError::Unoccupied {
            ..
        }) => Ok(None),
        _ => Err(JobError::Preparation(
            "offline placement clock is invalid".into(),
        )),
    }
}

/// What a Mod Grid can change or listen to while this arrangement plays.
pub fn mod_grid_reach(
    snapshot: &ProjectSnapshot,
) -> std::result::Result<ModGridReach<'_>, JobError> {
    let (_, _, limits) = offline_export::settings(DeviceSampleRate::DVD_QUALITY)?;
    let mut placed = BTreeSet::new();
    for placement in &snapshot.document().data().placements {
        if let Placement::Pattern(placement) = placement
            && pass_end(snapshot, placement.id, PlacementPass::new(0))?.is_some()
        {
            placed.insert(placement.track);
        }
    }
    Ok(ModGridReach::new(snapshot, &placed, &limits))
}

fn selected_sources(
    snapshot: &ProjectSnapshot,
    options: &RenderRequest,
) -> std::result::Result<Vec<PlacementSourceRequest>, JobError> {
    let data = snapshot.document().data();
    let mut requests = Vec::new();
    for placement in &data.placements {
        let Placement::Pattern(placement) = placement else {
            continue;
        };
        let mut ordinal = 0_u64;
        loop {
            let pass = PlacementPass::new(ordinal);
            let Some(extent) = pass_end(snapshot, placement.id, pass)? else {
                break;
            };
            if requests.len() == options.limits.passes.get() {
                return Err(JobError::Limit("offline placement passes"));
            }
            requests.push(PlacementSourceRequest::new(
                placement.id,
                pass,
                TransportPass::new(0),
                SongTick::new(
                    options
                        .source_stop
                        .as_u64()
                        .max(u64::try_from(extent.max(0)).map_err(preparation)?),
                ),
            ));
            ordinal = ordinal
                .checked_add(1)
                .ok_or(JobError::Limit("placement pass ordinal"))?;
        }
    }
    Ok(requests)
}
pub(crate) mod offline_export;
pub use offline_export::{
    ArrangementExport, ArrangementPreview, arrangement_end, inspect_arrangement,
};
pub mod live_parameters;
pub use crate::owned_patch::driven::is_driven;
pub use live_parameters::{Dial, LiveParameterTarget, ParameterValue, SendParameter};
pub mod observation;
pub use observation::{ObservationMap, ObservationTarget, ObserverNodeIntent, mod_grid_signals};
pub mod observation_hub;
pub use observation_hub::{
    LiveObservationHub, ObservationHubError, PlanSyncReport, TargetMeterSnapshot,
    TargetTelemetryStatus,
};
pub mod arrangement_note;
pub use arrangement_note::{ArrangementNote, ArrangementNoteRequest, needs_arrangement};
pub mod arrangement_playback;
pub use arrangement_playback::{
    ArrangementPlayback, ArrangementProgress, PreparedArrangementProgram, ReplaceAttempt,
    ReplaceCompiledAttempt, ReplacementStatus, SettingsAttempt,
};
pub mod loop_record;
pub mod settings;
pub use loop_record::{
    CaptureEventDisposition, CaptureSourceEvent, CaptureSourceInitialState, CapturedInputOutcome,
    LiveHeldNote, LiveTakePreview, LoopRecordConfig, LoopRecordSealReason, RecordingSourceId,
    SealedLoopTake,
};
pub use settings::{PreparedSettings, SettingsBase};
pub mod pattern_loop;
pub use pattern_loop::{
    ArticulationRejectionReason, LoopClock, LoopEventDiagnostic, LoopEventReason, LoopEventSource,
    LoopPassIndex, LoopPosition, LoopWrapCount, MappedInputPosition, MonitorDispatchOutcome,
    MonitorRefusalReason, OverlayNote, OverlayTakeId, OverlayUpdateReport, PatternLoopPlayback,
    PatternLoopProgress, PatternLoopWindow, PatternPlaybackDiagnostic, PatternUpdateClassification,
    PatternUpdateOutcome, PatternUpdateReport, RenderDeadlineCheck, classify_pattern_update,
    instrument_compiles_seed,
};

#[cfg(test)]
mod tests;

pub mod audition;
