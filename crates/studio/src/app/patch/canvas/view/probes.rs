use super::*;
use crate::components::status::Message;
use patch::probes::Action;

impl Palette {
    pub(super) fn probe_menus(
        self: &Rc<Self>,
        ui: &impl pert_ui::StateOwner,
        mut canvas: Element,
    ) -> Result<Element, RuntimeError> {
        for (key, label, slot) in [
            (
                "monitor-context",
                "Add parallel Signal monitor",
                &self.monitor.menus.branch,
            ),
            (
                "listen-context",
                "Open in Analyze",
                &self.monitor.menus.listen,
            ),
        ] {
            let owner = Rc::downgrade(self);
            let item = MenuItem::new(key, label, move |cx| {
                let Some(owner) = owner.upgrade() else {
                    return Ok(());
                };
                let Some(request) = owner.monitor.menus.request.take() else {
                    return Ok(());
                };
                cx.defer(move |ui| {
                    let Some(key) = owner.active.get()? else {
                        return Ok(());
                    };
                    let Some(editor) = owner.instruments.get(&key) else {
                        return Ok(());
                    };
                    if editor.id != request.instrument
                        || editor.song.borrow().core.snapshot().revision() != request.revision
                    {
                        return owner
                            .action_status
                            .set("Patch changed · select the source again".into());
                    }
                    match request.action {
                        Action::Branch(source) => {
                            let result = owner.apply_action(ui, &key, Edit::Monitor(source), None);
                            owner.action_status.set(match result {
                                Ok(()) => {
                                    Message::info("Signal monitor added · choose Live to listen")
                                }
                                Err(error) => Message::error(error),
                            })
                        }
                        Action::Listen(target) => (owner.monitor.open)(ui, target),
                    }
                })?;
                Ok(())
            });
            let menu = pert_ui::ContextMenu::new(ui, canvas, vec![item])?;
            slot.replace(Some(menu.controller()));
            canvas = Element::new(key, menu);
        }
        Ok(canvas)
    }
}
