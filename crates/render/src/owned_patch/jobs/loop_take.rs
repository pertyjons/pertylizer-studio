//! Cold preparation and conversion for a single instrument loop.
//! The caller owns input, source fences, monitoring and raw capture custody.
use super::offline_export;
use crate::owned_patch::{GraphRoute, MixPolicy, VoiceOwnership, compile_route, sources};
use perty_core::{DeviceSampleRate, MidiNote};
use perty_engine::{
    looping::{CompiledLoopStream, LoopSettings},
    quantities::PreparedBytes,
    recording::notes::{
        MusicalInterval, loop_capture::LoopCaptureSession, projection::ProjectedEnding,
    },
    schedule::AdmittedCompiledStream,
    tempo::{MusicalTick, TempoMap},
    transport::LoopInterval,
};
use perty_project::{
    authoring::recording::*, automation::SongTick, identity::InstrumentId, notes::NoteVelocity,
    sampling::UnitValue,
};
const _: () = assert!(SongTick::TICKS_PER_QUARTER == perty_engine::tempo::TICKS_PER_QUARTER as u64);

// Both domains use absolute ticks at the same resolution. They live in
// separate crates, so this adapter cannot implement From for either type.
fn engine_tick(tick: SongTick) -> MusicalTick {
    MusicalTick::new(tick.as_u64())
}

fn project_tick(tick: MusicalTick) -> SongTick {
    SongTick::new(tick.as_u64())
}

fn failure(error: impl std::fmt::Display) -> BackendError {
    BackendError::Message(error.to_string())
}

/// Prepare an exclusive renderer with no sequenced attacks. Its journal
/// records actual loop boundaries under the immutable arm tempo.
pub fn prepare_capture_stream(
    arm: &LoopNoteArmContext,
    instrument: InstrumentId,
    rate: DeviceSampleRate,
    storage: PreparedBytes,
) -> Result<(CompiledLoopStream, TempoMap, MusicalInterval), BackendError> {
    let _window = arm.validate().map_err(failure)?;
    let snapshot = &arm.base;
    let instance = snapshot
        .document()
        .data()
        .instruments
        .iter()
        .find(|i| i.id == instrument)
        .ok_or(BackendError::State("Missing recording instrument"))?;
    let (_, host, limits) = offline_export::audition_settings(rate).map_err(failure)?;
    let tempo = sources::tempo(snapshot, host, limits.clock).map_err(failure)?;
    let interval = MusicalInterval::new(
        engine_tick(arm.source.start()),
        engine_tick(arm.source.end()),
    )
    .map_err(failure)?;
    let start = tempo.position_of(interval.start()).map_err(failure)?;
    let end = tempo.position_of(interval.end()).map_err(failure)?;
    let settings = LoopSettings::new(
        LoopInterval::new(start, end).ok_or(BackendError::State("Empty loop interval"))?,
        start,
        storage,
    )
    .map_err(failure)?;
    let graph = compile_route(
        snapshot,
        GraphRoute::Audition(instance),
        host,
        &limits,
        MixPolicy::FloatHeadroom,
        VoiceOwnership::Exclusive,
    )
    .map_err(failure)?;
    let events = AdmittedCompiledStream::admit(&graph.plan, &[]).map_err(failure)?;
    let stream =
        CompiledLoopStream::prepare(graph.plan, events, host, settings).map_err(failure)?;
    Ok((stream, tempo, interval))
}

/// Copy a sealed, unsnapped engine projection under the application's grant.
/// The application joins occurrences and applies its own quantization once.
pub fn project_loop_capture(
    session: &mut LoopCaptureSession,
    limits: RecordingLimits,
) -> Result<OwnedLoopNoteProjection, BackendError> {
    if session.result().map_err(failure)?.context().quantization()
        != perty_engine::recording::notes::CaptureQuantization::Off
    {
        return Err(BackendError::State(
            "Project recording requires unsnapped input",
        ));
    }
    let projected = session.project_notes().map_err(failure)?;
    let count = projected.notes().len();
    let passes = projected.raw().loop_passes().count();
    let bytes = count
        .checked_mul(size_of::<ProjectedLoopSegment>())
        .and_then(|b| b.checked_add(passes.checked_mul(size_of::<RecordedPassId>())?))
        .and_then(|b| u64::try_from(b).ok());
    if count > limits.projection_notes.get()
        || bytes.is_none_or(|b| b > limits.projection_bytes.as_u64())
    {
        return Err(BackendError::State("Loop projection exceeds budget"));
    }
    let mut ids = Vec::new();
    ids.try_reserve_exact(passes).map_err(failure)?;
    for pass in projected.raw().loop_passes() {
        ids.push(RecordedPassId::try_new(pass.id().as_u64()).map_err(failure)?);
    }
    let mut segments = Vec::new();
    segments.try_reserve_exact(count).map_err(failure)?;
    for segment in projected.notes() {
        let note = segment.note();
        let occurrence = note.occurrence();
        segments.push(ProjectedLoopSegment {
            pass: RecordedPassId::try_new(segment.pass().as_u64()).map_err(failure)?,
            occurrence: RecordedOccurrence::new(
                RecordedSourceGeneration::try_new(occurrence.source().as_u64()).map_err(failure)?,
                RecordedOccurrenceOrdinal::try_new(occurrence.serial()).map_err(failure)?,
            ),
            start: project_tick(note.start()),
            end: project_tick(note.end()),
            pitch: MidiNote::new(note.key().as_u8()).map_err(failure)?,
            velocity: NoteVelocity::new(
                UnitValue::try_from(note.velocity().as_f32()).map_err(failure)?,
            ),
            onset_error: NativeFrameError::new(note.onset().error().as_i64()),
            release_error: NativeFrameError::new(note.release().error().as_i64()),
            attack: segment.attack(),
            continues: segment.continues(),
            ending: match note.ending() {
                ProjectedEnding::LoopContinuation => LoopSegmentEnding::LoopContinuation,
                ProjectedEnding::KeyRelease => LoopSegmentEnding::KeyRelease,
                ProjectedEnding::Synthetic {
                    key_held,
                    pedal_held,
                    ..
                } => LoopSegmentEnding::SyntheticClosure {
                    key_held,
                    pedal_held,
                },
            },
        });
    }
    Ok(OwnedLoopNoteProjection {
        passes: ids,
        segments,
        controllers: false,
    })
}
