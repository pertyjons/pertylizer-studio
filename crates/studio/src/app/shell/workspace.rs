//! Editor registration and per-document navigation. A visit can also reveal a detached tab.
use crate::app::{
    SongOwner,
    mixer::strips::StripId,
    objects::{Browser, Object},
    preview::Workspace,
};
use crate::components::toolbar;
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
        Editor::Start.tab(&nav.icons, start(nav)?),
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

/// The Start page: what each editor is for, and a way into it.
fn start(nav: &Navigation) -> Result<Element, RuntimeError> {
    let editors = [
        (Editor::Patch, "Build an instrument from modules and cables"),
        (
            Editor::Preview(Workspace::Patterns),
            "Write notes in a piano roll or tracker",
        ),
        (
            Editor::Preview(Workspace::Arrangement),
            "Place patterns on tracks to make a song",
        ),
        (
            Editor::Preview(Workspace::Mixer),
            "Balance the tracks and the master",
        ),
        (
            Editor::Preview(Workspace::Notes),
            "Process a pattern's notes with modules",
        ),
        (
            Editor::Preview(Workspace::Modulation),
            "Modulate the project with modules",
        ),
        (
            Editor::Preview(Workspace::Samples),
            "Import samples and map them to keys",
        ),
        (
            Editor::Preview(Workspace::Analyze),
            "Inspect waveform, spectrum and levels",
        ),
    ];
    let rows = editors.into_iter().map(|(editor, purpose)| {
        let (key, title) = editor.destination();
        let open = Link::new(title, nav.open(editor)).leading_icon(editor.icon(&nav.icons));
        [
            Row::new([toolbar::explained(
                &format!("start-{key}"),
                open,
                format!("Open {title}"),
            )])
            .key(format!("link-{key}")),
            Label::new(purpose)
                .color_role(pert_ui::ColorRole::Muted)
                .key(format!("purpose-{key}")),
        ]
    });
    let editors = pert_ui::Grid::new(
        [pert_ui::Track::CONTENT, pert_ui::Track::CONTENT],
        rows.flatten(),
    )?
    .gap(12);
    let page = Column::new([
        Label::new("Pertylizer Studio")
            .style(pert_ui::TextStyle::Heading)
            .key("title"),
        editors.key("editors"),
        Label::new(
            "Open and save projects from the File menu.\nDrag a tab out to give it its own window. Close the window to put it back.",
        )
        .color_role(pert_ui::ColorRole::Muted)
        .key("tips"),
    ])
    .gap(20)
    .key("page");
    Ok(pert_ui::ScrollArea::new(pert_ui::Container::page(page).key("inset")).key("welcome"))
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
    pub(in crate::app) status: Signal<String>,
    pub(in crate::app) window_status: Signal<String>,
    pub(in crate::app) history: NavigationHistory<Editor>,
    shown: Rc<std::cell::Cell<Option<pert_ui::HistoryEntryId>>>,
}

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
        let status = ui.signal(String::new());
        let window_status = ui.signal(String::new());
        let history = NavigationHistory::new(ui)?;
        let shown = Rc::default();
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
    fn remember(&self) -> Result<(), RuntimeError> {
        self.shown
            .set(self.history.current().get()?.map(|entry| entry.id()));
        Ok(())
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
                        MixChannel::Master => Editor::Preview(Workspace::Mixer),
                    };
                    let visit = nav
                        .objects
                        .current(Workspace::Modulation)?
                        .map_or(Visit::Open, Visit::Follow);
                    nav.show_channel(ui, editor, visit, Some(channel))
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
        self.show_channel(ui, editor, visit, None)
    }

    fn show_channel(
        &self,
        ui: &mut Runtime,
        editor: Editor,
        visit: Visit,
        channel: Option<MixChannel>,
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
            let strip = match (channel, editor) {
                (Some(MixChannel::Master), _) => Some("master".to_owned()),
                (_, Editor::Object(object)) => StripId::of(object).map(StripId::key),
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
                self.window_status.set(String::new())?;
                if let Editor::Object(object) = editor
                    && self.objects.select(object)?.is_none()
                {
                    return self.status.set(format!(
                        "{title} · The project object no longer exists. Choose another object."
                    ));
                }
                if let Editor::Object(object) = editor
                    && matches!(object.workspace(), Workspace::Notes | Workspace::Modulation)
                {
                    self.grids
                        .refresh(ui, object.workspace())
                        .map_err(crate::document::app_error)?;
                }
                return self.status.set(String::new());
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
                .set(format!("{message} Previous visit expired."));
        }
        self.status.set(message)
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
