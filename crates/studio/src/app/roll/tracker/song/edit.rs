//! Changes notes where clips play them.
//!
//! A change is worked out for every selected occurrence, and then for every note. The same
//! note can be there several times. It gets one value, or the whole edit is refused.
use super::*;
use crate::app::roll::selection as roll_selection;
use crate::document::Error;
use articulation::Articulation;
use copied::{At, Copied, Value, name};
use entry::{Command, Entry, over};
use perty_project::authoring::operations::NoteDraft;
use perty_project::{authoring::operations::EditorEdit, notes::Note};
use properties::NoteValue;
use select::{Hit, SEVERAL, targets};

const CELL: &str = "These clips share a pattern. A row of it cannot get different notes";
const NO_CLIP: &str = "Notes can only be pasted where a clip is heard";
const TIMES: &str =
    "This would give one note different times, since it is played several times. Select it once";
const VALUES: &str =
    "This would give one note different values, since it is played several times. Select it once";

/// What each note becomes. Refuses two different values for one note.
fn agree<V: PartialEq>(
    refusal: &'static str,
    values: impl Iterator<Item = Result<((PatternId, NoteId), V), Error>>,
) -> Result<BTreeMap<(PatternId, NoteId), V>, Error> {
    let mut agreed = BTreeMap::new();
    for value in values {
        let (key, value) = value?;
        if agreed.get(&key).is_some_and(|old| *old != value) {
            return Err(refusal.into());
        }
        agreed.insert(key, value);
    }
    Ok(agreed)
}

impl SongTracker {
    /// Makes one edit of the plan's document, and tells why it was refused.
    pub(super) fn edit(
        &self,
        ops: impl FnOnce(&Plan, &[Hit]) -> Result<Vec<Op>, Error>,
    ) -> Result<(), RuntimeError> {
        let Some(plan) = &self.plan else {
            return Ok(());
        };
        let result = (|| {
            if self.owner.borrow().core.snapshot().revision() != plan.snapshot.revision() {
                return Err("Project changed. Try again".into());
            }
            let hits = self.hits(plan)?;
            let ops = ops(plan, &hits)?;
            if ops.is_empty() {
                return Ok(());
            }
            self.owner.borrow_mut().apply_all(AtomicEdit::new(ops))
        })();
        let text = result
            .err()
            .map_or_else(String::new, |e: Error| e.to_string());
        self.message.set(text)
    }

    /// Writes one value for each note.
    fn values(
        &self,
        plan: &Plan,
        values: &BTreeMap<(PatternId, NoteId), NoteValue>,
    ) -> Result<Vec<Op>, Error> {
        let poly = self.inspector.poly.get()?;
        over(&targets(values.keys().copied()), |pattern, ids| {
            let value = |note: &Note| {
                let value = values.get(&(pattern, note.id)).copied();
                value.ok_or_else(|| "Note selection changed".into())
            };
            properties::changes_by(&plan.snapshot, pattern, ids, value, poly)
        })
    }

    pub(super) fn delete(&self) -> Result<(), RuntimeError> {
        self.edit(|plan, hits| {
            let notes: BTreeSet<_> = hits
                .iter()
                .map(|(_, hit)| (hit.pattern, hit.note))
                .collect();
            Ok(roll_selection::deletions(&plan.snapshot, notes))
        })
    }

    /// Moves the note at the cursor to another voice of its clip.
    pub(super) fn move_voice(&self, forward: bool) -> Result<(), RuntimeError> {
        if self.origin.is_some() {
            return self.say("Voices are changed for one note at a time");
        }
        self.edit(|plan, hits| {
            let [((_, slot), hit)] = hits else {
                return Err("Select a note to change its voice".into());
            };
            let Some(Slot::Voice(_, voice)) = plan.slots.get(*slot) else {
                return Ok(Vec::new());
            };
            let lane = voice.checked_add_signed(if forward { 1 } else { -1 });
            let lane = lane
                .and_then(|voice| u8::try_from(voice).ok())
                .ok_or("Outside the stored voice range")?;
            Ok(vec![Op::Editor(EditorEdit::SetNoteLane {
                note: hit.note,
                lane: Some(VoiceLaneIndex::new(lane)),
            })])
        })
    }

    fn corner(&self, plan: &Plan) -> At {
        let (rows, slots) = self.block(plan);
        (rows.start as u64, slots.start)
    }

    pub(super) fn copy_column(&self) -> Result<(), RuntimeError> {
        let Some(plan) = &self.plan else {
            return Ok(());
        };
        let copied = self.hits(plan).and_then(|hits| {
            let notes = hits.iter().filter_map(|(at, hit)| {
                let (note, _) = plan.note(hit)?;
                let offset = hit.start.as_u64() - plan.tick(at.0 as usize).as_u64();
                Some((*at, note, TickSpan::new(offset)))
            });
            // The corner of a single note is the note.
            Ok(Copied::of(self.field, self.corner(plan), notes)?)
        });
        let text = match copied {
            Ok(copied) => {
                let text = format!("Copied {}", copied.name());
                self.settings.copied.replace(Some(copied));
                text
            }
            Err(error) => error.to_string(),
        };
        self.message.set(text)
    }

    pub(super) fn paste_column(&self) -> Result<(), RuntimeError> {
        let Some(copied) = self.settings.copied.borrow().clone() else {
            return self.say("Copy a column of notes first");
        };
        if copied.field != self.field {
            return self.say(&format!("{} copied. Paste in that column", copied.name()));
        }
        let (count, made) = (Cell::new(0), Cell::new(false));
        self.edit(|plan, selected| {
            // Several values without a block go on from the cursor.
            let block = self.origin.is_some();
            let reached;
            let pool = if block || copied.single() {
                selected
            } else {
                let (rows, columns) = copied.size();
                let (row, slot) = (plan.row(self.cursor), self.slot(plan));
                let rows = row..row.saturating_add(rows).min(plan.count());
                let slots = slot..slot.saturating_add(columns).min(plan.slots.len());
                let (hits, several) = self.starts(plan, (rows, slots))?;
                if several {
                    return Err(SEVERAL.into());
                }
                reached = hits;
                &reached
            };
            let keys: Vec<_> = pool.iter().map(|hit| (hit.0, hit)).collect();
            let places: BTreeMap<At, &Hit> = keys.iter().copied().collect();
            let find = |at: At| places.get(&at).copied();
            let given = copied.give(&keys, self.corner(plan), block, find);
            let new = if copied.single() && !selected.is_empty() {
                BTreeMap::new()
            } else {
                self.new_notes(plan, &copied, &places)?
            };
            if given.is_empty() && new.is_empty() {
                return Err(copied::nowhere(copied.field).into());
            }
            let (mut ops, notes) = if given.is_empty() {
                (Vec::new(), 0)
            } else {
                self.pasted(plan, &given)?
            };
            let poly = self.inspector.poly.get()?;
            made.set(!new.is_empty());
            count.set(notes + new.values().map(Vec::len).sum::<usize>());
            for (pattern, notes) in &new {
                let mut bar = Bar::grid(&plan.snapshot, *pattern)?;
                bar.poly |= poly;
                ops.extend(roll_selection::copies(&bar, notes)?);
            }
            Ok(ops)
        })?;
        if self.message.get()?.is_empty() {
            let what = if made.get() {
                copied::notes(count.get())
            } else {
                name(copied.field, count.get())
            };
            return self.say(&format!("Pasted {what}"));
        }
        Ok(())
    }

    /// The copied notes that land in clips where there are none, by pattern and with voices.
    fn new_notes(
        &self,
        plan: &Plan,
        copied: &Copied,
        taken: &BTreeMap<At, &Hit>,
    ) -> Result<BTreeMap<PatternId, Vec<(NoteDraft, usize)>>, Error> {
        let (rows, slots) = self.block(plan);
        let block = self.origin.is_some();
        let mut new: BTreeMap<(PatternId, ClipTick, usize), NoteDraft> = BTreeMap::new();
        for (place, offset, note) in copied.notes(self.corner(plan)) {
            let row = usize::try_from(place.0)?;
            let inside = !block || rows.contains(&row) && slots.contains(&place.1);
            if !inside || taken.contains_key(&place) {
                continue;
            }
            let Some(Slot::Voice(group, voice)) = plan.slots.get(place.1).copied() else {
                return Err("The notes do not fit in these columns".into());
            };
            if offset >= plan.spacing {
                return Err("The offset does not fit within a row".into());
            }
            let at = SongTick::new(plan.tick(row).as_u64() + offset.as_u64());
            // The clip that is heard then, also where two meet inside the row.
            let mut clips = plan.clips(group, row);
            let (clip, start) = clips
                .find_map(|clip| Some((clip, clip.local(at)?)))
                .ok_or(NO_CLIP)?;
            if plan.problem(clip).is_some() {
                return Err("The pattern of this clip cannot be shown here".into());
            }
            let draft = NoteDraft {
                start,
                ..note.clone()
            };
            // Clips that share a pattern can get the same note twice, but a cell of the pattern
            // has room for one note.
            let cell = (clip.pattern, anchor(start, plan.spacing), voice);
            let cell = new.entry(cell).or_insert(draft.clone());
            if *cell != draft {
                return Err(CELL.into());
            }
        }
        let mut patterns: BTreeMap<PatternId, Vec<(NoteDraft, usize)>> = BTreeMap::new();
        for ((pattern, _, voice), draft) in new {
            patterns.entry(pattern).or_default().push((draft, voice));
        }
        Ok(patterns)
    }

    /// The edit, and how many notes it is for.
    fn pasted(&self, plan: &Plan, given: &[(&Hit, &Value)]) -> Result<(Vec<Op>, usize), Error> {
        if self.field == COMMAND {
            let commands = agree(
                VALUES,
                given.iter().filter_map(|((_, hit), value)| match value {
                    Value::Commands(commands) => Some(Ok(((hit.pattern, hit.note), commands))),
                    _ => None,
                }),
            )?;
            let ops = over(&targets(commands.keys().copied()), |pattern, ids| {
                articulation::edits(&plan.snapshot, pattern, ids, |note, draft| {
                    if let Some(commands) = commands.get(&(pattern, note.id)) {
                        Articulation::give(commands, draft);
                    }
                    Ok(())
                })
            })?;
            return Ok((ops, commands.len()));
        }
        let refusal = if self.field == 3 { TIMES } else { VALUES };
        let values = agree(
            refusal,
            given.iter().map(|(hit, value)| {
                let value = match value {
                    Value::Note(value) => *value,
                    Value::Offset(offset) => start(plan, hit, *offset)?,
                    Value::Commands(_) => return Err("Note selection changed".into()),
                };
                Ok(((hit.1.pattern, hit.1.note), value))
            }),
        )?;
        Ok((self.values(plan, &values)?, values.len()))
    }
}

/// Where a note starts in its pattern when it comes `offset` after the row that it is in.
fn start(plan: &Plan, (at, hit): &Hit, offset: TickSpan) -> Result<NoteValue, Error> {
    if offset >= plan.spacing {
        return Err("The offset does not fit within a row".into());
    }
    let (_, tone) = plan.note(hit).ok_or("Note selection changed")?;
    // Where this pass of the clip starts in the song.
    let origin =
        (hit.start.as_u64().checked_sub(tone.start.as_u64())).ok_or("Note selection changed")?;
    let song = plan.tick(usize::try_from(at.0)?).as_u64() + offset.as_u64();
    let local = song
        .checked_sub(origin)
        .ok_or("The note would start before its clip")?;
    Ok(NoteValue::Start(ClipTick::new(local)))
}

impl Entry for SongTracker {
    fn digits(&mut self) -> &mut String {
        &mut self.digits
    }
    fn chosen(&mut self) -> &mut Option<commands::Code> {
        &mut self.chosen
    }
    fn settings(&self) -> &Settings {
        &self.settings
    }
    fn field(&self) -> usize {
        self.field
    }
    fn hex(&self) -> bool {
        Self::hex(self)
    }
    fn spacing(&self) -> TickSpan {
        self.plan.as_ref().map_or(STEP, |plan| plan.spacing)
    }
    fn snap(&self) -> Result<TickSpan, RuntimeError> {
        self.inspector.snap.get()
    }
    fn codes(&self) -> Vec<commands::Code> {
        self.current()
            .map_or_else(Vec::new, |(note, _)| commands::Code::of(note))
    }
    fn any(&self) -> bool {
        !self.marked.is_empty()
    }
    fn all_have(&self, code: commands::Code) -> bool {
        self.plan.as_ref().is_some_and(|plan| {
            self.marked.iter().all(|(pattern, note)| {
                let source = plan.sources.get(pattern);
                let source = source.and_then(|source| source.as_ref().ok());
                source.is_some_and(|source| source.bar.note(*note).is_ok_and(|note| code.on(note)))
            })
        })
    }
    fn message(&self) -> &Signal<String> {
        &self.message
    }
    fn stop_following(&self) -> Result<(), RuntimeError> {
        self.follow.set(false)
    }
    fn write_values(
        &self,
        value: &dyn Fn(&Note) -> Result<NoteValue, Error>,
    ) -> Result<(), RuntimeError> {
        self.edit(|plan, hits| {
            let values = agree(
                VALUES,
                hits.iter().map(|(_, hit)| {
                    let (note, _) = plan.note(hit).ok_or("Note selection changed")?;
                    Ok(((hit.pattern, hit.note), value(note)?))
                }),
            )?;
            self.values(plan, &values)
        })
    }
    fn write_offset(&self, offset: TickSpan) -> Result<(), RuntimeError> {
        self.edit(|plan, hits| {
            let values = agree(
                TIMES,
                hits.iter()
                    .map(|hit| Ok(((hit.1.pattern, hit.1.note), start(plan, hit, offset)?))),
            )?;
            self.values(plan, &values)
        })
    }
    fn write_command(&self, command: Command) -> Result<(), RuntimeError> {
        self.edit(|plan, hits| {
            let targets = targets(hits.iter().map(|(_, hit)| (hit.pattern, hit.note)));
            command.ops(&plan.snapshot, &targets)
        })
    }
}

impl SongTracker {
    /// The note that starts at the cursor, if it is the only one.
    pub(super) fn current(&self) -> Option<(&Note, Occurrence)> {
        let plan = self.plan.as_ref()?;
        let row = plan.row(self.cursor);
        let slot = *plan.slots.get(self.slot(plan))?;
        if self
            .clip(plan)
            .is_some_and(|clip| plan.problem(clip).is_some())
        {
            return None;
        }
        let window = plan.window(row, 1, [slot]);
        let Some([hit]) = window.cells.values().next().map(Vec::as_slice) else {
            return None;
        };
        Some((plan.note(hit)?.0, hit.clone()))
    }
}
