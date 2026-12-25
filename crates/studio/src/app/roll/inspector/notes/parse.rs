//! Text input for note values, positions and lengths.
use super::*;

fn parse_midi_note(text: &str) -> Result<MidiNote, Error> {
    let name = text.trim().replace('#', "♯");
    (0..=127u8)
        .filter_map(|v| MidiNote::new(v).ok())
        .find(|n| note_name(*n).eq_ignore_ascii_case(&name))
        .ok_or_else(|| "Enter a note such as C4 or F#3".into())
}

pub(in crate::app::roll::inspector) fn parse_note(text: &str) -> Result<NoteValue, Error> {
    parse_midi_note(text).map(NoteValue::Pitch)
}

fn strip_unit<'a>(text: &'a str, unit: &str) -> &'a str {
    let trimmed = text.trim();
    if trimmed.len() >= unit.len() {
        let split = trimmed.len() - unit.len();
        if trimmed.is_char_boundary(split) && trimmed[split..].eq_ignore_ascii_case(unit) {
            return trimmed[..split].trim();
        }
    }
    trimmed
}

pub(super) fn parse_glide_source(text: &str) -> Result<GlideFrom, Error> {
    if let Ok(pitch) = parse_midi_note(text) {
        return Ok(GlideFrom::Pitch(pitch));
    }
    let raw: f32 = strip_unit(text, "st")
        .parse()
        .map_err(|_| "Enter semitones (e.g. -2) or a note (e.g. C4)")?;
    if !raw.is_finite() || raw.abs() > MAX_GLIDE_SEMITONES {
        return Err(format!(
            "Glide offset must be between -{MAX_GLIDE_SEMITONES} and {MAX_GLIDE_SEMITONES} st"
        )
        .into());
    }
    Ok(GlideFrom::Semitones(PitchOffset::try_from(
        Semitones::new(raw)?,
    )?))
}

pub(super) fn parse_note_time_ms(text: &str, max_seconds: f32) -> Result<NoteTime, Error> {
    let raw: f32 = strip_unit(text, "ms")
        .parse()
        .map_err(|_| "Enter a time in milliseconds (e.g. 50)")?;
    let max_ms = max_seconds * 1000.0;
    if !raw.is_finite() || !(0.0..=max_ms).contains(&raw) {
        return Err(format!("Time must be between 0 and {max_ms} ms").into());
    }
    Ok(NoteTime::try_from(Milliseconds::new(raw)?)?)
}

pub(super) fn parse_vibrato_rate(text: &str) -> Result<ModulationRate, Error> {
    let raw: f32 = strip_unit(text, "hz")
        .parse()
        .map_err(|_| "Enter a vibrato rate in Hz (e.g. 5.5)")?;
    if !raw.is_finite() || !(0.0..=MAX_VIBRATO_RATE_HZ).contains(&raw) {
        return Err(format!("Vibrato rate must be between 0 and {MAX_VIBRATO_RATE_HZ} Hz").into());
    }
    Ok(ModulationRate::try_from(Hertz::new(raw)?)?)
}

pub(super) fn parse_vibrato_depth(text: &str) -> Result<PitchOffset, Error> {
    let raw: f32 = strip_unit(text, "st")
        .parse()
        .map_err(|_| "Enter a vibrato depth in semitones (e.g. 0.5)")?;
    if !raw.is_finite() || raw.abs() > MAX_VIBRATO_SEMITONES {
        return Err(format!(
            "Vibrato depth must be between -{MAX_VIBRATO_SEMITONES} and {MAX_VIBRATO_SEMITONES} st"
        )
        .into());
    }
    Ok(PitchOffset::try_from(Semitones::new(raw)?)?)
}

pub(in crate::app::roll::inspector) fn position(t: ClipTick) -> String {
    let beat = SongTick::TICKS_PER_QUARTER;
    let ticks = t.as_u64();
    format!(
        "{}.{}.{:03}",
        ticks / phrase::BAR.as_u64() + 1,
        ticks / beat % 4 + 1,
        ticks % beat
    )
}

pub(in crate::app::roll::inspector) fn parse_position(text: &str) -> Result<NoteValue, Error> {
    let mut fields = text.trim().split('.');
    let mut part =
        || -> Result<u64, Error> { Ok(fields.next().ok_or("Enter bar.beat.tick")?.parse()?) };
    let (bar, beat, tick) = (part()?, part()?, part()?);
    if fields.next().is_some()
        || !(1..=4096).contains(&bar)
        || !(1..=4).contains(&beat)
        || tick >= SongTick::TICKS_PER_QUARTER
    {
        return Err("Use bar 1–4096, beat 1–4 and tick 0–959".into());
    }
    Ok(NoteValue::Start(ClipTick::new(
        ((bar - 1) * 4 + beat - 1) * SongTick::TICKS_PER_QUARTER + tick,
    )))
}

pub(in crate::app::roll::inspector) fn length(text: &str) -> Result<NoteValue, Error> {
    let Some((a, b)) = text.trim().split_once('/') else {
        return Ok(NoteValue::Length(TickSpan::new(text.trim().parse()?)));
    };
    let ticks = phrase::BAR
        .as_u64()
        .checked_mul(a.parse()?)
        .ok_or("Length overflow")?;
    let divisor = b.parse::<u64>()?;
    if divisor == 0 || !ticks.is_multiple_of(divisor) {
        return Err("Use a fraction with a whole number of ticks".into());
    }
    Ok(NoteValue::Length(TickSpan::new(ticks / divisor)))
}
