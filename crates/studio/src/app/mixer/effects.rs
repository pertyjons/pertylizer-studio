//! The Effects page: the chain of the shown strip and the controls of one effect in it.
use super::chain::{Chain, ChainId, Direction, catalogue};
use super::meters;
use crate::components::status::Message;
use crate::{
    app::{Retained, playback::MeterWindow, roll::panels::source::BrowserRow, shell::views::Views},
    components::toolbar,
    document::{Error, app_error},
    views::module::{Live, controls},
};
use pert_ui::{
    Align, Icon, PickChoice, PickItem, QuickPick, QuickPickController, StateOwner, TextStyle,
    component::*, prelude::*,
};
use perty_project::{
    authoring::{
        operations::ProjectOperation as Op, parameter_fields::ParameterOwner, presentation,
        revision::ProjectRevision,
    },
    graph::{GraphNode, NodeDefinition},
    identity::NodeId,
};
use perty_render::owned_patch::jobs::live_parameters::is_live_candidate;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

/// The effect whose controls show, and its place, which the next one takes over when it
/// disappears.
type Selected = Option<(NodeId, usize)>;

struct State {
    chain: ChainId,
    views: Views,
    icons: Rc<crate::icons::Icons>,
    levels: ReadSignal<Option<Rc<MeterWindow>>>,
    message: crate::console::EditorStatus,
    /// One for the whole life of the page, because the mounted picker keeps its first.
    picker: QuickPickController,
    selected: Cell<Selected>,
    /// The effects that the mounted content was built for.
    shown: RefCell<Option<Vec<(NodeId, String, bool)>>>,
    /// Content that waits for the page to take it.
    ready: RefCell<Option<Element>>,
    built: Signal<u64>,
    /// The page must be built again for another selected effect.
    asked: Cell<bool>,
    /// Content for a page that is gone would keep itself and its controls alive.
    gone: Cell<bool>,
}

/// Follows the document by itself. The inspector around it is drawn again for every
/// revision, but the page keeps its content, so a gesture in it goes on.
struct Page {
    state: Rc<State>,
    revision: ReadSignal<ProjectRevision>,
    seen: Option<ProjectRevision>,
}

pub(in crate::app) fn page(
    ui: &impl StateOwner,
    views: &Views,
    icons: &Rc<crate::icons::Icons>,
    levels: ReadSignal<Option<Rc<MeterWindow>>>,
    revision: ReadSignal<ProjectRevision>,
    message: &crate::console::EditorStatus,
    chain: ChainId,
) -> Element {
    let state = Rc::new(State {
        chain,
        views: views.clone(),
        icons: icons.clone(),
        levels,
        message: message.clone(),
        picker: QuickPickController::new(ui),
        selected: Cell::new(None),
        shown: RefCell::default(),
        ready: RefCell::default(),
        built: ui.signal(0),
        asked: Cell::new(false),
        gone: Cell::new(false),
    });
    let page = Page {
        state,
        revision,
        seen: None,
    };
    Element::new(chain.key(), page)
}

impl Drop for Page {
    fn drop(&mut self) {
        self.state.gone.set(true);
        self.state.ready.take();
    }
}

impl Component for Page {
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let revision = cx.read(&self.revision)?;
        cx.read(&self.state.built.read_only())?;
        if self.seen != Some(revision) || self.state.asked.get() {
            cx.notifier().request();
        }
        if let Some(content) = self.state.ready.take() {
            cx.request_children(vec![content]);
        }
        Ok(())
    }
    fn deliver_notifications(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        let revision = self.revision.get()?;
        let asked = self.state.asked.replace(false);
        if self.seen.replace(revision) != Some(revision) || asked {
            let state = self.state.clone();
            cx.defer(move |ui| state.follow(ui))?;
        }
        Ok(())
    }
}

fn effect_name(node: &GraphNode) -> Result<(&'static str, &'static str), Error> {
    Ok(presentation::module_type(&node.definition)?
        .map_or(("effect", "Effect"), |module| (module.variant, module.name)))
}

impl State {
    /// Brings the controls to the document's values, or builds the page again when the
    /// chain itself has changed.
    fn follow(self: &Rc<Self>, ui: &mut Runtime) -> Result<(), RuntimeError> {
        if self.gone.get() {
            return Ok(());
        }
        let snapshot = self.views.snapshot();
        // Without the chain's owner, the inspector shows something else.
        let Ok(chain) = self.chain.read(&snapshot) else {
            return Ok(());
        };
        let effects = roster(&chain).map_err(app_error)?;
        if self.shown.borrow().as_ref() == Some(&effects) {
            let Some((node, _)) = self.selected.get() else {
                return Ok(());
            };
            return crate::song::follow_node(self.views.owner(), node).map_err(app_error);
        }
        self.build(ui)
    }

    fn build(self: &Rc<Self>, ui: &mut Runtime) -> Result<(), RuntimeError> {
        let content = self.content(ui).unwrap_or_else(|error| {
            // The chain is saved. Only its controls are missing.
            self.shown.take();
            Label::new(format!("Cannot show the effects: {error}"))
                .overflow(pert_ui::TextOverflow::Wrap)
                .key("effects-unavailable")
        });
        self.ready.replace(Some(content));
        self.built.set(self.built.get()?.wrapping_add(1))
    }

    fn content(self: &Rc<Self>, ui: &mut Runtime) -> Result<Element, Error> {
        let snapshot = self.views.snapshot();
        let chain = self.chain.read(&snapshot)?;
        let effects = chain.effects();
        let selected = self.selected.get().and_then(|(id, place)| {
            (effects.iter().position(|effect| effect.node.id == id))
                .or_else(|| effects.len().checked_sub(1).map(|last| place.min(last)))
        });
        let selected = selected.or((!effects.is_empty()).then_some(0));
        self.selected
            .set(selected.and_then(|at| effects.get(at).map(|effect| (effect.node.id, at))));

        let mut rows = vec![self.add_button()];
        for (at, effect) in effects.iter().enumerate() {
            rows.push(self.row(
                &effect.node,
                effect.bypassed,
                at,
                effects.len(),
                selected == Some(at),
            )?);
        }
        if effects.is_empty() {
            rows.push(Label::new("No effects. The sound passes unchanged.").key("no-effects"));
        }
        if let Some(effect) = selected.and_then(|at| effects.get(at)) {
            let node = &effect.node;
            let mut live = Live::default();
            let panel = controls(ui, self.views.owner(), node, &mut live)?;
            let hint = Label::new(hint(node)?)
                .style(TextStyle::Caption)
                .overflow(pert_ui::TextOverflow::Wrap);
            let mut items = Vec::with_capacity(3);
            match node.definition {
                NodeDefinition::Compressor(_) => {
                    items.push(meters::gain_reduction(self.levels.clone(), node.id, 24.0));
                }
                NodeDefinition::NoiseGate(_) => {
                    items.push(meters::gain_reduction(self.levels.clone(), node.id, 60.0));
                }
                _ => {}
            }
            items.push(panel);
            items.push(hint.key("live-hint"));
            let body = Column::new(items)
                .gap(8)
                .align(Align::Stretch)
                .key("body");
            // New bindings need new controls, so each build gets its own key.
            let key = format!("controls-{}", self.built.get()?);
            let retained = Retained::new(body, live).key(key);
            rows.push(Column::new([retained]).key("effect-controls"));
        }
        self.shown.replace(Some(roster(&chain)?));
        Ok(Column::new(rows)
            .gap(4)
            .align(Align::Stretch)
            .key("effects"))
    }

    fn add_button(self: &Rc<Self>) -> Element {
        let items: Vec<_> = catalogue()
            .map(|module| {
                PickItem::new(module.variant, module.name)
                    .icon(self.icons.module(module.variant))
                    .detail(module.description)
            })
            .collect();
        let open = self.picker.clone();
        let button = toolbar::primary(
            "add-effect",
            Icon::Add,
            "Add effect",
            "Add an effect last in the chain",
            move |_| open.open(items.clone()),
        );
        let state = self.clone();
        QuickPick::new(self.picker.clone(), button, move |cx, item| {
            let (state, kind) = (state.clone(), item.key.clone());
            cx.defer(move |ui| {
                if state.edit(ui, |chain| chain.add(&kind))? {
                    let snapshot = state.views.snapshot();
                    let added = (state.chain.read(&snapshot))
                        .and_then(|chain| roster(&chain))
                        .map_err(app_error)?;
                    let place = added.len().saturating_sub(1);
                    state
                        .selected
                        .set(added.last().map(|(id, _, _)| (*id, place)));
                }
                Ok(())
            })?;
            Ok(PickChoice::Done)
        })
        .placeholder("Search effects")
        .name("Add effect")
        .key("effect-picker")
    }

    fn row(
        self: &Rc<Self>,
        node: &GraphNode,
        bypassed: bool,
        at: usize,
        count: usize,
        selected: bool,
    ) -> Result<Element, Error> {
        let id = node.id;
        let (variant, name) = effect_name(node)?;
        let state = self.clone();
        let select = BrowserRow {
            transfer: None,
            name: name.to_owned(),
            help: format!("Show the controls of {name}"),
            usage: bypassed.then(|| "Bypassed".to_owned()),
            selected,
        }
        .build(format!("effect-{}", id.as_u64()), move || {
            state.selected.set(Some((id, at)));
            state.shown.take();
            state.asked.set(true);
            state.built.set(state.built.get()?.wrapping_add(1))
        });
        let bypass_state = self.clone();
        let bypass_help = if bypassed {
            format!("Enable {name}")
        } else {
            format!("Bypass {name}")
        };
        let bypass = pert_ui::InlineToggle::controlled(bypassed, bypass_help, move |cx, _| {
            let state = bypass_state.clone();
            cx.defer(move |ui| state.edit(ui, |chain| chain.toggle_bypass(id)).map(|_| ()))?;
            Ok(())
        })
        .glyph("B")
        .key("bypass");
        let edit = |key: &str,
                    icon: Icon,
                    help: String,
                    enabled: bool,
                    make: fn(&Chain<'_>, NodeId) -> Result<Vec<Op>, Message>| {
            let state = self.clone();
            toolbar::action(key, icon, help.clone(), help, enabled, move |cx| {
                let state = state.clone();
                cx.defer(move |ui| state.edit(ui, |chain| make(chain, id)).map(|_| ()))?;
                Ok(())
            })
        };
        let row = Row::new([
            Label::new("")
                .leading_icon(self.icons.module(variant))
                .key("icon"),
            select.with_grow(1),
            bypass,
            edit(
                "up",
                Icon::ChevronUp,
                format!("Move {name} earlier"),
                at > 0,
                |chain, id| Ok(chain.shift(id, Direction::Up)?),
            ),
            edit(
                "down",
                Icon::ChevronDown,
                format!("Move {name} later"),
                at + 1 < count,
                |chain, id| Ok(chain.shift(id, Direction::Down)?),
            ),
            edit(
                "remove",
                Icon::Delete,
                format!("Remove {name}"),
                true,
                |chain, id| chain.remove(id),
            ),
        ]);
        Ok(row
            .align(Align::Center)
            .gap(4)
            .key(format!("effect-row-{}", id.as_u64())))
    }

    /// Whether the edit was applied. A refusal shows in the status line.
    fn edit<E: Into<Message>>(
        &self,
        ui: &mut Runtime,
        make: impl FnOnce(&Chain<'_>) -> Result<Vec<Op>, E>,
    ) -> Result<bool, RuntimeError> {
        let snapshot = self.views.snapshot();
        let result = (self.chain.read(&snapshot))
            .map_err(Message::from)
            .and_then(|chain| make(&chain).map_err(Into::into))
            .and_then(|ops| Ok(self.views.apply(ui, ops)?));
        let applied = result.is_ok();
        self.message.set(result.err().unwrap_or_default())?;
        Ok(applied)
    }
}

fn roster(chain: &Chain<'_>) -> Result<Vec<(NodeId, String, bool)>, Error> {
    (chain.effects().iter())
        .map(|effect| {
            let node = &effect.node;
            let kind = match &node.definition {
                // The source and the reserved names decide which parameters there are.
                NodeDefinition::Script(script) => {
                    format!("{:?} {}", script.parameters(), script.source().as_str())
                }
                _ => effect_name(node)?.0.to_owned(),
            };
            Ok((node.id, kind, effect.bypassed))
        })
        .collect()
}

/// When a change of the effect is heard while the song plays.
fn hint(node: &GraphNode) -> Result<String, Error> {
    if matches!(node.definition, NodeDefinition::Script(_)) {
        return Ok("The song cannot play with a Script among these effects.".to_owned());
    }
    let fields = ParameterOwner::Native(&node.definition).descriptors()?;
    let module = presentation::module_type(&node.definition)?;
    let (mut live, mut later) = (Vec::new(), false);
    for path in fields.iter().filter_map(|field| field["path"].as_str()) {
        if is_live_candidate(&node.definition, path) {
            let label = module.and_then(|module| module.field(path));
            live.extend(label.map(|placed| placed.text.label));
        } else {
            later = true;
        }
    }
    Ok(match (live.is_empty(), later) {
        (true, _) => {
            "While the song plays, settings that the effect uses are heard after you release the control.".to_owned()
        }
        (false, true) => format!(
            "While the song plays, {} can be heard as you change them, if the effect uses them. \
             Other settings that it uses are heard after you release the control.",
            live.join(", ")
        ),
        (false, false) => "While the song plays, changes can be heard as you drag, if the effect uses the setting.".to_owned(),
    })
}
