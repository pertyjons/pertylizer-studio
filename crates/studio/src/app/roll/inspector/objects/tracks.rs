//! Properties of an instrument track.
use super::*;
use crate::components::toolbar;

impl Form {
    pub(in crate::app::roll::inspector) fn track(
        &self,
        ui: &impl StateOwner,
        s: &ProjectSnapshot,
        id: TrackId,
    ) -> Result<Element, Error> {
        let data = s.document().data();
        let t = track(data, id)?;
        let form = self.clone();
        let initial = t.instrument;
        let choice = ui.signal(initial);
        let selector = pert_ui::Select::new(
            ui,
            choice.clone(),
            data.instruments
                .iter()
                .map(|i| pert_ui::Choice::new(Some(i.id), i.name.clone())),
        )?
        .on_change(move |_, v| {
            if !form.save(|_| {
                Ok(vec![Op::Track(TrackEdit::BindInstrument {
                    track: id,
                    instrument: *v,
                })])
            })? {
                choice.set(initial)?;
            }
            Ok(())
        });
        let [r, g, b, a] = t.metadata.color.as_rgba();
        let initial = pert_ui::Color::from_srgb8(r, g, b, a);
        let color = ui.signal(initial);
        let form = self.clone();
        let picker = pert_ui::ColorPicker::new(color.clone())
            .name("Track color")
            .on_change(move |_, v| {
                if !form.save(|s| {
                    let mut metadata = track(s.document().data(), id)?.metadata.clone();
                    metadata.color = perty_project::values::ProjectColor::new(v.to_srgb8());
                    Ok(vec![Op::Track(TrackEdit::SetMetadata {
                        track: id,
                        metadata,
                    })])
                })? {
                    color.set(initial)?;
                }
                Ok(())
            });
        let general = grid([
            self.text(
                ui,
                "track-name",
                "Name",
                t.metadata.name.clone(),
                move |s, v| {
                    let mut metadata = track(s.document().data(), id)?.metadata.clone();
                    metadata.name = v.to_owned();
                    Ok(vec![Op::Track(TrackEdit::SetMetadata {
                        track: id,
                        metadata,
                    })])
                },
            ),
            self.text(
                ui,
                "description",
                "Description",
                t.metadata.description.clone(),
                move |s, v| {
                    let mut metadata = track(s.document().data(), id)?.metadata.clone();
                    metadata.description = v.to_owned();
                    Ok(vec![Op::Track(TrackEdit::SetMetadata {
                        track: id,
                        metadata,
                    })])
                },
            ),
            Property::new(
                "instrument",
                "Instrument",
                toolbar::explained(
                    "music-instrument",
                    selector,
                    "Instrument that plays the track",
                ),
            ),
            Property::new(
                "color",
                "Color",
                toolbar::explained(
                    "music-color",
                    picker.into_popover(),
                    "Choose the track's color",
                ),
            ),
        ]);
        let mix = grid([
            self.text(
                ui,
                "volume",
                "Volume (0–1)",
                t.mix.volume.as_normalized().as_f32().to_string(),
                move |s, v| {
                    let mut mix = track(s.document().data(), id)?.mix.clone();
                    mix.volume = UnitValue::try_from(v.trim().parse::<f32>()?)?;
                    Ok(vec![Op::Track(TrackEdit::SetMix { track: id, mix })])
                },
            ),
            self.text(
                ui,
                "pan",
                "Pan (−1 to 1)",
                t.mix.pan.as_f32().to_string(),
                move |s, v| {
                    let mut mix = track(s.document().data(), id)?.mix.clone();
                    mix.pan = Pan::try_from(v.trim().parse::<f32>()?)?;
                    Ok(vec![Op::Track(TrackEdit::SetMix { track: id, mix })])
                },
            ),
            self.toggle(
                ui,
                "mute",
                "Silence the track",
                "Mute",
                t.mix.mute,
                move |s, v| {
                    let mut mix = track(s.document().data(), id)?.mix.clone();
                    mix.mute = v;
                    Ok(vec![Op::Track(TrackEdit::SetMix { track: id, mix })])
                },
            ),
        ]);
        let mut routing = vec![
            Label::new(format!(
                "{} sends · {} automation lanes",
                t.sends.len(),
                t.automation.len()
            ))
            .key("routing-summary"),
        ];
        for send in &t.sends {
            let target = send.target;
            let mut rows = vec![info("bus", "Bus", target.as_u64())];
            rows.push(self.text(
                ui,
                "level",
                "Level (0–1)",
                send.level.as_normalized().as_f32().to_string(),
                move |s, v| {
                    let mut sends = track(s.document().data(), id)?.sends.clone();
                    let send = sends
                        .iter_mut()
                        .find(|send| send.target == target)
                        .ok_or("Send removed")?;
                    send.level = UnitValue::try_from(v.trim().parse::<f32>()?)?;
                    Ok(vec![Op::Track(TrackEdit::SetSends { track: id, sends })])
                },
            ));
            for (key, label, initial) in [
                ("enabled", "Enabled", send.enabled),
                ("pre", "Pre-fader", send.pre_fader),
            ] {
                let tip = if key == "enabled" {
                    "Send the track's audio to this return"
                } else {
                    "Take the send before the track's volume fader"
                };
                rows.push(self.toggle(ui, key, tip, label, initial, move |s, v| {
                    let mut sends = track(s.document().data(), id)?.sends.clone();
                    let send = sends
                        .iter_mut()
                        .find(|send| send.target == target)
                        .ok_or("Send removed")?;
                    if key == "enabled" {
                        send.enabled = v;
                    } else {
                        send.pre_fader = v;
                    }
                    Ok(vec![Op::Track(TrackEdit::SetSends { track: id, sends })])
                }));
            }
            routing.push(PropertyGrid::new(rows).key(format!("send-{}", target.as_u64())));
        }
        let tabs = Tabs::new([
            page("general", "General", vec![general]),
            page("mix", "Mix", vec![mix]),
            page("routing", "Routing", routing),
        ]);
        Ok(titled(
            format!("Track · {}", t.metadata.name),
            tabs.key("music-tabs"),
            format!("track-inspector-{}", id.as_u64()),
        ))
    }
}
