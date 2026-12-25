//! Sorted and formatted rows of the note list.
use super::*;

fn display(n: &Note, column: &str) -> Option<String> {
    Some(match column {
        "position" => notes::position(n.start),
        "pitch" => note_name(n.pitch),
        "length" => n
            .duration
            .map_or_else(|| "Auto".into(), |d| d.as_u64().to_string()),
        "velocity" => (n.velocity.as_unit().as_normalized().as_f32() * 127.)
            .round()
            .to_string(),
        "legato" => if n.legato { "On" } else { "Off" }.into(),
        "glide" => n.glide.as_ref().map_or_else(
            || "Off".into(),
            |g| format!("{} ms", g.time.as_milliseconds().as_f32()),
        ),
        "tick" => n.start.as_u64().to_string(),
        _ => return None,
    })
}

// Keep the table's numeric drafts in MIDI units and ticks. Only the text
// representation changes for pitch names, musical positions and fractions.
pub(super) fn pitch_format() -> NumberFormat<i64> {
    NumberFormat::new(
        "C♯-1",
        |value: i64| match Field::Pitch.parse_integer(value) {
            Ok(NoteValue::Pitch(note)) => note_name(note),
            _ => value.to_string(),
        },
        |text| {
            if let Ok(value) = text.trim().parse() {
                return Ok(value);
            }
            match notes::parse_note(text) {
                Ok(NoteValue::Pitch(note)) => Ok(i64::from(note.as_u8())),
                _ => Err(NumberInputError::InvalidNumber),
            }
        },
    )
}

pub(super) fn timing_format(position: bool) -> NumberFormat<i64> {
    NumberFormat::new(
        "4096.4.959",
        move |value: i64| {
            if position && let Ok(tick) = u64::try_from(value) {
                return notes::position(ClipTick::new(tick));
            }
            value.to_string()
        },
        move |text| {
            let parsed = if position {
                notes::parse_position(text)
            } else {
                notes::length(text)
            };
            let ticks = match parsed {
                Ok(NoteValue::Start(t)) => t.as_u64(),
                Ok(NoteValue::Length(t)) => t.as_u64(),
                _ => return Err(NumberInputError::InvalidNumber),
            };
            i64::try_from(ticks).map_err(|_| NumberInputError::InvalidNumber)
        },
    )
}

#[derive(Default)]
pub(super) struct Rows {
    pub(super) pattern: Option<PatternId>,
    pub(super) notes: Vec<Note>,
    pub(super) editable: bool,
}

impl TableItems for Rows {
    fn len(&self) -> usize {
        self.notes.len()
    }
    fn key(&self, index: usize) -> Option<String> {
        Some(key(self.pattern?, self.notes.get(index)?.id))
    }
    fn cell(&self, index: usize, column: &str) -> Option<Element> {
        Some(Label::new(self.text(index, column)?).key("value"))
    }
    fn text(&self, index: usize, column: &str) -> Option<String> {
        display(self.notes.get(index)?, column)
    }
    fn editable(&self, row: usize, column: &str) -> bool {
        self.editable
            && self.notes.get(row).is_some_and(|note| match column {
                "position" | "tick" => i64::try_from(note.start.as_u64()).is_ok(),
                "length" => note
                    .duration
                    .is_none_or(|d| d.as_u64() > 0 && i64::try_from(d.as_u64()).is_ok()),
                _ => true,
            })
    }
}

pub(super) fn compare(a: &Note, b: &Note, sort: Option<&TableSort>) -> std::cmp::Ordering {
    let by_time = || (a.start, a.pitch, a.id).cmp(&(b.start, b.pitch, b.id));
    let Some(sort) = sort else { return by_time() };
    let order = match sort.column.as_str() {
        "pitch" => a.pitch.cmp(&b.pitch),
        "length" => a.duration.cmp(&b.duration),
        "velocity" => a
            .velocity
            .as_unit()
            .as_normalized()
            .as_f32()
            .total_cmp(&b.velocity.as_unit().as_normalized().as_f32()),
        "legato" => a.legato.cmp(&b.legato),
        "glide" => {
            let time = |n: &Note| {
                n.glide
                    .as_ref()
                    .map_or(-1., |g| g.time.as_milliseconds().as_f32())
            };
            time(a).total_cmp(&time(b))
        }
        _ => a.start.cmp(&b.start),
    };
    sort.apply(order).then_with(by_time)
}
