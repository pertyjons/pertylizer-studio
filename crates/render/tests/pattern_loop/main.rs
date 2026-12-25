//! Integration tests for `LoopClock` and `PatternLoopPlayback` (Tracker T4 & T5 Core).
//!
//! Exercises project-tempo mapping (non-120 BPM & mid-window tempo changes) at 44.1 kHz
//! and 48 kHz across 10 passes and varied buffer sizes, consumed-frame audible clock
//! separation with single calibrated offset auditing, stop/panic -> resume stream sync,
//! stale post-seek timestamp refusal, editor-only updates (`SetNoteLane`) without clock
//! reset, full-pattern reading with rich fields and zero-duration diagnostics, exact
//! same-key retrigger timing (gap 0, < Q, == Q, > Q), mid-pass updates with render-deadline
//! reporting, live monitoring while looping, stop/panic cleanup, and atomic overlay handoff.

mod articulation;
mod clock;
mod edits;
mod notes;
mod overdub;
mod recording;
mod recording_regressions;
mod recording_release;
mod replacement;

use perty_core::{DeviceSampleRate, MidiNote, Semitones};
use perty_engine::{
    tempo::{Bpm, MusicalTick, TempoChange as EngineTempoChange, TempoMap},
    time::{FrameCount, FrameDelta, QUANTUM_FRAMES, SampleTime},
};
use perty_project::{
    archive::{self, ArchiveLimits, DecodedArchive},
    authoring::{
        application::ApplicationService,
        copy::{CopyChoiceCount, CopyEntityCount},
        operations::{
            ApplicationCore, ApplicationLimits, AtomicEdit, DocumentByteCount, EditorEdit,
            GridEdit, HistoryByteCount, HistoryUnitCount, MusicalEdit, NoteDraft, OperationCount,
            OperationEffect, PatternProperties, PatternTarget, PreparationByteCount,
            ProjectOperation, RetainedAssetByteCount, RoutingEdit,
        },
        revision::{OpenInstanceCount, OpenInstanceRegistry},
    },
    automation::SongTick,
    editor::{EditorRowCount, EditorRowGrid, EditorTicksPerRow, VoiceLaneIndex},
    identity::{EntityKind, GraphId, InstrumentId, NodeId, PatternId},
    note_grid::{
        ChordSelection, ChromaticInterval, EuclideanPulseCount, EuclideanRotation,
        EuclideanStepCount, NoteGridConfig, NoteGridOutput, NoteInput, NoteSignal, StrumDirection,
    },
    notes::{
        ClipTick, GlideFrom, GlideInterpolation, NoteExpression, NoteGlide, NoteVelocity, Ornament,
        OrnamentDynamics, OrnamentHitCount, OrnamentPlacement, OrnamentSpacing, TickSpan, Vibrato,
        VibratoShape,
    },
    patterns::ClipLength,
    sampling::UnitValue,
    transport::{TempoBpm, TempoChange, TempoShape},
    values::{LinearGain, ModulationRate, NoteTime, PitchOffset, ProjectSeed, Transpose},
};
use perty_render::owned_patch::jobs::arrangement_playback::{ReplaceAttempt, ReplacementStatus};
use perty_render::owned_patch::jobs::audition::CutoffControls;
use perty_render::owned_patch::jobs::loop_record::{
    CaptureEventDisposition, CaptureSourceEvent, CaptureSourceInitialState, LoopRecordConfig,
    LoopRecordSealReason,
};
use perty_render::owned_patch::jobs::observation::ObservationTarget;
use perty_render::owned_patch::jobs::pattern_loop::{
    ArticulationRejectionReason, LoopClock, LoopPassIndex, LoopWrapCount, MonitorDispatchOutcome,
    MonitorRefusalReason, OverlayNote, OverlayTakeId, PatternLoopPlayback, PatternLoopWindow,
    PatternPlaybackDiagnostic, PatternReplaceCompiledAttempt, PatternUpdateClassification,
    PatternUpdateOutcome, PreparedPatternLoopProgram, RenderDeadlineCheck, classify_pattern_update,
};

fn open_subtractive_service_with_changes(
    bpm: f64,
    pattern_ticks: u64,
    tempo_changes: Vec<TempoChange>,
) -> (ApplicationService<()>, PatternId, InstrumentId) {
    let source = include_bytes!("../../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut std::io::Cursor::new(source), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("native project");
    };
    let mut candidate = document.into_candidate();
    candidate.transport.default_tempo = TempoBpm::try_from(bpm).unwrap();
    candidate.transport.tempo_changes = tempo_changes;
    let pattern = &mut candidate.patterns[0];
    pattern.length = ClipLength::try_from(pattern_ticks).unwrap();
    pattern.notes.clear();
    pattern.note_order.clear();
    let pattern_id = pattern.id;
    candidate.editor.note_lanes.clear();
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

fn open_subtractive_service(
    bpm: f64,
    pattern_ticks: u64,
) -> (ApplicationService<()>, PatternId, InstrumentId) {
    open_subtractive_service_with_changes(bpm, pattern_ticks, Vec::new())
}

fn note_draft(start: u64, duration: u64, pitch: u8, velocity: f32) -> NoteDraft {
    NoteDraft {
        start: ClipTick::new(start),
        duration: Some(TickSpan::new(duration)),
        pitch: MidiNote::new(pitch).unwrap(),
        velocity: vel(velocity),
        legato: false,
        glide: None,
        expression: None,
        ornament: None,
        note_graph: None,
    }
}

fn vel(v: f32) -> NoteVelocity {
    NoteVelocity::new(UnitValue::try_from(v).unwrap())
}

fn peak_abs(samples: &[f32]) -> f32 {
    samples.iter().copied().map(f32::abs).fold(0.0f32, f32::max)
}

#[path = "../support/exact_loop.rs"]
mod exact;

fn open_seeded_subtractive_service(
    bpm: f64,
    pattern_ticks: u64,
    seed: u64,
) -> (ApplicationService<()>, PatternId, InstrumentId) {
    let source = include_bytes!("../../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut std::io::Cursor::new(source), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("native project");
    };
    let mut candidate = document.into_candidate();
    candidate.seed = Some(ProjectSeed::new(seed));
    candidate.placements.clear(); // Explicitly unplaced!
    candidate.transport.default_tempo = TempoBpm::try_from(bpm).unwrap();
    let pattern = &mut candidate.patterns[0];
    pattern.length = ClipLength::try_from(pattern_ticks).unwrap();
    pattern.notes.clear();
    pattern.note_order.clear();
    let pattern_id = pattern.id;
    candidate.editor.note_lanes.clear();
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
