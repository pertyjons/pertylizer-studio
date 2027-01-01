//! Replaces the open project with another, after asking about unsaved work.
use super::{examples::Example, new_project::new_project, recent};
use crate::{
    app::*,
    document::{Document, Error, Offer, app_error},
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
    question: Signal<Question>,
    asked: Rc<RefCell<Option<Asked>>>,
    offer: Signal<Option<Offer>>,
}

/// Where the next project comes from.
pub(in crate::app) enum Source {
    File(PathBuf),
    New,
    Example(&'static Example),
    Recovery(Offer),
}

/// A project to mount, and what goes with it.
struct Staged {
    document: Document,
    recovered: bool,
    warning: Option<String>,
}

impl Source {
    fn stage(self, current: &Document) -> Result<Staged, Error> {
        let document = match self {
            Self::File(path) => current.stage_open(&path)?,
            Self::New => current.stage_detached(new_project()?)?,
            Self::Example(example) => current.stage_detached(example.load()?)?,
            Self::Recovery(offer) => {
                if current.workspace.offer().map(|o| o.id) != Some(offer.id) {
                    return Err("The selected recovery file changed meanwhile.".into());
                }
                let (document, warning) = current.workspace.recover(&current.id, offer.mode)?;
                return Ok(Staged {
                    document,
                    recovered: true,
                    warning,
                });
            }
        };
        Ok(Staged {
            document,
            recovered: false,
            warning: None,
        })
    }
}

/// What the dialog asks before something is lost.
#[derive(Clone, Default, PartialEq)]
struct Question {
    title: &'static str,
    message: String,
    accept: &'static str,
}

enum Asked {
    Open(Request),
    DiscardRecovery(Offer),
}

struct Request {
    source: Source,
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
            question: ui.signal(Question::default()),
            asked: Rc::default(),
            offer: ui.signal(None),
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
        source: Source,
        expected: Option<ProjectRevision>,
    ) -> Result<(), RuntimeError> {
        let scripts = self.owner.borrow().unapplied_scripts()?;
        let message = self.at_stake(&scripts)?;
        let request = Request {
            source,
            expected,
            scripts,
        };
        let Some(message) = message else {
            return self.start(cx, request);
        };
        let question = Question {
            title: "Discard changes?",
            message: message.to_owned(),
            accept: "Discard changes",
        };
        self.ask(cx, question, Asked::Open(request))
    }

    fn ask(
        &self,
        cx: &mut EventContext,
        question: Question,
        asked: Asked,
    ) -> Result<(), RuntimeError> {
        self.asked.replace(Some(asked));
        self.question.set(question)?;
        // The file dialog that a path came from has to close first.
        let dialog = self.dialog.clone();
        cx.defer(move |_| dialog.open())?;
        Ok(())
    }

    /// The recovery file that waits for an answer.
    pub(in crate::app) fn offer(&self) -> ReadSignal<Option<Offer>> {
        self.offer.read_only()
    }

    /// Shows what the workspace has selected.
    pub(in crate::app) fn follow_offer(&self) -> Result<(), RuntimeError> {
        self.offer.set(self.owner.borrow().core.workspace.offer())
    }

    /// Leaves the recovery file for another session and shows the next.
    pub(in crate::app) fn keep_offer(&self) -> Result<(), RuntimeError> {
        self.answer(|document| document.workspace.leave_offer())
    }

    /// Removes the recovery file, after a question.
    pub(in crate::app) fn discard_offer(
        &self,
        cx: &mut EventContext,
        offer: Offer,
    ) -> Result<(), RuntimeError> {
        let question = Question {
            title: "Discard the recovered work?",
            message: format!("{} This cannot be undone.", describe(&offer)),
            accept: "Discard",
        };
        self.ask(cx, question, Asked::DiscardRecovery(offer))
    }

    /// Acts on the offer, then looks for the next one.
    fn answer(
        &self,
        act: impl FnOnce(&Document) -> Result<String, Error>,
    ) -> Result<(), RuntimeError> {
        let outcome = {
            let song = self.owner.borrow();
            act(&song.core).and_then(|message| {
                let workspace = &song.core.workspace;
                if workspace.offer().is_none() {
                    // A file that cannot be read is offered too. The page says so.
                    if let Err(error) = workspace.find_recovery()
                        && workspace.offer().is_none()
                    {
                        return Err(error);
                    }
                }
                Ok(message)
            })
        };
        self.follow_offer()?;
        match outcome {
            Ok(message) => self.status.set(message),
            Err(error) => self.status.error(format!("Recovery: {error}")),
        }
    }

    fn at_stake(&self, scripts: &[Unapplied]) -> Result<Option<&'static str>, RuntimeError> {
        let song = self.owner.borrow();
        let edits = (song.has_unsaved_changes()).map_err(app_error)?;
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
                let current = opener.clone();
                if let Err(error) = opener.replace(ui, request, &previous) {
                    current.follow_offer()?;
                    status.error(format!("Open failed: {error}"))?;
                }
                Ok(())
            })
        })?;
        Ok(())
    }

    fn replace(self, ui: &mut Runtime, request: Request, previous: &WidgetId) -> Result<(), Error> {
        let Request {
            source,
            expected,
            scripts,
        } = request;
        // Stopping the audio can take a while, and Studio can be used meanwhile.
        let unchanged = Some(self.revision()) == expected
            && self.owner.borrow().unapplied_scripts()? == scripts;
        if !unchanged {
            return Err("The project changed meanwhile. Try again.".into());
        }
        let close = self.owner.borrow().core.close_intent()?;
        let workspace = self.owner.borrow().core.workspace.clone();
        let Staged {
            document,
            recovered,
            warning,
        } = source.stage(&self.owner.borrow().core)?;
        let id = document.id.clone();
        let commands = self.commands.clone();
        workspace.with_candidate(&id, recovered, || {
            let path = document.active_path()?;
            let key = format!("studio-{}", document.snapshot().revision().instance());
            let song = Rc::new(RefCell::new(Song::from_document(document)?));
            mount_with_commands(
                ui,
                song.clone(),
                path,
                self.endpoint,
                key,
                self.commands,
                Some((previous, close)),
            )?;
            if let Some(warning) = warning {
                song.borrow().core.report_status(warning);
            }
            Ok(())
        })?;
        if recovered {
            // The next one is offered beside the recovered project.
            let found = workspace.find_recovery();
            let session = commands.session()?;
            session.opener.follow_offer()?;
            if let Err(error) = found
                && workspace.offer().is_none()
            {
                session
                    .opener
                    .status
                    .error(format!("Recovery discovery: {error}"))?;
            }
        }
        Ok(())
    }

    /// Lists the mounted project. Recovered edits are not in its file, so a project
    /// that has any keeps the summary from before.
    pub(in crate::app) fn opened(&self) -> Result<(), RuntimeError> {
        self.follow_file()?;
        let observed = (self.owner.borrow().core.observed()).map_err(app_error)?;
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
        self.active.set(path.map_err(app_error)?)
    }

    fn record(&self, path: PathBuf) -> Result<(), RuntimeError> {
        let snapshot = self.owner.borrow().core.snapshot();
        let summary = recent::Summary::of(snapshot.document().data());
        self.recent().record(path, summary)
    }

    /// Wraps the window in the question about unsaved work.
    pub(in crate::app) fn asking(&self, content: Element) -> Result<Element, RuntimeError> {
        let title = self.question.read_only().map(|q| q.title.to_owned())?;
        let message = self.question.read_only().map(|q| q.message.clone())?;
        let accept = self.question.read_only().map(|q| q.accept.to_owned())?;
        let dialog = AlertDialog::new(self.dialog.clone(), content, title, message, accept)
            .application_modal();
        Ok(Element::new(
            "unsaved-work",
            Asking {
                child: Some(Element::new("unsaved-question", dialog)),
                opener: self.clone(),
            },
        ))
    }
}

/// What a recovery file holds, for the person who decides about it.
pub(in crate::app) fn describe(offer: &Offer) -> String {
    use perty_project::authoring::save::RecoveryOpenMode;
    match (&offer.name, offer.mode) {
        (None, _) => "A recovery file from an earlier session cannot be read.".into(),
        (Some(name), RecoveryOpenMode::Reconnect) => {
            format!("“{name}” has changes from an earlier session that were not saved.")
        }
        (Some(name), RecoveryOpenMode::Unsaved) => format!(
            "“{name}” has changes from an earlier session that were not saved. Its file has changed since, so they open as a copy."
        ),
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
        match (outcome, self.opener.asked.take()) {
            (DialogOutcome::Accepted, Some(Asked::Open(request))) => self.opener.start(cx, request),
            (DialogOutcome::Accepted, Some(Asked::DiscardRecovery(offer))) => {
                self.opener.answer(|document| {
                    if document.workspace.offer().map(|o| o.id) != Some(offer.id) {
                        return Err("The selected recovery file changed meanwhile.".into());
                    }
                    document.workspace.discard_offer()
                })
            }
            (DialogOutcome::Failed(reason), _) => self.opener.status.error(format!(
                "Nothing was done: Studio could not ask about unsaved work ({reason:?})."
            )),
            _ => Ok(()),
        }
    }
}
