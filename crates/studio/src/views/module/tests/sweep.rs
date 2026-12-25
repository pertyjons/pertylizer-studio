//! Exercise the real outline row bindings alongside their isolated module cards.
use super::*;
use perty_project::authoring::operations::HistoryDirection::{self, Redo, Undo};

type Owner = Rc<RefCell<Song>>;

fn sampler() -> Result<(Owner, GraphNode, Value), Error> {
    use perty_project::{
        authoring::AllocationAuthority,
        sampling::{SampleMap, SampleZone, SamplingData, ZoneSelection},
    };
    let (mut data, assets) = sample_map_fixture::fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let mut maps = data.sampling.maps().to_vec();
    let zone = maps
        .first()
        .and_then(|map| map.zones().first())
        .ok_or("Missing source zone")?;
    let id = batch.allocate()?;
    maps.push(SampleMap::new(
        id,
        "Alternate".into(),
        ZoneSelection::FirstMatch,
        vec![SampleZone::new(
            batch.allocate()?,
            zone.sample(),
            zone.settings(),
        )],
    )?);
    data.allocation = batch.candidate_snapshot(&authority)?;
    data.sampling = SamplingData::new(data.sampling.samples().to_vec(), maps)?;
    let node = data
        .master
        .effects
        .nodes
        .iter()
        .find(|node| matches!(node.definition, NodeDefinition::Sampler(_)))
        .ok_or("Missing sampler")?
        .clone();
    let song = Song::from_document(crate::document::open_core(data, assets)?)?;
    Ok((Rc::new(RefCell::new(song)), node, json!(id)))
}

// Author one end of each slot so all sixteen route cards are visible.
fn matrix() -> Result<(Owner, GraphNode), Error> {
    matrix_document_with(|graph| {
        let slots = graph["nodes"]
            .as_array_mut()
            .ok_or("nodes")?
            .iter_mut()
            .find(|node| node["definition"].get("mod_matrix").is_some())
            .ok_or("matrix")?["definition"]["mod_matrix"]["slots"]
            .as_array_mut()
            .ok_or("slots")?;
        for slot in slots {
            slot["source"] = json!({"signal":{"node":"60","port":"out"}});
        }
        Ok(())
    })
}

fn fields_for(song: &Owner, node: &GraphNode) -> Result<Vec<Field>, Error> {
    let owner = match &node.definition {
        NodeDefinition::Script(definition) => ParameterOwner::Script {
            definition,
            hosted: false,
        },
        native => ParameterOwner::Native(native),
    };
    let mut fields = field::read(owner)?;
    if matches!(node.definition, NodeDefinition::ModMatrix(_)) {
        let snapshot = song.borrow().core.snapshot();
        let graph = &snapshot.document().data().instruments[0].patch.graph;
        let names = crate::views::patch::PatchNames::new(&graph.nodes)?;
        let scope = super::super::Scope {
            graph,
            names: &names,
            show: None,
            edit: None,
        };
        super::super::routes::Choices::new(&scope, node.id)?.apply(&mut fields, &scope);
    }
    Ok(fields)
}

fn settle(m: &mut Mounted) -> Result<(), Error> {
    Driver::new(&mut m.ui).settle().map_err(|e| e.to_string())?;
    Ok(())
}

fn expand(m: &mut Mounted, fields: &[Field]) -> Result<(), Error> {
    for section in plan::plan(fields).sections {
        let group = format!("group-{}", section.place.group);
        let mut keys = Vec::new();
        if !section.open() {
            keys.push(group);
        }
        for table in section.tables {
            if table.rows.len() > plan::OPEN_ROWS {
                keys.push(format!(
                    "table-{}",
                    table.title.to_lowercase().replace(' ', "-")
                ));
            }
        }
        for key in keys {
            if let Some(id) = m.ui.find_descendant(&m.root, &key)? {
                m.ui.focus(&id)?;
                Driver::new(&mut m.ui)
                    .key(KeyCode::Enter)
                    .map_err(|e| e.to_string())?;
                settle(m)?;
            }
        }
    }
    Ok(())
}

fn control(m: &Mounted, f: &Field, side: &str) -> Result<WidgetId, Error> {
    let key = f.key().replace('/', "-");
    let part = match f.kind {
        Kind::Choice { .. } => "select",
        Kind::Switch => "toggle",
        _ => "value",
    };
    m.part(side, &key, part)
}

fn value(m: &mut Mounted, id: &WidgetId) -> Result<SemanticValue, Error> {
    Driver::new(&mut m.ui)
        .semantics(id)
        .map_err(|e| e.to_string())?
        .value
        .ok_or_else(|| "No value".into())
}

fn edit(m: &mut Mounted, f: &Field, map: &Value, id: &WidgetId) -> Result<Value, Error> {
    let expected = match &f.kind {
        Kind::Dial(travel) => {
            let initial: f32 = serde_json::from_value(f.value.clone())?;
            let end = if initial == travel.minimum {
                travel.maximum
            } else {
                travel.minimum
            };
            let text = f.readout.exact(end);
            if matches!(value(m, id)?, SemanticValue::Number { .. }) {
                m.ui.focus(id)?;
                let key = if initial == travel.minimum {
                    KeyCode::End
                } else {
                    KeyCode::Home
                };
                Driver::new(&mut m.ui).key(key).map_err(|e| e.to_string())?;
            } else {
                m.enter_value(id, &text)?;
            }
            json!(end)
        }
        Kind::Step { minimum, maximum } => {
            let end = if f.value.as_i64() == Some(*minimum) {
                maximum
            } else {
                minimum
            };
            m.enter_value(id, &end.to_string())?;
            json!(end)
        }
        Kind::Switch => {
            Driver::new(&mut m.ui)
                .click(id)
                .map_err(|e| e.to_string())?;
            json!(!f.value.as_bool().ok_or("Not a switch")?)
        }
        Kind::Choice { options, .. } => {
            if options.len() < 2 {
                return Err("Expected at least two options".into());
            }
            if matches!(value(m, id)?, SemanticValue::Text(_)) {
                let current = options
                    .iter()
                    .position(|o| o.value == f.value)
                    .ok_or("Unknown waveform")?;
                let (key, next) = if current == 0 {
                    (KeyCode::ArrowRight, 1)
                } else {
                    (KeyCode::ArrowLeft, current - 1)
                };
                m.ui.focus(id)?;
                Driver::new(&mut m.ui).key(key).map_err(|e| e.to_string())?;
                settle(m)?;
                return Ok(options[next].value.clone());
            }
            let index = usize::from(options[0].value == f.value);
            let mut d = Driver::new(&mut m.ui);
            d.click(id).map_err(|e| e.to_string())?;
            d.key(KeyCode::Home).map_err(|e| e.to_string())?;
            if index > 0 {
                d.key(KeyCode::ArrowDown).map_err(|e| e.to_string())?;
            }
            d.key(KeyCode::Enter).map_err(|e| e.to_string())?;
            options[index].value.clone()
        }
        Kind::Reference(_) => {
            if f.path != "/map" {
                return Err("Unexpected reference".into());
            }
            m.enter_value(id, &map.to_string())?;
            map.clone()
        }
    };
    settle(m)?;
    Ok(expected)
}

fn history(
    m: &mut Mounted,
    song: &Owner,
    node: &GraphNode,
    direction: HistoryDirection,
) -> Result<(), Error> {
    let expected = song.borrow().core.snapshot().revision().expected();
    song.borrow_mut().core.change_history(expected, direction)?;
    follow_node(song, node.id)?;
    settle(m)
}

fn card(m: &mut Mounted, variant: &str, f: &Field) -> Result<Option<WidgetId>, Error> {
    let id = match (variant, f.key()) {
        // The route list replaces the grid on the card. The outline retains it.
        ("mod_matrix", "grid_size") => return Ok(None),
        ("mod_matrix", _) => {
            let (_, slot, part) = f.cell().ok_or("Missing slot")?;
            let route =
                m.ui.find_descendant(&m.root, &format!("route-{slot}"))?
                    .ok_or("Missing route")?;
            let (container, key) = match part {
                "enabled" => ("amount", "toggle"),
                "amount" => ("amount", "value"),
                _ => (part, "select"),
            };
            let row =
                m.ui.find_descendant(&route, container)?
                    .ok_or("Missing route control")?;
            m.ui.find_descendant(&row, key)?
                .ok_or("Missing route value")?
        }
        ("oscillator" | "lfo" | "sub_oscillator", "waveform") => editor(m, "waveform-editor")?.0,
        ("mixer", key) if key == "master" || key.starts_with("input_levels/") => {
            let bank = editor(m, "faders")?.0;
            let index = key.strip_prefix("input_levels/").unwrap_or("8");
            m.ui.find(&bank, &[&format!("strip-{index}"), "scale", "level"])?
                .ok_or("Missing fader")?
        }
        _ => control(m, f, "content")?,
    };
    Ok(Some(id))
}

#[derive(Debug, PartialEq)]
struct State {
    native: Value,
    tree: SemanticValue,
    card: Option<SemanticValue>,
}

fn state(
    m: &mut Mounted,
    song: &Owner,
    node: &GraphNode,
    variant: &str,
    f: &Field,
) -> Result<State, Error> {
    let native = read_back(song, node, &f.path)?;
    let id = control(m, f, "tree")?;
    let tree = value(m, &id)?;
    let card = card(m, variant, f)?
        .map(|widget| value(m, &widget))
        .transpose()?;
    let correct = match (&f.kind, &tree) {
        (Kind::Dial(_), SemanticValue::Text(text)) => {
            *text == f.readout.exact(serde_json::from_value(native.clone())?)
        }
        (Kind::Step { .. } | Kind::Reference(_), SemanticValue::Text(text)) => {
            *text == serde_json::to_string(&native)?
        }
        (Kind::Switch, SemanticValue::Bool(on)) => native == *on,
        (Kind::Choice { .. }, SemanticValue::Choice { label: Some(_), .. }) => {
            chosen(&mut Driver::new(&mut m.ui), &id)? == f.shown(&native)
        }
        _ => false,
    };
    if !correct {
        return Err(format!("Tree {tree:?} disagrees with {native}").into());
    }
    let agrees = match (&card, &tree) {
        (
            Some(SemanticValue::Text(label)),
            SemanticValue::Choice {
                label: Some(choice),
                ..
            },
        ) => label == choice,
        (Some(SemanticValue::Number { value, .. }), _) => {
            *value == f64::from(serde_json::from_value::<f32>(native.clone())?)
        }
        (Some(view), _) => *view == tree,
        (None, _) => variant == "mod_matrix" && f.key() == "grid_size",
    };
    if !agrees {
        return Err(format!("Card {card:?} disagrees with {tree:?}").into());
    }
    if variant == "lfo" && f.key() == "tempo_sync" {
        let cycle =
            m.ui.find_descendant(&m.root, "cycle-source")?
                .ok_or("Missing LFO source")?;
        let expected = if native == true {
            "Authored cycle: Div"
        } else {
            "Authored cycle: Rate"
        };
        if Driver::new(&mut m.ui)
            .semantics(&cycle)
            .map_err(|e| e.to_string())?
            .name
            .as_deref()
            != Some(expected)
        {
            return Err("Wrong LFO cycle source".into());
        }
    }
    Ok(State { native, tree, card })
}

fn siblings(song: &Owner, node: &GraphNode, f: &Field) -> Result<Value, Error> {
    let mut fields = song.borrow().parameters(node.id)?;
    fields
        .as_array_mut()
        .ok_or("Missing parameters")?
        .retain(|other| other["path"] != f.path);
    Ok(fields)
}

fn exercise(
    m: &mut Mounted,
    song: &Owner,
    node: &GraphNode,
    variant: &str,
    f: &Field,
    map: &Value,
) -> Result<Value, Error> {
    let before = state(m, song, node, variant, f)?;
    if before.native != f.value {
        return Err("Field does not match the mounted fixture".into());
    }
    let original = song.borrow().core.snapshot();
    let position = song.borrow().core.history_position()?.get();
    let unchanged = siblings(song, node, f)?;
    let mut changes = Vec::new();
    for side in ["tree", "card"] {
        let fixed = variant == "script" && matches!(f.kind, Kind::Reference(_));
        // Each refusal must produce fresh feedback.
        if fixed {
            *m = mount(song, node)?;
        }
        // Reacquire after history. Dynamic content can replace a control.
        let id = if side == "tree" {
            control(m, f, "tree")?
        } else if let Some(widget) = card(m, variant, f)? {
            widget
        } else {
            continue;
        };
        if fixed {
            if !diagnostic(m)?.is_empty() {
                return Err("Stale diagnostic".into());
            }
            let revision = song.borrow().core.snapshot().revision();
            m.enter_value(&id, "2")?;
            if song.borrow().core.snapshot().revision() != revision
                || diagnostic(m)?.is_empty()
                || read_back(song, node, &f.path)? != before.native
            {
                return Err("Fixed declaration must reject the edit with feedback".into());
            }
            changes.push(json!({"side":side,"refused":true}));
            continue;
        }
        let expected = edit(m, f, map, &id)?;
        let after = state(m, song, node, variant, f)?;
        let valid = match f.kind {
            // The register stores f32 values. Compare at that precision without an epsilon.
            Kind::Dial(_) => {
                serde_json::from_value::<f32>(after.native.clone())?
                    == serde_json::from_value::<f32>(expected.clone())?
            }
            _ => after.native == expected,
        };
        if !valid
            || after.native == before.native
            || after.tree == before.tree
            || after.card.is_some() && after.card == before.card
        {
            return Err(format!("{side} was {before:?} expected {expected} got {after:?}").into());
        }
        if siblings(song, node, f)? != unchanged {
            return Err(format!("{side} changed a sibling parameter").into());
        }
        let changed = song.borrow().core.snapshot();
        if song.borrow().core.history_position()?.get() != position + 1 {
            return Err("Expected exactly one edit".into());
        }
        for (direction, wanted, document) in [
            (Undo, &before, &original),
            (Redo, &after, &changed),
            (Undo, &before, &original),
        ] {
            history(m, song, node, direction)?;
            let observed = state(m, song, node, variant, f)?;
            if observed != *wanted
                || song.borrow().core.snapshot().document() != document.document()
            {
                return Err(format!("{direction:?} mismatch {observed:?} != {wanted:?}").into());
            }
        }
        changes.push(json!({"side":side,"native":after.native}));
    }
    Ok(json!({"initial":before.native,"checks":changes}))
}

fn distinct_controls(m: &mut Mounted, variant: &str, fields: &[Field]) -> Result<(), Error> {
    let mut ids = BTreeSet::new();
    for field in fields {
        let tree = control(m, field, "tree")?;
        for widget in [Some(tree), card(m, variant, field)?].into_iter().flatten() {
            if !ids.insert(m.ui.inspection_id(&widget)?) || m.ui.bounds(&widget)?.is_none() {
                return Err(
                    format!("Shared or unmeasured control for {variant}{}", field.path).into(),
                );
            }
        }
    }
    Ok(())
}

fn script() -> Result<(Owner, GraphNode), Error> {
    let project = coverage::script_fixture()?;
    let node = GraphNode {
        id: project.script,
        description: "YAMS Script".into(),
        definition: project.definition(project.script)?,
    };
    Ok((Rc::new(RefCell::new(project.song)), node))
}

fn run_module(variant: &str, config: &Value) -> Result<Vec<Value>, Error> {
    let mut rows = Vec::new();
    let mut map = Value::Null;
    let (song, node) = match variant {
        "sampler" => {
            let (song, node, alternate) = sampler()?;
            map = alternate;
            (song, node)
        }
        "mod_matrix" => matrix()?,
        "script" => script()?,
        _ => document(variant, config)?,
    };
    let fields = fields_for(&song, &node)?;
    let mut m = if variant == "mod_matrix" {
        mount_in_graph(&song, &node)?
    } else {
        mount(&song, &node)?
    };
    expand(&mut m, &fields)?;
    distinct_controls(&mut m, variant, &fields)?;
    let mut blocked = false;
    for f in &fields {
        let mut row = json!({"variant":variant,"path":f.path,"label":f.label});
        if blocked {
            row["error"] = json!("Not run after an earlier failure in this fixture");
            rows.push(row);
            continue;
        }
        match exercise(&mut m, &song, &node, variant, f, &map) {
            Ok(result) => row["result"] = result,
            Err(error) => {
                let detail = format!("{variant}{}: {error}", f.path);
                blocked = true;
                row["error"] = json!(detail);
            }
        }
        rows.push(row);
    }

    Ok(rows)
}

fn sweep(cases: impl IntoIterator<Item = (&'static str, Value)>) -> Vec<Value> {
    let mut rows = Vec::new();
    for (variant, config) in cases {
        match run_module(variant, &config) {
            Ok(results) => rows.extend(results),
            Err(error) => {
                rows.push(
                    json!({"variant":variant,"error":format!("Fixture setup failed: {error}")}),
                );
            }
        }
    }
    rows
}

#[test]
fn setup_error_keeps_other_modules() -> Result<(), Error> {
    let rows = sweep([
        ("filter", configuration("filter")?),
        ("lfo", Value::Null),
        ("mixer", configuration("mixer")?),
    ]);
    for variant in ["filter", "mixer"] {
        assert!(
            rows.iter()
                .any(|r| r["variant"] == variant && r["result"].is_object())
        );
    }
    assert!(
        rows.iter()
            .any(|r| r["variant"] == "lfo" && r["error"].is_string() && r.get("path").is_none())
    );
    Ok(())
}

#[test]
fn registered_fields_and_script_declarations() -> Result<(), Error> {
    let rows = sweep(cases().into_iter().chain([("script", Value::Null)]));
    if let Some(path) = std::env::var_os("STUDIO_UI_EVIDENCE") {
        let mut file = tempfile::Builder::new()
            .prefix("interactions-")
            .suffix(".json")
            .tempfile_in(path)?;
        serde_json::to_writer_pretty(&mut file, &rows)?;
        let (_, path) = file.keep()?;
        eprintln!("Interaction results in {}", path.display());
    }
    let mut seen = BTreeSet::new();
    for row in &rows {
        if let Some(error) = row.get("error") {
            return Err(format!("{}: {error}", row["variant"]).into());
        }
        let variant = row["variant"].as_str().ok_or("Missing variant")?;
        let path = row["path"].as_str().ok_or("Missing field path")?;
        assert!(seen.insert((variant, path)), "Duplicate {variant}{path}");
    }
    for domain in REGISTER {
        assert!(
            seen.contains(&(domain.variant, domain.path)),
            "Missing {}{}",
            domain.variant,
            domain.path
        );
    }
    assert_eq!(
        seen.iter()
            .filter(|(variant, _)| *variant == "script")
            .count(),
        3
    );
    assert_eq!(rows.len(), REGISTER.len() + 3);
    Ok(())
}
