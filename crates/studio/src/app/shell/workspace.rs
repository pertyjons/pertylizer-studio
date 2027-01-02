//! Editor registration and per-document navigation. A visit can also reveal a detached tab.
use crate::app::{
    SongOwner,
    mixer::strips::StripId,
    objects::{Browser, Object},
    preview::Workspace,
};
use crate::components::{
    status::{Follow, Message, Place},
    toolbar,
};
use pert_ui::prelude::*;
use perty_render::owned_patch::MixChannel;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Editor {
    Start,
    Patch,
    Preview(Workspace),
    Object(Object),
    Parameters,
}

impl Editor {
    // View lists the layout trials first. Tab order is independent of command order.
    pub(in crate::app) fn all() -> impl Iterator<Item = Self> {
        Workspace::ALL.into_iter().map(Self::Preview).chain([
            Self::Patch,
            Self::Parameters,
            Self::Start,
        ])
    }

    pub(in crate::app) fn destination(self) -> (&'static str, &'static str) {
        match self {
            Self::Start => ("start", "Start"),
            Self::Patch => ("patch", "Patch Editor"),
            Self::Preview(view) => view.destination(),
            Self::Object(object) => object.workspace().destination(),
            Self::Parameters => ("parameters", "Project parameters"),
        }
    }

    /// The same symbol marks an editor's tab, its links and its history.
    pub(in crate::app) fn icon(self, icons: &crate::icons::Icons) -> pert_ui::IconGlyph {
        match self {
            Self::Start => &icons.home,
            Self::Patch => &icons.patch_cable,
            Self::Parameters => &icons.project,
            Self::Preview(view) => match view {
                Workspace::Arrangement => &icons.arrangement,
                Workspace::Patterns => &icons.piano_roll,
                Workspace::Mixer => &icons.mixer,
                Workspace::Notes => &icons.note_fx,
                Workspace::Modulation => &icons.mod_graph,
                Workspace::Samples => &icons.sampler,
                Workspace::Analyze => &icons.audio_analyze,
            },
            Self::Object(object) => return Self::Preview(object.workspace()).icon(icons),
        }
        .clone()
    }

    fn tab(self, icons: &crate::icons::Icons, content: Element) -> Tab {
        let (key, title) = self.destination();
        let tab = Tab::new(key, title, content).leading_icon(self.icon(icons));
        match self {
            Self::Start => tab.detachable(false),
            Self::Patch | Self::Preview(_) | Self::Object(_) => tab.fixed(),
            Self::Parameters => tab,
        }
    }
}

pub(in crate::app) fn tabs(
    ui: &mut Runtime,
    session: &crate::app::Session,
    patch: Element,
    parameters: Element,
) -> Result<Tabs, RuntimeError> {
    let nav = &session.nav;
    let mut tabs = vec![
        Editor::Start.tab(&nav.icons, crate::app::start::view(ui, session)?),
        Editor::Patch.tab(&nav.icons, patch),
    ];
    for view in Workspace::ALL {
        tabs.push(Editor::Preview(view).tab(&nav.icons, view.content(ui, session)?));
    }
    tabs.push(Editor::Parameters.tab(&nav.icons, parameters));
    let nav = nav.clone();
    Ok(Tabs::new(tabs)
        .selected(Editor::Patch.destination().0)
        .detachable(true)
        .on_select(move |_, change| {
            if change.origin == pert_ui::ChangeOrigin::User
                && let Some(key) = &change.selected
                && let Some(editor) = Editor::all().find(|editor| editor.destination().0 == key)
            {
                nav.visit(editor)?;
            }
            Ok(())
        }))
}

pub(in crate::app) enum Visit {
    Open,
    Follow(Object),
    Previous,
    Next,
    Replay,
}

#[derive(Clone)]
pub(in crate::app) struct Navigation {
    pub(in crate::app) icons: Rc<crate::icons::Icons>,
    pub(in crate::app) defaults: crate::app::shell::layout::Defaults,
    pub(in crate::app) requests: crate::app::shell::layout::Requests,
    pub(in crate::app) objects: Browser,
    pub(in crate::app) grids: Rc<crate::app::grids::Editors>,
    pub(in crate::app) root: Rc<RefCell<Option<WidgetId>>>,
    pub(in crate::app) status: crate::console::EditorStatus,
    pub(in crate::app) window_status: crate::console::EditorStatus,
    pub(in crate::app) history: NavigationHistory<Editor>,
    shown: Rc<std::cell::Cell<Option<pert_ui::HistoryEntryId>>>,
    /// Runs each time Start is opened, also with Back and Forward.
    pub(in crate::app) on_start: Rc<RefCell<Option<Arrival>>>,
    /// Shows an instrument or a sample map, which no view has as a project object.
    pub(in crate::app) on_place: Rc<RefCell<Option<Showing>>>,
}

pub(in crate::app) type Showing = Rc<dyn Fn(&mut Runtime, Place) -> Result<(), RuntimeError>>;
pub(in crate::app) type Arrival = Rc<dyn Fn() -> Result<(), RuntimeError>>;

impl Navigation {
    pub(in crate::app) fn new(
        ui: &Runtime,
        owner: &SongOwner,
        icons: Rc<crate::icons::Icons>,
    ) -> Result<Self, RuntimeError> {
        let objects = Browser::new(ui, owner);
        let root = Rc::new(RefCell::new(None));
        let grids = crate::app::grids::Editors::new(
            owner.clone(),
            objects.clone(),
            root.clone(),
            icons.clone(),
        );
        let defaults = crate::app::shell::layout::Defaults::new();
        let requests = ui.signal(Vec::new());
        let status = owner.borrow().editor_status(ui);
        let window_status = owner.borrow().editor_status(ui);
        let history = NavigationHistory::new(ui)?;
        let shown = Rc::default();
        let on_start = Rc::default();
        let on_place = Rc::default();
        let around = move |grids| Self {
            grids,
            icons: icons.clone(),
            defaults: defaults.clone(),
            requests: requests.clone(),
            objects: objects.clone(),
            root: root.clone(),
            status: status.clone(),
            window_status: window_status.clone(),
            history: history.clone(),
            shown: Rc::clone(&shown),
            on_start: Rc::clone(&on_start),
            on_place: Rc::clone(&on_place),
        };
        let nav = around(grids.clone());
        // The grids rebuild their toolbars themselves. They must not own the
        // navigation that owns them.
        let weak = Rc::downgrade(&grids);
        grids.navigate_with(move || weak.upgrade().map(&around));
        nav.visit(Editor::Patch)?;
        Ok(nav)
    }

    pub(in crate::app) fn visit(&self, editor: Editor) -> Result<(), RuntimeError> {
        let editor = self.location(editor)?;
        let label = if let Editor::Object(object) = editor {
            format!("{} · {}", editor.destination().1, object.label())
        } else {
            editor.destination().1.to_owned()
        };
        self.history
            .visit_with_icon(editor, label, editor.icon(&self.icons))?;
        self.remember()
    }

    fn location(&self, editor: Editor) -> Result<Editor, RuntimeError> {
        if let Editor::Preview(view) = editor
            && let Some(object) = self.objects.current(view)?
        {
            return Ok(Editor::Object(object));
        }
        Ok(editor)
    }
    /// Keeps the shown entry, and tells Start if it was opened just now.
    fn remember(&self) -> Result<(), RuntimeError> {
        let entry = self.history.current().get()?;
        let shown = entry.as_ref().map(|entry| entry.id());
        let moved = self.shown.replace(shown) != shown;
        let arrival = self.on_start.borrow().clone();
        match arrival {
            Some(arrival) if moved && entry.is_some_and(|e| *e.value() == Editor::Start) => {
                arrival()
            }
            _ => Ok(()),
        }
    }

    pub(in crate::app) fn open(
        &self,
        editor: Editor,
    ) -> impl FnMut(&mut EventContext) -> Result<(), RuntimeError> + 'static {
        let nav = self.clone();
        move |cx| {
            let nav = nav.clone();
            cx.defer(move |ui| nav.show(ui, editor, Visit::Open))?;
            Ok(())
        }
    }

    /// Where the links in a status line go.
    pub(in crate::app) fn places(&self) -> Follow {
        let nav = self.clone();
        Rc::new(move |cx, place| {
            let nav = nav.clone();
            cx.defer(move |ui| nav.show_place(ui, place))?;
            Ok(())
        })
    }

    pub(in crate::app) fn show_place(
        &self,
        ui: &mut Runtime,
        place: Place,
    ) -> Result<(), RuntimeError> {
        let snapshot = self.objects.owner.borrow().core.snapshot();
        let data = snapshot.document().data();
        // A message can be older than the latest edit.
        let held = match place {
            Place::Track(id) => data.tracks.iter().any(|entry| entry.id() == id),
            Place::Clip(id) => data.placements.iter().any(|entry| entry.id() == id),
            Place::Instrument(id) => data.instruments.iter().any(|entry| entry.id == id),
            Place::Return(id) => data.returns.iter().any(|entry| entry.id == id),
            Place::ModGrid(id) => data.mod_grids.iter().any(|entry| entry.data().id == id),
            Place::SampleMap(id) => data.sampling.maps().iter().any(|entry| entry.id() == id),
        };
        if !held {
            return (self.status).set("The link leads to something that was removed".into());
        }
        // The Arrangement has no rows in another meter.
        let rows = crate::app::arrangement::edit::regular_meter(&snapshot);
        let editor = match place {
            Place::Clip(id) => Editor::Object(Object::Placement(id)),
            Place::Return(id) => Editor::Object(Object::Return(id)),
            Place::ModGrid(id) => match self.objects.mod_grid(id) {
                Some(grid) => Editor::Object(grid),
                None => return self.status.set("The Mod Grid was removed".into()),
            },
            Place::Track(id) if !rows => Editor::Object(Object::Track(id)),
            Place::Track(_) => Editor::Preview(Workspace::Arrangement),
            Place::Instrument(_) => Editor::Patch,
            Place::SampleMap(_) => Editor::Preview(Workspace::Samples),
        };
        self.show(ui, editor, Visit::Open)?;
        match place {
            Place::Track(id) if rows => {
                self.objects.choose_track(id)?;
                return self.objects.reveal.set(Some(id));
            }
            Place::Clip(id) if rows => return self.objects.jump.set(Some(id)),
            _ => {}
        }
        let showing = self.on_place.borrow().clone();
        showing.map_or(Ok(()), |show| show(ui, place))
    }

    /// A toolbar button that opens another editor.
    pub(in crate::app) fn link(&self, editor: Editor) -> Element {
        let (key, title) = editor.destination();
        toolbar::action(
            &format!("open-{key}"),
            editor.icon(&self.icons),
            title,
            format!("Open {title}"),
            true,
            self.open(editor),
        )
    }

    /// How a Mod Grid's target shows its strips.
    pub(in crate::app) fn mixer_link(&self) -> crate::views::outline::MixerLink {
        let nav = self.clone();
        crate::views::outline::MixerLink {
            icon: self.icons.mixer.clone(),
            show: Rc::new(move |cx, channel| {
                let nav = nav.clone();
                cx.defer(move |ui| {
                    let editor = match channel {
                        MixChannel::Track(id) => Editor::Object(Object::Track(id)),
                        MixChannel::Return(id) => Editor::Object(Object::Return(id)),
                        MixChannel::Master => Editor::Object(Object::Master),
                    };
                    let visit = nav
                        .objects
                        .current(Workspace::Modulation)?
                        .map_or(Visit::Open, Visit::Follow);
                    nav.show(ui, editor, visit)
                })?;
                Ok(())
            }),
        }
    }

    pub(in crate::app) fn show(
        &self,
        ui: &mut Runtime,
        editor: Editor,
        visit: Visit,
    ) -> Result<(), RuntimeError> {
        let editor = self.location(editor)?;
        let (key, title) = editor.destination();
        let mut reveal = || -> Result<bool, RuntimeError> {
            let Some(root) = self.root.borrow().clone() else {
                return Ok(false);
            };
            let Some(tabs) = ui.find_descendant(&root, "views")? else {
                return Ok(false);
            };
            let Some(target) = ui.find(&tabs, &[key])? else {
                return Ok(false);
            };
            if ui.window_of(&target)? != pert_ui::host::HostIntegration::current_window(ui)
                && self.requests.get()?.len() >= Runtime::MAX_WINDOW_REQUESTS
            {
                return Err(pert_ui::ApplicationError::from(
                    "Studio is waiting for earlier window requests.".to_owned(),
                )
                .into());
            }
            let focus_key = match visit {
                Visit::Previous => Some("previous-object"),
                Visit::Open => None,
                Visit::Next | Visit::Follow(_) | Visit::Replay => Some("next-object"),
            };
            // The strip can be scrolled out of view.
            let strip = match editor {
                Editor::Object(Object::Master) => Some("master".to_owned()),
                Editor::Object(object) => StripId::of(object).map(StripId::key),
                _ => None,
            };
            let strip = match strip {
                Some(key) => ui.find_descendant(&target, &key)?,
                None => None,
            };
            let raised = match strip {
                Some(strip) => ui.reveal(&strip)?.activation().cloned(),
                None => None,
            };
            let outcome = if matches!(editor, Editor::Object(_))
                && let Some(key) = focus_key
                && let Some(button) = ui.find_descendant(&target, key)?
            {
                ui.reveal_and_focus(&button)?
            } else {
                ui.reveal(&target)?
            };
            if let Some(receipt) = outcome.activation().or(raised.as_ref()) {
                self.requests
                    .update(|requests| requests.push((Some(title), receipt.clone())))?;
            }
            Ok(outcome.is_revealed())
        };
        let message = match reveal() {
            Ok(true) => {
                // Visiting a source can truncate forward history. Commit both
                // ends of a link only after its destination is visible.
                if let Visit::Follow(source) = visit {
                    self.visit(Editor::Object(source))?;
                }
                if matches!(visit, Visit::Replay) {
                    self.remember()?;
                } else {
                    self.visit(editor)?;
                }
                self.window_status.set(Message::default())?;
                if let Editor::Object(object) = editor
                    && self.objects.select(object)?.is_none()
                {
                    return self.status.set(Message::warning(format!(
                        "{title} · The project object no longer exists. Choose another object."
                    )));
                }
                if let Editor::Object(object) = editor
                    && matches!(object.workspace(), Workspace::Notes | Workspace::Modulation)
                {
                    self.grids
                        .refresh(ui, object.workspace())
                        .map_err(crate::document::app_error)?;
                }
                return self.status.set(Message::default());
            }
            Ok(false) => format!("Could not show {title}. Check its window."),
            Err(error) => format!("Could not show {title}. {error}"),
        };
        // Both HistoryNavigator and the shortcuts move before revealing.
        if matches!(visit, Visit::Replay)
            && let Some(id) = self.shown.get()
            && self.history.go_to(id)?.is_none()
        {
            return self
                .status
                .set(Message::error(format!("{message} Previous visit expired.")));
        }
        self.status.set(Message::error(message))
    }

    pub(in crate::app) fn navigator(&self, ui: &Runtime) -> Result<Element, RuntimeError> {
        let nav = self.clone();
        Ok(
            HistoryNavigator::new(ui, self.history.clone(), move |cx, entry| {
                let (nav, entry) = (nav.clone(), entry.clone());
                cx.defer(move |ui| nav.show(ui, *entry.value(), Visit::Replay))?;
                Ok(())
            })?
            .key("navigator"),
        )
    }
}
