//! Numeric editing uses the same note checks and replacement operation as dragging.
use super::*;
use crate::components::status::Message;
use crate::components::toolbar;
use pert_ui::{Dynamic, InlineInteger, InlineReadout};
use std::collections::BTreeMap;

/// Keys and titles of the fields, in order.
const FIELDS: [(&str, &str); 4] = [PITCH, START, LENGTH, VELOCITY];
const PITCH: (&str, &str) = ("pitch", "MIDI");
const START: (&str, &str) = ("start", "Start (ticks)");
const LENGTH: (&str, &str) = ("length", "Length (ticks)");
const VELOCITY: (&str, &str) = ("velocity", "Velocity");

#[derive(Clone, Copy)]
pub(super) enum Field {
    Pitch,
    Start,
    Length,
    Velocity,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum NoteValue {
    Pitch(MidiNote),
    Start(ClipTick),
    Length(TickSpan),
    Velocity(NoteVelocity),
}

impl NoteValue {
    pub(super) fn apply(self, mut tone: Tone) -> Tone {
        match self {
            Self::Pitch(pitch) => tone.pitch = pitch,
            Self::Start(start) => tone.start = start,
            Self::Length(length) => tone.length = length,
            Self::Velocity(velocity) => tone.velocity = velocity,
        }
        tone
    }
}

impl Field {
    // InlineInteger exchanges raw numbers only at the widget boundary.
    pub(super) fn parse_integer(self, value: i64) -> Result<NoteValue, crate::document::Error> {
        Ok(match self {
            Self::Pitch => NoteValue::Pitch(MidiNote::new(u8::try_from(value)?)?),
            Self::Start => NoteValue::Start(ClipTick::new(u64::try_from(value)?)),
            Self::Length => NoteValue::Length(TickSpan::new(u64::try_from(value)?)),
            Self::Velocity => NoteValue::Velocity(NoteVelocity::new(UnitValue::try_from(
                f32::from(u8::try_from(value)?) / 127.,
            )?)),
        })
    }
}

impl Roll {
    pub(super) fn publish_selection(&self) -> Result<(), RuntimeError> {
        // An automatic panel expansion must not resize a captured gesture.
        if self.level.is_none()
            && self.drag.is_none()
            && self.band.is_none()
            && let Ok(bar) = &self.bar
        {
            self.inspector.notes(bar.id, &self.marked)?;
        }
        self.publish_single_note()
    }

    pub(super) fn publish_single_note(&self) -> Result<(), RuntimeError> {
        let id = self
            .marked
            .first()
            .copied()
            .filter(|_| self.marked.len() == 1);
        if self.options.note.get()? != id {
            self.options.note.set(id)?;
        }
        Ok(())
    }
}

pub(super) fn panel(
    session: &Session,
    selected: &ReadSignal<Option<PatternId>>,
    options: &controls::Options,
    song: &ReadSignal<bool>,
    message: &crate::console::EditorStatus,
    prefix: &str,
) -> Result<Element, RuntimeError> {
    let owner = session.owner.clone();
    let message = message.clone();
    let source = ReadSignal::combine(
        (
            &options.inspect.read_only(),
            selected,
            &options.note.read_only(),
            &session.nav.objects.revision(),
            song,
        ),
        |(show, id, note, rev, song)| (*show && !*song).then_some((*id, *note, *rev)),
    )?;
    let poly = options.poly.clone();
    let settings = options.tracker.clone();
    let name = prefix.to_owned();
    Ok(Dynamic::new(source, move |cx, state| {
        let Some((id, note, revision)) = *state else {
            return Row::new(Vec::<Element>::new()).key("closed");
        };
        let snapshot = owner.borrow().core.snapshot();
        let Some((pattern, note, tone)) = id.zip(note).and_then(|(id, note)| {
            let bar = Bar::grid(&snapshot, id).ok()?;
            bar.notes
                .iter()
                .find(|(key, _)| *key == note)
                .map(|(_, tone)| (id, note, *tone))
        }) else {
            return empty(&name);
        };
        let mut fields = Vec::new();
        let length = phrase::BAR.as_u64() * 4096;
        for (field, (key, title), help, value, low, high) in [
            (
                Field::Pitch,
                PITCH,
                "MIDI pitch of the selected note",
                u64::from(tone.pitch.as_u8()),
                0,
                127,
            ),
            (
                Field::Start,
                START,
                "Start of the note from the start of the pattern. A quarter note is 960 ticks",
                tone.start.as_u64(),
                0,
                length - 1,
            ),
            (
                Field::Length,
                LENGTH,
                "Length of the note. A quarter note is 960 ticks",
                tone.length.as_u64(),
                1,
                length,
            ),
            (
                Field::Velocity,
                VELOCITY,
                "Velocity of the note, 0–127",
                (tone.velocity.as_unit().as_normalized().as_f32() * 127.).round() as u64,
                0,
                127,
            ),
        ] {
            let (Ok(initial), Ok(upper)) = (i64::try_from(value), i64::try_from(high)) else {
                return Label::new("Note outside editor range").key("range");
            };
            let signal = cx.signal(initial);
            let owner = owner.clone();
            let message = message.clone();
            let poly = poly.clone();
            let settings = settings.clone();
            let Ok(control) = InlineInteger::new(signal.clone())
                .label(title)
                .range(low, upper)
            else {
                return Label::new("Invalid note limits").key("range");
            };
            fields.push(toolbar::explained(
                &format!("{name}-note-{key}"),
                control.on_save(move |_, value| {
                    let allow = poly.get()?;
                    let result = (|| -> Result<(), crate::document::Error> {
                        let snapshot = owner.borrow().core.snapshot();
                        if snapshot.revision() != revision {
                            return Err("Pattern changed. Select the note again".into());
                        }
                        let ops = changes(
                            &snapshot,
                            pattern,
                            &BTreeSet::from([note]),
                            field.parse_integer(value)?,
                            allow,
                            tracker::rows(&settings.enabled, &settings.spacing, &snapshot)?,
                        )?;
                        if ops.is_empty() {
                            return Ok(());
                        }
                        owner
                            .borrow_mut()
                            .apply_all(perty_project::authoring::operations::AtomicEdit::new(ops))
                    })();
                    if let Err(error) = result {
                        signal.set(initial)?;
                        message.set(Message::error(error))
                    } else {
                        message.set(Message::default())
                    }
                }),
                help,
            ));
        }
        Row::new(fields).key("fields")
    })
    .key(format!("{prefix}-properties")))
}

/// The same row without values, so that the editor below keeps its place.
fn empty(name: &str) -> Element {
    let field = |(key, title): (&str, &str)| {
        toolbar::explained(
            &format!("{name}-empty-{key}"),
            InlineReadout::new("–").label(title).width_hint("0000"),
            "Select a single note to edit its values",
        )
    };
    Row::new(FIELDS.map(field)).key("empty")
}

pub(super) fn changes(
    snapshot: &perty_project::authoring::revision::ProjectSnapshot,
    pattern: PatternId,
    ids: &BTreeSet<NoteId>,
    value: NoteValue,
    poly: bool,
    rows: Option<TickSpan>,
) -> Result<Vec<Op>, crate::document::Error> {
    changes_by(snapshot, pattern, ids, |_| Ok(value), poly, rows)
}

/// Changes one value of each note. With the length of the `rows` in Tracker, notes also stay
/// in the voices that they have there.
pub(super) fn changes_by(
    snapshot: &perty_project::authoring::revision::ProjectSnapshot,
    pattern: PatternId,
    ids: &BTreeSet<NoteId>,
    field: impl Fn(&perty_project::notes::Note) -> Result<NoteValue, crate::document::Error>,
    poly: bool,
    rows: Option<TickSpan>,
) -> Result<Vec<Op>, crate::document::Error> {
    let before = Bar::grid(snapshot, pattern)?;
    let mut bar = before.clone();
    bar.poly |= poly;
    let selected: Vec<_> = bar
        .notes
        .iter()
        .copied()
        .filter(|(id, _)| ids.contains(id))
        .collect();
    if selected.len() != ids.len() {
        return Err("Note selection changed".into());
    }
    bar.notes.retain(|(id, _)| !ids.contains(id));
    let mut ops = Vec::new();
    let mut moved = BTreeMap::new();
    for (id, old) in selected {
        let value = field(bar.note(id)?)?;
        let next = value.apply(old);
        if next.start != old.start || next.pitch != old.pitch || next.length != old.length {
            bar.check_change(next, None, Some(old))?;
        }
        bar.notes.push((id, next));
        if next.start != old.start || next.length != old.length {
            moved.insert(id, next);
        }
        let explicit = matches!(value, NoteValue::Length(_)) && bar.note(id)?.duration.is_none();
        if next != old || explicit {
            let mut draft = bar.replacement(id, next)?;
            if explicit {
                draft.duration = Some(next.length);
            }
            ops.push(Op::Musical(MusicalEdit::ReplaceNote {
                pattern: PatternTarget::Existing(pattern),
                note: id,
                draft,
            }));
        }
    }
    if let Some(rows) = rows.filter(|_| !moved.is_empty()) {
        ops.extend(tracker::kept(&before, rows, &moved)?);
    }
    Ok(ops)
}
