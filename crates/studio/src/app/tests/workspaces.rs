//! Every editor view side by side: pictures for review and shared rules for its controls.
use super::*;
use crate::{
    app::{
        preview::Workspace,
        workspace::{Editor, Visit},
    },
    song::Song,
};

struct Views {
    ui: Runtime,
    root: WidgetId,
    session: Rc<Session>,
}

impl Views {
    fn mount(song: Song, size: (f32, f32), mode: pert_ui::ThemeMode) -> Result<Self, BoxError> {
        let mut ui = crate::test_runtime();
        ui.set_viewport(Viewport::new(size.0, size.1, 1.)?)?;
        ui.theme().set_mode(mode)?;
        let commands = commands::Commands::new(&mut ui)?;
        let root = mount_with_commands(
            &mut ui,
            Rc::new(std::cell::RefCell::new(song)),
            None,
            None,
            "views".into(),
            commands.clone(),
            None,
        )?;
        let session = commands.session()?;
        Driver::new(&mut ui).settle()?;
        Ok(Self { ui, root, session })
    }

    fn show(&mut self, editor: Editor) -> TestResult {
        self.session.nav.show(&mut self.ui, editor, Visit::Open)?;
        Driver::new(&mut self.ui).settle()?;
        Ok(())
    }

    /// The mounted content of one editor's tab.
    fn tab(&self, editor: Editor) -> Result<WidgetId, BoxError> {
        let views = self
            .ui
            .find_descendant(&self.root, "views")?
            .ok_or("views")?;
        Ok(self
            .ui
            .find(&views, &[editor.destination().0])?
            .ok_or("editor tab")?)
    }

    fn click(&mut self, editor: Editor, key: &str) -> TestResult {
        let tab = self.tab(editor)?;
        let target = self
            .ui
            .find_descendant(&tab, key)?
            .ok_or_else(|| format!("missing {key}"))?;
        let mut driver = Driver::new(&mut self.ui);
        driver.click(&target)?;
        driver.settle()?;
        Ok(())
    }

    fn save(&mut self, file: &std::path::Path) -> TestResult {
        self.ui.set_capture_support(true);
        let window = self.ui.primary_window();
        let pending = self
            .ui
            .request_capture(CaptureRequest::new(CaptureTarget::window(&window)));
        Driver::new(&mut self.ui).settle()?;
        CpuRenderer::new().serve_captures(&mut self.ui);
        std::fs::write(file, pending.try_reply()?.value?.image.encode_png())?;
        Ok(())
    }
}

type BoxError = Box<dyn std::error::Error>;
type Lab = fn() -> Result<Song, crate::document::Error>;

/// Each editor with a small project that gives it something to show.
fn cases() -> Vec<(&'static str, Editor, Lab)> {
    let arranged: Lab = crate::app::arrangement_lab;
    let patch: Lab = Song::connection_lab;
    let notes: Lab = Song::note_fx_lab;
    vec![
        ("start", Editor::Start, notes),
        ("patch", Editor::Patch, patch),
        ("add-module", Editor::Patch, patch),
        (
            "arrangement",
            Editor::Preview(Workspace::Arrangement),
            arranged,
        ),
        (
            "automation",
            Editor::Preview(Workspace::Arrangement),
            arranged,
        ),
        (
            "automation-pattern",
            Editor::Preview(Workspace::Patterns),
            arranged,
        ),
        ("patterns", Editor::Preview(Workspace::Patterns), arranged),
        ("mixer", Editor::Preview(Workspace::Mixer), arranged),
        ("note-grid", Editor::Preview(Workspace::Notes), notes),
        ("mod-grid", Editor::Preview(Workspace::Modulation), notes),
        ("samples", Editor::Preview(Workspace::Samples), patch),
        ("analyze", Editor::Preview(Workspace::Analyze), patch),
        ("parameters", Editor::Parameters, patch),
    ]
}

fn prepare(views: &mut Views, name: &str, editor: Editor) -> TestResult {
    views.show(editor)?;
    match name {
        "patch" => {
            let selection = &views.session.projection.selection;
            selection.set_active(Some("module-node-42".into()))?;
            Driver::new(&mut views.ui).settle()?;
        }
        "samples" => views.click(editor, "add-tone")?,
        "add-module" => {
            views.click(editor, "add-module")?;
            Driver::new(&mut views.ui).type_text("Filter")?;
            Driver::new(&mut views.ui).settle()?;
        }
        "automation" => {
            use crate::app::arrangement::{LEFT, TOP};
            press(views, editor, "timeline", (LEFT + 12., TOP + 12.))?;
            automated(views, editor, LEFT)?;
        }
        "automation-pattern" => automated(views, editor, crate::app::roll::LEFT)?,
        "mod-grid" => views.click(editor, "new-grid")?,
        "start" => {
            let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../assets/examples/native-projects");
            let snapshot = views.session.owner.borrow().core.snapshot();
            let summary = crate::app::files::recent::Summary::of(snapshot.document().data());
            let recent = views.session.opener.recent();
            for name in ["Sidechain Demo", "Neon Horizon"] {
                let path = examples.join(format!("{name}.ptz.zip"));
                recent.record(std::fs::canonicalize(path)?, summary.clone())?;
            }
            Driver::new(&mut views.ui).settle()?;
            views.click(editor, "recent-1")?;
        }
        _ => {}
    }
    Ok(())
}

/// Draws a volume lane in the panel below an editor.
fn automated(views: &mut Views, editor: Editor, left: f32) -> TestResult {
    let tab = views.tab(editor)?;
    let stripe = (views.ui.find_descendant(&tab, "stripe-bottom")?).ok_or("stripe")?;
    views.ui.reveal(&stripe)?;
    Driver::new(&mut views.ui).settle()?;
    let mut driver = Driver::new(&mut views.ui);
    let items = driver.semantics(&stripe)?.items;
    let button = (items.into_iter()).find(|item| item.name.as_deref() == Some("Automation"));
    let [x, y, w, h] = button.and_then(|item| item.bounds).ok_or("button")?;
    driver.click_at(pert_ui::Rect::new(x, y, w, h)?.center())?;
    driver.settle()?;
    let menu = (views.ui.find_descendant(&tab, "add-lane")?).ok_or("add lane")?;
    views.ui.reveal(&menu)?;
    Driver::new(&mut views.ui).settle()?;
    let mut driver = Driver::new(&mut views.ui);
    let trigger = driver.exposed_part(&menu, "trigger")?;
    driver.click(&trigger)?;
    let sections = driver.exposed_part(&menu, "items")?;
    driver.click_item(&sections, 0)?;
    let track = driver.exposed_part(&menu, "submenu/track")?;
    let choices = driver.exposed_part(&track, "items")?;
    driver.click_item(&choices, 0)?;
    driver.settle()?;
    let curve = (views.ui.find_descendant(&tab, "automation-curve")?).ok_or("curve")?;
    views.ui.reveal(&curve)?;
    Driver::new(&mut views.ui).settle()?;
    for (x, y) in [(20., -30.), (90., -50.), (170., -20.), (230., -60.)] {
        press(views, editor, "automation-curve", (left + x, y))?;
    }
    Ok(())
}

#[test]
#[ignore = "writes images; run with STUDIO_VIEWS set to a directory"]
fn view_sheet() -> TestResult {
    let dir = std::path::PathBuf::from(std::env::var_os("STUDIO_VIEWS").ok_or("STUDIO_VIEWS")?);
    std::thread::scope(|scope| {
        let runs: Vec<_> = cases()
            .into_iter()
            .map(|(name, editor, lab)| {
                let dir = dir.clone();
                scope.spawn(move || -> Result<(), String> {
                    for (mode, theme) in [
                        (pert_ui::ThemeMode::Dark, "dark"),
                        (pert_ui::ThemeMode::Light, "light"),
                    ] {
                        for (width, height) in [(1920., 1080.), (1280., 820.), (900., 600.)] {
                            let run = || -> TestResult {
                                let mut views = Views::mount(
                                    lab().map_err(crate::document::app_error)?,
                                    (width, height),
                                    mode,
                                )?;
                                prepare(&mut views, name, editor)?;
                                if width > 1900. {
                                    open_panels(&mut views, editor, |_| ())?;
                                }
                                views.save(&dir.join(format!("{name}-{width}-{theme}.png")))
                            };
                            run().map_err(|e| format!("{name} {theme} {width}: {e}"))?;
                        }
                    }
                    Ok(())
                })
            })
            .collect();
        for run in runs {
            run.join().map_err(|_| "capture panicked")??;
        }
        Ok(())
    })
}

/// Opens the panels that start closed, one after another. Panels of one group
/// replace each other, so `seen` runs after each. Returns how many opened.
fn open_panels(
    views: &mut Views,
    editor: Editor,
    mut seen: impl FnMut(&Views),
) -> Result<usize, BoxError> {
    let mut opened = 0;
    for stripe in ["stripe-left", "stripe-right", "stripe-bottom"] {
        let tab = views.tab(editor)?;
        let Some(stripe) = views.ui.find_descendant(&tab, stripe)? else {
            continue;
        };
        let count = Driver::new(&mut views.ui).semantics(&stripe)?.items.len();
        for index in 0..count {
            let mut driver = Driver::new(&mut views.ui);
            let items = driver.semantics(&stripe)?.items;
            let closed = items.get(index).filter(|item| item.expanded == Some(false));
            let Some([x, y, w, h]) = closed.and_then(|item| item.bounds) else {
                continue;
            };
            driver.click_at(pert_ui::Rect::new(x, y, w, h)?.center())?;
            driver.settle()?;
            seen(views);
            opened += 1;
        }
    }
    Ok(opened)
}

/// The visible controls that neither hovering nor focusing explains.
fn silent(views: &Views) -> Vec<String> {
    use pert_ui::SemanticRole as Role;
    let components = views.ui.inspect().components;
    let components: std::collections::BTreeMap<_, _> =
        components.into_iter().map(|c| (c.id, c)).collect();
    let mut silent = Vec::new();
    for control in components.values().filter(|c| c.visible) {
        let Some(semantics) = &control.details.semantics else {
            continue;
        };
        let interactive = matches!(
            semantics.role,
            Role::Button
                | Role::Link
                | Role::Checkbox
                | Role::Switch
                | Role::ComboBox
                | Role::SegmentedChoice
        );
        if interactive && !explained(&components, control) {
            silent.push(format!("{} {:?}", control.key, semantics.name));
        }
    }
    silent
}

/// Whether hovering or focusing the control explains it. `help_owner` leaves
/// out a `Tooltip` around a whole row, which explains the controls in it too.
fn explained(
    components: &std::collections::BTreeMap<u64, pert_ui::ComponentInspection>,
    control: &pert_ui::ComponentInspection,
) -> bool {
    let mut around = std::iter::successors(Some(control), |c| {
        c.parent.and_then(|id| components.get(&id))
    });
    control.help_owner.is_some()
        || around.any(|c| {
            let role = c.details.semantics.as_ref().map(|s| s.role);
            role == Some(pert_ui::SemanticRole::Tooltip)
        })
}

#[test]
fn every_control_explains_itself() -> TestResult {
    let mut found = std::collections::BTreeSet::new();
    let mut opened = 0;
    // The search results of Add module carry their own descriptions.
    for (name, editor, lab) in cases().into_iter().filter(|c| c.0 != "add-module") {
        let song = lab().map_err(crate::document::app_error)?;
        let mut views = Views::mount(song, (2560., 1440.), pert_ui::ThemeMode::Dark)?;
        prepare(&mut views, name, editor)?;
        let mut check = |views: &Views| {
            found.extend(silent(views).into_iter().map(|c| format!("{name}: {c}")));
        };
        check(&views);
        opened += open_panels(&mut views, editor, check)?;
    }
    assert!(opened >= 10, "only {opened} panels opened");
    assert!(found.is_empty(), "controls without help:\n{found:#?}");
    Ok(())
}

#[test]
fn an_imported_sample_is_listed_with_its_map() -> TestResult {
    for (name, editor, lab) in cases().into_iter().filter(|case| case.0 == "samples") {
        let song = lab().map_err(crate::document::app_error)?;
        let mut views = Views::mount(song, (1280., 820.), pert_ui::ThemeMode::Dark)?;
        prepare(&mut views, name, editor)?;
        let components = views.ui.inspect().components;
        for list in ["sample-list", "map-list"] {
            let list = components
                .iter()
                .find(|c| c.key == list && c.visible)
                .ok_or(list)?;
            let items = list.details.semantics.as_ref().map(|s| &s.items);
            let names: Vec<_> = items
                .into_iter()
                .flatten()
                .filter_map(|item| item.name.as_deref())
                .collect();
            assert_eq!(names, ["A4 · 440 Hz"], "{}", list.key);
        }
    }
    Ok(())
}

/// Clicks at an offset from a corner of a grid. A negative offset counts from
/// the right or bottom edge.
fn press(views: &mut Views, editor: Editor, key: &str, (x, y): (f32, f32)) -> TestResult {
    let tab = views.tab(editor)?;
    let grid = views.ui.find_descendant(&tab, key)?.ok_or("grid")?;
    let r = views.ui.bounds(&grid)?.ok_or("grid bounds")?;
    let from = |start: f32, extent: f32, by: f32| start + by + if by < 0. { extent } else { 0. };
    let at = Point::new(from(r.x(), r.width(), x), from(r.y(), r.height(), y))?;
    let mut driver = Driver::new(&mut views.ui);
    driver.click_at(at)?;
    driver.settle()?;
    Ok(())
}

/// The pages of the inspector that `tab` shows.
fn tabs_of(views: &Views, tab: &pert_ui::WidgetId) -> Result<pert_ui::WidgetId, BoxError> {
    for key in ["inspect-tabs", "music-tabs"] {
        if let Some(tabs) = views.ui.find_descendant(tab, key)? {
            return Ok(tabs);
        }
    }
    Err("inspector pages".into())
}

#[test]
fn every_inspector_page_explains_its_controls() -> TestResult {
    use crate::app::{arrangement, roll};
    let patterns = Editor::Preview(Workspace::Patterns);
    let clips = Editor::Preview(Workspace::Arrangement);
    let bar = (arrangement::LEFT + 12., arrangement::TOP + 12.);
    // The subject, where to click to select it, and one control its pages must have.
    let subjects = [
        ("module", Editor::Patch, None, "port-details"),
        ("instrument", Editor::Patch, None, "stealing"),
        ("pattern", patterns, None, "slots"),
        (
            "notes",
            patterns,
            Some(("note-editor", (roll::LEFT + 30., -12.))),
            "music-shape",
        ),
        ("clip", clips, Some(("timeline", bar)), "music-track"),
        (
            "track",
            clips,
            Some(("timeline", (20., arrangement::TOP + 12.))),
            "music-instrument",
        ),
    ];
    let pictures = std::env::var_os("STUDIO_VIEWS").map(std::path::PathBuf::from);
    let mut found = std::collections::BTreeSet::new();
    for (subject, editor, click, expected) in subjects {
        let (_, _, lab) = cases()
            .into_iter()
            .find(|case| case.1 == editor)
            .ok_or("case")?;
        let song = lab().map_err(crate::document::app_error)?;
        let mut views = Views::mount(song, (1920., 2400.), pert_ui::ThemeMode::Dark)?;
        views.show(editor)?;
        if subject == "module" {
            prepare(&mut views, "patch", editor)?;
        }
        open_panels(&mut views, editor, |_| ())?;
        if let Some((grid, at)) = click {
            press(&mut views, editor, grid, at)?;
        }
        let mut seen = std::collections::BTreeSet::new();
        let tab = views.tab(editor)?;
        let stripe = views
            .ui
            .find_descendant(&tab, "stripe-right")?
            .ok_or("stripe")?;
        let mut driver = Driver::new(&mut views.ui);
        let items = driver.semantics(&stripe)?.items;
        let inspector = items
            .iter()
            .find(|item| item.name.as_deref() == Some("Inspector"))
            .ok_or("inspector button")?;
        if inspector.expanded == Some(false) {
            let [x, y, w, h] = inspector.bounds.ok_or("inspector bounds")?;
            driver.click_at(pert_ui::Rect::new(x, y, w, h)?.center())?;
            driver.settle()?;
        }
        if subject == "notes" {
            // Their shape controls appear when the articulation is on.
            for toggle in ["music-glide", "music-vibrato"] {
                views
                    .ui
                    .reveal_child(&tabs_of(&views, &tab)?, "expression")?;
                Driver::new(&mut views.ui).settle()?;
                views.click(editor, toggle)?;
                Driver::new(&mut views.ui).settle()?;
            }
        }
        let tabs = tabs_of(&views, &tab)?;
        for page in views.ui.children(&tabs)? {
            let id = views.ui.inspection_id(&page)?;
            let components = views.ui.inspect().components;
            let Some(key) = components
                .iter()
                .find(|c| c.id == id)
                .map(|c| c.key.clone())
            else {
                continue;
            };
            views.ui.reveal_child(&tabs, &key)?;
            Driver::new(&mut views.ui).settle()?;
            found.extend(
                silent(&views)
                    .into_iter()
                    .map(|c| format!("{subject}/{key}: {c}")),
            );
            let shown = views.ui.inspect().components;
            seen.extend(shown.into_iter().filter(|c| c.visible).map(|c| c.key));
            if let Some(directory) = &pictures {
                views.save(&directory.join(format!("inspect-{subject}-{key}.png")))?;
            }
        }
        assert!(
            seen.contains(expected),
            "{subject}: no {expected} in {seen:?}"
        );
    }
    assert!(found.is_empty(), "controls without help:\n{found:#?}");
    Ok(())
}

#[test]
fn freeze_and_pin_ask_for_a_note_without_a_capture() -> TestResult {
    let editor = Editor::Preview(Workspace::Analyze);
    for button in ["freeze", "pin-a"] {
        let song = crate::song::Song::open().map_err(crate::document::app_error)?;
        let mut views = Views::mount(song, (1280., 820.), pert_ui::ThemeMode::Dark)?;
        views.show(editor)?;
        views.click(editor, "disarm")?;
        views.click(editor, button)?;
        Driver::new(&mut views.ui).settle()?;
        let tab = views.tab(editor)?;
        let notice = views.ui.find_descendant(&tab, "notice")?.ok_or("notice")?;
        let name = Driver::new(&mut views.ui).semantics(&notice)?.name;
        assert_eq!(name.as_deref(), Some("Play a note first"), "{button}");
    }
    Ok(())
}
