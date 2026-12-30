//! The Patch tab's own toolbar.
use super::*;
use crate::app::canvas_tools::view_tools;
use crate::components::toolbar;
use pert_ui::component::EventContext;

const PANELS: &str = "Hide or restore Instruments and Modules";

pub(super) fn patch_toolbar(
    ui: &Runtime,
    palette: &Rc<canvas::Palette>,
    instrument: ReadSignal<String>,
    actions: Option<Element>,
) -> Result<Element, RuntimeError> {
    let icons = &palette.icons;
    let tools = toolbar::Tools::default().subject([
        toggle_panels(icons.sidebar_left.clone(), palette.panels.clone()),
        toolbar::caption("instrument", instrument)?,
    ])?;
    let Some(actions) = actions else {
        return tools.build(ui, "patch-tools");
    };
    let shown = palette.active.map(|key| {
        key.as_ref()
            .is_some_and(|key| key.starts_with("instrument-"))
    })?;
    let target = palette.clone();
    let send = move |action| {
        if let Some(key) = target.active.get()?
            && let Some(editor) = target.instruments.get(&key)
        {
            editor.actions.set(Some(action))?;
        }
        Ok(())
    };
    let arrange = palette.clone();
    let arrange = move |_: &mut EventContext| {
        if let Some(key) = arrange.active.get()?
            && let Some(editor) = arrange.instruments.get(&key)
        {
            let result = arrange.arrange(editor);
            arrange.action_status.set(match result {
                Ok(()) => String::new(),
                Err(error) => format!("Could not arrange modules. {error}"),
            })?;
        }
        Ok(())
    };
    let doomed = palette.clone();
    let remove = toolbar::action(
        "remove-instrument",
        pert_ui::Icon::Delete,
        "Remove instrument",
        "Remove this instrument from the project. Tracks that play it have to go first",
        shown.clone(),
        move |cx| {
            let palette = doomed.clone();
            cx.defer(move |ui| {
                let Some(key) = palette.active.get()? else {
                    return Ok(());
                };
                let result = palette.remove_instrument(ui, &key);
                let refusal = |e| crate::app::removal::refusal("instrument", &e);
                (palette.action_status).set(result.err().map_or_else(String::new, refusal))
            })?;
            Ok(())
        },
    );
    tools
        .essential([actions])
        .group([remove])
        .group(view_tools(icons, "patch", shown, arrange, send))
        .build(ui, "patch-tools")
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
