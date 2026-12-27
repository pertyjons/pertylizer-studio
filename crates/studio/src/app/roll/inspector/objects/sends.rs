//! The sends of a track or a return.
use super::*;
use crate::{
    app::mixer::strips::{StripId, bus, conflicts},
    components::toolbar,
};
use pert_ui::{ColorRole, Icon, Menu, MenuItem};
use perty_project::{document::TrackSendBinding, identity::BusId};

impl Form {
    pub(super) fn sends(
        &self,
        ui: &impl StateOwner,
        s: &ProjectSnapshot,
        id: StripId,
        mixer: &std::rc::Rc<crate::app::mixer::Mixer>,
    ) -> Result<Vec<Element>, Error> {
        let data = s.document().data();
        let sends = id.sends(s)?;
        let mut routing = Vec::new();
        if let StripId::Track(track) = id {
            let lanes = self::track(data, track)?.automation.len();
            let count = |number: usize, noun: &str| {
                format!("{number} {noun}{}", if number == 1 { "" } else { "s" })
            };
            let summary = format!(
                "{} · {}",
                count(sends.len(), "send"),
                count(lanes, "automation lane")
            );
            routing.push(Label::new(summary).key("routing-summary"));
            let others: Vec<_> = (conflicts(s, track)?.iter())
                .map(|track| track.metadata.name.clone())
                .collect();
            if !others.is_empty() {
                let text = format!(
                    "Plays the same instrument as {}. The song cannot play until they have the \
                     same volume, pan, mute and sends.",
                    others.join(", ")
                );
                let text = Label::new(text)
                    .color_role(ColorRole::Warning)
                    .overflow(pert_ui::TextOverflow::Wrap);
                routing.push(text.key("shared-instrument"));
            }
        }
        routing.push(self.add_send(ui, s, id)?);
        let warning = id.shared_warning(s)?;
        if let Some(reason) = &warning
            && !sends.is_empty()
        {
            routing.push(
                Label::new(reason.clone())
                    .overflow(pert_ui::TextOverflow::Wrap)
                    .key("shared-send"),
            );
        }
        for send in &sends {
            let level = if warning.is_some() {
                Label::new(send.level.as_normalized().as_f32().to_string()).key("shared-level")
            } else {
                mixer.send_knob(id, send.target)
            };
            routing.push(self.send(ui, id, send, &bus(data, send.target)?.metadata.name, level));
        }
        Ok(routing)
    }

    fn add_send(
        &self,
        ui: &impl StateOwner,
        s: &ProjectSnapshot,
        id: StripId,
    ) -> Result<Element, Error> {
        let free = id.free_returns(s)?;
        if free.is_empty() {
            let text = if s.document().data().returns.is_empty() {
                "Add a return in the Mixer to send to it."
            } else {
                "No more returns to send to."
            };
            return Ok(Label::new(text).key("no-returns"));
        }
        let items = free.iter().map(|bus| {
            let (form, target) = (self.clone(), bus.id);
            let key = format!("return-{}", target.as_u64());
            MenuItem::new(key, bus.metadata.name.clone(), move |_| {
                form.save(|s| {
                    let mut sends = id.sends(s)?;
                    sends.push(TrackSendBinding {
                        target,
                        level: UnitValue::try_from(0.5)?,
                        pre_fader: false,
                        enabled: true,
                    });
                    Ok(vec![id.set_sends(sends)])
                })?;
                Ok(())
            })
        });
        Ok(toolbar::explained(
            "add-send",
            Menu::new(ui, "Add send", items.collect())?,
            "Send a copy of the sound to a return",
        ))
    }

    fn send(
        &self,
        ui: &impl StateOwner,
        id: StripId,
        send: &TrackSendBinding,
        name: &str,
        level: Element,
    ) -> Element {
        let target = send.target;
        let form = self.clone();
        let remove = toolbar::action(
            "remove-send",
            Icon::Delete,
            format!("Remove the send to {name}"),
            format!("Remove the send to {name}"),
            true,
            move |_| {
                form.save(|s| {
                    let mut sends = id.sends(s)?;
                    sends.retain(|send| send.target != target);
                    Ok(vec![id.set_sends(sends)])
                })?;
                Ok(())
            },
        );
        let title = Label::new(name.to_owned()).overflow(pert_ui::TextOverflow::Ellipsis);
        let mut rows = vec![
            Property::new("return", "Return", title.key("value")),
            Property::new("level", "Level (0–1)", level),
            info(
                "tap",
                "Tap",
                if send.pre_fader {
                    "Pre-fader"
                } else {
                    "Post-fader"
                },
            ),
            self.toggle(
                ui,
                "enabled",
                "Send the sound to this return",
                "Enabled",
                send.enabled,
                move |s, v| change(s, id, target, |send| send.enabled = v),
            ),
        ];
        if matches!(id, StripId::Track(_)) {
            rows.push(self.toggle(
                ui,
                "pre",
                "Take the send before the instrument's channel fader. The track's own volume, \
                 pan and mute still apply",
                "Pre-fader",
                send.pre_fader,
                move |s, v| change(s, id, target, |send| send.pre_fader = v),
            ));
        }
        rows.push(Property::new("remove", "Remove", remove));
        PropertyGrid::new(rows).key(format!("send-{}", target.as_u64()))
    }
}

fn change(
    s: &ProjectSnapshot,
    id: StripId,
    target: BusId,
    edit: impl FnOnce(&mut TrackSendBinding),
) -> Edits {
    let mut sends = id.sends(s)?;
    let send = (sends.iter_mut())
        .find(|send| send.target == target)
        .ok_or("Send removed")?;
    edit(send);
    Ok(vec![id.set_sends(sends)])
}
