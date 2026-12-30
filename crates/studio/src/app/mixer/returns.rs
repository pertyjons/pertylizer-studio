//! Add a return with a first effect, or remove one together with the sends to it.
//! The same button removes a selected track. It is in the header of the track list.
use super::{
    strips::{StripId, all, bus},
    *,
};
use crate::app::{objects::Object, patch::canvas::creation::wet};
use crate::components::status::Message;
use pert_ui::{Icon, Menu, MenuItem};
use perty_project::{
    authoring::operations::{DeleteEntity, NodeDraft, ReturnDraft},
    document::{TrackMetadata, TrackPerformanceMix},
    identity::BusId,
    sampling::UnitValue,
    values::{Pan, ProjectColor},
};

pub(in crate::app) fn draft(
    snapshot: &ProjectSnapshot,
    effect: Option<(&str, &str)>,
) -> Result<Op, Error> {
    let title = effect.map_or("Return", |(_, name)| name);
    let taken = |name: &str| {
        (snapshot.document().data().returns.iter()).any(|bus| bus.metadata.name == name)
    };
    let mut name = title.to_owned();
    let mut number = 2_u32;
    while taken(&name) {
        name = format!("{title} {number}");
        number += 1;
    }
    let effects = effect
        .map(|(kind, _)| {
            wet(kind).map(|factory| NodeDraft {
                description: String::new(),
                factory,
            })
        })
        .transpose()?;
    Ok(Op::CreateReturn(ReturnDraft {
        metadata: TrackMetadata {
            name,
            description: String::new(),
            color: ProjectColor::new([139, 119, 201, 255]),
        },
        mix: TrackPerformanceMix {
            volume: UnitValue::MAX,
            pan: Pan::CENTER,
            mute: false,
        },
        effects: effects.into_iter().collect(),
    }))
}

/// Everything that sends to the return stops doing so in the same undo step.
pub(super) fn removal(snapshot: &ProjectSnapshot, id: BusId) -> Result<Vec<Op>, Error> {
    let data = snapshot.document().data();
    bus(data, id)?;
    crate::app::removal::unused(data, "return", id, &["track.send", "bus.send"])?;
    let mut ops = Vec::new();
    for strip in all(snapshot).filter(|strip| *strip != StripId::Return(id)) {
        let mut sends = strip.sends(snapshot)?;
        let before = sends.len();
        sends.retain(|send| send.target != id);
        if sends.len() != before {
            ops.push(strip.set_sends(sends));
        }
    }
    ops.push(Op::Delete(DeleteEntity::Return(id)));
    Ok(ops)
}

pub(super) fn adding(ui: &Runtime, session: &Session) -> Result<Element, RuntimeError> {
    let bank = &session.mixer;
    let items = [
        ("reverb", "Reverb", Some(("reverb", "Reverb"))),
        ("delay", "Delay", Some(("delay", "Delay"))),
        ("empty", "Without effect", None),
    ]
    .map(|(key, title, effect)| {
        let (views, status) = (session.views(), bank.status.clone());
        let objects = session.nav.objects.clone();
        let icon = effect.map_or_else(
            || session.nav.icons.mixer.clone(),
            |(kind, _)| session.nav.icons.module(kind),
        );
        MenuItem::new(key, title, move |cx| {
            let (views, status, objects) = (views.clone(), status.clone(), objects.clone());
            cx.defer(move |ui| {
                let added = draft(&views.snapshot(), effect)
                    .and_then(|op| views.apply(ui, vec![op]))
                    .map(|()| {
                        let snapshot = views.snapshot();
                        (snapshot.document().data().returns.last()).map(|bus| bus.id)
                    });
                match added {
                    Ok(Some(id)) => {
                        let _caption = objects.select(Object::Return(id))?;
                        status.set(Message::default())
                    }
                    Ok(None) => status.set("Return removed".into()),
                    Err(error) => status.set(Message::error(error)),
                }
            })?;
            Ok(())
        })
        .leading_icon(icon)
    });
    Ok(toolbar::explained(
        "add-return",
        Menu::new(ui, "Add return", items.into())?,
        "Add a return that tracks can send to, such as a shared reverb",
    ))
}

pub(super) fn removing(session: &Session) -> Result<Element, RuntimeError> {
    let selected = session.nav.objects.strip()?;
    let enabled = selected.map(Option::is_some)?;
    let (views, status) = (session.views(), session.mixer.status.clone());
    Ok(toolbar::action(
        "remove-strip",
        Icon::Delete,
        "Remove track or return",
        "Remove the selected track with its clips, or the selected return with the sends to it",
        enabled,
        move |cx| {
            let Some(id) = selected.get()? else {
                return status.set("Select a track or a return".into());
            };
            let (views, status) = (views.clone(), status.clone());
            cx.defer(move |ui| {
                let snapshot = views.snapshot();
                let ops = match id {
                    StripId::Track(id) => crate::app::removal::track(&snapshot, id),
                    StripId::Return(id) => removal(&snapshot, id),
                };
                let result = ops.and_then(|ops| views.apply(ui, ops));
                status.set(result.err().map_or_else(Message::default, Message::from))
            })?;
            Ok(())
        },
    ))
}
