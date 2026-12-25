//! The canvas between its tool windows.
use super::*;
use crate::components::panels;

pub(super) fn editor(
    projection: &Rc<canvas::Palette>,
    views: InstrumentViews,
    inspector: ToolWindow,
) -> Result<pert_ui::ToolWindowLayout, RuntimeError> {
    let icons = &projection.icons;
    Ok(
        panels::editor(canvas(projection, views), &projection.panels, icons)
            .detachable(true)
            .window(
                panels::browser(
                    "instruments",
                    "Instruments",
                    instrument_tree(projection)?.key("instrument-tree"),
                    icons.piano.clone(),
                )
                .expanded(true),
            )
            .window(
                panels::browser(
                    "modules",
                    "Modules",
                    projection
                        .navigation
                        .browser(projection.browser.read_only())?
                        .key("module-tree"),
                    icons.synth_module.clone(),
                )
                .group(pert_ui::StripeGroup::End)
                .expanded(true),
            )
            .window(inspector)
            .window(
                ToolWindow::new("script", "Script", projection.clone().script_editor())
                    .edge(ToolEdge::Right)
                    .icon(icons.module("script"))
                    .extent(Length::new(420.0)?),
            ),
    )
}

/// The canvases, inside a menu that follows the project's sample maps.
fn canvas(projection: &Rc<canvas::Palette>, views: InstrumentViews) -> Element {
    let InstrumentViews {
        follow,
        children,
        active,
        selected,
    } = views;
    let children = std::cell::RefCell::new(children);
    let canvas = move || {
        Element::new(
            "canvas",
            InstrumentViews {
                follow: follow.clone(),
                children: children.take(),
                active: active.clone(),
                selected: selected.clone(),
            },
        )
    };
    if projection.instruments.is_empty() {
        return canvas();
    }
    let palette = projection.clone();
    pert_ui::Dynamic::new(projection.maps.read_only(), move |cx, maps| {
        palette
            .context_menu(cx, maps, canvas())
            .unwrap_or_else(|e| Label::new(e.to_string()).key("menu-error"))
    })
    .key("patch-menu-host")
}

fn instrument_tree(projection: &canvas::Palette) -> Result<Tree, RuntimeError> {
    let roster = &projection.roster;
    let (choices, inventory) = (roster.context.clone(), roster.items.clone());
    let status = projection.action_status.clone();
    let selection = projection.selection.clone();
    let requests = projection.navigation.clone();
    let browser = projection.browser.clone();
    Ok(
        Tree::new(&roster.tree, MetricRole::ControlHeight)?.on_selection_change(
            move |_, change| {
                let active = change.active.as_deref();
                choices.choose(active)?;
                status.set(String::new())?;
                selection.clear()?;
                requests.trace.set(None)?;
                requests.locate.set(None)?;
                let source = modules_of(&inventory.borrow(), active);
                browser.set(source)
            },
        ),
    )
}
