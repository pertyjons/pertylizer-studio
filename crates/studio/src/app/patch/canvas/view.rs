//! The canvas element and its context menu.
use super::edit::Edit;
use crate::components::status::Message;
mod actions;
mod gestures;
mod pick;
mod probes;
use super::*;

impl Palette {
    pub fn context_menu(
        self: &Rc<Self>,
        ui: &impl pert_ui::StateOwner,
        maps: &[(perty_project::identity::SampleMapId, String)],
        canvas: Element,
    ) -> Result<Element, RuntimeError> {
        let mut groups = Vec::new();
        let modules = catalogue(maps);
        for category in presentation::Category::ALL {
            let mut items = Vec::new();
            for entry in modules
                .iter()
                .filter(|e| e.kind.as_deref() == Some(category.name()))
            {
                let owner = self.clone();
                let kind = entry.key.clone();
                let label = entry.label.clone();
                let item = MenuItem::new(entry.key.clone(), entry.label.clone(), move |cx| {
                    let kind = kind.clone();
                    let label = label.clone();
                    let Some(key) = owner.active.get()? else {
                        return Ok(());
                    };
                    let owner = owner.clone();
                    cx.defer(move |ui| {
                        let position = owner
                            .editor(&key)
                            .and_then(|e| e.memory.menu_position.take());
                        let result = owner.apply_action(ui, &key, Edit::Command(&kind), position);
                        owner.action_status.set(match result {
                            Ok(()) => Message::info(format!("Added {label}")),
                            Err(error) => Message::error(error),
                        })
                    })?;
                    Ok(())
                });
                let item = item.leading_icon(self.icons.module(&entry.key));
                items.push(if entry.disabled {
                    item.disabled()
                } else {
                    item
                });
            }
            groups.push(
                MenuItem::submenu(category.name(), category.name(), items)
                    .leading_icon(self.icons.category(category)),
            );
        }
        self.probe_menus(
            ui,
            Element::new(
                "module-context",
                pert_ui::ContextMenu::new(
                    ui,
                    canvas,
                    vec![MenuItem::submenu("new", "New", groups).leading_icon(pert_ui::Icon::Add)],
                )?,
            ),
        )
    }

    pub fn element(self: Rc<Self>, ui: &Runtime) -> Result<Element, RuntimeError> {
        let picker = QuickPickController::new(ui);
        for (key, editor) in &*self.instruments.borrow() {
            self.follow_gestures(key, editor);
        }
        let buttons = Row::new([
            self.add_module(&picker),
            self.connections(&picker),
            self.reset_parameter(&picker)?,
        ])
        .key("actions");
        Ok(
            QuickPick::new(picker, buttons, move |cx, item| self.choose(cx, item))
                .matcher(PickMatcher::new(pick::score))
                .key("module-palette"),
        )
    }
}
