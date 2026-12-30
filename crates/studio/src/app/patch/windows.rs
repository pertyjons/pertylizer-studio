//! The canvas between its tool windows.
use super::*;
use crate::components::panels;
use crate::components::status::Message;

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
                .actions(remove_instrument(
                    projection,
                    &projection.action_status,
                    "remove-instrument",
                )?)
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
                .actions(toolbar::remove_module(projection)?)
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

fn instrument_tree(projection: &Rc<canvas::Palette>) -> Result<Tree, RuntimeError> {
    let palette = projection.clone();
    Ok(
        Tree::new(&projection.roster.tree, MetricRole::ControlHeight)?.on_selection_change(
            move |_, change| {
                // Choices from other views have already been followed.
                if change.origin == pert_ui::ChangeOrigin::User {
                    palette.follow_instrument(change.active.as_deref())?;
                }
                Ok(())
            },
        ),
    )
}

impl canvas::Palette {
    /// Shows an instrument, or returns false if it has no canvas. One that is
    /// already open keeps its selected module.
    pub(in crate::app) fn open_instrument(
        &self,
        id: perty_project::identity::InstrumentId,
    ) -> Result<bool, RuntimeError> {
        let key = Instruments::key(id);
        if !self.instruments.contains_key(&key) {
            return Ok(false);
        }
        let open = self.active.get()?.as_deref() == Some(key.as_str());
        self.roster.tree.selection().set_active(Some(key.clone()))?;
        if open {
            self.roster.context.choose(Some(&key))?;
        } else {
            self.follow_instrument(Some(&key))?;
        }
        Ok(true)
    }

    /// Takes a choice from another view, even for an instrument without a canvas.
    pub(in crate::app) fn choose_instrument(
        &self,
        id: perty_project::identity::InstrumentId,
    ) -> Result<(), RuntimeError> {
        if !self.open_instrument(id)? {
            self.roster.context.choose(Some(&Instruments::key(id)))?;
        }
        Ok(())
    }

    fn follow_instrument(&self, active: Option<&str>) -> Result<(), RuntimeError> {
        // A category row leaves the open instrument as it is.
        if self.roster.context.resolve(active).is_none() {
            return Ok(());
        }
        self.roster.context.choose(active)?;
        self.action_status.set(Message::default())?;
        self.show_instrument(active)
    }

    /// Lists the modules of the instrument on the canvas, with none of them selected.
    pub(super) fn show_instrument(&self, active: Option<&str>) -> Result<(), RuntimeError> {
        self.selection.clear()?;
        self.navigation.trace.set(None)?;
        self.navigation.locate.set(None)?;
        self.browser
            .set(modules_of(&self.roster.items.borrow(), active))
    }
}
