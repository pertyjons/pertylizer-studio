//! Pitch checks of a glide that starts at a fixed pitch.
use super::*;
use perty_engine::articulation::MAX_GLIDE_SEMITONES;
use perty_project::{
    document::Track,
    timeline::Placement,
    tuning::{TuningDefinition, TuningSelection},
};

pub(in crate::app::roll) fn transpose(note: MidiNote, semitones: Semitones) -> Option<MidiNote> {
    let offset = semitones.as_f32().round();
    if !(-127.0..=127.0).contains(&offset) {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    let shifted = i16::from(note.as_u8()) + offset as i16;
    u8::try_from(shifted)
        .ok()
        .and_then(|raw| MidiNote::new(raw).ok())
}

fn check_tuned_interval(
    tuning: Option<&TuningDefinition>,
    src: MidiNote,
    dst: MidiNote,
) -> Result<(), Error> {
    let interval = if let Some(def) = tuning {
        let f_src = f64::from(def.frequency_at(src)?.as_f32());
        let f_dst = f64::from(def.frequency_at(dst)?.as_f32());
        if !(f_src.is_finite() && f_dst.is_finite() && f_src > 0.0 && f_dst > 0.0) {
            return Err("Tuned frequencies for per-note glide are invalid".into());
        }
        12.0 * (f_src / f_dst).log2()
    } else {
        f64::from(src.as_u8()) - f64::from(dst.as_u8())
    };
    if !interval.is_finite() || interval.abs() > f64::from(MAX_GLIDE_SEMITONES) {
        return Err(format!(
            "Glide interval must be within ±{MAX_GLIDE_SEMITONES} st of the note pitch"
        )
        .into());
    }
    Ok(())
}

/// Whether every clip of the pattern can play the glide, if it starts at a fixed pitch.
pub(in crate::app) fn check(
    snapshot: &ProjectSnapshot,
    pattern: PatternId,
    target_pitch: MidiNote,
    glide: Option<&NoteGlide>,
) -> Result<(), Error> {
    let Some(&NoteGlide {
        from: GlideFrom::Pitch(src),
        ..
    }) = glide
    else {
        return Ok(());
    };
    let data = snapshot.document().data();
    let default_tuning = data.tunings.iter().find(|t| t.id() == data.default_tuning);
    let mut checked_any_placement = false;

    for placement in &data.placements {
        let Placement::Pattern(placed) = placement else {
            continue;
        };
        if placed.pattern != pattern {
            continue;
        }
        let placed_target =
            transpose(target_pitch, placed.transpose.as_semitones()).unwrap_or(target_pitch);
        let placed_src = transpose(src, placed.transpose.as_semitones())
            .ok_or("Glide source pitch is outside MIDI 0–127 after clip transpose")?;
        let Some(instrument_id) = data.tracks.iter().find_map(|track| match track {
            Track::Instrument(t) if t.id == placed.track => t.instrument,
            _ => None,
        }) else {
            check_tuned_interval(default_tuning, placed_src, placed_target)?;
            checked_any_placement = true;
            continue;
        };
        let Some(instance) = data.instruments.iter().find(|i| i.id == instrument_id) else {
            check_tuned_interval(default_tuning, placed_src, placed_target)?;
            checked_any_placement = true;
            continue;
        };
        if !instance.performance.key_range.holds(placed_target) {
            continue;
        }
        let Some(inst_target) =
            transpose(placed_target, instance.performance.transpose.as_semitones())
        else {
            continue;
        };
        let inst_src = transpose(placed_src, instance.performance.transpose.as_semitones())
            .ok_or("Glide source pitch is outside MIDI 0–127 after instrument transpose")?;
        let tuning = match instance.performance.tuning {
            TuningSelection::ProjectDefault {} => default_tuning,
            TuningSelection::Definition { tuning } => {
                data.tunings.iter().find(|t| t.id() == tuning)
            }
        };
        check_tuned_interval(tuning, inst_src, inst_target)?;
        checked_any_placement = true;
    }

    if !checked_any_placement {
        check_tuned_interval(default_tuning, src, target_pitch)?;
    }
    Ok(())
}
