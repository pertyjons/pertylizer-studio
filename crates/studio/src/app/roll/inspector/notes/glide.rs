//! Glide rows and pitch checks.
use super::*;
use crate::components::toolbar;

#[derive(Clone, Copy, PartialEq, Eq)]
enum GlideMode {
    Semitones,
    Pitch,
}

fn default_glide() -> Result<NoteGlide, Error> {
    Ok(NoteGlide {
        from: GlideFrom::Semitones(PitchOffset::try_from(Semitones::new(-2.0)?)?),
        time: NoteTime::try_from(Milliseconds::new(50.0)?)?,
        interpolation: GlideInterpolation::Continuous,
    })
}

fn transpose_midi(note: MidiNote, semitones: Semitones) -> Option<MidiNote> {
    let offset = semitones.as_f32().round();
    if !(-127.0..=127.0).contains(&offset) {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    let shifted = i16::from(note.as_u8()) + offset as i16;
    u8::try_from(shifted)
        .ok()
        .and_then(|raw| MidiNote::new(raw).ok())
}

fn check_tuned_glide_interval(
    tuning: Option<&TuningDefinition>,
    src: MidiNote,
    dst: MidiNote,
) -> Result<(), Error> {
    let interval = if let Some(def) = tuning {
        let f_src = f64::from(def.frequency_at(src)?.as_f32());
        let f_dst = f64::from(def.frequency_at(dst)?.as_f32());
        if !(f_src.is_finite() && f_dst.is_finite() && f_src > 0.0 && f_dst > 0.0) {
            return Err("Tuned frequencies for per-note glide are invalid".into());
        }
        12.0 * (f_src / f_dst).log2()
    } else {
        f64::from(src.as_u8()) - f64::from(dst.as_u8())
    };
    if !interval.is_finite() || interval.abs() > f64::from(MAX_GLIDE_SEMITONES) {
        return Err(format!(
            "Glide interval must be within ±{MAX_GLIDE_SEMITONES} st of the note pitch"
        )
        .into());
    }
    Ok(())
}

fn validate_glide_pitch_source(
    snapshot: &ProjectSnapshot,
    pattern: PatternId,
    target_pitch: MidiNote,
    src: MidiNote,
) -> Result<(), Error> {
    let data = snapshot.document().data();
    let default_tuning = data.tunings.iter().find(|t| t.id() == data.default_tuning);
    let mut checked_any_placement = false;

    for placement in &data.placements {
        let Placement::Pattern(placed) = placement else {
            continue;
        };
        if placed.pattern != pattern {
            continue;
        }
        let placed_target =
            transpose_midi(target_pitch, placed.transpose.as_semitones()).unwrap_or(target_pitch);
        let placed_src = transpose_midi(src, placed.transpose.as_semitones())
            .ok_or("Glide source pitch is outside MIDI 0–127 after clip transpose")?;
        let Some(instrument_id) = data.tracks.iter().find_map(|track| match track {
            Track::Instrument(t) if t.id == placed.track => t.instrument,
            _ => None,
        }) else {
            check_tuned_glide_interval(default_tuning, placed_src, placed_target)?;
            checked_any_placement = true;
            continue;
        };
        let Some(instance) = data.instruments.iter().find(|i| i.id == instrument_id) else {
            check_tuned_glide_interval(default_tuning, placed_src, placed_target)?;
            checked_any_placement = true;
            continue;
        };
        if !instance.performance.key_range.holds(placed_target) {
            continue;
        }
        let Some(inst_target) =
            transpose_midi(placed_target, instance.performance.transpose.as_semitones())
        else {
            continue;
        };
        let inst_src = transpose_midi(placed_src, instance.performance.transpose.as_semitones())
            .ok_or("Glide source pitch is outside MIDI 0–127 after instrument transpose")?;
        let tuning = match instance.performance.tuning {
            TuningSelection::ProjectDefault {} => default_tuning,
            TuningSelection::Definition { tuning } => {
                data.tunings.iter().find(|t| t.id() == tuning)
            }
        };
        check_tuned_glide_interval(tuning, inst_src, inst_target)?;
        checked_any_placement = true;
    }

    if !checked_any_placement {
        check_tuned_glide_interval(default_tuning, src, target_pitch)?;
    }
    Ok(())
}

fn convert_glide_mode(
    snapshot: &ProjectSnapshot,
    pattern: PatternId,
    draft: &mut NoteDraft,
    mode: GlideMode,
) -> Result<(), Error> {
    let target_pitch = draft.pitch;
    let glide = match draft.glide.as_mut() {
        Some(existing) => existing,
        None => draft.glide.insert(default_glide()?),
    };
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
            let midi = transpose_midi(target_pitch, offset.as_semitones())
                .ok_or("Converted glide source pitch is outside MIDI 0–127")?;
            validate_glide_pitch_source(snapshot, pattern, target_pitch, midi)?;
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
                articulation_edits(s, pattern, &glide_ids, |draft| {
                    if enabled {
                        if draft.glide.is_none() {
                            draft.glide = Some(default_glide()?);
                        }
                    } else {
                        draft.glide = None;
                    }
                    Ok(())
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
                    articulation_edits(s, pattern, &mode_ids, |draft| {
                        convert_glide_mode(s, pattern, draft, mode)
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
                articulation_edits(s, pattern, &src_ids, |draft| {
                    if let GlideFrom::Pitch(src) = from {
                        validate_glide_pitch_source(s, pattern, draft.pitch, src)?;
                    }
                    let glide = match draft.glide.as_mut() {
                        Some(existing) => existing,
                        None => draft.glide.insert(default_glide()?),
                    };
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
                articulation_edits(s, pattern, &time_ids, |draft| {
                    let glide = match draft.glide.as_mut() {
                        Some(existing) => existing,
                        None => draft.glide.insert(default_glide()?),
                    };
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
                    articulation_edits(s, pattern, &curve_ids, |draft| {
                        let glide = match draft.glide.as_mut() {
                            Some(existing) => existing,
                            None => draft.glide.insert(default_glide()?),
                        };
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
