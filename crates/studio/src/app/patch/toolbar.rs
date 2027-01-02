//! The Patch tab's own toolbar.
use super::*;
use crate::app::canvas_tools::view_tools;
use crate::components::status::Message;
use crate::components::toolbar;
use pert_ui::component::EventContext;

const PANELS: &str = "Hide or restore Instruments and Modules";

pub(super) fn patch_toolbar(
    ui: &Runtime,
    palette: &Rc<canvas::Palette>,
    instrument: ReadSignal<String>,
    actions: Element,
) -> Result<Element, RuntimeError> {
    let icons = &palette.icons;
    let tools = toolbar::Tools::default().subject([
        toggle_panels(icons.sidebar_left.clone(), palette.panels.clone()),
        toolbar::caption("instrument", instrument)?,
    ])?;
    let shown = palette.active.map(|key| {
        key.as_ref()
            .is_some_and(|key| key.starts_with("instrument-"))
    })?;
    let target = palette.clone();
    let send = move |action| {
        if let Some(key) = target.active.get()?
            && let Some(editor) = target.editor(&key)
        {
            editor.actions.set(Some(action))?;
        }
        Ok(())
    };
    let arrange = palette.clone();
    let arrange = move |_: &mut EventContext| {
        if let Some(key) = arrange.active.get()?
            && let Some(editor) = arrange.editor(&key)
        {
            let result = arrange.arrange(&editor);
            arrange.action_status.set(match result {
                Ok(()) => Message::default(),
                Err(error) => Message::error(format!("Could not arrange modules. {error}")),
            })?;
        }
        Ok(())
    };
    tools
        .essential([actions])
        .group([toolbar::primary(
            "add-instrument",
            icons.piano.clone(),
            "Add instrument",
            ADD_INSTRUMENT,
            add_instrument(palette, &palette.action_status, || Ok(())),
        )])
        .group(view_tools(icons, "patch", shown, arrange, send))
        .build(ui, "patch-tools")
}

pub(in crate::app) const ADD_INSTRUMENT: &str =
    "Add an instrument that plays a saw wave, with a track of its own";

/// What Add instrument does in each toolbar that has it. `reveal` shows the new track.
pub(in crate::app) fn add_instrument(
    palette: &Rc<canvas::Palette>,
    status: &crate::console::EditorStatus,
    reveal: impl Fn() -> Result<(), RuntimeError> + Clone + 'static,
) -> impl FnMut(&mut EventContext) -> Result<(), RuntimeError> + 'static {
    let (palette, status) = (palette.clone(), status.clone());
    move |cx| {
        let (palette, status, reveal) = (palette.clone(), status.clone(), reveal.clone());
        cx.defer(move |ui| {
            let name = match palette.add_instrument(ui) {
                Ok(name) => name,
                Err(error) => return status.set(Message::error(error)),
            };
            reveal()?;
            let pinned = palette.roster.context.pinned().get()?;
            status.set(Message::info(if pinned {
                format!(
                    "Added {name} and its track · Another instrument is pinned. Unpin to play it"
                )
            } else {
                format!("Added {name} and its track")
            }))
        })?;
        Ok(())
    }
}

/// The button in the header of an instrument list. It removes the instrument that
/// Patch Editor shows, which the lists in the other views mark too.
pub(in crate::app) fn remove_instrument(
    palette: &Rc<canvas::Palette>,
    status: &crate::console::EditorStatus,
    key: &str,
) -> Result<Element, RuntimeError> {
    let shown = palette.active.map(Option::is_some)?;
    let (palette, status) = (palette.clone(), status.clone());
    Ok(toolbar::action(
        key,
        pert_ui::Icon::Delete,
        "Remove instrument",
        "Remove the selected instrument from the project. Tracks that play it have to go first",
        shown,
        move |cx| {
            let (palette, status) = (palette.clone(), status.clone());
            cx.defer(move |ui| {
                let Some(key) = palette.active.get()? else {
                    return Ok(());
                };
                let result = palette.remove_instrument(ui, &key);
                status.set(result.err().unwrap_or_default())
            })?;
            Ok(())
        },
    ))
}

/// The button in the header of the module list.
pub(super) fn remove_module(palette: &Rc<canvas::Palette>) -> Result<Element, RuntimeError> {
    let selected = palette.selection.active().map(Option::is_some)?;
    let palette = Rc::downgrade(palette);
    Ok(toolbar::action(
        "patch-remove-module",
        pert_ui::Icon::Delete,
        "Remove module",
        "Remove the selected module and its cables from the instrument",
        selected,
        move |cx| {
            let palette = palette.clone();
            cx.defer(move |ui| {
                let Some(palette) = palette.upgrade() else {
                    return Ok(());
                };
                let result = palette.remove_module(ui);
                (palette.action_status).set(result.err().unwrap_or_default())
            })?;
            Ok(())
        },
    ))
}

fn toggle_panels(icon: pert_ui::IconGlyph, panels: pert_ui::ToolWindowController) -> Element {
    toolbar::action(
        "toggle-patch-panels",
        icon,
        "Browser panels",
        PANELS,
        true,
        move |_| {
            let pair = [
                ("instruments", pert_ui::StripeGroup::Start),
                ("modules", pert_ui::StripeGroup::End),
            ];
            // Preserve the recovery path for moved, floating and detached panels.
            let mut hide = true;
            for (key, group) in pair {
                let (edge, current, _) = panels.placement(key)?;
                hide &= (edge, current) == (ToolEdge::Left, group)
                    && panels.mode(key)? == pert_ui::ToolWindowMode::Docked
                    && !panels.is_overlay(key)?
                    && panels.is_expanded(key)?;
            }
            for (key, group) in pair {
                if hide {
                    panels.collapse(key)?;
                    continue;
                }
                panels.move_to(key, ToolEdge::Left, group)?;
                panels.set_mode(key, pert_ui::ToolWindowMode::Docked)?;
                panels.set_overlay(key, false)?;
                panels.expand(key)?;
            }
            Ok(())
        },
    )
}
