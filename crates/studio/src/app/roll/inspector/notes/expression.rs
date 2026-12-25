//! Articulation, expression and ornament rows.
use super::*;

fn normalize_expression(expression: &mut Option<NoteExpression>) {
    if let Some(expr) = expression.as_ref()
        && expr.vibrato.is_none()
        && expr.accent.is_none()
        && expr.gate.is_none()
        && !expr.ghost
        && expr.probability.is_none()
    {
        *expression = None;
    }
}

pub(super) fn ensure_expression(draft: &mut NoteDraft) -> &mut NoteExpression {
    draft.expression.get_or_insert(NoteExpression {
        vibrato: None,
        accent: None,
        gate: None,
        ghost: false,
        probability: None,
    })
}

pub(super) fn articulation_edits(
    snapshot: &ProjectSnapshot,
    pattern: PatternId,
    ids: &BTreeSet<NoteId>,
    change: impl Fn(&mut NoteDraft) -> Result<(), Error>,
) -> Edits {
    let p = snapshot
        .document()
        .data()
        .patterns
        .iter()
        .find(|p| p.id == pattern)
        .ok_or("Pattern removed")?;
    let selected: Vec<_> = p.notes.iter().filter(|n| ids.contains(&n.id)).collect();
    if selected.len() != ids.len() {
        return Err("Note selection changed".into());
    }
    let mut ops = Vec::new();
    for old in selected {
        let original = phrase::note_draft(old);
        let mut next = original.clone();
        change(&mut next)?;
        normalize_expression(&mut next.expression);
        if next != original {
            ops.push(Op::Musical(MusicalEdit::ReplaceNote {
                pattern: PatternTarget::Existing(pattern),
                note: old.id,
                draft: next,
            }));
        }
    }
    Ok(ops)
}

impl Form {
    pub(super) fn expression(
        &self,
        ui: &impl StateOwner,
        pattern: PatternId,
        ids: &BTreeSet<NoteId>,
        notes: &[&Note],
    ) -> Result<Vec<Element>, Error> {
        let mut rows = Vec::new();

        let all_legato = notes.iter().all(|n| n.legato);
        let any_legato = notes.iter().any(|n| n.legato);
        let legato_label = if any_legato && !all_legato {
            "Legato (mixed)"
        } else {
            "Legato"
        };
        let legato_ids = ids.clone();
        rows.push(self.toggle(
            ui,
            "legato",
            "Join the note to the one before without a new attack",
            legato_label,
            all_legato,
            move |s, enabled| {
                articulation_edits(s, pattern, &legato_ids, |draft| {
                    draft.legato = enabled;
                    Ok(())
                })
            },
        ));

        self.push_glide_rows(ui, pattern, ids, notes, &mut rows)?;
        self.push_vibrato_rows(ui, pattern, ids, notes, &mut rows)?;
        rows.extend(readonly_expression_rows(notes));

        Ok(vec![
            Label::new(
                "Arrangement playback supports per-note legato, glide and vibrato. Legato ignores gate shaping; pattern preview requires plain notes.",
            )
            .key("support"),
            grid(rows),
        ])
    }
}

fn readonly_expression_rows(notes: &[&Note]) -> [Property; 5] {
    [
        info(
            "accent",
            "Accent",
            common(notes, |n| {
                n.expression
                    .as_ref()
                    .and_then(|e| e.accent)
                    .map_or_else(|| "None".into(), |g| g.as_gain().as_f32().to_string())
            }),
        ),
        info(
            "gate",
            "Gate",
            common(notes, |n| {
                n.expression
                    .as_ref()
                    .and_then(|e| e.gate)
                    .map_or_else(|| "None".into(), |g| g.as_normalized().as_f32().to_string())
            }),
        ),
        info(
            "ghost",
            "Ghost",
            common(notes, |n| {
                let ghost = n.expression.as_ref().is_some_and(|e| e.ghost);
                if ghost { "Yes" } else { "No" }.into()
            }),
        ),
        info(
            "chance",
            "Probability",
            common(notes, |n| {
                n.expression
                    .as_ref()
                    .and_then(|e| e.probability)
                    .map_or_else(|| "None".into(), |g| g.as_normalized().as_f32().to_string())
            }),
        ),
        info(
            "graph",
            "Note graph",
            common(notes, |n| {
                n.note_graph
                    .map_or_else(|| "None".into(), |g| g.as_u64().to_string())
            }),
        ),
    ]
}

pub(super) fn ornament(notes: &[&Note]) -> Vec<Element> {
    let rows = [
        ("count", "Hits"),
        ("spacing", "Spacing (ticks)"),
        ("curve", "Spacing curve"),
        ("dynamics", "Dynamics"),
        ("placement", "Placement"),
        ("offset", "Pitch offset"),
        ("gate", "Grace gate"),
    ]
    .map(|(key, label)| {
        info(
            key,
            label,
            common(notes, |n| {
                n.ornament.as_ref().map_or_else(
                    || "None".into(),
                    |o| match key {
                        "count" => o.count.as_u32().to_string(),
                        "spacing" => o.spacing.as_u64().to_string(),
                        "curve" => format!("{:?}", o.spacing_curve),
                        "dynamics" => format!("{:?}", o.dynamics),
                        "placement" => format!("{:?}", o.placement),
                        "offset" => format!("{} st", o.pitch_offset.as_semitones().as_f32()),
                        _ => o.grace_gate.as_normalized().as_f32().to_string(),
                    },
                )
            }),
        )
    });
    vec![
        Label::new("Read only · Pattern preview requires plain notes.").key("support"),
        grid(rows),
    ]
}
