//! The Patch tab's own toolbar.
use super::*;
use crate::components::toolbar;
use crate::views::graph::PatchAction;

const PANELS: &str = "Hide or restore Instruments and Modules";

pub(super) fn patch_toolbar(
    ui: &Runtime,
    palette: &Rc<canvas::Palette>,
    instrument: ReadSignal<String>,
    actions: Option<Element>,
) -> Result<Element, RuntimeError> {
    let icons = &palette.icons;
    let tools = toolbar::Tools::default().essential([
        toggle_panels(icons.sidebar_left.clone(), palette.panels.clone()),
        toolbar::caption("instrument", instrument)?,
    ]);
    let Some(actions) = actions else {
        return tools.build(ui, "patch-tools");
    };
    let shown = palette.active.map(|key| {
        key.as_ref()
            .is_some_and(|key| key.starts_with("instrument-"))
    })?;
    let zoom =
        |key: &str, icon: &pert_ui::IconGlyph, name: &str, help: &str, action: PatchAction| {
            let palette = palette.clone();
            toolbar::action(key, icon.clone(), name, help, shown.clone(), move |_| {
                if let Some(key) = palette.active.get()?
                    && let Some(editor) = palette.instruments.get(&key)
                {
                    editor.actions.set(Some(action.clone()))?;
                }
                Ok(())
            })
        };
    let arrange = palette.clone();
    let arrange = toolbar::action(
        "patch-auto-arrange",
        icons.auto_arrange.clone(),
        "Auto arrange",
        "Arrange the modules along the signal flow",
        shown.clone(),
        move |_| {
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
        },
    );
    tools
        .essential([actions])
        .group([
            arrange,
            zoom(
                "patch-zoom-out",
                &icons.zoom_out,
                "Zoom out",
                "Zoom out in the patch",
                PatchAction::ZoomOut,
            ),
            zoom(
                "patch-zoom-in",
                &icons.zoom_in,
                "Zoom in",
                "Zoom in on the patch",
                PatchAction::ZoomIn,
            ),
            zoom(
                "patch-zoom-reset",
                &icons.zoom_actual_size,
                "Reset patch zoom (1:1)",
                "Reset patch zoom to 100%",
                PatchAction::ActualSize,
            ),
        ])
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
