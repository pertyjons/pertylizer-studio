mod card_fields;
mod coverage;
mod curves;
mod faders;
mod gallery;
mod grids;
mod layout;
mod matrix;
mod sweep;
mod sync;
mod tooltips;
mod values;

#[path = "../../../../project/tests/support/note_rack_fixture.rs"]
mod canonical_fixture;
#[path = "../../../../project/tests/support/sample_map_fixture.rs"]
mod sample_map_fixture;
use super::{
    binding::{Live, Target, bind},
    build::{Links, ModulePanel, panel},
    field::{self, Field, Kind},
    plan,
};
use crate::{
    document::Error,
    song::{Song, follow_node},
};
use pert_ui::{
    Density, Element, KeyCode, Runtime, SemanticValue, Viewport, prelude::*, testing::*,
};
use perty_project::{
    authoring::{
        parameter_domains::{self, REGISTER},
        parameter_fields::ParameterOwner,
    },
    document::ProjectCandidate,
    graph::{GraphNode, NodeDefinition},
};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

#[path = "../../../../project/tests/support/native_configurations.rs"]
mod native_configurations;

/// Every native node type with a valid configuration.
fn cases() -> Vec<(&'static str, Value)> {
    let mut cases = native_configurations::cases();
    cases.extend([
        ("oscillator", serde_json::to_value(perty_project::authoring::presentation::oscillator_preset().unwrap()).unwrap()),
        ("amplifier", json!({"level":0.5,"pan":0.0,"cv_bipolar":false})),
        ("sampler", json!({"map":"1","pitch_tracking":true,"level":1.0,"play_mode":"Sustain","direction":"Forward","velocity_sensitivity":0.5,"fine_tune":0.0,"start_offset":0.0})),
        ("mod_matrix", json!({"grid_size":"Grid1x1","slots":(0..16).map(|position| json!({"position":position,"source":null,"destination":null,"amount":0,"enabled":false,"script":null})).collect::<Vec<_>>()})),
    ]);
    cases
}

fn definition(variant: &str, configuration: &Value) -> Result<NodeDefinition, Error> {
    Ok(serde_json::from_str(
        &json!({variant: configuration}).to_string(),
    )?)
}

/// A document holding one node of a type, free of cables.
fn document(variant: &str, configuration: &Value) -> Result<(Rc<RefCell<Song>>, GraphNode), Error> {
    let mut project = Song::fixture()?;
    let graph = &mut project["instruments"][0]["patch"]["graph"];
    graph["edges"] = json!([]);
    graph["nodes"][0]["definition"] = json!({variant: configuration});
    // Through text, since the native decoders refuse binary64 numbers.
    let candidate: ProjectCandidate = serde_json::from_str(&project.to_string())?;
    let song = Song::of(candidate)?;
    let node = song.core.snapshot().document().data().instruments[0]
        .patch
        .graph
        .nodes[0]
        .clone();
    Ok((Rc::new(RefCell::new(song)), node))
}

fn read_back(song: &Rc<RefCell<Song>>, node: &GraphNode, path: &str) -> Result<Value, Error> {
    Ok(song.borrow().read_field(node.id, path)?["native_value"].clone())
}

struct Mounted {
    ui: Runtime,
    root: WidgetId,
    _live: Live,
}

/// Mounts a card with its tree rows, as a patch and its browser would.
fn mount(song: &Rc<RefCell<Song>>, node: &GraphNode) -> Result<Mounted, Error> {
    mount_spec(song, crate::views::module::ModuleSpec::read(node)?)
}

fn mount_spec(
    song: &Rc<RefCell<Song>>,
    spec: crate::views::module::ModuleSpec<'_>,
) -> Result<Mounted, Error> {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1000., 4000., 1.)?)?;
    let mut live = Live::default();
    let ModulePanel {
        content, fields, ..
    } = panel(
        &mut ui,
        song,
        spec,
        "Module",
        Links::default(),
        None,
        &mut live,
    )?;
    let rows = fields
        .iter()
        .map(|(key, entry)| Container::new(entry.element()).key(key.replace('/', "-")));
    let root = ui.mount_tree(
        Row::new([content, Column::new(rows.collect::<Vec<_>>()).key("tree")]).key("root"),
    )?;
    Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
    Ok(Mounted {
        ui,
        root,
        _live: live,
    })
}

impl Mounted {
    /// The part of a field's control on one side, `content` or `tree`.
    fn part(&self, side: &str, field: &str, part: &str) -> Result<WidgetId, Error> {
        let side_id = self.ui.find_descendant(&self.root, side)?.ok_or("side")?;
        // A field named "value" shares its key with the editor inside every row.
        let row = if field == "value" {
            let parent = if side == "content" {
                self.ui
                    .find_descendant(&side_id, "numbers")?
                    .ok_or("numbers")?
            } else {
                side_id
            };
            self.ui
                .children(&parent)?
                .into_iter()
                .find(|child| self.ui.key(child).is_ok_and(|key| key == field))
        } else {
            self.ui.find_descendant(&side_id, field)?
        }
        .ok_or_else(|| format!("{side} {field}"))?;
        self.ui
            .find_descendant(&row, part)?
            .ok_or_else(|| format!("{side} {field} {part}").into())
    }
    fn enter(&mut self, side: &str, field: &str, text: &str) -> Result<(), Error> {
        let value = self.part(side, field, "value")?;
        self.enter_value(&value, text)
    }
    fn enter_value(&mut self, value: &WidgetId, text: &str) -> Result<(), Error> {
        self.ui
            .text_command(value, pert_ui::TextCommand::BeginEdit)?;
        let mut driver = Driver::new(&mut self.ui);
        driver.settle().map_err(|e| e.to_string())?;
        driver.type_text(text).map_err(|e| e.to_string())?;
        driver.key(KeyCode::Enter).map_err(|e| e.to_string())?;
        driver.settle().map_err(|e| e.to_string())?;
        Ok(())
    }
    fn text(&mut self, side: &str, field: &str) -> Result<Option<SemanticValue>, Error> {
        let value = self.part(side, field, "value")?;
        Ok(Driver::new(&mut self.ui)
            .semantics(&value)
            .map_err(|e| e.to_string())?
            .value)
    }
}

fn fields(variant: &str, configuration: &Value) -> Result<Vec<Field>, Error> {
    field::read(ParameterOwner::Native(&definition(variant, configuration)?))
}

fn configuration(variant: &str) -> Result<Value, Error> {
    Ok(cases()
        .into_iter()
        .find(|(v, _)| *v == variant)
        .ok_or("type")?
        .1)
}

/// A type's sockets as a card draws them, every third one connected.
fn sockets(variant: &str) -> Result<Vec<crate::views::module_frame::Socket>, Error> {
    Ok(super::ModuleType::lookup(variant.into())
        .sockets()?
        .iter()
        .enumerate()
        .map(|(i, s)| s.shown(usize::from(i % 3 == 0)))
        .collect())
}

fn mount_frame(
    ui: &mut Runtime,
    variant: &str,
    title: &str,
    content: Element,
) -> Result<WidgetId, Error> {
    let kind = super::ModuleType::lookup(variant.into());
    let frame = crate::views::module_frame::ModuleFrame::new(
        ui,
        crate::views::patch::chrome(crate::icons::Icons::register(ui)?.as_ref(), title, &kind),
        content,
        &sockets(variant)?,
    )?;
    let row = Row::new([Element::new("card", frame)]).align(pert_ui::Align::Start);
    let root = ui.mount_tree(Column::new([row.key("row")]).key("root"))?;
    Ok(root)
}

/// The editor a card shows under `key`, and where it is on screen.
fn editor(mounted: &Mounted, key: &str) -> Result<(WidgetId, pert_ui::Rect), Error> {
    let content = mounted
        .ui
        .find_descendant(&mounted.root, "content")?
        .ok_or("content")?;
    let shown = mounted
        .ui
        .find_descendant(&content, key)?
        .ok_or(key.to_owned())?;
    let editor = mounted
        .ui
        .find_descendant(&shown, "editor")?
        .ok_or("editor")?;
    let bounds = mounted.ui.bounds(&editor)?.ok_or("editor bounds")?;
    Ok((editor, bounds))
}

/// A property the editor reports, by name.
fn reported(mounted: &Mounted, property: &str) -> Result<String, Error> {
    mounted
        .ui
        .inspect()
        .components
        .into_iter()
        .filter(|c| c.key == "editor")
        .find_map(|c| match c.details.properties.get(property) {
            Some(pert_ui::InspectValue::Text(text)) => Some(text.clone()),
            _ => None,
        })
        .ok_or_else(|| format!("no {property}").into())
}

/// Reported `x,y` points, moved onto the screen.
fn on_screen(text: &str, bounds: pert_ui::Rect) -> Result<Vec<pert_ui::Point>, Error> {
    text.split_whitespace()
        .map(|pair| {
            let (x, y) = pair.split_once(',').ok_or("point")?;
            Ok(pert_ui::Point::new(
                bounds.x() + x.parse::<f32>()?,
                bounds.y() + y.parse::<f32>()?,
            )?)
        })
        .collect()
}

fn pointer(ui: &mut Runtime, at: pert_ui::Point, kind: PointerKind) -> Result<(), Error> {
    Driver::new(ui)
        .pointer(at, kind)
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn revision(song: &Rc<RefCell<Song>>) -> u64 {
    song.borrow().core.snapshot().revision().ordinal().as_u64()
}

fn number(song: &Rc<RefCell<Song>>, node: &GraphNode, path: &str) -> Result<f64, Error> {
    read_back(song, node, path)?
        .as_f64()
        .ok_or_else(|| format!("{path} is not a number").into())
}

/// The card's diagnostic line, empty when nothing was refused.
fn diagnostic(mounted: &mut Mounted) -> Result<String, Error> {
    let content = mounted
        .ui
        .find_descendant(&mounted.root, "content")?
        .ok_or("content")?;
    let line = mounted
        .ui
        .find_descendant(&content, "field-diagnostic")?
        .ok_or("field-diagnostic")?;
    let text = mounted.ui.find_descendant(&line, "text")?.ok_or("text")?;
    Ok(Driver::new(&mut mounted.ui)
        .semantics(&text)
        .map_err(|e| e.to_string())?
        .name
        .unwrap_or_default())
}

/// The fixture's voice with an LFO and an empty matrix beside it.
fn matrix_document() -> Result<(Rc<RefCell<Song>>, GraphNode), Error> {
    matrix_document_with(|_| Ok(()))
}

/// The matrix fixture after `edit` changes the instrument's graph.
fn matrix_document_with(
    edit: impl FnOnce(&mut Value) -> Result<(), Error>,
) -> Result<(Rc<RefCell<Song>>, GraphNode), Error> {
    let mut project = Song::fixture()?;
    let graph = &mut project["instruments"][0]["patch"]["graph"];
    let nodes = graph["nodes"].as_array_mut().ok_or("nodes")?;
    nodes
        .push(json!({"id": "60", "description": "", "definition": {"lfo": configuration("lfo")?}}));
    nodes.push(
        json!({"id": "61", "description": "", "definition": {"mod_matrix": {
            "grid_size": "Grid2x2",
            "slots": (0..16).map(|position| json!({"position": position, "source": null,
                "destination": null, "amount": 0, "enabled": true, "script": null}))
                .collect::<Vec<_>>()
        }}}),
    );
    edit(graph)?;
    project["allocation"]["high_water"] = json!("100");
    let candidate: ProjectCandidate = serde_json::from_str(&project.to_string())?;
    let song = Song::of(candidate)?;
    let node = song.core.snapshot().document().data().instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::ModMatrix(_)))
        .ok_or("matrix")?
        .clone();
    Ok((Rc::new(RefCell::new(song)), node))
}

/// Mounts a matrix's card within its graph, as the instrument canvas does.
fn mount_in_graph(song: &Rc<RefCell<Song>>, node: &GraphNode) -> Result<Mounted, Error> {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1000., 4000., 1.)?)?;
    let mut live = Live::default();
    let graph = song.borrow().core.snapshot().document().data().instruments[0]
        .patch
        .graph
        .clone();
    let names = crate::views::patch::PatchNames::new(&graph.nodes)?;
    let scope = super::Scope {
        graph: &graph,
        names: &names,
        show: None,
        edit: None,
    };
    let ModulePanel {
        content, fields, ..
    } = panel(
        &mut ui,
        song,
        crate::views::module::ModuleSpec::read(node)?,
        "Mod matrix 1",
        Links::default(),
        Some(&scope),
        &mut live,
    )?;
    let rows = fields
        .iter()
        .map(|(key, entry)| Container::new(entry.element()).key(key.replace('/', "-")));
    let root = ui.mount_tree(
        Row::new([content, Column::new(rows.collect::<Vec<_>>()).key("tree")]).key("root"),
    )?;
    Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
    Ok(Mounted {
        ui,
        root,
        _live: live,
    })
}

impl Mounted {
    /// The routes the card shows, by slot.
    fn routes(&self) -> Vec<usize> {
        // A view stays and hides its content: the route's frame says.
        let shown = |slot: usize| -> Option<bool> {
            let route = self
                .ui
                .find_descendant(&self.root, &format!("route-{slot}"))
                .ok()??;
            let frame = self.ui.find_descendant(&route, "frame").ok()??;
            let id = self.ui.inspection_id(&frame).ok()?;
            let found = self.ui.query(&pert_ui::InspectionQuery::components(
                pert_ui::Selector::id(id),
            ));
            found.components.first().map(|c| c.visible)
        };
        (0..16).filter(|slot| shown(*slot) == Some(true)).collect()
    }
    /// The text of a label inside a route.
    fn route_text(&mut self, slot: usize, part: &str) -> Result<String, Error> {
        let route = self
            .ui
            .find_descendant(&self.root, &format!("route-{slot}"))?
            .ok_or("route")?;
        let part = self.ui.find_descendant(&route, part)?.ok_or("part")?;
        let text = self.ui.find_descendant(&part, "text")?.ok_or("text")?;
        Ok(Driver::new(&mut self.ui)
            .semantics(&text)
            .map_err(|e| e.to_string())?
            .name
            .unwrap_or_default())
    }
}

fn route_write(
    song: &Rc<RefCell<Song>>,
    node: &GraphNode,
    fields: &[(&str, &str)],
) -> Result<(), Error> {
    let expected = song.borrow().core.snapshot().revision().expected();
    let fields: Vec<_> = fields
        .iter()
        .map(|(path, token)| ((*path).to_owned(), (*token).to_owned()))
        .collect();
    song.borrow_mut()
        .write_fields_json(expected, node.id, &fields)?;
    follow_node(song, node.id)
}

/// A closed dropdown's choice as its value names it: "Group › Label" for a
/// grouped one, as the dropdown shows it.
fn chosen(d: &mut Driver<'_>, select: &pert_ui::WidgetId) -> Result<String, Error> {
    let semantics = d.semantics(select).map_err(|e| e.to_string())?;
    let Some(SemanticValue::Choice {
        label: Some(label),
        group,
        ..
    }) = semantics.value
    else {
        return Err("no choice".into());
    };
    Ok(group.map_or_else(|| label.clone(), |group| format!("{group} › {label}")))
}

/// Two routes with distinct playback outcomes. Read the updated node after both edits.
fn routed_matrix() -> Result<(Rc<RefCell<Song>>, GraphNode), Error> {
    let (song, node) = matrix_document()?;
    route_write(
        &song,
        &node,
        &[
            (
                "/slots/0/source",
                r#"{"signal":{"node":"60","port":"out"}}"#,
            ),
            (
                "/slots/0/destination",
                r#"{"node":"43","parameter":{"native":"cutoff"}}"#,
            ),
            ("/slots/0/amount", "0.4"),
        ],
    )?;
    route_write(
        &song,
        &node,
        &[
            ("/slots/1/source", r#"{"macro":"mod_wheel"}"#),
            (
                "/slots/1/destination",
                r#"{"node":"43","parameter":{"native":"resonance"}}"#,
            ),
            ("/slots/1/amount", "-0.25"),
        ],
    )?;
    let snapshot = song.borrow().core.snapshot();
    let current = snapshot.document().data().instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|candidate| candidate.id == node.id)
        .ok_or("matrix")?
        .clone();
    Ok((song, current))
}
