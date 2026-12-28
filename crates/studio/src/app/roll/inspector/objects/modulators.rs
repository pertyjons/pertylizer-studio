//! The Mod Grids that target a strip.
use super::super::Desk;
use crate::app::{
    objects::Object,
    preview::Workspace,
    workspace::{Editor, Navigation, Visit},
};
use pert_ui::{Align, TextOverflow, TextStyle, component::*, prelude::*};
use perty_project::{
    authoring::revision::ProjectSnapshot,
    identity::GraphId,
    mod_grid::{ModGridConfig, ModGridDefinition},
};
use perty_render::owned_patch::{MixChannel, mod_grid_channels};

/// The grids with a target that names `channel`, each once and in the project's order. The
/// renderer decides, as for the names on the target's own card.
pub(in crate::app) fn grids(
    s: &ProjectSnapshot,
    channel: MixChannel,
) -> impl Iterator<Item = &ModGridDefinition> {
    (s.document().data().mod_grids.iter()).filter(move |grid| {
        grid.data().nodes.iter().any(|node| match &node.config {
            ModGridConfig::Target { target, .. } => {
                mod_grid_channels(s, grid, target).contains(&channel)
            }
            _ => false,
        })
    })
}

/// A heading and a button for each grid. Nothing without grids.
pub(in crate::app::roll::inspector) fn list(
    s: &ProjectSnapshot,
    channel: MixChannel,
    desk: &Desk,
) -> Option<Element> {
    let (nav, home) = (&desk.nav, desk.home);
    let mut rows: Vec<_> = grids(s, channel)
        .map(|grid| {
            let grid = grid.data();
            let (id, nav) = (grid.id, nav.clone());
            let button = pert_ui::Button::new(grid.name.clone(), move |cx| {
                let nav = nav.clone();
                cx.defer(move |ui| open(&nav, ui, id, channel, home))?;
                Ok(())
            });
            crate::components::toolbar::explained(
                &format!("grid-{}", id.as_u64()),
                button,
                format!("Open {} in Mod Grid", grid.name),
            )
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    let heading = Label::new("Mod Grids that target this")
        .style(TextStyle::Caption)
        .overflow(TextOverflow::Wrap);
    rows.insert(0, heading.key("heading"));
    Some(
        Column::new(rows)
            .gap(4)
            .align(Align::Start)
            .key("mod-grids"),
    )
}

fn open(
    nav: &Navigation,
    ui: &mut Runtime,
    id: GraphId,
    channel: MixChannel,
    home: Workspace,
) -> Result<(), RuntimeError> {
    let track = match channel {
        MixChannel::Track(id) => Some(id),
        _ => None,
    };
    let Some(grid) = nav.objects.grid(id, track) else {
        return nav.status.set("The Mod Grid no longer exists.".into());
    };
    // Back returns to the shown strip, which the history may not know.
    let source = (home == Workspace::Mixer).then_some(match channel {
        MixChannel::Track(id) => Object::Track(id),
        MixChannel::Return(id) => Object::Return(id),
        MixChannel::Master => Object::Master,
    });
    nav.show(
        ui,
        Editor::Object(grid),
        source.map_or(Visit::Open, Visit::Follow),
    )
}
