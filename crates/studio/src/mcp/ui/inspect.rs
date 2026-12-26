//! `ui_inspect`: a compact description of the mounted interface.
use super::{
    Code, RESULT, Refusal, Reply, encoded,
    owner::Owner,
    request::{Detail, Inspect},
};
use pert_ui::{
    ComponentInspection, InspectValue, InspectionQuery, Runtime, Selector, SemanticItem,
    SemanticRole, SemanticValue,
};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    hash::{BuildHasher, RandomState},
};

/// The most handles kept. The oldest are forgotten first.
const HANDLES: usize = 4096;

/// What a handle stood for when it was issued.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Seen {
    pub window: u64,
    pub bounds: Option<[f32; 4]>,
}

/// Handles given to the client, with the bounds it was told.
pub(super) struct Issued {
    session: String,
    seen: BTreeMap<u64, Seen>,
    order: VecDeque<u64>,
}

impl Default for Issued {
    fn default() -> Self {
        Self {
            // Random, so a handle from another process names nothing here.
            session: format!("{:x}", RandomState::new().hash_one("session")),
            seen: BTreeMap::new(),
            order: VecDeque::new(),
        }
    }
}

impl Issued {
    pub(super) fn issue(&mut self, component: &ComponentInspection) -> String {
        let seen = Seen {
            window: component.window,
            bounds: component.details.box_model.border_box,
        };
        if self.seen.insert(component.id, seen).is_none() {
            self.order.push_back(component.id);
            if self.order.len() > HANDLES
                && let Some(oldest) = self.order.pop_front()
            {
                self.seen.remove(&oldest);
            }
        }
        self.handle(component)
    }

    /// The text of a handle, without recording that the client has it.
    pub(super) fn handle(&self, component: &ComponentInspection) -> String {
        format!("{}-{}", self.session, component.id)
    }

    /// The component a handle names, if it is still mounted in its window.
    pub(super) fn resolve(
        &self,
        ui: &Runtime,
        handle: &str,
    ) -> Result<(ComponentInspection, Seen), Refusal> {
        let stale = || Refusal::new(Code::StaleTarget, "Inspect again to get a current target");
        let id: u64 = handle
            .strip_prefix(&self.session)
            .and_then(|rest| rest.strip_prefix('-'))
            .and_then(|id| id.parse().ok())
            .ok_or_else(stale)?;
        let seen = *self.seen.get(&id).ok_or_else(stale)?;
        let component = find(ui, id).ok_or_else(stale)?;
        if component.window != seen.window {
            return Err(stale());
        }
        Ok((component, seen))
    }
}

pub(super) fn select(ui: &Runtime, selector: Selector) -> Vec<ComponentInspection> {
    ui.query(&InspectionQuery::components(selector).detail(pert_ui::Detail::Full))
        .components
}

pub(super) fn find(ui: &Runtime, id: u64) -> Option<ComponentInspection> {
    select(ui, Selector::Id(id)).pop()
}

/// The part of a control inside its window and every scroll area around it.
pub(super) fn visible(component: &ComponentInspection) -> Option<[f32; 4]> {
    if !component.visible {
        return None;
    }
    let [x, y, w, h] = component.details.box_model.border_box?;
    let [cx, cy, cw, ch] = component.details.validation.clip?;
    let (left, top) = (x.max(cx), y.max(cy));
    let (right, bottom) = ((x + w).min(cx + cw), (y + h).min(cy + ch));
    (right > left && bottom > top).then_some([left, top, right - left, bottom - top])
}

pub(super) fn run(owner: &mut Owner, ui: &mut Runtime, request: &Inspect) -> Reply {
    owner.connected()?;
    // Pending edits, and the first layout of a new window, belong to the answer.
    super::input::settle(ui)?;
    let revision = owner.app.revision()?;
    // Another document could skip or repeat controls between two pages.
    if request
        .revision
        .as_ref()
        .map_or(request.offset > 0, |r| *r != revision)
    {
        return Err(Refusal::new(
            Code::StaleRevision,
            "Start again without offset, or pass the revision of the first page",
        ));
    }
    let role = request.role.as_deref().map(parse_role).transpose()?;
    let found = match &request.within {
        Some(handle) => {
            let (target, _) = owner.issued.resolve(ui, handle)?;
            let mut inside = select(
                ui,
                Selector::within(Selector::Id(target.id), Selector::Window(target.window)),
            );
            // `within` can leave out the ancestor. It belongs to the answer.
            if !inside.iter().any(|c| c.id == target.id) {
                inside.insert(0, target);
            }
            inside
        }
        None => ui
            .native_windows()
            .iter()
            .flat_map(|window| select(ui, Selector::Window(window.id())))
            .collect(),
    };
    let name = request.name.as_ref().map(|name| name.to_lowercase());
    let matches: Vec<_> = found
        .iter()
        .filter(|c| {
            let semantics = c.details.semantics.as_ref();
            // An editor drawn as one control may have no role of its own.
            let useful = semantics.is_some_and(|s| role.is_some() || !decoration(s))
                || c.focused
                || c.details.validation.interactive
                || request.key.is_some();
            (request.all || (useful && visible(c).is_some()))
                && request.key.as_ref().is_none_or(|key| *key == c.key)
                && role.is_none_or(|role| semantics.is_some_and(|s| s.role == role))
                && name.as_ref().is_none_or(|name| {
                    semantics
                        .and_then(|s| s.name.as_ref())
                        .is_some_and(|own| own.to_lowercase().contains(name))
                })
        })
        .collect();
    let main = ui.primary_window().id();
    let mut body = json!({
        "revision": revision,
        "matched": matches.len(),
        "controls": [],
        "truncated": false,
        "next_offset": null,
    });
    // Room for the largest `next_offset` and a longer `truncated`.
    let mut room = RESULT.saturating_sub(encoded(&body) + 24);
    let mut controls = Vec::new();
    let mut next = request.offset;
    for component in matches.iter().skip(request.offset) {
        let mut item = describe(component, request.detail, main);
        item.insert("target".into(), owner.issued.handle(component).into());
        let mut item = Value::Object(item);
        // One control that cannot fit alone is shortened, or paging would stop.
        if controls.is_empty() {
            shorten(&mut item, room);
        }
        let size = encoded(&item) + 1;
        if size > room {
            break;
        }
        room -= size;
        // Only now, or an old handle would pass with bounds nobody was told.
        owner.issued.issue(component);
        controls.push(item);
        next += 1;
    }
    let more = next < matches.len();
    let cut = controls.iter().any(|c| c.get("shortened").is_some());
    body["controls"] = controls.into();
    body["truncated"] = (more || cut).into();
    if more {
        body["next_offset"] = next.into();
    }
    Ok(body)
}

/// Closed help and dialogs, and lines between groups, show nothing to act on.
fn decoration(semantics: &pert_ui::Semantics) -> bool {
    match semantics.role {
        SemanticRole::Separator => true,
        SemanticRole::Tooltip | SemanticRole::Dialog | SemanticRole::AlertDialog => {
            semantics.expanded == Some(false)
        }
        _ => false,
    }
}

/// Removes the least useful detail until the control fits.
pub(super) fn shorten(item: &mut Value, room: usize) {
    if encoded(item) < room {
        return;
    }
    item["shortened"] = true.into();
    while encoded(item) >= room {
        let Some(rows) = item.get_mut("items").and_then(Value::as_array_mut) else {
            break;
        };
        if rows.is_empty() {
            break;
        }
        // Halving measures a long list only a few times.
        rows.truncate(rows.len() / 2);
    }
    for field in ["state", "items", "help", "value", "name", "key"] {
        if encoded(item) < room {
            return;
        }
        if let Some(fields) = item.as_object_mut() {
            fields.remove(field);
        }
    }
}

pub(super) fn describe(
    component: &ComponentInspection,
    detail: Detail,
    main: u64,
) -> Map<String, Value> {
    let mut item = Map::new();
    item.insert("key".into(), component.key.clone().into());
    if component.window != main {
        item.insert("window".into(), component.window.into());
    }
    if component.focused {
        item.insert("focused".into(), true.into());
    }
    let bounds = component.details.box_model.border_box;
    let shown = visible(component);
    if let Some(bounds) = bounds {
        item.insert("bounds".into(), rect(bounds));
    }
    match shown {
        None => {
            item.insert("hidden".into(), true.into());
        }
        // Only a clipped control needs both rectangles.
        Some(part) if bounds.map(rect) != Some(rect(part)) => {
            item.insert("visible".into(), rect(part));
        }
        Some(_) => {}
    }
    if let Some(semantics) = &component.details.semantics {
        item.insert("role".into(), role_name(semantics.role).into());
        let texts = [
            ("name", &semantics.name),
            (
                "help",
                if detail == Detail::Full {
                    &semantics.description
                } else {
                    &None
                },
            ),
        ];
        for (field, text) in texts {
            if let Some(text) = text {
                item.insert(field.into(), text.clone().into());
            }
        }
        if !semantics.protected
            && let Some(value) = &semantics.value
        {
            item.insert("value".into(), semantic_value(value));
        }
        for (field, set) in [
            ("disabled", semantics.disabled),
            ("read_only", semantics.read_only),
            ("invalid", semantics.invalid),
            ("warning", semantics.warning),
        ] {
            if set {
                item.insert(field.into(), true.into());
            }
        }
        if let Some(expanded) = semantics.expanded {
            item.insert("expanded".into(), expanded.into());
        }
        if detail == Detail::Full && !semantics.items.is_empty() {
            let origin = bounds.map_or([0., 0.], |[x, y, _, _]| [x, y]);
            let rows: Vec<_> = semantics.items.iter().map(|r| row(r, origin)).collect();
            item.insert("items".into(), rows.into());
        }
    }
    let protected = component
        .details
        .semantics
        .as_ref()
        .is_some_and(|s| s.protected);
    if detail == Detail::Full && !protected && !component.details.properties.is_empty() {
        let state: Map<_, _> = component
            .details
            .properties
            .iter()
            .map(|(name, value)| (name.clone(), plain(value)))
            .collect();
        item.insert("state".into(), state.into());
    }
    item
}

/// One drawn row. `at` is its middle, ready for an input step.
fn row(item: &SemanticItem, [x, y]: [f32; 2]) -> Value {
    let mut row = Map::new();
    if let Some(name) = &item.name {
        row.insert("name".into(), name.clone().into());
    }
    for (field, set) in [("selected", item.selected), ("disabled", item.disabled)] {
        if set {
            row.insert(field.into(), true.into());
        }
    }
    for (field, state) in [("expanded", item.expanded), ("checked", item.checked)] {
        if let Some(state) = state {
            row.insert(field.into(), state.into());
        }
    }
    if let Some(shortcut) = &item.shortcut {
        row.insert("shortcut".into(), shortcut.clone().into());
    }
    if let Some([left, top, width, height]) = item.bounds {
        let at = json!({"x": tenth(left - x + width / 2.), "y": tenth(top - y + height / 2.)});
        row.insert("at".into(), at);
    }
    row.into()
}

pub(super) fn rect(bounds: [f32; 4]) -> Value {
    bounds.map(tenth).to_vec().into()
}

/// Tenths of a pixel keep replies short and still hit any control.
fn tenth(value: f32) -> Value {
    number((f64::from(value) * 10.).round() / 10.)
}

/// Writes 4 instead of 4.0, which most counts and positions are.
fn number(value: f64) -> Value {
    if value.fract() == 0. && value.abs() < f64::from(i32::MAX) {
        // Whole and in range, so the cast is exact.
        return Value::from(value as i32);
    }
    value.into()
}

fn semantic_value(value: &SemanticValue) -> Value {
    match value {
        SemanticValue::Text(text) => text.clone().into(),
        SemanticValue::Bool(on) => (*on).into(),
        SemanticValue::Number {
            value,
            minimum,
            maximum,
        } => json!({"number":number(*value),"min":minimum.map(number),"max":maximum.map(number)}),
        SemanticValue::Choice {
            selected,
            count,
            label,
            ..
        } => json!({"selected":selected,"count":count,"label":label}),
        _ => Value::Null,
    }
}

pub(super) fn plain(value: &InspectValue) -> Value {
    match value {
        InspectValue::Bool(on) => (*on).into(),
        InspectValue::Number(value) => number(*value),
        InspectValue::Text(text) => text.clone().into(),
        InspectValue::List(list) => list.iter().map(plain).collect::<Vec<_>>().into(),
        InspectValue::Object(fields) => fields
            .iter()
            .map(|(name, value)| (name.clone(), plain(value)))
            .collect::<Map<_, _>>()
            .into(),
    }
}

fn role_name(role: SemanticRole) -> String {
    let mut name = String::new();
    for c in format!("{role:?}").chars() {
        if c.is_ascii_uppercase() && !name.is_empty() {
            name.push('_');
        }
        name.push(c.to_ascii_lowercase());
    }
    name
}

const ROLES: &[SemanticRole] = &[
    SemanticRole::Label,
    SemanticRole::Button,
    SemanticRole::Link,
    SemanticRole::Checkbox,
    SemanticRole::Switch,
    SemanticRole::RadioGroup,
    SemanticRole::SegmentedChoice,
    SemanticRole::Slider,
    SemanticRole::NumberInput,
    SemanticRole::TextInput,
    SemanticRole::SearchInput,
    SemanticRole::MultilineTextInput,
    SemanticRole::Readout,
    SemanticRole::ProgressIndicator,
    SemanticRole::ComboBox,
    SemanticRole::ListBox,
    SemanticRole::Menu,
    SemanticRole::MenuBar,
    SemanticRole::TabList,
    SemanticRole::View,
    SemanticRole::Group,
    SemanticRole::Field,
    SemanticRole::ScrollArea,
    SemanticRole::List,
    SemanticRole::Tree,
    SemanticRole::Table,
    SemanticRole::Cell,
    SemanticRole::Toolbar,
    SemanticRole::Dialog,
    SemanticRole::AlertDialog,
    SemanticRole::Alert,
    SemanticRole::Notifications,
    SemanticRole::Tooltip,
    SemanticRole::Popover,
    SemanticRole::Window,
    SemanticRole::Splitter,
    SemanticRole::Separator,
    SemanticRole::Image,
];

fn parse_role(name: &str) -> Result<SemanticRole, Refusal> {
    ROLES
        .iter()
        .copied()
        .find(|role| role_name(*role) == name)
        .ok_or_else(|| {
            let known: Vec<_> = ROLES.iter().map(|role| role_name(*role)).collect();
            Refusal::new(
                Code::InvalidRequest,
                format!("Unknown role. Use one of {}", known.join(", ")),
            )
        })
}
