//! The text of a note's columns, the same in a pattern and in the whole song.
use super::*;
use perty_project::notes::Note;

pub(super) type Texts = [String; FIELDS];

pub(super) fn number(value: u64, hex: bool, width: usize) -> String {
    if hex {
        format!("{value:0width$X}")
    } else {
        format!("{value:0width$}")
    }
}

pub(super) fn pitch_name(note: MidiNote) -> String {
    let pitch = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ][usize::from(note.pitch_class())];
    let octave = note.octave();
    if octave < 0 {
        format!("{pitch}{octave}")
    } else {
        format!("{pitch:-<2}{octave}")
    }
}

pub(super) fn velocity(tone: &Tone, hex: bool) -> String {
    let level = tone.velocity.as_unit().as_normalized().as_f32();
    number((level * 127.).round() as u64, hex, if hex { 2 } else { 3 })
}

/// A row without a note.
pub(super) fn blank(hex: bool) -> Texts {
    [
        "···".to_owned(),
        if hex { "··" } else { "···" }.into(),
        "····".into(),
        "···".into(),
        "··".into(),
    ]
}

/// A note that starts `offset` ticks into its row. `chosen` is the command to show, or else
/// the first one, and how many more there are: `A125+2`.
pub(super) fn texts(
    note: &Note,
    tone: &Tone,
    offset: u64,
    hex: bool,
    chosen: Option<commands::Code>,
) -> Texts {
    let codes = commands::Code::of(note);
    let command = match chosen.or(codes.first().copied()) {
        None => "··".to_owned(),
        Some(code) => match codes.len().saturating_sub(1) {
            0 => code.text(note),
            more => format!("{}+{more}", code.text(note)),
        },
    };
    [
        pitch_name(tone.pitch),
        velocity(tone, hex),
        note.duration
            .map_or_else(|| "Auto".into(), |_| number(tone.length.as_u64(), hex, 4)),
        format!("+{}", number(offset, hex, 2)),
        command,
    ]
}

#[cfg(test)]
mod tests;
