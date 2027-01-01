//! A temporary dialog root stays in Studio across document replacement.
use super::*;
use crate::app::Session;
use pert_ui::host::HostIntegration;
use pert_ui::{DialogController, DialogOutcome, DialogStatus, component::*};

pub(super) struct Open {
    pub(super) appearance: Rc<appearance::Appearance>,
    pub(super) audio: Rc<audio::Page>,
    pub(super) root: WidgetId,
    origin: Option<WidgetId>,
    pub(super) dialog: DialogController,
    pub(super) session: Box<dyn Fn() -> Result<Rc<Session>, RuntimeError>>,
}
impl Open {
    fn restore_focus(&self, ui: &mut Runtime) -> Result<(), RuntimeError> {
        let session = (self.session)()?;
        let root = session
            .nav
            .root
            .borrow()
            .clone()
            .ok_or(RuntimeError::Unmounted)?;
        let target = match self.origin.as_ref().filter(|id| id.is_visible()) {
            Some(origin) => origin.clone(),
            None => ui.find_descendant(&root, "views")?.unwrap_or(root),
        };
        let outcome = ui.reveal_and_focus(&target)?;
        if let Some(request) = outcome.activation() {
            session
                .nav
                .requests
                .update(|list| list.push((Some("Editor"), request.clone())))?;
        }
        Ok(())
    }
}

impl Preferences {
    #[cfg(test)]
    pub(in crate::app) fn settings_root(&self) -> Option<WidgetId> {
        self.window.borrow().as_ref().map(|open| open.root.clone())
    }
    pub(in crate::app) fn settings_open(&self) -> bool {
        self.window.borrow().is_some()
    }

    pub(super) fn dismiss(
        self: &Rc<Self>,
    ) -> impl Fn(&mut EventContext) -> Result<(), RuntimeError> + 'static {
        let prefs = self.clone();
        move |_| {
            if let Some(open) = prefs.window.borrow().as_ref() {
                open.dialog.cancel()?;
            }
            Ok(())
        }
    }

    pub(in crate::app) fn open_window(
        self: &Rc<Self>,
        ui: &mut Runtime,
        session: impl Fn() -> Result<Rc<Session>, RuntimeError> + Clone + 'static,
    ) -> Result<(), RuntimeError> {
        if self.settings_open() {
            return Ok(());
        }
        let origin = ui.focused();
        let dialog = DialogController::new(ui);
        let appearance = appearance::Appearance::new(ui, self)?;
        let audio = audio::Page::new(ui, self);
        let body = audio.layout(ui, self, &appearance, session.clone())?;
        let panel = Element::new(
            "settings-panel",
            Panel {
                body: vec![body],
                size: Size::from([660, 545]),
            },
        );
        let surface = pert_ui::Dialog::new(dialog.clone(), Label::new("").key("anchor"), panel)
            .application_modal()
            .key("settings");
        dialog.open()?;
        let previous = ui.current_window();
        let primary = ui.primary_window();
        ui.select_window(&primary)?;
        let mounted = ui.mount_tree(Element::new(
            "settings-dialog",
            Window {
                content: vec![surface],
                preferences: self.clone(),
                dialog: dialog.clone(),
                progress: audio.progress.status(),
                started: false,
            },
        ));
        ui.select_window(&previous)?;
        let root = mounted?;
        self.window.replace(Some(Open {
            origin,
            appearance,
            audio,
            dialog,
            root: root.clone(),
            session: Box::new(session.clone()),
        }));
        // The modal surface blocks its owner. Reveal a descendant inside it.
        if previous != primary
            && let Some(panel) = ui.find_descendant(&root, "settings-panel")?
            && let Some(request) = ui.reveal(&panel)?.activation()
        {
            session()?
                .nav
                .requests
                .update(|list| list.push((Some("Settings"), request.clone())))?;
        }
        Ok(())
    }
}

// Dialog scrolls oversized content. Keep the footer in view and let the
// page scroll independently at normal window sizes and zoom levels.
struct Panel {
    body: Vec<Element>,
    size: Size,
}
impl Component for Panel {
    fn take_children(&mut self) -> Vec<Element> {
        std::mem::take(&mut self.body)
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let view = cx.viewport();
        self.size = Size::new(
            (view.width() - 72.).clamp(480., 660.),
            (view.height() - 72.).clamp(340., 545.),
        )?;
        Ok(())
    }
    fn measure(&self, _: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        Ok(self.size)
    }
}
struct Window {
    progress: ReadSignal<DialogStatus>,
    started: bool,
    content: Vec<Element>,
    preferences: Rc<Preferences>,
    dialog: DialogController,
}

impl Component for Window {
    fn take_children(&mut self) -> Vec<Element> {
        std::mem::take(&mut self.content)
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let status = cx.read(&self.dialog.status())?;

        // A fast failure can start and finish between two UI updates.
        let finish_progress = match cx.read(&self.progress)? {
            DialogStatus::Open => !cx.read(&self.preferences.audio.working.read_only())?,
            DialogStatus::Finished(_) => true,
            DialogStatus::Idle => false,
        };
        if !self.started || finish_progress || matches!(status, DialogStatus::Finished(_)) {
            self.started = true;
            cx.notifier().request();
        }
        Ok(())
    }
    fn inspect(&self) -> pert_ui::ComponentDetails {
        let mut details = pert_ui::ComponentDetails::default();
        details.validation.overlap = pert_ui::OverlapPolicy::Allow;
        details
    }
    fn deliver_notifications(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        if let DialogStatus::Finished(outcome) = self.dialog.status().get()? {
            let prefs = self.preferences.clone();
            prefs.audio.cancel();
            cx.defer(move |ui| {
                if let Some(open) = prefs.window.take() {
                    ui.unmount(&open.root)?;
                    if let Err(error) = open.restore_focus(ui) {
                        prefs.warning(&format!("Could not restore editor focus: {error}"));
                    }
                    if let DialogOutcome::Failed(reason) = outcome {
                        prefs.warning(&format!("Could not open Settings: {reason:?}"));
                    }
                }
                Ok(())
            })?;
            return Ok(());
        }
        self.timer_elapsed(cx)
    }
    fn timer_elapsed(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        if let Some(open) = self.preferences.window.borrow().as_ref() {
            open.audio
                .update(&self.preferences, &(open.session)()?.audition)?;
            open.audio
                .scan(&self.preferences, &(open.session)()?.audition, cx)?;
            if let Some(key) = open.audio.take_focus() {
                let root = open.root.clone();
                cx.defer(move |ui| {
                    if let Some(id) = ui.find_descendant(&root, key)? {
                        let _outcome = ui.reveal_and_focus(&id)?;
                    }
                    Ok(())
                })?;
            }
        }
        cx.set_timer(std::time::Duration::from_millis(250))
    }
}
