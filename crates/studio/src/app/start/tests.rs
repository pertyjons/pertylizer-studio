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
}

impl Start {
    fn mount() -> Result<Self, Box<dyn std::error::Error>> {
        let mut ui = crate::test_runtime();
        ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
        let commands = commands::Commands::new(&mut ui)?;
        let song = crate::song::Song::note_fx_lab().map_err(crate::document::app_error)?;
        let root = mount_with_commands(
            &mut ui,
            Rc::new(std::cell::RefCell::new(song)),
            None,
            None,
            "start-test".into(),
            commands.clone(),
            None,
        )?;
        let session = commands.session()?;
        let page = ui.find_descendant(&root, "start-layout")?.ok_or("start")?;
        let mut start = Self { ui, page, session };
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
        Ok(Driver::new(&mut self.ui).semantics(&label)?.name)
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
