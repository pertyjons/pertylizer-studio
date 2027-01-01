use crate::app::{
    commands, mount_with_commands,
    preview::Workspace,
    workspace::{Editor, Visit},
    *,
};
use pert_ui::testing::Driver;

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct Start {
    ui: Runtime,
    page: WidgetId,
    session: Rc<Session>,
    commands: commands::Commands,
}

impl Start {
    fn mount() -> Result<Self, Box<dyn std::error::Error>> {
        Self::with(
            crate::song::Song::note_fx_lab().map_err(crate::document::app_error)?,
            None,
        )
    }

    fn with(
        song: crate::song::Song,
        path: Option<PathBuf>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let mut ui = crate::test_runtime();
        ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
        let commands = commands::Commands::new(&mut ui)?;
        let root = mount_with_commands(
            &mut ui,
            Rc::new(std::cell::RefCell::new(song)),
            path,
            None,
            "start-test".into(),
            commands.clone(),
            None,
        )?;
        let session = commands.session()?;
        let page = ui.find_descendant(&root, "start-layout")?.ok_or("start")?;
        let mut start = Self {
            ui,
            page,
            session,
            commands,
        };
        start.show(Editor::Start)?;
        Ok(start)
    }

    fn show(&mut self, editor: Editor) -> TestResult {
        self.session.nav.show(&mut self.ui, editor, Visit::Open)?;
        Driver::new(&mut self.ui).settle()?;
        Ok(())
    }

    fn click(&mut self, key: &str) -> TestResult {
        let target = self.ui.find_descendant(&self.page, key)?.ok_or("target")?;
        self.ui.reveal(&target)?;
        let mut driver = Driver::new(&mut self.ui);
        driver.settle()?;
        driver.click(&target)?;
        driver.settle()?;
        Ok(())
    }

    fn has(&self, key: &str) -> Result<bool, RuntimeError> {
        Ok(self.ui.find_descendant(&self.page, key)?.is_some())
    }

    /// Follows the document that replaced the one shown so far.
    fn reopened(&mut self) -> TestResult {
        self.session = self.commands.session()?;
        let root = self.session.nav.root.borrow().clone().ok_or("root")?;
        let page = self.ui.find_descendant(&root, "start-layout")?;
        self.page = page.ok_or("start")?;
        self.show(Editor::Start)
    }

    /// The titles of the recent projects from top to bottom.
    fn recent(&self) -> Result<Vec<String>, RuntimeError> {
        let projects = self.commands.preferences.recent.projects().get()?;
        Ok(projects.iter().map(|project| project.title()).collect())
    }

    /// The keys of the instrument rows from top to bottom.
    fn rows(&self) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        let list = self.ui.find_descendant(&self.page, "instrument-rows")?;
        let rows = self.ui.children(&list.ok_or("list")?)?;
        Ok(rows
            .iter()
            .map(|row| self.ui.key(row).map(str::to_owned))
            .collect::<Result<_, _>>()?)
    }

    fn text(&mut self, key: &str) -> Result<Option<String>, Box<dyn std::error::Error>> {
        let label = self.ui.find_descendant(&self.page, key)?.ok_or("label")?;
        let shown = Driver::new(&mut self.ui).semantics(&label)?;
        // A name that can be edited is the value of its field.
        Ok(match shown.value {
            Some(pert_ui::SemanticValue::Text(text)) => Some(text),
            _ => shown.name,
        })
    }
}

#[test]
fn a_chosen_instrument_rises_when_start_opens_again() -> TestResult {
    let mut start = Start::mount()?;
    let before = start.rows()?;
    assert!(before.len() > 2, "{before:?}");
    let last = before.last().ok_or("last")?.clone();
    start.click(&last)?;
    let id = start.session.instruments.chosen().get()?.ok_or("chosen")?;
    assert_eq!(last, format!("start-instrument-{}", id.as_u64()));
    assert_eq!(start.rows()?, before, "a click must not move the rows");
    start.show(Editor::Start)?;
    assert_eq!(start.rows()?, before, "Start was already open");
    start
        .session
        .nav
        .show(&mut start.ui, Editor::Start, Visit::Replay)?;
    Driver::new(&mut start.ui).settle()?;
    assert_eq!(start.rows()?, before, "Start was already open");
    start.show(Editor::Preview(Workspace::Mixer))?;
    start.show(Editor::Start)?;
    let after = start.rows()?;
    assert_eq!(after.first(), Some(&last));
    assert_eq!(after.len(), before.len());
    Ok(())
}

#[test]
fn details_follow_the_instrument_and_open_it() -> TestResult {
    let mut start = Start::mount()?;
    let snapshot = start.session.owner.borrow().core.snapshot();
    let data = snapshot.document().data();
    assert_eq!(
        start.text("project-name")?.as_deref(),
        Some(data.metadata.name.as_str())
    );
    let other = data.instruments.last().ok_or("instrument")?;
    start.click(&format!("start-instrument-{}", other.id.as_u64()))?;
    assert_eq!(
        start.text("instrument-name")?.as_deref(),
        Some(other.name.as_str())
    );
    start.click("open-instrument")?;
    let entry = start.session.nav.history.current().get()?.ok_or("visit")?;
    assert_eq!(*entry.value(), Editor::Patch);
    let shown = start.session.projection.active.get()?;
    assert_eq!(shown, Some(crate::app::context::Instruments::key(other.id)));
    Ok(())
}

/// Two saved projects, of which the first is open.
fn two_projects(dir: &std::path::Path) -> Result<Start, Box<dyn std::error::Error>> {
    use crate::{app::files::recent::Summary, song::Song};
    let path = |name: &str| dir.join(format!("{name}.ptz.zip"));
    for (name, song) in [
        ("First", Song::note_fx_lab as fn() -> _),
        ("Second", Song::connection_lab),
    ] {
        let song: Song = song().map_err(crate::document::app_error)?;
        let _saved = song
            .save_native(&path(name))
            .map_err(crate::document::app_error)?;
    }
    let first = Song::open_native(&path("First")).map_err(crate::document::app_error)?;
    let mut start = Start::with(first, Some(path("First")))?;
    assert_eq!(start.recent()?, ["First"]);
    let second = Song::open_native(&path("Second")).map_err(crate::document::app_error)?;
    let summary = Summary::of(second.core.snapshot().document().data());
    let recent = &start.commands.preferences.recent;
    recent.record(path("Second"), summary)?;
    Driver::new(&mut start.ui).settle()?;
    Ok(start)
}

#[test]
fn a_recent_project_opens_from_its_details() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mut start = two_projects(dir.path())?;
    start.click("recent-1")?;
    assert!(!start.has("open-project")?, "the open project");
    start.click("recent-0")?;
    let name = start.text("project-name")?;
    assert_eq!(name.as_deref(), Some("Connection lab"));
    start.click("open-project")?;
    start.reopened()?;
    let active = start.session.owner.borrow().core.active_path();
    let active = active.map_err(crate::document::app_error)?;
    assert_eq!(active, Some(dir.path().join("Second.ptz.zip")));
    assert_eq!(start.recent()?, ["Second", "First"]);
    // An instrument takes the details back from a project.
    start.click("recent-1")?;
    assert!(start.has("open-project")?);
    let row = start.rows()?.first().ok_or("row")?.clone();
    start.click(&row)?;
    assert!(start.has("open-instrument")? && !start.has("open-project")?);
    Ok(())
}

/// Changes the open project without saving it.
fn edit(start: &Start) -> TestResult {
    use perty_project::authoring::operations::{EditorEdit, ProjectOperation};
    let instrument = start.session.instruments.chosen().get()?.ok_or("chosen")?;
    let owner = &start.session.owner;
    owner
        .borrow_mut()
        .apply(ProjectOperation::Editor(EditorEdit::SetFocusedInstrument(
            Some(instrument),
        )))
        .map_err(crate::document::app_error)?;
    let dirty = owner.borrow().has_unsaved_changes();
    assert!(dirty.map_err(crate::document::app_error)?);
    Ok(())
}

impl Start {
    fn question(&self, part: &str) -> Result<Option<WidgetId>, Box<dyn std::error::Error>> {
        let root = self.session.nav.root.borrow().clone().ok_or("root")?;
        let question = self.ui.find_descendant(&root, "unsaved-question")?;
        let confirmation = self
            .ui
            .find_descendant(&question.ok_or("question")?, "confirmation")?;
        Ok(confirmation.map_or(Ok(None), |id| self.ui.find_exposed_part(&id, part))?)
    }

    fn answer(&mut self, part: &str) -> TestResult {
        let button = self.question(part)?.ok_or("Studio did not ask")?;
        let mut driver = Driver::new(&mut self.ui);
        driver.click(&button)?;
        driver.settle()?;
        Ok(())
    }

    fn replaced(&self) -> Result<bool, RuntimeError> {
        Ok(!Rc::ptr_eq(&self.commands.session()?, &self.session))
    }

    fn active(&self) -> Result<Option<PathBuf>, RuntimeError> {
        let active = self.session.owner.borrow().core.active_path();
        active.map_err(crate::document::app_error)
    }
}

#[test]
fn unsaved_edits_are_kept_until_the_user_discards_them() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mut start = two_projects(dir.path())?;
    edit(&start)?;
    start.click("recent-0")?;
    start.click("open-project")?;
    assert!(!start.replaced()?);
    start.answer("cancel")?;
    assert!(!start.replaced()?);
    start.click("open-project")?;
    start.answer("accept")?;
    assert!(start.replaced()?);
    start.reopened()?;
    assert_eq!(start.active()?, Some(dir.path().join("Second.ptz.zip")));
    Ok(())
}

#[test]
fn an_edit_made_during_the_question_is_not_discarded() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mut start = two_projects(dir.path())?;
    edit(&start)?;
    start.click("recent-0")?;
    start.click("open-project")?;
    let before = start.session.opener.revision();
    let song = rename(&start)?;
    assert_ne!(song, before);
    start.answer("accept")?;
    assert!(!start.replaced()?);
    Ok(())
}

/// Another edit, as an MCP client could make it.
fn rename(
    start: &Start,
) -> Result<perty_project::authoring::revision::ProjectRevision, Box<dyn std::error::Error>> {
    use perty_project::authoring::operations::{EditorEdit, ProjectOperation};
    start
        .session
        .owner
        .borrow_mut()
        .apply(ProjectOperation::Editor(EditorEdit::SetFocusedInstrument(
            None,
        )))
        .map_err(crate::document::app_error)?;
    Ok(start.session.opener.revision())
}

#[test]
fn a_double_click_in_file_open_asks_about_unsaved_edits() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mut start = two_projects(dir.path())?;
    edit(&start)?;
    let root = start.session.nav.root.borrow().clone().ok_or("root")?;
    crate::test_files::open_listed(&mut start.ui, &root, true).map_err(|e| e.to_string())?;
    assert!(!start.replaced()?);
    start.answer("accept")?;
    assert!(start.replaced()?);
    Ok(())
}

#[test]
fn script_text_that_is_not_applied_is_asked_about() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mut start = two_projects(dir.path())?;
    let snapshot = start.session.owner.borrow().core.snapshot();
    let instrument = snapshot.document().data().instruments.first();
    let node = instrument.ok_or("instrument")?.patch.graph.nodes[0].id;
    let draft = (start.session.owner.borrow().note_drafts).open(&start.ui, node, "saved")?;
    start.click("recent-0")?;
    draft.text.set("changed".into())?;
    start.click("open-project")?;
    assert!(!start.replaced()?);
    start.answer("cancel")?;
    // Text written during the question is not discarded by its answer.
    start.click("open-project")?;
    draft.text.set("changed again".into())?;
    start.answer("accept")?;
    assert!(!start.replaced()?);
    draft.text.set("saved".into())?;
    start.click("open-project")?;
    assert!(start.replaced()?);
    Ok(())
}

#[test]
fn a_missing_project_stays_closed_and_can_be_removed() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mut start = two_projects(dir.path())?;
    std::fs::remove_file(dir.path().join("Second.ptz.zip"))?;
    start.click("recent-0")?;
    start.click("open-project")?;
    assert!(!start.replaced()?);
    assert_eq!(start.active()?, Some(dir.path().join("First.ptz.zip")));
    start.click("forget-project")?;
    assert_eq!(start.recent()?, ["First"]);
    assert!(start.has("open-instrument")?);
    Ok(())
}

#[test]
fn back_to_start_also_puts_the_chosen_instrument_first() -> TestResult {
    let mut start = Start::mount()?;
    let last = start.rows()?.last().ok_or("last")?.clone();
    start.click(&last)?;
    start.show(Editor::Preview(Workspace::Mixer))?;
    let nav = start.session.nav.clone();
    let entry = nav.history.back()?.ok_or("Start")?;
    nav.show(&mut start.ui, *entry.value(), Visit::Replay)?;
    Driver::new(&mut start.ui).settle()?;
    assert_eq!(start.rows()?.first(), Some(&last));
    Ok(())
}

#[test]
fn recovered_edits_do_not_describe_the_file_in_the_list() -> TestResult {
    use crate::song::Song;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("First.ptz.zip");
    let open = || Song::open_native(&path).map_err(crate::document::app_error);
    let song = Song::note_fx_lab().map_err(crate::document::app_error)?;
    let _saved = song
        .save_native(&path)
        .map_err(crate::document::app_error)?;
    let clean = Start::with(open()?, Some(path.clone()))?;
    assert_eq!(clean.recent()?, ["First"]);
    let mut song = open()?;
    song.apply(
        perty_project::authoring::operations::ProjectOperation::Editor(
            perty_project::authoring::operations::EditorEdit::SetFocusedInstrument(None),
        ),
    )
    .map_err(crate::document::app_error)?;
    assert!(
        song.has_unsaved_changes()
            .map_err(crate::document::app_error)?
    );
    let recovered = Start::with(song, Some(path.clone()))?;
    assert!(recovered.recent()?.is_empty());
    Ok(())
}

#[test]
fn the_song_is_renamed_in_its_details_and_undo_restores_the_name() -> TestResult {
    let mut start = Start::mount()?;
    let name = |start: &Start| {
        let snapshot = start.session.owner.borrow().core.snapshot();
        snapshot.document().data().metadata.name.clone()
    };
    let before = name(&start);
    let field = start.ui.find_descendant(&start.page, "project-name")?;
    let field = field.ok_or("name")?;
    start.ui.reveal(&field)?;
    start
        .ui
        .text_command(&field, pert_ui::TextCommand::BeginEdit)?;
    Driver::new(&mut start.ui).settle()?;
    start
        .ui
        .text_command(&field, pert_ui::TextCommand::SelectAll)?;
    start.ui.text_input(" New song ")?;
    start
        .ui
        .key_input(pert_ui::KeyCode::Enter, pert_ui::KeyAction::Press)?;
    Driver::new(&mut start.ui).settle()?;
    assert_eq!(name(&start), "New song");
    assert_eq!(start.text("project-name")?.as_deref(), Some("New song"));
    let revision = start
        .session
        .owner
        .borrow()
        .core
        .snapshot()
        .revision()
        .expected();
    start
        .session
        .owner
        .borrow_mut()
        .core
        .change_history(
            revision,
            perty_project::authoring::operations::HistoryDirection::Undo,
        )
        .map_err(crate::document::app_error)?;
    Driver::new(&mut start.ui).settle()?;
    assert_eq!(name(&start), before);
    assert_eq!(start.text("project-name")?, Some(before));
    Ok(())
}

fn opened(start: &Start) -> String {
    let snapshot = start.session.owner.borrow().core.snapshot();
    snapshot.document().data().metadata.name.clone()
}

#[test]
fn a_new_project_replaces_the_open_one_after_a_question() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mut start = two_projects(dir.path())?;
    edit(&start)?;
    start.click("new-project")?;
    start.answer("cancel")?;
    assert!(!start.replaced()?);
    start.click("new-project")?;
    start.answer("accept")?;
    assert!(start.replaced()?);
    start.reopened()?;
    assert_eq!((opened(&start).as_str(), start.active()?), ("", None));
    assert_eq!(start.recent()?, ["Second", "First"]);
    // A new project that is left unchanged is not asked about.
    start.click("new-project")?;
    assert!(start.replaced()?);
    Ok(())
}

#[test]
fn an_example_opens_as_a_copy_without_a_file() -> TestResult {
    let mut start = Start::mount()?;
    let menu = start.ui.find_descendant(&start.page, "examples")?;
    let menu = menu.ok_or("menu")?;
    let mut driver = Driver::new(&mut start.ui);
    let trigger = driver.exposed_part(&menu, "trigger")?;
    let items = driver.exposed_part(&menu, "items")?;
    driver.click(&trigger)?;
    driver.click_item(&items, 0)?;
    driver.settle()?;
    assert!(start.replaced()?);
    start.reopened()?;
    assert_eq!(opened(&start), "Escape from Stockholm");
    assert_eq!(start.active()?, None);
    assert!(start.recent()?.is_empty());
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod recovery {
    use super::*;
    use crate::{
        document::{Error, Workspace},
        song::Song,
    };
    use perty_project::authoring::{operations::ProjectOperation, save::SaveIntent};

    /// A session that ended with unsaved work in each of the named projects.
    fn lost(dir: &std::path::Path, names: &[&str]) -> Result<(), Error> {
        for name in names {
            let path = dir.join(format!("{name}.ptz.zip"));
            let _saved = Song::connection_lab()?.save_native(&path)?;
            let mut song = Song::open_in(&path, &Workspace::in_folder(dir.join("recovery"))?)?;
            song.apply(ProjectOperation::SetSongName((*name).to_owned()))?;
            let revision = song.core.snapshot().revision().expected();
            let _copy = song.core.save(revision, SaveIntent::Autosave)?;
        }
        Ok(())
    }

    fn started(dir: &std::path::Path) -> Result<Start, Box<dyn std::error::Error>> {
        let song = || -> Result<Song, Error> {
            let workspace = Workspace::in_folder(dir.join("recovery"))?;
            Song::from_document(workspace.detached(crate::app::new_project()?)?)
        };
        Start::with(song().map_err(crate::document::app_error)?, None)
    }

    /// The project that Start offers.
    fn offered(start: &Start) -> Result<Option<String>, RuntimeError> {
        let offer = start.session.opener.offer().get()?;
        assert_eq!(start.has("offer")?, offer.is_some());
        Ok(offer.and_then(|offer| offer.name))
    }

    #[test]
    fn lost_work_is_offered_and_opens_as_its_own_project() -> TestResult {
        let dir = tempfile::tempdir()?;
        lost(dir.path(), &["Lost"]).map_err(|e| e.to_string())?;
        let mut start = started(dir.path())?;
        assert_eq!(offered(&start)?.as_deref(), Some("Lost"));
        start.click("recover")?;
        assert!(start.replaced()?);
        start.reopened()?;
        assert_eq!(opened(&start), "Lost");
        assert_eq!(start.active()?, Some(dir.path().join("Lost.ptz.zip")));
        assert_eq!(offered(&start)?, None);
        Ok(())
    }

    #[test]
    fn work_whose_file_has_changed_opens_as_a_copy() -> TestResult {
        let dir = tempfile::tempdir()?;
        lost(dir.path(), &["Lost"]).map_err(|e| e.to_string())?;
        let other = Song::phrase_lab().map_err(crate::document::app_error)?;
        let path = dir.path().join("Lost.ptz.zip");
        std::fs::remove_file(&path)?;
        let _saved = (other.save_native(&path)).map_err(crate::document::app_error)?;
        let mut start = started(dir.path())?;
        start.click("recover")?;
        start.reopened()?;
        assert_eq!((opened(&start).as_str(), start.active()?), ("Lost", None));
        Ok(())
    }

    #[test]
    fn work_whose_file_is_saved_while_it_is_offered_opens_as_a_copy() -> TestResult {
        let dir = tempfile::tempdir()?;
        lost(dir.path(), &["Lost"]).map_err(|e| e.to_string())?;
        let mut start = started(dir.path())?;
        let path = dir.path().join("Lost.ptz.zip");
        std::fs::remove_file(&path)?;
        let other = Song::phrase_lab().map_err(crate::document::app_error)?;
        let _saved = (other.save_native(&path)).map_err(crate::document::app_error)?;
        start.click("recover")?;
        assert!(!start.replaced()?);
        let text = start.text("offer-text")?.ok_or("text")?;
        assert!(text.contains("open as a copy"), "{text}");
        start.click("recover")?;
        start.reopened()?;
        assert_eq!((opened(&start).as_str(), start.active()?), ("Lost", None));
        Ok(())
    }

    #[test]
    fn a_project_that_was_never_saved_is_recovered_before_the_next_is_offered() -> TestResult {
        let dir = tempfile::tempdir()?;
        let unsaved = |name: &str| -> Result<(), Error> {
            let workspace = Workspace::in_folder(dir.path().join("recovery"))?;
            let project = workspace.detached(crate::app::new_project()?)?;
            let mut song = Song::from_document(project)?;
            song.apply(ProjectOperation::SetSongName(name.to_owned()))?;
            let _copy = song.core.recovery_checkpoint()?;
            Ok(())
        };
        unsaved("One").map_err(|e| e.to_string())?;
        unsaved("Two").map_err(|e| e.to_string())?;
        let mut start = started(dir.path())?;
        let first = offered(&start)?.ok_or("first")?;
        start.click("recover")?;
        start.reopened()?;
        assert_eq!((opened(&start), start.active()?), (first.clone(), None));
        let owner = start.session.owner.clone();
        let changed = owner.borrow().has_unsaved_changes();
        assert!(changed.map_err(crate::document::app_error)?);
        let second = offered(&start)?.ok_or("second")?;
        assert_ne!(first, second);
        Ok(())
    }

    #[test]
    fn each_offer_is_answered_in_turn() -> TestResult {
        let dir = tempfile::tempdir()?;
        lost(dir.path(), &["One", "Two"]).map_err(|e| e.to_string())?;
        let mut start = started(dir.path())?;
        let first = offered(&start)?.ok_or("first")?;
        start.click("discard-recovery")?;
        start.answer("cancel")?;
        assert_eq!(offered(&start)?.as_ref(), Some(&first));
        start.click("discard-recovery")?;
        start.answer("accept")?;
        let second = offered(&start)?.ok_or("second")?;
        assert_ne!(first, second);
        start.click("keep-recovery")?;
        assert_eq!(offered(&start)?, None);
        assert!(!start.replaced()?);
        drop(start);
        // Only what was kept comes back.
        let mut next = started(dir.path())?;
        assert_eq!(offered(&next)?, Some(second));
        next.click("keep-recovery")?;
        assert_eq!(offered(&next)?, None);
        Ok(())
    }
}
