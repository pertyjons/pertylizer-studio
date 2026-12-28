//! Properties of an arrangement clip.
use super::*;
use crate::components::toolbar;

pub(super) fn clip(data: &ProjectCandidate, id: PlacementId) -> Result<&PatternPlacement, Error> {
    clips(data)
        .find(|c| c.id == id)
        .ok_or_else(|| "Clip removed".into())
}

fn span(data: &ProjectCandidate, p: &PatternPlacement) -> Result<TickSpan, Error> {
    Ok(p.length_override
        .unwrap_or(TickSpan::new(pattern(data, p.pattern)?.length.as_u64())))
}

pub(super) fn check_space(
    data: &ProjectCandidate,
    p: &PatternPlacement,
    length: TickSpan,
) -> Result<(), Error> {
    if length.as_u64() == 0 {
        return Err("Clip length must be positive. Enter Auto to use the pattern length".into());
    }
    let end = p
        .start
        .as_u64()
        .checked_add(length.as_u64())
        .ok_or("Clip extends past song range")?;
    for other in
        clips(data).filter(|c| c.track == p.track && c.id != p.id && c.start.as_u64() < end)
    {
        if p.start == other.start
            || p.start.as_u64()
                < other
                    .start
                    .as_u64()
                    .saturating_add(span(data, other)?.as_u64())
        {
            return Err("Destination occupied".into());
        }
    }
    Ok(())
}

fn clip_edit(
    s: &ProjectSnapshot,
    id: PlacementId,
    change: impl FnOnce(&mut PatternPlacement) -> Result<(), Error>,
) -> Edits {
    let data = s.document().data();
    let old = clip(data, id)?;
    let mut p = old.clone();
    change(&mut p)?;
    if p.start != old.start || p.length_override != old.length_override || p.track != old.track {
        if !crate::app::arrangement::regular_meter(s) || track(data, p.track)?.instrument.is_none()
        {
            return Err("Choose a bound track in a 4/4 project".into());
        }
        check_space(data, &p, span(data, &p)?)?;
    }
    Ok(crate::app::arrangement::relocated(data, &p))
}

impl Form {
    pub(in crate::app::roll::inspector) fn clip(
        &self,
        ui: &impl StateOwner,
        s: &ProjectSnapshot,
        id: PlacementId,
    ) -> Result<Element, Error> {
        let data = s.document().data();
        let p = clip(data, id)?;
        let source = p.pattern;
        let name = pattern(data, source)?.name.clone();
        let form = self.clone();
        let initial = p.track;
        let choice = ui.signal(initial);
        let selector = pert_ui::Select::new(
            ui,
            choice.clone(),
            data.tracks.iter().filter_map(|t| match t {
                Track::Instrument(t) if t.instrument.is_some() => {
                    Some(pert_ui::Choice::new(t.id, t.metadata.name.clone()))
                }
                _ => None,
            }),
        )?
        .on_change(move |_, v| {
            if form.save(|s| {
                clip_edit(s, id, |p| {
                    p.track = *v;
                    Ok(())
                })
            })? {
                form.missing(|clip| clip.id == id)
            } else {
                choice.set(initial)
            }
        });
        let form = self.clone();
        let general = grid([
            Property::new(
                "source",
                "Pattern",
                toolbar::explained(
                    "music-source",
                    Button::new(name.clone(), move |_| {
                        if form.objects.select(Object::Pattern(source))?.is_none() {
                            return form.message.set("Pattern removed".into());
                        }
                        form.inspector.pattern(source)
                    }),
                    "Show the properties of the clip's pattern",
                ),
            ),
            Property::new(
                "track",
                "Track",
                toolbar::explained("music-track", selector, "Track that plays the clip"),
            ),
            self.text(
                ui,
                "clip-start",
                "Start (ticks)",
                p.start.as_u64().to_string(),
                move |s, v| {
                    clip_edit(s, id, |p| {
                        p.start = SongTick::new(v.trim().parse()?);
                        Ok(())
                    })
                },
            ),
            self.text_then(
                ui,
                "clip-length",
                "Length (ticks)",
                p.length_override
                    .map_or_else(|| "Auto".into(), |t| t.as_u64().to_string()),
                move |s, v| {
                    clip_edit(s, id, |p| {
                        p.length_override = if v.trim().eq_ignore_ascii_case("auto") {
                            None
                        } else {
                            Some(TickSpan::new(v.trim().parse()?))
                        };
                        Ok(())
                    })
                },
                // A longer clip can reach automation that it did not play.
                move |form| form.missing(|clip| clip.id == id),
            ),
            info("effective", "Effective ticks", span(data, p)?.as_u64()),
        ]);
        let playback = grid([
            self.toggle(
                ui,
                "repeat",
                "Start the pattern again when the clip is longer than it",
                "Repeat",
                p.loop_mode == LoopMode::Repeat,
                move |s, v| {
                    clip_edit(s, id, |p| {
                        p.loop_mode = if v { LoopMode::Repeat } else { LoopMode::Clip };
                        Ok(())
                    })
                },
            ),
            self.text(
                ui,
                "transpose",
                "Transpose (st)",
                p.transpose.as_semitones().as_f32().to_string(),
                move |s, v| {
                    clip_edit(s, id, |p| {
                        p.transpose = Semitones::new(v.trim().parse()?)?.try_into()?;
                        Ok(())
                    })
                },
            ),
            self.text(
                ui,
                "gain",
                "Linear gain",
                p.gain.as_gain().as_f32().to_string(),
                move |s, v| {
                    clip_edit(s, id, |p| {
                        p.gain = LinearGain::try_from(Gain::new(v.trim().parse()?)?)?;
                        Ok(())
                    })
                },
            ),
        ]);
        let shared = pattern(data, source)?;
        let carries = !shared.automation.is_empty() || !shared.node_slots.is_empty();
        let mut links = vec![
            Label::new(if carries {
                "Make unique unavailable · a pattern with automation can only be linked."
            } else {
                "Make unique unavailable · use Independent copy when placing a new clip."
            })
            .key("unique"),
        ];
        links.extend(self.usage(data, source));
        let slots = self.slots(ui, data, p)?;
        let tabs = Tabs::new(
            [
                page("general", "General", vec![general]),
                page("playback", "Playback", vec![playback]),
            ]
            .into_iter()
            .chain(slots.map(|slots| page("automation", "Automation", vec![slots])))
            .chain([page("links", "References", links)]),
        );
        Ok(titled(
            format!("Clip · {name}"),
            tabs.key("music-tabs"),
            format!("clip-inspector-{}", id.as_u64()),
        ))
    }
}
