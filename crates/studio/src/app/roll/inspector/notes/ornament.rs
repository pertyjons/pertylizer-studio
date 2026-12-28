//! Ornament rows.
use super::*;
use perty_project::{
    note_sources::MAX_SOURCE_ORNAMENT_HITS,
    notes::{Ornament, OrnamentDynamics, OrnamentHitCount, OrnamentPlacement, OrnamentSpacing},
};

type Change = Box<dyn Fn(&mut Ornament) -> Result<(), Error>>;

impl Form {
    pub(super) fn ornament(
        &self,
        ui: &impl StateOwner,
        pattern: PatternId,
        ids: &BTreeSet<NoteId>,
        notes: &[&Note],
    ) -> Result<Vec<Element>, Error> {
        let has = |n: &Note| n.ornament.is_some();
        let (label, all) = switch_label(notes, "Ornament", "Ornament (mixed)", has);
        let selected = ids.clone();
        let mut rows = vec![self.toggle(
            ui,
            "ornament",
            "Repeat the note with quick grace notes",
            label,
            all,
            move |s, on| {
                articulation::edits(s, pattern, &selected, |_, draft| {
                    articulation::ornament::switch(draft, on)
                })
            },
        )];
        if !notes.iter().any(|n| has(n)) {
            return Ok(vec![grid(rows)]);
        }
        let text =
            |key, name, show: fn(&Ornament) -> String, parse: fn(&str) -> Result<Change, Error>| {
                let shown = common(notes, |n| {
                    n.ornament.as_ref().map_or_else(|| "—".into(), show)
                });
                let selected = ids.clone();
                self.text(ui, key, name, shown, move |s, value| {
                    let change = parse(value)?;
                    articulation::edits(s, pattern, &selected, |_, draft| {
                        change(articulation::ornament::of(draft)?)
                    })
                })
            };
        rows.push(text(
            "hits",
            "Hits",
            |o| o.count.as_u32().to_string(),
            |value| {
                let most = MAX_SOURCE_ORNAMENT_HITS.as_u32();
                let count = value.trim().parse().ok().filter(|count| *count <= most);
                let count = count.ok_or_else(|| format!("Enter 0 to {most} hits"))?;
                Ok(Box::new(move |o| {
                    o.count = OrnamentHitCount::new(count);
                    Ok(())
                }))
            },
        ));
        rows.push(text(
            "spacing",
            "Spacing (ticks)",
            |o| o.spacing.as_u64().to_string(),
            |value| {
                let ticks = value
                    .trim()
                    .parse()
                    .map_err(|_| "Enter a number of ticks")?;
                Ok(Box::new(move |o| {
                    o.spacing = TickSpan::new(ticks);
                    Ok(())
                }))
            },
        ));
        rows.push(text(
            "offset",
            "Pitch offset (st)",
            |o| o.pitch_offset.as_semitones().as_f32().to_string(),
            |value| {
                // Grace notes play whole semitones.
                let semitones: i8 = value
                    .trim()
                    .parse()
                    .map_err(|_| "Enter whole semitones (e.g. -2)")?;
                let offset = PitchOffset::try_from(Semitones::new(f32::from(semitones))?)?;
                Ok(Box::new(move |o| {
                    o.pitch_offset = offset;
                    Ok(())
                }))
            },
        ));
        rows.push(text(
            "grace-gate",
            "Grace length (%)",
            |o| Percent::of_unit(o.grace_gate).to_string(),
            |value| {
                let gate = Percent::parse(value)?.unit()?;
                Ok(Box::new(move |o| {
                    o.grace_gate = gate;
                    Ok(())
                }))
            },
        ));
        rows.push(self.choice(
            ui,
            (pattern, ids),
            (
                "spacing-curve",
                "Timing",
                "How the time between the hits changes",
            ),
            common_opt(notes, |n| n.ornament.as_ref().map(|o| o.spacing_curve)).filter(|_| all),
            [
                (OrnamentSpacing::Even, "Even"),
                (OrnamentSpacing::Accelerate, "Faster"),
                (OrnamentSpacing::Decelerate, "Slower"),
            ],
            |o, value| o.spacing_curve = value,
        )?);
        rows.push(self.choice(
            ui,
            (pattern, ids),
            (
                "dynamics",
                "Dynamics",
                "How the velocity of the hits changes",
            ),
            common_opt(notes, |n| n.ornament.as_ref().map(|o| o.dynamics)).filter(|_| all),
            [
                (OrnamentDynamics::Flat, "Even"),
                (OrnamentDynamics::Crescendo, "Louder"),
                (OrnamentDynamics::Decrescendo, "Softer"),
            ],
            |o, value| o.dynamics = value,
        )?);
        rows.push(self.choice(
            ui,
            (pattern, ids),
            (
                "placement",
                "Placement",
                "Whether the grace notes come before or after the note",
            ),
            common_opt(notes, |n| n.ornament.as_ref().map(|o| o.placement)).filter(|_| all),
            [
                (OrnamentPlacement::LeadIn, "Before the note"),
                (OrnamentPlacement::OnBeat, "After the note"),
            ],
            |o, value| o.placement = value,
        )?);
        let early = early(notes);
        if early > 0 {
            rows.push(info(
                "early",
                "Not heard",
                format!("{early} before the pattern starts"),
            ));
        }
        Ok(vec![grid(rows)])
    }

    fn choice<T: Copy + Eq + 'static, const N: usize>(
        &self,
        ui: &impl StateOwner,
        (pattern, ids): (PatternId, &BTreeSet<NoteId>),
        (key, name, help): (&'static str, &'static str, &'static str),
        initial: Option<T>,
        choices: [(T, &'static str); N],
        set: fn(&mut Ornament, T),
    ) -> Result<Property, Error> {
        let mixed = initial.is_none().then(|| pert_ui::Choice::new(None, "—"));
        let choices = choices.map(|(value, label)| pert_ui::Choice::new(Some(value), label));
        let signal = ui.signal(initial);
        let form = self.clone();
        let ids = ids.clone();
        let choices: Vec<_> = mixed.into_iter().chain(choices).collect();
        let select =
            pert_ui::Select::new(ui, signal.clone(), choices)?.on_change(move |_, selected| {
                let Some(value) = *selected else {
                    return Ok(());
                };
                let saved = form.save(|s| {
                    articulation::edits(s, pattern, &ids, |_, draft| {
                        set(articulation::ornament::of(draft)?, value);
                        Ok(())
                    })
                })?;
                if !saved {
                    signal.set(initial)?;
                }
                Ok(())
            });
        let control = toolbar::explained(&format!("music-{key}"), select, help);
        Ok(Property::new(key, name, control))
    }
}

/// How many hits would start before the pattern.
fn early(notes: &[&Note]) -> usize {
    let hits = notes.iter().filter_map(|n| {
        let ornament = n.ornament.as_ref()?;
        ornament.hits(n.start, n.duration, n.pitch, n.velocity).ok()
    });
    hits.flatten().filter(|hit| hit.onset().get() < 0).count()
}
