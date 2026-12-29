//! Replaces the open project with one from disk, after asking about unsaved work.
use super::recent;
use crate::{
    app::*,
    song::{Song, drafts::Unapplied},
};
use pert_ui::{AlertDialog, DialogController, DialogOutcome, DialogStatus, component::*};
use perty_project::authoring::{revision::ProjectRevision, save::DirtyState};
use std::{cell::RefCell, path::Path};

/// What opening a project needs from the mounted document.
#[derive(Clone)]
pub(in crate::app) struct Opener {
    owner: SongOwner,
    root: Rc<RefCell<Option<WidgetId>>>,
    status: crate::console::Status,
    endpoint: Option<Rc<crate::mcp::Endpoint>>,
    commands: commands::Commands,
    /// The open project's file.
    active: Signal<Option<PathBuf>>,
    dialog: DialogController,
    message: Signal<String>,
    asked: Rc<RefCell<Option<Request>>>,
}

struct Request {
    path: PathBuf,
    /// The revision that the user chose to leave.
    expected: Option<ProjectRevision>,
    /// The Script text that is not applied, as it was then.
    scripts: Vec<Unapplied>,
}

impl Opener {
    pub(in crate::app) fn new(
        ui: &Runtime,
        owner: SongOwner,
        root: Rc<RefCell<Option<WidgetId>>>,
        status: crate::console::Status,
        endpoint: Option<Rc<crate::mcp::Endpoint>>,
        commands: commands::Commands,
    ) -> Self {
        Self {
            owner,
            root,
            status,
            endpoint,
            commands,
            active: ui.signal(None),
            dialog: DialogController::new(ui),
            message: ui.signal(String::new()),
            asked: Rc::default(),
        }
    }

    pub(in crate::app) fn recent(&self) -> &recent::Recent {
        &self.commands.preferences.recent
    }

    pub(in crate::app) fn active(&self) -> ReadSignal<Option<PathBuf>> {
        self.active.read_only()
    }

    pub(in crate::app) fn revision(&self) -> ProjectRevision {
        self.owner.borrow().core.snapshot().revision()
    }

    /// Opens a project. If that would lose work, the user is asked first.
    pub(in crate::app) fn open(
        &self,
        cx: &mut EventContext,
        path: PathBuf,
        expected: Option<ProjectRevision>,
    ) -> Result<(), RuntimeError> {
        let scripts = self.owner.borrow().unapplied_scripts()?;
        let message = self.at_stake(&scripts)?;
        let request = Request {
            path,
            expected,
            scripts,
        };
        let Some(message) = message else {
            return self.start(cx, request);
        };
        self.asked.replace(Some(request));
        self.message.set(message.to_owned())?;
        // The file dialog that the path came from has to close first.
        let dialog = self.dialog.clone();
        cx.defer(move |_| dialog.open())?;
        Ok(())
    }

    fn at_stake(&self, scripts: &[Unapplied]) -> Result<Option<&'static str>, RuntimeError> {
        let song = self.owner.borrow();
        let edits = (song.has_unsaved_changes()).map_err(crate::document::app_error)?;
        Ok(match (edits, !scripts.is_empty()) {
            (true, true) => Some(
                "The open project has unsaved changes, and a Script in it has changes that are not applied.",
            ),
            (true, false) => Some("The open project has unsaved changes."),
            (false, true) => Some("A Script in the open project has changes that are not applied."),
            (false, false) => None,
        })
    }

    fn start(&self, cx: &mut EventContext, request: Request) -> Result<(), RuntimeError> {
        let opener = self.clone();
        let previous = self.root.borrow().clone().ok_or(RuntimeError::Unmounted)?;
        cx.defer(move |ui| {
            let audio = opener.commands.preferences.audio.clone();
            audio.after_stop(ui, move |ui| {
                let status = opener.status.clone();
                if let Err(error) = opener.replace(ui, request, &previous) {
                    status.error(format!("Open failed: {error}"))?;
                }
                Ok(())
            })
        })?;
        Ok(())
    }

    fn replace(
        self,
        ui: &mut Runtime,
        request: Request,
        previous: &WidgetId,
    ) -> Result<(), crate::document::Error> {
        let Request {
            path,
            expected,
            scripts,
        } = request;
        // Stopping the audio can take a while, and Studio can be used meanwhile.
        let unchanged = Some(self.revision()) == expected
            && self.owner.borrow().unapplied_scripts()? == scripts;
        if !unchanged {
            return Err(
                "The document changed while Open was pending. Select the project again.".into(),
            );
        }
        let close = self.owner.borrow().core.close_intent()?;
        let workspace = self.owner.borrow().core.workspace.clone();
        let candidate = self.owner.borrow().core.stage_open(&path)?;
        let id = candidate.id.clone();
        workspace.with_candidate(&id, false, || {
            let key = format!("studio-{}", candidate.snapshot().revision().instance());
            let song = Rc::new(RefCell::new(Song::from_document(candidate)?));
            mount_with_commands(
                ui,
                song,
                Some(path),
                self.endpoint,
                key,
                self.commands,
                Some((previous, close)),
            )?;
            Ok(())
        })
    }

    /// Lists the mounted project. Recovered edits are not in its file, so a project
    /// that has any keeps the summary from before.
    pub(in crate::app) fn opened(&self) -> Result<(), RuntimeError> {
        self.follow_file()?;
        let observed = (self.owner.borrow().core.observed()).map_err(crate::document::app_error)?;
        match self.active.get()? {
            Some(path) if observed.dirty == DirtyState::Clean => self.record(path),
            _ => Ok(()),
        }
    }

    /// Lists the file that was written, even if the project did not move to it.
    pub(in crate::app) fn saved(&self, path: &Path) -> Result<(), RuntimeError> {
        self.follow_file()?;
        self.record(std::path::absolute(path).map_err(pert_ui::ApplicationError::new)?)
    }

    fn follow_file(&self) -> Result<(), RuntimeError> {
        let path = self.owner.borrow().core.active_path();
        self.active.set(path.map_err(crate::document::app_error)?)
    }

    fn record(&self, path: PathBuf) -> Result<(), RuntimeError> {
        let snapshot = self.owner.borrow().core.snapshot();
        let summary = recent::Summary::of(snapshot.document().data());
        self.recent().record(path, summary)
    }

    /// Wraps the window in the question about unsaved work.
    pub(in crate::app) fn asking(&self, content: Element) -> Element {
        let dialog = AlertDialog::new(
            self.dialog.clone(),
            content,
            "Discard changes and open?",
            self.message.read_only(),
            "Discard and open",
        )
        .application_modal();
        Element::new(
            "unsaved-work",
            Asking {
                child: Some(Element::new("unsaved-question", dialog)),
                opener: self.clone(),
            },
        )
    }
}

/// Acts on the answer.
struct Asking {
    child: Option<Element>,
    opener: Opener,
}

impl Component for Asking {
    fn take_children(&mut self) -> Vec<Element> {
        self.child.take().into_iter().collect()
    }
    fn measure(&self, cx: &MeasureContext<'_>, space: Constraints) -> Result<Size, RuntimeError> {
        cx.measure(0, space)
    }
    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        cx.place(0, pert_ui::Rect::from_size(size))
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        if matches!(
            cx.read(&self.opener.dialog.status())?,
            DialogStatus::Finished(_)
        ) {
            cx.notifier().request();
        }
        Ok(())
    }
    fn deliver_notifications(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        let Some(outcome) = self.opener.dialog.take_outcome()? else {
            return Ok(());
        };
        let request = self.opener.asked.take();
        match outcome {
            DialogOutcome::Accepted => match request {
                Some(request) => self.opener.start(cx, request),
                None => Ok(()),
            },
            DialogOutcome::Failed(reason) => self.opener.status.error(format!(
                "Open failed: Studio could not ask about unsaved work ({reason:?})."
            )),
            _ => Ok(()),
        }
    }
}
