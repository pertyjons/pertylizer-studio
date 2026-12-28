//! Glide rows and pitch checks.
use super::*;
use crate::components::toolbar;

#[derive(Clone, Copy, PartialEq, Eq)]
enum GlideMode {
    Semitones,
    Pitch,
}

fn convert_glide_mode(draft: &mut NoteDraft, mode: GlideMode) -> Result<(), Error> {
    let target_pitch = draft.pitch;
    let glide = articulation::glide_of(draft)?;
    match (mode, &glide.from) {
        (GlideMode::Semitones, GlideFrom::Semitones(_))
        | (GlideMode::Pitch, GlideFrom::Pitch(_)) => {}
        (GlideMode::Semitones, GlideFrom::Pitch(src)) => {
            let diff = f32::from(src.as_u8()) - f32::from(target_pitch.as_u8());
            if diff.abs() > MAX_GLIDE_SEMITONES {
                return Err(format!(
                    "Glide offset must be between -{MAX_GLIDE_SEMITONES} and {MAX_GLIDE_SEMITONES} st"
                )
                .into());
            }
            glide.from = GlideFrom::Semitones(PitchOffset::try_from(Semitones::new(diff)?)?);
        }
        (GlideMode::Pitch, GlideFrom::Semitones(offset)) => {
            let midi = articulation::glide::transpose(target_pitch, offset.as_semitones())
                .ok_or("Converted glide source pitch is outside MIDI 0–127")?;
            glide.from = GlideFrom::Pitch(midi);
        }
    }
    Ok(())
}

impl Form {
    pub(super) fn push_glide_rows(
        &self,
        ui: &impl StateOwner,
        pattern: PatternId,
        ids: &BTreeSet<NoteId>,
        notes: &[&Note],
        rows: &mut Vec<Property>,
    ) -> Result<(), Error> {
        let all_glide = notes.iter().all(|n| n.glide.is_some());
        let any_glide = notes.iter().any(|n| n.glide.is_some());
        let glide_label = if any_glide && !all_glide {
            "Glide (mixed)"
        } else {
            "Glide"
        };
        let glide_ids = ids.clone();
        rows.push(self.toggle(
            ui,
            "glide",
            "Slide into the note from another pitch",
            glide_label,
            all_glide,
            move |s, enabled| {
                articulation::edits(s, pattern, &glide_ids, |_, draft| {
                    articulation::switch_glide(draft, enabled)
                })
            },
        ));

        if !any_glide {
            return Ok(());
        }

        let mode_initial = if all_glide {
            common_opt(notes, |n| {
                n.glide.as_ref().map(|g| match g.from {
                    GlideFrom::Semitones(_) => GlideMode::Semitones,
                    GlideFrom::Pitch(_) => GlideMode::Pitch,
                })
            })
        } else {
            None
        };
        let mut mode_choices = Vec::new();
        if mode_initial.is_none() {
            mode_choices.push(pert_ui::Choice::new(None, "—"));
        }
        mode_choices.push(pert_ui::Choice::new(
            Some(GlideMode::Semitones),
            "Semitones",
        ));
        mode_choices.push(pert_ui::Choice::new(Some(GlideMode::Pitch), "Pitch"));
        let mode_signal = ui.signal(mode_initial);
        let mode_form = self.clone();
        let mode_ids = ids.clone();
        let mode_select = pert_ui::Select::new(ui, mode_signal.clone(), mode_choices)?.on_change(
            move |_, selected| {
                let Some(mode) = *selected else {
                    return Ok(());
                };
                if !mode_form.save(|s| {
                    articulation::edits(s, pattern, &mode_ids, |_, draft| {
                        convert_glide_mode(draft, mode)
                    })
                })? {
                    mode_signal.set(mode_initial)?;
                }
                Ok(())
            },
        );
        rows.push(Property::new(
            "glide-mode",
            "Glide mode",
            toolbar::explained(
                "music-glide-mode",
                mode_select,
                "Give the start as an interval or as a fixed pitch",
            ),
        ));

        let source_initial = common(notes, |n| {
            n.glide.as_ref().map_or_else(
                || "—".into(),
                |g| match g.from {
                    GlideFrom::Pitch(p) => note_name(p),
                    GlideFrom::Semitones(st) => format!("{} st", st.as_semitones().as_f32()),
                },
            )
        });
        let src_ids = ids.clone();
        rows.push(self.text(
            ui,
            "glide-from",
            "Glide from",
            source_initial,
            move |s, value| {
                let from = parse_glide_source(value)?;
                articulation::edits(s, pattern, &src_ids, |_, draft| {
                    let glide = articulation::glide_of(draft)?;
                    glide.from = from.clone();
                    Ok(())
                })
            },
        ));

        let time_initial = common(notes, |n| {
            n.glide.as_ref().map_or_else(
                || "—".into(),
                |g| g.time.as_milliseconds().as_f32().to_string(),
            )
        });
        let time_ids = ids.clone();
        rows.push(self.text(
            ui,
            "time",
            "Glide time (ms)",
            time_initial,
            move |s, value| {
                let time = parse_note_time_ms(value, MAX_GLIDE_SECONDS)?;
                articulation::edits(s, pattern, &time_ids, |_, draft| {
                    let glide = articulation::glide_of(draft)?;
                    glide.time = time;
                    Ok(())
                })
            },
        ));

        let curve_initial = if all_glide {
            common_opt(notes, |n| n.glide.as_ref().map(|g| g.interpolation))
        } else {
            None
        };
        let mut curve_choices = Vec::new();
        if curve_initial.is_none() {
            curve_choices.push(pert_ui::Choice::new(None, "—"));
        }
        curve_choices.push(pert_ui::Choice::new(
            Some(GlideInterpolation::Continuous),
            "Continuous",
        ));
        curve_choices.push(pert_ui::Choice::new(
            Some(GlideInterpolation::Stepped),
            "Stepped",
        ));
        let curve_signal = ui.signal(curve_initial);
        let curve_form = self.clone();
        let curve_ids = ids.clone();
        let curve_select = pert_ui::Select::new(ui, curve_signal.clone(), curve_choices)?
            .on_change(move |_, selected| {
                let Some(interpolation) = *selected else {
                    return Ok(());
                };
                if !curve_form.save(|s| {
                    articulation::edits(s, pattern, &curve_ids, |_, draft| {
                        let glide = articulation::glide_of(draft)?;
                        glide.interpolation = interpolation;
                        Ok(())
                    })
                })? {
                    curve_signal.set(curve_initial)?;
                }
                Ok(())
            });
        rows.push(Property::new(
            "curve",
            "Interpolation",
            toolbar::explained("music-curve", curve_select, "Shape of the glide"),
        ));
        Ok(())
    }
}
