//! Mounts a document, its session and its views, and replaces an open document.
use super::*;
use crate::{components::status::Place, console::Level};

/// What Studio shows first.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FirstView {
    Start,
    Patch,
    Tracker,
}

pub(crate) fn mount(ui: &mut Runtime) -> Result<WidgetId, RuntimeError> {
    let song = crate::song::Song::open().map_err(pert_ui::ApplicationError::from)?;
    mount_workspace(ui, song)
}

pub(crate) fn mount_workspace(
    ui: &mut Runtime,
    song: crate::song::Song,
) -> Result<WidgetId, RuntimeError> {
    mount_document(ui, song, None, None, "studio".into())
}

#[cfg(test)]
pub(crate) fn mount_tracker_lab(
    ui: &mut Runtime,
    song: crate::song::Song,
    endpoint: Option<Rc<crate::mcp::Endpoint>>,
) -> Result<WidgetId, RuntimeError> {
    let commands = commands::Commands::new(ui)?;
    mount_startup(ui, song, None, endpoint, FirstView::Tracker, commands)
}

pub(crate) fn mount_native(
    ui: &mut Runtime,
    song: crate::song::Song,
    path: Option<PathBuf>,
    endpoint: Option<Rc<crate::mcp::Endpoint>>,
    view: FirstView,
    lab: bool,
) -> Result<Rc<preferences::Preferences>, RuntimeError> {
    let commands = commands::Commands::new(ui)?;
    let preferences = commands.preferences.clone();
    preferences.load(ui, lab);
    mount_startup(ui, song, path, endpoint, view, commands)?;
    Ok(preferences)
}

/// Mounts a lab for automation.
#[cfg(target_os = "linux")]
pub(crate) fn mount_automated(
    ui: &mut Runtime,
    song: crate::song::Song,
    path: Option<PathBuf>,
    view: FirstView,
) -> Result<(Automation, Rc<preferences::Preferences>), RuntimeError> {
    let commands = commands::Commands::new(ui)?;
    let preferences = commands.preferences.clone();
    preferences.load(ui, true);
    mount_startup(ui, song, path, None, view, commands.clone())?;
    Ok((Automation::new(commands), preferences))
}

fn mount_startup(
    ui: &mut Runtime,
    song: crate::song::Song,
    path: Option<PathBuf>,
    endpoint: Option<Rc<crate::mcp::Endpoint>>,
    view: FirstView,
    commands: commands::Commands,
) -> Result<WidgetId, RuntimeError> {
    let root = mount_with_commands(
        ui,
        Rc::new(std::cell::RefCell::new(song)),
        path,
        endpoint,
        "studio".into(),
        commands.clone(),
        None,
    )?;
    let session = commands.session()?;
    let editor = match view {
        FirstView::Patch => return Ok(root),
        FirstView::Start => workspace::Editor::Start,
        FirstView::Tracker => {
            session.pattern_tracker.set(true)?;
            workspace::Editor::Preview(preview::Workspace::Patterns)
        }
    };
    session.nav.show(ui, editor, workspace::Visit::Open)?;
    Ok(root)
}

pub(crate) fn mount_document(
    ui: &mut Runtime,
    song: crate::song::Song,
    path: Option<PathBuf>,
    endpoint: Option<Rc<crate::mcp::Endpoint>>,
    root_key: String,
) -> Result<WidgetId, RuntimeError> {
    let commands = commands::Commands::new(ui)?;
    mount_with_commands(
        ui,
        Rc::new(std::cell::RefCell::new(song)),
        path,
        endpoint,
        root_key,
        commands,
        None,
    )
}

pub(super) fn mount_with_commands(
    ui: &mut Runtime,
    owner: SongOwner,
    path: Option<PathBuf>,
    endpoint: Option<Rc<crate::mcp::Endpoint>>,
    root_key: String,
    commands: commands::Commands,
    previous: Option<(&WidgetId, crate::document::CloseDocument)>,
) -> Result<WidgetId, RuntimeError> {
    let file_status = commands.console.status(ui, crate::console::Source::Project);
    owner.borrow_mut().core.status = Some(file_status.clone());
    let history_warning = commands
        .console
        .status(ui, crate::console::Source::History)
        .with_level(Level::Warning);
    owner.borrow_mut().history_warning = Some(history_warning.clone());
    let nav = workspace::Navigation::new(ui, &owner, commands.icons.clone())?;
    let audition = playback::Controller::with_output(
        ui,
        owner.borrow().core.snapshot(),
        commands.preferences.audio.clone(),
        &commands.console,
    )?;
    owner.borrow_mut().dial_preview = Some(audition.dial_preview());
    let patch = patch::build(
        ui,
        &owner,
        &nav,
        crate::app::analyze::monitor::cards(&audition, &nav),
    )?;
    let recorder = record::Recorder::new(
        ui,
        &owner,
        &audition,
        nav.objects.pattern()?,
        patch.instruments.target(),
    )?;
    let opener = files::Opener::new(
        ui,
        owner.clone(),
        nav.root.clone(),
        file_status.clone(),
        endpoint.clone(),
        commands.clone(),
    );
    let session = Rc::new(Session {
        samples: samples::Editor::new(
            ui,
            owner.clone(),
            nav.clone(),
            audition.clone(),
            patch.instruments.target(),
        ),
        pattern_tracker: ui.signal(false),
        pattern_panels: pert_ui::ToolWindowController::new(),
        pattern_lane: ui.signal(None),
        copied_lane: ui.signal(None),
        mixer: mixer::Mixer::new(ui, &owner).map_err(crate::document::app_error)?,
        audition,
        tempo: ui.signal(tempo(&owner.borrow().core.snapshot())),
        bars: ui.signal(bars(&owner.borrow().core.snapshot())),
        recorder,
        owner: owner.clone(),
        projection: patch.projection,
        instruments: patch.instruments,
        nav,
        opener,
        palette: pert_ui::CommandPaletteController::new(ui),
    });
    // Links from a status line. The session owns the navigation, so it is not held here.
    let canvases = Rc::downgrade(&session.projection);
    let samples = Rc::downgrade(&session.samples);
    let show_place: workspace::Showing = Rc::new(move |ui, place| match place {
        Place::Instrument(id) => canvases
            .upgrade()
            .map_or(Ok(()), |c| c.choose_instrument(id)),
        Place::SampleMap(id) => samples.upgrade().map_or(Ok(()), |s| s.show_map(ui, id)),
        _ => Ok(()),
    });
    session.nav.on_place.replace(Some(show_place));
    let mut live = crate::views::module::Live::default();
    let view = crate::views::module::project_parameters(ui, &owner, &mut live)?;
    let parameters = pert_ui::Container::new(Retained::new(view, live).key("other-graphs"))
        .padding(crate::components::panels::INSET)
        .key("parameter-host");

    let song = owner.borrow();
    let snapshot = song.core.snapshot();
    let tabs = workspace::tabs(ui, &session, patch.view, parameters)?;
    let (mut level, mut initial_status) = if snapshot.document().data().placements.is_empty() {
        (Level::Info, "The arrangement is empty".to_owned())
    } else {
        match perty_render::owned_patch::jobs::inspect_arrangement(
            &snapshot,
            perty_core::units::DeviceSampleRate::DVD_QUALITY,
        ) {
            Ok(Some(missing)) => (Level::Warning, missing),
            Ok(None) => (Level::Info, "Arrangement ready for WAV export".to_owned()),
            Err(reason) => {
                eprintln!("[studio] arrangement inspection failed: {reason}");
                (Level::Warning, format!("Editing only · {reason}"))
            }
        }
    };
    if previous.is_none() && song.core.workspace.has_recovery() {
        match song.core.workspace.find_recovery() {
            Ok(message) if song.core.workspace.offer().is_some() => {
                level = Level::Warning;
                initial_status.push_str(&format!(
                    " · {message} · Answer on Start or in File → Recovery"
                ))
            }
            Err(error) => {
                level = Level::Error;
                initial_status.push_str(&format!(" · Recovery discovery: {error}"));
            }
            _ => {}
        }
    }
    session.opener.follow_offer()?;
    file_status.at(level, initial_status)?;
    let recovery_status = commands
        .console
        .status(ui, crate::console::Source::Recovery);

    drop(song);
    let mcp_document = endpoint
        .as_ref()
        .map(|_| crate::mcp::OpenDocument::new(owner.clone()));
    let files = files::Files::new(
        ui,
        owner.clone(),
        path,
        file_status.clone(),
        recovery_status.clone(),
        mcp_document.clone(),
    )?;
    let mut file_items = files.menu(&session.opener);
    if owner.borrow().core.workspace.has_recovery() {
        file_items.push(files::recovery::menu(&owner, &session.opener, &file_status));
    }

    let messages = shell::Messages {
        file_status: file_status.binding(),
        history_warning: history_warning.binding(),
        recovery_status: recovery_status.binding(),
    };
    let content = shell::build(ui, &session, &commands, tabs, file_items, messages)?;
    let element = files.wrap(ui, content, session.clone(), root_key)?;
    let prior = previous.as_ref().map(|(root, _)| layout::capture(ui, root));
    let root = ui.mount_tree(element)?;
    let mut warning = None;
    if let Some((previous, close)) = previous {
        let retirement = ui
            .children(previous)
            .and_then(|_| close.finish().map_err(crate::document::app_error));
        match retirement {
            Err(error) => {
                if let Err(rollback) = ui.unmount(&root) {
                    return Err(pert_ui::ApplicationError::from(format!(
                        "Retirement failed ({error}). Candidate view cleanup failed ({rollback})."
                    ))
                    .into());
                }
                return Err(error);
            }
            Ok(cleanup) => {
                warning = cleanup;
                if let Err(error) = ui.unmount(previous) {
                    warning = Some(format!(
                        "Previous document closed. Its view could not be removed ({error}). {}",
                        warning.unwrap_or_default()
                    ));
                }
            }
        }
    }
    if let Err(error) = session.nav.defaults.mount(ui, &root, prior) {
        let detail = format!("Could not restore the full panel layout. {error}");
        warning = Some(match warning {
            Some(previous) => format!("{previous} {detail}"),
            None => detail,
        });
    }
    let revision = patch.revision;
    let selections = session.nav.objects.observer(session.nav.status.clone());
    let mixer = Rc::downgrade(&session.mixer);
    let audition = Rc::downgrade(&session.audition);
    let projection = Rc::downgrade(&session.projection);
    let recorder = Rc::downgrade(&session.recorder);
    let (shown_tempo, shown_bars) = (session.tempo.clone(), session.bars.clone());
    owner.borrow_mut().core.projection = Some(Box::new(move |snapshot| {
        let cancelled = audition
            .upgrade()
            .map(|controller| controller.changed(snapshot))
            .transpose();
        let previewed = recorder.upgrade().map_or(Ok(()), |r| r.follow(snapshot));
        let refreshed = selections(snapshot);
        let mixed = mixer.upgrade().map_or(Ok(()), |m| m.follow(snapshot));
        let followed = projection
            .upgrade()
            .map_or(Ok(()), |palette| palette.follow(snapshot));
        let timed = shown_tempo.set(tempo(snapshot));
        let barred = shown_bars.set(bars(snapshot));
        revision.set(snapshot.revision().ordinal())?;
        cancelled?;
        previewed?;
        followed?;
        mixed?;
        timed?;
        barred?;
        refreshed
    }));
    commands.attach(&session);
    if let (Some(endpoint), Some(mcp_document)) = (&endpoint, &mcp_document) {
        endpoint.attach(mcp_document);
    }
    session.nav.root.replace(Some(root.clone()));
    if let Err(error) = session.opener.opened() {
        eprintln!("[studio] The project is not listed among the recent ones: {error}");
    }
    owner
        .borrow()
        .core
        .workspace
        .set_feedback(file_status.clone());
    if let Some(warning) = warning
        && let Err(error) = file_status.at(Level::Warning, warning.clone())
    {
        eprintln!("Studio document replacement: {warning}. Status update failed: {error}");
    }
    Ok(root)
}

fn tempo(snapshot: &perty_project::authoring::revision::ProjectSnapshot) -> f64 {
    let transport = &snapshot.document().data().transport;
    transport.start_tempo().as_f64()
}

fn bars(
    snapshot: &perty_project::authoring::revision::ProjectSnapshot,
) -> perty_project::transport::SongBars {
    snapshot.document().data().transport.bars()
}

/// Keeps the bindings behind a view for as long as the view is mounted.
pub(super) struct Retained {
    pub(super) child: Vec<Element>,
    pub(super) _live: crate::views::module::Live,
}

impl Retained {
    pub(super) fn new(child: Element, live: crate::views::module::Live) -> Self {
        Self {
            child: vec![child],
            _live: live,
        }
    }
}

impl pert_ui::component::Component for Retained {
    fn take_children(&mut self) -> Vec<Element> {
        std::mem::take(&mut self.child)
    }
    fn update(&mut self, _: &mut pert_ui::component::UpdateContext) -> Result<(), RuntimeError> {
        Ok(())
    }
    fn measure(
        &self,
        cx: &pert_ui::component::MeasureContext<'_>,
        space: pert_ui::component::Constraints,
    ) -> Result<Size, RuntimeError> {
        cx.measure(0, space)
    }
    fn arrange(
        &self,
        cx: &mut pert_ui::component::ArrangeContext<'_>,
        size: Size,
    ) -> Result<(), RuntimeError> {
        cx.place(0, pert_ui::Rect::from_size(size))
    }
}

pub(crate) fn capture(file: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut ui = Runtime::with_fonts(pert_ui::system_fonts());
    ui.set_viewport(Viewport::new(1280.0, 820.0, 1.0)?)?;
    mount(&mut ui)?;
    Driver::new(&mut ui).settle()?;
    ui.set_capture_support(true);
    let pending = ui.request_capture(CaptureRequest::new(CaptureTarget::window(
        &ui.primary_window(),
    )));
    Driver::new(&mut ui).settle()?;
    CpuRenderer::new().serve_captures(&mut ui);
    let capture = pending.try_reply()?.value?;
    std::fs::write(file, capture.image.encode_png())?;
    Ok(())
}
