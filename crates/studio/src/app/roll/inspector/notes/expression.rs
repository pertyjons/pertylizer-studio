//! Articulation and expression rows.
use super::*;

/// "Accent", or "Accent (mixed)" when only some of the notes have one.
pub(super) fn switch_label(
    notes: &[&Note],
    name: &'static str,
    mixed: &'static str,
    has: impl Fn(&Note) -> bool,
) -> (&'static str, bool) {
    let count = notes.iter().filter(|n| has(n)).count();
    let all = count == notes.len();
    (if count == 0 || all { name } else { mixed }, all)
}

struct Level {
    shade: Shade,
    key: &'static str,
    name: &'static str,
    mixed: &'static str,
    tip: &'static str,
    value_key: &'static str,
    value: &'static str,
}

const LEVELS: [Level; 3] = [
    Level {
        shade: Shade::Accent,
        key: "accent",
        name: "Accent",
        mixed: "Accent (mixed)",
        tip: "Multiply the velocity of the note. The result stops at the highest velocity",
        value_key: "accent-level",
        value: "Accent level (%)",
    },
    Level {
        shade: Shade::Gate,
        key: "gate",
        name: "Gate",
        mixed: "Gate (mixed)",
        tip: "Sound for a part of the note's length. Legato notes and automatic lengths are not changed",
        value_key: "gate-level",
        value: "Gate length (%)",
    },
    Level {
        shade: Shade::Probability,
        key: "chance",
        name: "Probability",
        mixed: "Probability (mixed)",
        tip: "Play the note in some passes only. The choice is the same each time you play",
        value_key: "chance-level",
        value: "Probability (%)",
    },
];

impl Form {
    pub(super) fn expression(
        &self,
        ui: &impl StateOwner,
        (s, desk): (&ProjectSnapshot, &Desk),
        pattern: PatternId,
        ids: &BTreeSet<NoteId>,
        notes: &[&Note],
    ) -> Result<Vec<Element>, Error> {
        let mut rows = Vec::new();
        let (label, all) = switch_label(notes, "Legato", "Legato (mixed)", |n| n.legato);
        let selected = ids.clone();
        rows.push(self.toggle(
            ui,
            "legato",
            "Join the note to the one before without a new attack",
            label,
            all,
            move |s, on| {
                articulation::edits(s, pattern, &selected, |_, draft| {
                    draft.legato = on;
                    Ok(())
                })
            },
        ));
        for level in &LEVELS {
            self.push_level(ui, pattern, ids, notes, level, &mut rows);
        }
        let (label, all) = switch_label(notes, "Ghost", "Ghost (mixed)", articulation::is_ghost);
        let selected = ids.clone();
        rows.push(self.toggle(
            ui,
            "ghost",
            "Play the note softly. Multiplies the velocity by 40 %, together with the accent",
            label,
            all,
            move |s, on| {
                articulation::edits(s, pattern, &selected, |_, draft| {
                    articulation::set_ghost(draft, on);
                    Ok(())
                })
            },
        ));
        self.push_glide_rows(ui, pattern, ids, notes, &mut rows)?;
        self.push_vibrato_rows(ui, pattern, ids, notes, &mut rows)?;
        let first = notes.first().ok_or("Note removed")?;
        let same = notes.iter().all(|n| n.note_graph == first.note_graph);
        let bound = note_fx::Bound {
            graph: same.then_some(first.note_graph),
            pattern,
            note: Some(first.id),
        };
        let selected = ids.clone();
        let help = "Process these notes before the Note Grid of the pattern";
        rows.extend(self.note_fx(ui, s, desk, &bound, help, move |s, graph| {
            articulation::edits(s, pattern, &selected, |_, draft| {
                draft.note_graph = graph;
                Ok(())
            })
        })?);
        Ok(vec![grid(rows)])
    }

    /// A switch and, when some of the notes have the value, a field for it.
    fn push_level(
        &self,
        ui: &impl StateOwner,
        pattern: PatternId,
        ids: &BTreeSet<NoteId>,
        notes: &[&Note],
        level: &Level,
        rows: &mut Vec<Property>,
    ) {
        let shade = level.shade;
        let has = |n: &Note| shade.read(n).is_some();
        let (label, all) = switch_label(notes, level.name, level.mixed, has);
        let selected = ids.clone();
        rows.push(
            self.toggle(ui, level.key, level.tip, label, all, move |s, on| {
                shade.switch(s, pattern, &selected, on)
            }),
        );
        if notes.iter().any(|n| has(n)) {
            let shown = common(notes, |n| {
                shade.read(n).map_or_else(|| "—".into(), |v| v.to_string())
            });
            let selected = ids.clone();
            rows.push(
                self.text(ui, level.value_key, level.value, shown, move |s, text| {
                    shade.set(s, pattern, &selected, Some(Percent::parse(text)?))
                }),
            );
        }
    }
}
