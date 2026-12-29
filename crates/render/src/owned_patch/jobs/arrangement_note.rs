//! One note of an instrument, rendered offline through the whole arrangement.
//!
//! Mod Grids can reach other tracks and the mix, so they exist only in the plan of the
//! whole project. This renders a copy of the project where every placed track is silent
//! except for the note. The song starts with the note, and so do the Mod Grids.
use super::*;
use crate::owned_patch::mod_grids;
use perty_core::{Gain, Hertz, MidiNote, Semitones};
use perty_engine::{
    tempo::{MusicalTick, TempoMap},
    time::QUANTUM_FRAMES,
};
use perty_project::{
    authoring::{
        AllocationAuthority,
        revision::{OpenInstanceCount, OpenInstanceRegistry},
    },
    document::{InstrumentInstance, ProjectCandidate, Track},
    identity::{InstrumentId, TrackId},
    notes::{ClipTick, Note, NoteVelocity, TickSpan},
    patterns::{ClipLength, Pattern},
    timeline::{LoopMode, PatternPlacement},
    tuning::TuningSelection,
    values::{LinearGain, Transpose},
};

/// Whether the project has Mod Grids that an audition of one instrument refuses.
#[must_use]
pub fn needs_arrangement(snapshot: &ProjectSnapshot) -> bool {
    !snapshot.document().data().mod_grids.is_empty() && !mod_grids::is_static_master_shape(snapshot)
}

/// The note to render. Its key is the one that is played, before the instrument's
/// transposition.
#[derive(Debug, Clone, Copy)]
pub struct ArrangementNoteRequest {
    pub instrument: InstrumentId,
    pub key: MidiNote,
    pub velocity: NoteVelocity,
    pub hold: FrameCount,
    pub tail: FrameCount,
    pub rate: DeviceSampleRate,
}

/// A rendered note, as the master output plays it.
#[must_use]
pub struct ArrangementNote {
    samples: Vec<[f32; 2]>,
    release: FrameCount,
    key: MidiNote,
    pitch: Hertz,
}

impl ArrangementNote {
    /// Returns `None` when the owner cancels the render. Automation is left out, as it is
    /// when a single instrument is played.
    pub fn render(
        snapshot: &ProjectSnapshot,
        request: ArrangementNoteRequest,
        cancelled: impl Fn() -> bool,
    ) -> std::result::Result<Option<Self>, JobError> {
        let data = snapshot.document().data();
        let instrument = data
            .instruments
            .iter()
            .find(|instrument| instrument.id == request.instrument)
            .ok_or_else(|| preparation("Unknown instrument"))?;
        let key = audition::Audition::effective_key(&instrument.performance, request.key)?;
        let pitch = pitch(data, instrument, key)?;
        if pitch.as_f32() >= request.rate.as_f32() / 2.0 {
            return Err(preparation("Tuned key reaches or exceeds Nyquist"));
        }

        let (_, host, limits) = offline_export::settings(request.rate)?;
        let clock = sources::tempo(snapshot, host, limits.clock).map_err(preparation)?;
        let hold = covering(&clock, request.hold)?;
        // The output leaves the renderer one quantum after the note.
        let latency = u64::from(QUANTUM_FRAMES);
        let wanted = request
            .hold
            .as_u64()
            .checked_add(request.tail.as_u64())
            .ok_or(JobError::Limit("note frames"))?;
        let frames = wanted
            .checked_add(latency)
            .ok_or(JobError::Limit("note frames"))?;
        let end = covering(&clock, FrameCount::new(frames))?.max(hold);
        let release = clock.position_of(hold).map_err(preparation)?;

        let song = solo_note(snapshot, instrument, &request, hold, end)?;
        let Some(preview) = ArrangementPreview::prepare(&song, request.rate, cancelled)? else {
            return Ok(None);
        };
        let start = usize::try_from(latency).map_err(preparation)?;
        let stop = usize::try_from(frames).map_err(preparation)?;
        let samples = preview
            .stereo()
            .get(start..stop)
            .ok_or_else(|| preparation("The render is shorter than the note"))?
            .to_vec();
        Ok(Some(Self {
            samples,
            release: FrameCount::new(release.as_u64()),
            key,
            pitch,
        }))
    }

    /// The note from its onset through its tail.
    #[must_use]
    pub fn stereo(&self) -> &[[f32; 2]] {
        &self.samples
    }

    /// The frame where the key is released: the first tick that covers the hold.
    pub const fn release(&self) -> FrameCount {
        self.release
    }

    /// The key that the patch plays, and its tuned fundamental.
    pub const fn expected_pitch(&self) -> (MidiNote, Hertz) {
        (self.key, self.pitch)
    }
}

fn pitch(
    data: &ProjectCandidate,
    instrument: &InstrumentInstance,
    key: MidiNote,
) -> std::result::Result<Hertz, JobError> {
    let id = match instrument.performance.tuning {
        TuningSelection::ProjectDefault {} => data.default_tuning,
        TuningSelection::Definition { tuning } => tuning,
    };
    data.tunings
        .iter()
        .find(|tuning| tuning.id() == id)
        .ok_or_else(|| preparation("Unknown tuning"))?
        .frequency_at(key)
        .map_err(preparation)
}

/// The first tick at or after a frame, and at least one.
fn covering(clock: &TempoMap, frame: FrameCount) -> std::result::Result<MusicalTick, JobError> {
    let reaches = |tick: u64| {
        clock
            .position_of(MusicalTick::new(tick))
            .map(|at| at.as_u64() >= frame.as_u64())
            .map_err(preparation)
    };
    let mut upper = 1_u64;
    while !reaches(upper)? {
        upper = upper
            .checked_mul(2)
            .ok_or(JobError::Limit("note end tick"))?;
    }
    // Zero never reaches a later frame, and a note needs at least one tick.
    let mut lower = upper / 2;
    while upper - lower > 1 {
        let middle = lower + (upper - lower) / 2;
        if reaches(middle)? {
            upper = middle;
        } else {
            lower = middle;
        }
    }
    Ok(MusicalTick::new(upper))
}

/// A copy of the project that plays only the note. The other placed tracks get an empty
/// pattern, because a Mod Grid can only reach what the arrangement plays.
fn solo_note(
    snapshot: &ProjectSnapshot,
    instrument: &InstrumentInstance,
    request: &ArrangementNoteRequest,
    hold: MusicalTick,
    end: MusicalTick,
) -> std::result::Result<ProjectSnapshot, JobError> {
    let mut data = snapshot.document().data().clone();
    let track = data
        .tracks
        .iter()
        .filter_map(|track| match track {
            Track::Instrument(track) if track.instrument == Some(instrument.id) => {
                Some((track.mix.mute, track.id))
            }
            _ => None,
        })
        // A track that is heard, if there is one.
        .min()
        .map(|(_, track)| track)
        .ok_or_else(|| {
            preparation("A note with a Mod Grid needs a track that plays this instrument")
        })?;
    let mut silent: BTreeSet<TrackId> = data
        .placements
        .iter()
        .filter(|placement| matches!(placement, Placement::Pattern(_)))
        .map(Placement::track)
        .collect();
    silent.remove(&track);

    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let note = Note {
        id: batch.allocate().map_err(preparation)?,
        start: ClipTick::new(0),
        duration: Some(TickSpan::new(hold.as_u64())),
        pitch: request.key,
        velocity: request.velocity,
        legato: false,
        glide: None,
        expression: None,
        ornament: None,
        note_graph: None,
    };
    let length = ClipLength::try_from(end.as_u64()).map_err(preparation)?;
    let mut pattern = |notes: Vec<Note>| -> std::result::Result<Pattern, JobError> {
        Ok(Pattern {
            id: batch.allocate().map_err(preparation)?,
            name: "Rendered note".into(),
            description: String::new(),
            length,
            note_order: notes.iter().map(|note| note.id).collect(),
            notes,
            node_slots: Vec::new(),
            automation: Vec::new(),
            note_graph: None,
        })
    };
    let (played, empty) = (pattern(vec![note])?, pattern(Vec::new())?);
    let clips = std::iter::once((track, played.id))
        .chain(silent.into_iter().map(|track| (track, empty.id)));
    let mut placements = Vec::new();
    for (track, pattern) in clips {
        placements.push(Placement::Pattern(PatternPlacement {
            id: batch.allocate().map_err(preparation)?,
            pattern,
            track,
            start: SongTick::new(0),
            length_override: None,
            loop_mode: LoopMode::Clip,
            transpose: Transpose::try_from(Semitones::ZERO).map_err(preparation)?,
            gain: LinearGain::try_from(Gain::UNITY).map_err(preparation)?,
            node_bindings: Vec::new(),
        }));
    }
    data.placements = placements;
    data.patterns.extend([played, empty]);
    data.automation.clear();
    data.transport.loop_region = None;
    data.allocation = batch.candidate_snapshot(&authority).map_err(preparation)?;
    Ok(OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(data, snapshot.assets().clone())
        .map_err(preparation)?
        .snapshot())
}

#[cfg(test)]
mod tests;
