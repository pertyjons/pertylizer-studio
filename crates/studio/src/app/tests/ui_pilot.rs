//! Local Connection Lab checks. Only synthetic projects may enter this fixture.
mod conformance;
mod evidence;
mod input;
mod inspection;
mod layout;
mod parameters;
mod replay;
use super::*;
use pert_ui::{InspectValue, KeyChord, ProfileOperation, SemanticValue};
use perty_project::identity::NodeId;

type Checked<T> = Result<T, Box<dyn std::error::Error>>;

struct Lab {
    ui: Runtime,
    owner: SongOwner,
    root: WidgetId,
    node: NodeId,
}

fn one(ui: &Runtime, selector: Selector) -> Checked<ComponentInspection> {
    let label = format!("{selector:?}");
    let result = ui.query(
        &InspectionQuery::components(selector)
            .detail(Detail::Full)
            .limit(2),
    );
    if result.matched != 1 || result.truncated {
        return Err(format!(
            "Expected one component for {label}, matched {}",
            result.matched
        )
        .into());
    }
    result
        .components
        .into_iter()
        .next()
        .ok_or_else(|| "Missing component".into())
}

fn child(ui: &Runtime, parent: &WidgetId, key: &str) -> Checked<WidgetId> {
    let component = one(
        ui,
        Selector::within(Selector::Id(ui.inspection_id(parent)?), Selector::key(key)),
    )?;
    let id = ui
        .find_descendant(parent, key)?
        .ok_or_else(|| format!("Missing {key}"))?;
    if component.id != ui.inspection_id(&id)? {
        return Err(format!("Wrong incarnation for {key}").into());
    }
    Ok(id)
}

impl Lab {
    fn new() -> Checked<Self> {
        Self::at(
            Viewport::new(1280., 820., 1.)?,
            pert_ui::UiZoom::new(1.)?,
            pert_ui::ThemeMode::Dark,
        )
    }
    fn at(viewport: Viewport, zoom: pert_ui::UiZoom, mode: pert_ui::ThemeMode) -> Checked<Self> {
        let mut ui = crate::test_runtime();
        ui.set_viewport(viewport)?;
        ui.ui_settings().set_zoom(zoom)?;
        ui.theme().set_mode(mode)?;
        let song =
            crate::song::Song::connection_lab().map_err(|e| e as Box<dyn std::error::Error>)?;
        let node = NodeId::try_from(42_u64)?;
        let owner = Rc::new(std::cell::RefCell::new(song));
        let commands = commands::Commands::new(&mut ui)?;
        let root = mount_with_commands(
            &mut ui,
            owner.clone(),
            None,
            None,
            "studio".into(),
            commands,
            None,
        )?;
        Driver::new(&mut ui).settle()?;
        Ok(Self {
            ui,
            owner,
            root,
            node,
        })
    }

    fn card(&self) -> Checked<WidgetId> {
        let canvas = child(&self.ui, &self.root, "canvas")?;
        child(&self.ui, &canvas, &format!("node-{}", self.node.as_u64()))
    }
    fn frequency(&self) -> Checked<WidgetId> {
        child(
            &self.ui,
            &child(&self.ui, &self.card()?, "frequency")?,
            "value",
        )
    }
    fn tree(&self) -> Checked<WidgetId> {
        child(&self.ui, &self.root, "module-tree")
    }
    fn inspect_module(&mut self) -> TestResult {
        let tree = self.tree()?;
        let key = format!("module-node-{}", self.node.as_u64());
        let item = self.ui.find(&tree, &[&key])?.ok_or("module row")?;
        Driver::new(&mut self.ui).click(&item)?;
        Driver::new(&mut self.ui).settle()?;
        Ok(())
    }
    fn inspector_frequency(&self) -> Checked<WidgetId> {
        let key = format!(
            "inspect-module-node-{}/parameters/frequency",
            self.node.as_u64()
        );
        child(&self.ui, &child(&self.ui, &self.root, &key)?, "value")
    }
    fn field(&self) -> Checked<serde_json::Value> {
        self.owner
            .borrow()
            .read_field(self.node, "/frequency")
            .map_err(|e| e as Box<dyn std::error::Error>)
    }
}

pub(super) fn inspect(ui: &Runtime, id: &WidgetId) -> Checked<ComponentInspection> {
    one(ui, Selector::Id(ui.inspection_id(id)?))
}

fn center(target: &ComponentInspection) -> Checked<Point> {
    if !target.visible {
        return Err("Hidden target".into());
    }
    let [x, y, w, h] = target
        .details
        .box_model
        .border_box
        .ok_or("Unmeasured target")?;
    let clip = target.details.validation.clip.ok_or("Missing clip")?;
    if clip[2] <= 0. || clip[3] <= 0. {
        return Err("No visible area".into());
    }
    let point = Point::new(x + w / 2., y + h / 2.)?;
    if point.x() < clip[0]
        || point.x() >= clip[0] + clip[2]
        || point.y() < clip[1]
        || point.y() >= clip[1] + clip[3]
    {
        return Err("Clipped click point".into());
    }
    Ok(point)
}

// Keep the runtime-owned handle. Numeric inspection IDs can collide
// between independent fixtures, even for an identical document.
struct Target {
    widget: WidgetId,
    record: ComponentInspection,
}

impl Lab {
    fn target(&self, widget: WidgetId) -> Checked<Target> {
        Ok(Target {
            record: inspect(&self.ui, &widget)?,
            widget,
        })
    }
}

fn ready(ui: &Runtime, selected: &Target) -> Checked<Point> {
    let target = &selected.record;
    if ui.current_window().id() != target.window {
        return Err("Wrong window".into());
    }
    let current = inspect(ui, &selected.widget)?;
    if current != *target {
        return Err("Stale target".into());
    }
    let point = center(&current)?;
    let palette = one(ui, Selector::key("command-palette"))?;
    match palette.details.properties.get("status") {
        Some(InspectValue::Text(status)) if status == "Closed" => Ok(point),
        Some(InspectValue::Text(status)) if status == "Open" => {
            Err("Blocked by command palette".into())
        }
        _ => Err("Unknown palette state".into()),
    }
}

// Probe the original coordinate without Driver::click's automatic reveal.
fn press(ui: &mut Runtime, target: &ComponentInspection, at: Point) -> TestResult {
    let enabled = ui.profile().enabled;
    ui.set_profiling(true)?;
    let sent = ui.clear_profile().and_then(|()| {
        ui.pointer_input(PointerEvent::new(
            at,
            PointerKind::Press(PointerButton::Primary),
        ))
    });
    let profile = ui.profile();
    ui.set_profiling(enabled)?;
    sent?;
    let scopes = || {
        profile
            .stats
            .iter()
            .filter(|s| s.operation == ProfileOperation::PointerButton)
    };
    let events: u64 = scopes()
        .filter(|s| s.component.is_none())
        .map(|s| s.calls)
        .sum();
    if events != 1
        || profile.dropped_scopes != 0
        || !scopes().any(|s| s.component == Some(target.id))
    {
        let delivered: Vec<_> = scopes().filter_map(|s| s.component).collect();
        return Err(format!(
            "Expected {} in window {} at {at:?}, got {delivered:?} from {events} events",
            target.id, target.window
        )
        .into());
    }
    Ok(())
}

fn edit(ui: &mut Runtime, target: &Target, text: &str) -> TestResult {
    input::click(ui, target)?;
    let focused = one(
        ui,
        Selector::within(Selector::Id(target.record.id), Selector::Focused),
    )?;
    if focused.window != target.record.window {
        return Err("Editor focus moved windows".into());
    }
    let mut driver = Driver::new(ui);
    driver.type_text(text)?;
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    Ok(())
}

impl Lab {
    fn check(&self, text: &str) -> TestResult {
        let field = self.field()?;
        assert_eq!(field["display_unit"], "Hz");
        assert_eq!(field["native_unit"], "Hz");
        assert_eq!(field["native_value"].as_f64(), Some(text.parse()?));
        let card = inspect(&self.ui, &self.frequency()?)?;
        assert_eq!(
            card.details.semantics.ok_or("No semantics")?.value,
            Some(SemanticValue::Text(text.into()))
        );
        let inspector = inspect(&self.ui, &self.inspector_frequency()?)?;
        assert_eq!(
            inspector.details.properties.get("display_value"),
            Some(&InspectValue::Text(text.into()))
        );
        Ok(())
    }
}

#[test]
fn frequency_edit() -> TestResult {
    let mut lab = Lab::new()?;
    lab.inspect_module()?;
    lab.check("440")?;
    let target = lab.target(lab.frequency()?)?;
    edit(&mut lab.ui, &target, "512.5")?;
    lab.check("512.5")?;
    let target = lab.target(lab.inspector_frequency()?)?;
    let inspector_path = target.record.path.clone().ok_or("Missing editor path")?;
    edit(&mut lab.ui, &target, "375")?;
    lab.check("375")?;
    for (chord, value) in [
        (KeyChord::primary('z'), "512.5"),
        (KeyChord::primary('z').shifted(), "375"),
    ] {
        lab.ui.focus(&lab.tree()?)?;
        let mut driver = Driver::new(&mut lab.ui);
        driver.chord(chord, KeyCode::KeyZ)?;
        driver.settle()?;
        lab.check(value)?;
        assert!(ready(&lab.ui, &target).is_err());
        let current = lab.target(lab.inspector_frequency()?)?;
        assert_ne!(target.record.id, current.record.id);
        // The binding's revision key changes, the owning property stays the same.
        let property = |path: &[String]| {
            path.iter()
                .take_while(|key| !key.starts_with("row-"))
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(
            property(&current.record.path.ok_or("Missing path")?),
            property(&inspector_path)
        );
    }
    let before = lab.owner.borrow().core.snapshot().revision();
    let target = lab.target(lab.frequency()?)?;
    edit(&mut lab.ui, &target, "-1")?;
    let rejected = inspect(&lab.ui, &target.widget)?
        .details
        .semantics
        .ok_or("Missing rejection state")?;
    assert!(rejected.invalid);
    lab.check("375")?;
    assert_eq!(lab.owner.borrow().core.snapshot().revision(), before);
    Ok(())
}

#[test]
fn detached_editor_rejects_the_original_window_and_cancels_the_press() -> TestResult {
    let mut lab = Lab::new()?;
    let original = lab.target(lab.frequency()?)?;
    let snapshot = lab.owner.borrow().core.snapshot();
    let tabs = child(&lab.ui, &lab.root, "views")?;
    let patch = lab.ui.find(&tabs, &["patch"])?.ok_or("Missing patch")?;
    let ui = &mut lab.ui;
    let prepared = ui.prepare_detach(&patch, NativeWindowOptions::new("Patch")?)?;
    let detached = ui.commit_detach(prepared)?;
    ui.select_window(&detached)?;
    ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
    ui.flush_windows(ui.now())?;
    let current = lab.target(lab.frequency()?)?;
    assert_eq!(current.record.window, detached.id());
    assert!(ready(&lab.ui, &original).is_err());
    let at = ready(&lab.ui, &current)?;
    press(&mut lab.ui, &current.record, at)?;
    Driver::new(&mut lab.ui).settle()?;
    lab.ui.cancel_input()?;
    lab.ui.pointer_input(
        PointerEvent::new(at, PointerKind::Release(PointerButton::Primary)).outside(),
    )?;
    lab.ui
        .pointer_input(PointerEvent::new(at, PointerKind::Move))?;
    Driver::new(&mut lab.ui).settle()?;
    // The press also opens an independent text draft. Cancel it explicitly.
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(
        lab.owner.borrow().core.snapshot().revision(),
        snapshot.revision()
    );
    lab.ui.redock(&detached)?;
    lab.ui.select_window(&lab.ui.primary_window())?;
    Driver::new(&mut lab.ui).settle()?;
    assert!(ready(&lab.ui, &current).is_err());
    let restored = lab.target(lab.frequency()?)?;
    edit(&mut lab.ui, &restored, "492")?;
    assert_eq!(lab.field()?["native_value"], 492.);
    Ok(())
}

fn obstructed(lab: &mut Lab) -> Checked<(Target, String)> {
    let target = lab.target(lab.frequency()?)?;
    ready(&lab.ui, &target)?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.chord(KeyChord::primary('p').shifted(), KeyCode::KeyP)?;
    driver.settle()?;
    let target = lab.target(lab.frequency()?)?;
    let snapshot = lab.ui.inspect();
    let blocker = edit(&mut lab.ui, &target, "512.5").unwrap_err().to_string();
    assert_eq!(blocker, "Blocked by command palette");
    assert_eq!(lab.ui.inspect(), snapshot);
    Ok((target, blocker))
}

#[test]
fn modal_blocks_frequency_before_delivery() -> TestResult {
    let mut lab = Lab::new()?;
    let before = lab.owner.borrow().core.snapshot().revision();
    let (target, blocker) = obstructed(&mut lab)?;
    evidence::verify_bundle(&mut lab, &target.record, &blocker)?;
    assert_eq!(lab.owner.borrow().core.snapshot().revision(), before);
    Ok(())
}

#[test]
fn foreign_and_hidden_targets_never_receive_input() -> TestResult {
    let mut lab = Lab::new()?;
    let other = Lab::new()?;
    let foreign = other.target(other.frequency()?)?;
    assert!(edit(&mut lab.ui, &foreign, "512.5").is_err());
    let original = lab.target(lab.frequency()?)?;
    let tabs = child(&lab.ui, &lab.root, "views")?;
    lab.ui.reveal_child(&tabs, "mixer")?;
    Driver::new(&mut lab.ui).settle()?;
    let hidden = lab.target(lab.frequency()?)?;
    assert!(center(&hidden.record).is_err());
    assert!(edit(&mut lab.ui, &original, "512.5").is_err());
    assert_eq!(lab.field()?["native_value"], 440.);
    Ok(())
}
