//! Vibrato rows.
use super::*;
use crate::components::toolbar;

fn default_vibrato() -> Result<Vibrato, Error> {
    Ok(Vibrato {
        depth: PitchOffset::try_from(Semitones::new(0.5)?)?,
        rate: ModulationRate::try_from(Hertz::new(5.5)?)?,
        delay: NoteTime::try_from(Milliseconds::new(100.0)?)?,
        shape: VibratoShape::Sine,
    })
}

impl Form {
    pub(super) fn push_vibrato_rows(
        &self,
        ui: &impl StateOwner,
        pattern: PatternId,
        ids: &BTreeSet<NoteId>,
        notes: &[&Note],
        rows: &mut Vec<Property>,
    ) -> Result<(), Error> {
        let all_vibrato = notes
            .iter()
            .all(|n| n.expression.as_ref().is_some_and(|e| e.vibrato.is_some()));
        let any_vibrato = notes
            .iter()
            .any(|n| n.expression.as_ref().is_some_and(|e| e.vibrato.is_some()));
        let vibrato_label = if any_vibrato && !all_vibrato {
            "Vibrato (mixed)"
        } else {
            "Vibrato"
        };
        let vib_ids = ids.clone();
        rows.push(self.toggle(
            ui,
            "vibrato",
            "Vary the pitch while the note sounds",
            vibrato_label,
            all_vibrato,
            move |s, enabled| {
                articulation_edits(s, pattern, &vib_ids, |draft| {
                    if enabled {
                        let expr = ensure_expression(draft);
                        if expr.vibrato.is_none() {
                            expr.vibrato = Some(default_vibrato()?);
                        }
                    } else if let Some(expr) = draft.expression.as_mut() {
                        expr.vibrato = None;
                    }
                    Ok(())
                })
            },
        ));

        if !any_vibrato {
            return Ok(());
        }

        let shape_initial = if all_vibrato {
            common_opt(notes, |n| {
                n.expression
                    .as_ref()
                    .and_then(|e| e.vibrato.as_ref())
                    .map(|v| v.shape)
            })
        } else {
            None
        };
        let mut shape_choices = Vec::new();
        if shape_initial.is_none() {
            shape_choices.push(pert_ui::Choice::new(None, "—"));
        }
        for (variant, label) in [
            (VibratoShape::Sine, "Sine"),
            (VibratoShape::Triangle, "Triangle"),
            (VibratoShape::Square, "Square"),
            (VibratoShape::Saw, "Saw"),
        ] {
            shape_choices.push(pert_ui::Choice::new(Some(variant), label));
        }
        let shape_signal = ui.signal(shape_initial);
        let shape_form = self.clone();
        let shape_ids = ids.clone();
        let shape_select = pert_ui::Select::new(ui, shape_signal.clone(), shape_choices)?
            .on_change(move |_, selected| {
                let Some(shape) = *selected else {
                    return Ok(());
                };
                if !shape_form.save(|s| {
                    articulation_edits(s, pattern, &shape_ids, |draft| {
                        let expr = ensure_expression(draft);
                        let vib = match expr.vibrato.as_mut() {
                            Some(existing) => existing,
                            None => expr.vibrato.insert(default_vibrato()?),
                        };
                        vib.shape = shape;
                        Ok(())
                    })
                })? {
                    shape_signal.set(shape_initial)?;
                }
                Ok(())
            });
        rows.push(Property::new(
            "shape",
            "Waveform",
            toolbar::explained("music-shape", shape_select, "Waveform of the vibrato"),
        ));

        let rate_initial = common(notes, |n| {
            n.expression
                .as_ref()
                .and_then(|e| e.vibrato.as_ref())
                .map_or_else(|| "—".into(), |v| v.rate.as_hertz().as_f32().to_string())
        });
        let rate_ids = ids.clone();
        rows.push(
            self.text(ui, "rate", "Rate (Hz)", rate_initial, move |s, value| {
                let rate = parse_vibrato_rate(value)?;
                articulation_edits(s, pattern, &rate_ids, |draft| {
                    let expr = ensure_expression(draft);
                    let vib = match expr.vibrato.as_mut() {
                        Some(existing) => existing,
                        None => expr.vibrato.insert(default_vibrato()?),
                    };
                    vib.rate = rate;
                    Ok(())
                })
            }),
        );

        let depth_initial = common(notes, |n| {
            n.expression
                .as_ref()
                .and_then(|e| e.vibrato.as_ref())
                .map_or_else(
                    || "—".into(),
                    |v| v.depth.as_semitones().as_f32().to_string(),
                )
        });
        let depth_ids = ids.clone();
        rows.push(
            self.text(ui, "depth", "Depth (st)", depth_initial, move |s, value| {
                let depth = parse_vibrato_depth(value)?;
                articulation_edits(s, pattern, &depth_ids, |draft| {
                    let expr = ensure_expression(draft);
                    let vib = match expr.vibrato.as_mut() {
                        Some(existing) => existing,
                        None => expr.vibrato.insert(default_vibrato()?),
                    };
                    vib.depth = depth;
                    Ok(())
                })
            }),
        );

        let delay_initial = common(notes, |n| {
            n.expression
                .as_ref()
                .and_then(|e| e.vibrato.as_ref())
                .map_or_else(
                    || "—".into(),
                    |v| v.delay.as_milliseconds().as_f32().to_string(),
                )
        });
        let delay_ids = ids.clone();
        rows.push(self.text(
            ui,
            "delay",
            "Fade-in (ms)",
            delay_initial,
            move |s, value| {
                let delay = parse_note_time_ms(value, MAX_VIBRATO_FADE_SECONDS)?;
                articulation_edits(s, pattern, &delay_ids, |draft| {
                    let expr = ensure_expression(draft);
                    let vib = match expr.vibrato.as_mut() {
                        Some(existing) => existing,
                        None => expr.vibrato.insert(default_vibrato()?),
                    };
                    vib.delay = delay;
                    Ok(())
                })
            },
        ));
        Ok(())
    }
}
