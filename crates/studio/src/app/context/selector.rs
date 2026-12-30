//! The instrument selector and its pin, which the transport shows in every view.
use super::Names;
use crate::components::status::Message;
use crate::{app::Session, components::toolbar};
use pert_ui::{Choice, InlineSelect, InlineToggle, ToolGroup, prelude::*};
use perty_project::identity::InstrumentId;
use std::collections::BTreeSet;

/// Room for an ordinary name. The open list shows longer ones in full.
const NAME: &str = "Carpenter Pulse Bass";
/// The selector's narrowest width with the pin beside it.
const NARROW: f32 = 180.;

pub(in crate::app) fn group(ui: &Runtime, session: &Session) -> Result<ToolGroup, RuntimeError> {
    let context = &session.instruments;
    let (chosen, palette, status) = (
        context.clone(),
        session.projection.clone(),
        session.nav.status.clone(),
    );
    let select = InlineSelect::bound(ui, context.playing.clone(), context.names().map(choices)?)
        .label("Instrument")
        .width_hint(NAME)
        .placeholder("No instrument")
        .on_change(move |_, id| {
            // With a pin, the choice moves the pin and leaves the editors alone.
            if let Some(id) = id
                && !chosen.pinned.get()?
            {
                palette.choose_instrument(*id)?;
            }
            status.set(Message::default())
        });
    let (pin, status) = (context.clone(), session.nav.status.clone());
    let pin = InlineToggle::new(
        context.pinned.clone(),
        "Pin: keep playing this instrument while you edit another",
    )
    .icon(session.nav.icons.pin.clone())
    .enabled(context.target().map(Option::is_some)?)
    .on_change(move |_, on| {
        pin.set_pinned(on)?;
        status.set(Message::default())
    });
    Ok(ToolGroup::new(
        "active-instrument-tools",
        [
            toolbar::explained(
                "active-instrument",
                select,
                "The instrument that the keys, Loop pattern and Add track use. \
                 Patch Editor shows it unless it is pinned",
            )
            .with_grow(1),
            pin.key("pin-instrument"),
        ],
    )
    .essential()
    .shrink_to(Length::new(NARROW)?))
}

/// Names as the user wrote them. If any are shared, all get the instrument's number, so
/// a numbered name can never equal one that a user wrote.
fn choices(names: &Names) -> Vec<Choice<Option<InstrumentId>>> {
    let shared = names.values().collect::<BTreeSet<_>>().len() < names.len();
    names
        .iter()
        .map(|(&id, name)| {
            let label = if shared {
                format!("{} · {name}", id.as_u64())
            } else {
                name.clone()
            };
            Choice::new(Some(id), label)
        })
        .collect()
}

#[cfg(test)]
mod tests;
