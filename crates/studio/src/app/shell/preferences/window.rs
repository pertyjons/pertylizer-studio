//! One application-owned root survives document replacement.
use super::*;
use crate::app::Session;
use pert_ui::{
    CommandContext, DetachedClosePolicy, NativeWindowId, NativeWindowOptions, PresentationReceipt,
    PresentationStatus, component::*,
};

pub(super) struct Open {
    pub(super) draft: Rc<draft::Draft>,
    pub(super) audio: Rc<audio::Page>,
    pub(super) root: WidgetId,
    presentation: PresentationReceipt,
    origin: Option<WidgetId>,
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
    pub(in crate::app) fn window_id(&self) -> Option<NativeWindowId> {
        match self.window.borrow().as_ref()?.presentation.status() {
            PresentationStatus::Presented(window) => Some(window),
            _ => None,
        }
    }

    pub(in crate::app) fn is_settings(&self, window: &NativeWindowId) -> bool {
        self.window_id().as_ref() == Some(window)
    }

    pub(crate) fn closing(&self, ui: &mut Runtime, window: &NativeWindowId) {
        if self.is_settings(window) {
            self.audio.cancel();
        }
        if self.is_settings(window)
            && let Some(open) = self.window.take()
            && let Err(error) = open.restore_focus(ui)
        {
            self.warning(&format!("Could not restore editor focus: {error}"));
        }
    }

    pub(in crate::app) fn open_window(
        self: &Rc<Self>,
        ui: &mut Runtime,
        context: &CommandContext,
        audio: bool,
        session: impl Fn() -> Result<Rc<Session>, RuntimeError> + Clone + 'static,
    ) -> Result<(), RuntimeError> {
        let origin = context.focused.clone().or_else(|| context.target.clone());
        let existing = {
            let mut slot = self.window.borrow_mut();
            if let Some(open) = slot.as_mut() {
                match open.presentation.status() {
                    PresentationStatus::Pending | PresentationStatus::Failed(_) => return Ok(()),
                    PresentationStatus::Presented(id) if ui.contains_window(&id) => {
                        if id != context.window {
                            open.origin = origin.clone();
                        }
                        Some(open.root.clone())
                    }
                    _ => None,
                }
            } else {
                None
            }
        };
        if let Some(root) = existing {
            if audio {
                self.navigate(ui, true, None)?;
            }
            let result = ui.reveal(&root)?;
            if let Some(request) = result.activation() {
                session()?
                    .nav
                    .requests
                    .update(|list| list.push((Some("Settings"), request.clone())))?;
            }
            return Ok(());
        }
        let options = NativeWindowOptions::new("Settings")?
            .size(Size::from([680, 580]))?
            .close_policy(DetachedClosePolicy::RemoveView);
        let receipt = ui.signal(None);
        let current = session.clone();
        let draft = draft::Draft::new(ui, self)?;
        let audio = audio::Page::new(ui, self, audio || self.last_audio.get());
        let body = audio.layout(ui, self, &draft, session)?;
        let root = ui.mount_tree(Element::new(
            "settings-window",
            Window {
                content: vec![pert_ui::Container::new(body).padding(16).key("content")],
                receipt: receipt.read_only(),
                preferences: self.clone(),
                presented: false,
            },
        ))?;
        let presentation = match ui.request_detach(&root, options) {
            Ok(request) => request,
            Err(error) => {
                ui.unmount(&root)?;
                return Err(error);
            }
        };
        receipt.set(Some(presentation.clone()))?;
        self.window.replace(Some(Open {
            draft,
            audio,
            root,
            presentation,
            origin,
            session: Box::new(current),
        }));
        Ok(())
    }
}

pub(super) fn dismiss(cx: &mut EventContext) -> Result<(), RuntimeError> {
    // The host reports rejected window requests through its window error handler.
    cx.close_window().map(|_| ())
}

struct Window {
    presented: bool,
    content: Vec<Element>,
    receipt: ReadSignal<Option<PresentationReceipt>>,
    preferences: Rc<Preferences>,
}
impl Component for Window {
    fn take_children(&mut self) -> Vec<Element> {
        std::mem::take(&mut self.content)
    }
    fn measure(&self, cx: &MeasureContext<'_>, space: Constraints) -> Result<Size, RuntimeError> {
        if cx.is_empty() {
            return Ok(Size::from([0, 0]));
        }
        cx.measure(0, space)
    }
    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        if cx.is_empty() {
            return Ok(());
        }
        cx.place(0, pert_ui::Rect::from_size(size))
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        if let Some(receipt) = cx.read(&self.receipt)? {
            match cx.read(&receipt.status_binding())? {
                PresentationStatus::Failed(_) => cx.notifier().request(),
                PresentationStatus::Presented(_) if !self.presented => {
                    self.presented = true;
                    cx.notifier().request();
                    cx.request_layout();
                }
                _ => {}
            }
        }
        Ok(())
    }
    // Before host admission this root shares the editor viewport for one frame.
    // Keep it transparent and inert until it owns its native window.
    fn inspect(&self) -> pert_ui::ComponentDetails {
        let mut details = pert_ui::ComponentDetails::default();
        if !self.presented {
            details.validation.overlap = pert_ui::OverlapPolicy::Allow;
        }
        details
    }
    fn child_visible(&self, _: &str) -> bool {
        self.presented
    }
    fn hit_test(&self, _: pert_ui::Point) -> bool {
        self.presented
    }
    fn deliver_notifications(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        self.timer_elapsed(cx)?;
        let prefs = self.preferences.clone();
        cx.defer(move |ui| {
            let failed = prefs.window.borrow_mut().take_if(|open| {
                matches!(open.presentation.status(), PresentationStatus::Failed(_))
            });
            if let Some(open) = failed {
                prefs.warning(&format!(
                    "Could not open Settings: {:?}",
                    open.presentation.status()
                ));
                ui.unmount(&open.root)?;
            }
            Ok(())
        })?;
        Ok(())
    }
    fn timer_elapsed(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        if let Some(open) = self.preferences.window.borrow().as_ref() {
            open.audio
                .update(&self.preferences, &(open.session)()?.audition)?;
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
    fn receives_unfocused_keys(&self) -> bool {
        true
    }
    fn keyboard_event(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        _: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        if self.presented
            && event.code == KeyCode::Escape
            && event.transition == KeyTransition::Pressed
        {
            dismiss(cx)?;
            return Ok(InputOutcome::Handled);
        }
        Ok(InputOutcome::Ignored)
    }
}
