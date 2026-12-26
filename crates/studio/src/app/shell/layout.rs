//! Session-only panel preferences. Keep selection, zoom, drafts and project data out.
use crate::app::shell::workspace::Navigation;
use crate::document::Error;
use pert_ui::{
    PresentationReceipt, PresentationStatus, Workspace, WorkspacePath, WorkspaceSettings,
    component::*, prelude::*,
};
use std::{cell::RefCell, rc::Rc};

#[must_use]
#[derive(Clone)]
pub(in crate::app) struct Defaults {
    layout: Rc<RefCell<Option<Workspace>>>,
    pub(in crate::app) global: pert_ui::ToolWindowController,
}

pub(in crate::app) fn capture(ui: &Runtime, root: &WidgetId) -> Result<Workspace, Error> {
    let key = ui.key(root).map_err(|e| e.to_string())?;
    let all = ui.capture_workspace().map_err(|e| e.to_string())?;
    let mut entries = Vec::new();
    for (path, state) in all.entries() {
        let mut parts = path.segments();
        if parts.next() != Some(key) || !matches!(state.kind(), "tool-windows" | "split") {
            continue;
        }
        let relative = WorkspacePath::new(parts).map_err(|e| e.to_string())?;
        entries.push((relative, state.clone()));
    }
    if entries.is_empty() {
        return Err("No panel layout available.".into());
    }
    Ok(Workspace::new(WorkspaceSettings::default(), entries)?)
}

fn restore(ui: &mut Runtime, root: &WidgetId, layout: &Workspace) -> Result<(), Error> {
    let key = ui.key(root).map_err(|e| e.to_string())?;
    let mut entries = Vec::new();
    for (path, state) in layout.entries() {
        let path = WorkspacePath::new(std::iter::once(key).chain(path.segments()))
            .map_err(|e| e.to_string())?;
        entries.push((path, state.clone()));
    }
    let workspace =
        Workspace::new(WorkspaceSettings::default(), entries).map_err(|e| e.to_string())?;
    let report = ui
        .restore_workspace(&workspace)
        .map_err(|e| e.to_string())?;
    if !report.is_complete() {
        return Err(format!(
            "Only {} of {} layout entries restored.",
            report.applied().count(),
            workspace.len()
        )
        .into());
    }
    Ok(())
}

impl Defaults {
    pub(in crate::app) fn new() -> Self {
        Self {
            layout: Default::default(),
            global: pert_ui::ToolWindowController::new(),
        }
    }

    pub(in crate::app) fn mount(
        &self,
        ui: &mut Runtime,
        root: &WidgetId,
        prior: Option<Result<Workspace, Error>>,
    ) -> Result<(), Error> {
        self.layout.replace(Some(capture(ui, root)?));
        if let Some(layout) = prior {
            restore(ui, root, &layout?)?;
        }
        Ok(())
    }
    pub(in crate::app) fn reset(&self, ui: &mut Runtime, root: &WidgetId) -> Result<(), Error> {
        let layout = self.layout.borrow();
        restore(
            ui,
            root,
            layout.as_ref().ok_or("Default layout unavailable.")?,
        )
    }
}

pub(in crate::app) fn menu(
    nav: &Navigation,
    prefs: &Rc<super::preferences::Preferences>,
) -> Vec<MenuItem> {
    let settings = prefs.clone();
    let reset_settings = prefs.clone();
    let reset = nav.clone();
    let dock = nav.clone();
    vec![
        MenuItem::new(
            "recover-windows",
            "Return windows to workspace",
            move |cx| {
                let nav = dock.clone();
                let settings = settings.clone();
                cx.defer(move |ui| nav.recover_windows(ui, settings.window_id()))?;
                Ok(())
            },
        ),
        MenuItem::new("reset-layout", "Reset panels and splits", move |cx| {
            let nav = reset.clone();
            let settings = reset_settings.clone();
            cx.defer(move |ui| {
                let Some(root) = nav.root.borrow().clone() else {
                    return Ok(());
                };
                if ui.children(&root).is_err() {
                    return Ok(());
                }
                if workspace_windows(ui, settings.window_id()).next().is_some() {
                    return nav
                        .status
                        .set("Return windows to the workspace before resetting panels.".into());
                }
                match nav.defaults.reset(ui, &root) {
                    Ok(()) => nav.status.set("Panel layout reset.".into()),
                    Err(error) => nav.status.set(format!("Layout reset failed. {error}")),
                }
            })?;
            Ok(())
        }),
    ]
}

pub(in crate::app) type Requests = Signal<Vec<(Option<&'static str>, PresentationReceipt)>>;
pub(in crate::app) struct WindowFeedback {
    pub(in crate::app) children: Vec<Element>,
    pub(in crate::app) requests: Requests,
    pub(in crate::app) status: Signal<String>,
}
fn workspace_windows(
    ui: &Runtime,
    settings: Option<pert_ui::NativeWindowId>,
) -> impl Iterator<Item = pert_ui::NativeWindowId> {
    let primary = ui.primary_window();
    ui.native_windows()
        .into_iter()
        .filter(move |w| *w != primary && Some(w) != settings.as_ref())
}
impl Navigation {
    pub(in crate::app) fn recover_windows(
        &self,
        ui: &Runtime,
        settings: Option<pert_ui::NativeWindowId>,
    ) -> Result<(), RuntimeError> {
        let Some(root) = self.root.borrow().clone() else {
            return Ok(());
        };
        if ui.children(&root).is_err() {
            return Ok(());
        }
        let patch = ui
            .find_descendant(&root, "patch-view")?
            .ok_or(RuntimeError::Unmounted)?;
        let owner = ui.window_of(&patch)?;
        let mut panels = Vec::new();
        for key in [
            "module-tree",
            "instrument-tree",
            "session",
            "inspector-body",
        ] {
            let content = ui
                .find_descendant(&patch, key)?
                .ok_or(RuntimeError::Unmounted)?;
            let window = ui.window_of(&content)?;
            if window != owner {
                panels.push(window);
            }
        }
        let windows = workspace_windows(ui, settings);
        self.return_windows(windows, |window| {
            // Only a close can return a panel to an inactive Patch tab.
            if panels.contains(window) {
                ui.request_close(window)
            } else {
                ui.request_redock(window)
            }
        })
    }

    pub(in crate::app) fn return_windows(
        &self,
        windows: impl Iterator<Item = pert_ui::NativeWindowId>,
        mut request: impl FnMut(&pert_ui::NativeWindowId) -> Result<PresentationReceipt, RuntimeError>,
    ) -> Result<(), RuntimeError> {
        let mut sent = 0;
        let mut failed = 0;
        let mut reason = None;
        let capacity = Runtime::MAX_WINDOW_REQUESTS.saturating_sub(self.requests.get()?.len());
        for window in windows {
            if sent == capacity {
                failed += 1;
                reason.get_or_insert_with(|| {
                    "Studio is waiting for earlier window requests.".to_owned()
                });
                continue;
            }
            match request(&window) {
                Ok(receipt) => {
                    self.requests.update(|list| list.push((None, receipt)))?;
                    sent += 1;
                }
                Err(error) => {
                    failed += 1;
                    reason.get_or_insert_with(|| error.to_string());
                }
            }
        }
        let message = match reason {
            Some(error) => format!("Sent {sent} window requests. Could not send {failed}. {error}"),
            None => format!("Requested return of {sent} windows."),
        };
        self.window_status.set(message)
    }
}

impl Component for WindowFeedback {
    fn take_children(&mut self) -> Vec<Element> {
        std::mem::take(&mut self.children)
    }
    fn measure(&self, cx: &MeasureContext<'_>, space: Constraints) -> Result<Size, RuntimeError> {
        cx.measure(0, space)
    }
    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        cx.place(0, pert_ui::Rect::from_size(size))
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        for (_, receipt) in cx.read(&self.requests.read_only())? {
            if cx.read(&receipt.status_binding())? != PresentationStatus::Pending {
                cx.notifier().request();
                break;
            }
        }
        Ok(())
    }
    fn deliver_notifications(&mut self, _: &mut EventContext) -> Result<(), RuntimeError> {
        let mut pending = Vec::new();
        let mut messages = Vec::<String>::new();
        for (title, receipt) in self.requests.get()? {
            match receipt.status() {
                PresentationStatus::Pending => pending.push((title, receipt)),
                PresentationStatus::ActivationRequested(_)
                | PresentationStatus::Presented(_)
                | PresentationStatus::Closed => {}
                outcome => {
                    let message = match (title,outcome) {
                        (None,_) => "A window could not return to the workspace. Try closing it from its title bar.".to_owned(),
                        (Some(name), PresentationStatus::ActivationUnsupported(_)) => format!(
                            "Select the {name} window manually. Automatic activation is unavailable."
                        ),
                        (Some(name),_) => format!("Could not show the {name} window. Check View → Layout."),
                    };
                    messages.push(message);
                }
            }
        }
        if !messages.is_empty() {
            self.status.update(|status| {
                for message in messages {
                    if !status.contains(&message) {
                        if !status.is_empty() {
                            status.push_str(" · ");
                        }
                        status.push_str(&message);
                    }
                }
            })?;
        }
        self.requests.set(pending)
    }
}

/// ScrollArea asks for unbounded content. Report only the editor's minimum
/// usable height, then fill the actual allocation, even on a large desktop.
pub(in crate::app) struct EditorSpace(pub(in crate::app) Vec<Element>);
impl Component for EditorSpace {
    fn take_children(&mut self) -> Vec<Element> {
        std::mem::take(&mut self.0)
    }
    fn update(&mut self, _: &mut UpdateContext) -> Result<(), RuntimeError> {
        Ok(())
    }
    fn measure(&self, cx: &MeasureContext<'_>, space: Constraints) -> Result<Size, RuntimeError> {
        let height = cx.metric(pert_ui::MetricRole::TabHeight)
            + 7. * cx.metric(pert_ui::MetricRole::ControlHeight);
        Ok(Size::new(space.width().unwrap_or_default(), height)?)
    }
    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        cx.place(0, pert_ui::Rect::from_size(size))
    }
}
