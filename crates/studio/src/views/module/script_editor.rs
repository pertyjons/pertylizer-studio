//! The Script editor: a Script's source, checked as it is typed, and the
//! binding table that says which node each of its module references reads.
//!
//! Nothing is written until Apply. A reference with no binding is marked, and
//! a name match is offered as a proposal the user confirms.
mod references;
use crate::components::toolbar;
use references::{Offer, Reference, Use, describe, offered, offers, references, summary};
mod completion;

use crate::{
    document::Error,
    scripting::script::{self, Check},
    views::patch::PatchNames,
};
use pert_ui::{
    Button, Choice, ChoiceGroup, ColorRole, DescribeContext, Dynamic, EventContext, InlineSelect,
    Label, ReadSignal, RuntimeError, TextStyle, Tooltip, prelude::*,
};
use perty_project::{
    graph::{GraphDefinition, NodeDefinition},
    identity::NodeId,
    script_bindings::{
        ScriptBindingConstant, ScriptBindingTarget, ScriptModuleSelector, ScriptParameterAddress,
    },
    values::{ParameterKey, PortKey},
};
use std::{collections::BTreeMap, rc::Rc};

/// A draft's bindings, by the reference they bind.
pub(crate) type Bindings = BTreeMap<ScriptModuleSelector, ScriptBindingTarget>;

/// Writes a draft and its bindings.
pub(crate) type Apply = Rc<dyn Fn(&mut EventContext, String, Bindings) -> Result<(), RuntimeError>>;
/// Reads the Script from the document again.
pub(crate) type Revert = Rc<dyn Fn(&mut EventContext) -> Result<(), RuntimeError>>;

/// What the editor's buttons do.
pub(crate) struct Actions {
    pub apply: Apply,
    pub revert: Revert,
}

/// What the editor holds until Apply.
pub(crate) struct Draft {
    pub text: ReadSignal<String>,
    pub bindings: ReadSignal<Bindings>,
}

/// The editor for one Script of a graph, and what it holds.
pub(crate) fn editor(
    cx: &DescribeContext<'_>,
    graph: &GraphDefinition,
    node: NodeId,
    names: &PatchNames,
    icons: &Rc<crate::icons::Icons>,
    actions: Actions,
) -> Result<(Element, Draft), Error> {
    let definition = graph.script(node).ok_or("The Script was removed")?;
    let dialect = script::dialect(graph, node, definition.domain());
    let offers = Rc::new(offers(graph, node, definition.domain(), names)?);
    let completion::Source {
        heading,
        field,
        draft,
    } = completion::source(
        cx,
        definition,
        dialect,
        graph,
        &offers,
        names.module(node)?,
        icons,
    )?;
    let bindings = cx.signal(script::bound(definition));
    let edited = Draft {
        text: draft.clone(),
        bindings: bindings.read_only(),
    };
    let checked = draft.map(move |text| script::check(dialect, text))?;
    let state = ReadSignal::combine((&checked, &bindings), |(check, bound)| {
        (summary(check, bound), references(check, bound))
    })?;
    let status = state.map(|(status, _)| status.clone())?;
    let rows = state.map(|(_, rows)| rows.clone())?;
    let names = Rc::new(names.clone());
    let graph = Rc::new(graph.clone());
    let table = {
        let (bindings, offers, names) = (bindings.clone(), offers.clone(), names.clone());
        Dynamic::new(rows, move |cx, rows| {
            let built: Result<Vec<Element>, Error> = rows
                .iter()
                .enumerate()
                .map(|(index, reference)| {
                    let proposal = offered(&graph, &reference.selector, &offers);
                    row(cx, reference, proposal, &bindings, &offers, &names)
                        .map(|row| pert_ui::Container::new(row).key(format!("reference-{index}")))
                })
                .collect();
            match built {
                Ok(rows) if rows.is_empty() => Label::new("The source reads no module.")
                    .style(TextStyle::Caption)
                    .key("empty"),
                Ok(rows) => Column::new(rows).gap(4).key("rows"),
                Err(error) => Label::new(error.to_string()).key("error"),
            }
        })
    };
    let status = Dynamic::new(status, |_, (text, role)| {
        Label::new(text.clone())
            .style(TextStyle::Caption)
            .color_role(*role)
            .key("text")
    });
    let apply = {
        let (draft, bindings, apply) = (draft.clone(), bindings.clone(), actions.apply.clone());
        toolbar::explained(
            "apply",
            Button::new("Apply", move |cx| apply(cx, draft.get()?, bindings.get()?)),
            "Save the source and bindings to the project",
        )
    };
    let revert = {
        let revert = actions.revert.clone();
        toolbar::explained(
            "revert",
            Button::new("Revert", move |cx| revert(cx)),
            "Discard the changes and read the project's Script again",
        )
    };
    // The check and the actions stay in view when the panel is lower than the rest.
    let content = Column::new([
        Label::new(heading).style(TextStyle::Caption).key("heading"),
        field,
        Tooltip::new(
            Label::new("Bindings").style(TextStyle::Caption).key("text"),
            "Each module reference in the source, such as flt-1.cutoff, reads the \
             node its binding names. A reference without one stops the Script \
             from running.",
        )
        .key("bindings-heading"),
        table.key("bindings"),
    ])
    .gap(8)
    .key("content");
    let editor = Column::new([
        pert_ui::ScrollArea::new(content)
            .key("script-scroll")
            .with_grow(1),
        status.key("status"),
        Row::new([revert, apply]).gap(8).key("actions"),
    ])
    .gap(8)
    .key("editor");
    Ok((editor, edited))
}

/// One reference: its spelling and the menu that binds it, with its state
/// beneath.
fn row(
    cx: &DescribeContext<'_>,
    reference: &Reference,
    proposal: Option<ScriptBindingTarget>,
    bindings: &pert_ui::Signal<Bindings>,
    offers: &[Offer],
    names: &PatchNames,
) -> Result<Element, Error> {
    let bind = |target: Option<ScriptBindingTarget>| {
        let (bindings, selector) = (bindings.clone(), reference.selector.clone());
        move |_: &mut EventContext| {
            bindings.update(|map| match &target {
                Some(target) => {
                    map.insert(selector.clone(), target.clone());
                }
                None => {
                    map.remove(&selector);
                }
            })
        }
    };
    // The menu's choices: Unbound, every offer under its module's heading in
    // graph order, a constant, and last a target the graph does not offer, kept as bound.
    let constant = match &reference.target {
        Some(ScriptBindingTarget::Constant(value)) => Some(*value),
        _ => None,
    };
    let kept = (reference.target.clone())
        .filter(|target| constant.is_none() && !offers.iter().any(|o| &o.target == target));
    let mut choices = vec![Choice::new(0, "Unbound")];
    let mut groups: Vec<(String, Vec<Choice<usize>>)> = Vec::new();
    for (index, offer) in offers.iter().enumerate() {
        let choice = Choice::new(index + 1, offer.leaf.clone());
        match groups.iter_mut().find(|(group, _)| *group == offer.group) {
            Some((_, choices)) => choices.push(choice),
            None => groups.push((offer.group.clone(), vec![choice])),
        }
    }
    choices.extend(
        groups
            .into_iter()
            .flat_map(|(group, choices)| ChoiceGroup::new(group, choices)),
    );
    let (fixed, other) = (offers.len() + 1, offers.len() + 2);
    choices.push(Choice::new(fixed, "Constant"));
    if let Some(target) = &kept {
        choices.push(Choice::new(other, describe(target, offers, names)));
    }
    let current = match &reference.target {
        None => 0,
        Some(ScriptBindingTarget::Constant(_)) => fixed,
        Some(target) => offers
            .iter()
            .position(|o| &o.target == target)
            .map_or(other, |index| index + 1),
    };
    let chosen = {
        let (bindings, selector) = (bindings.clone(), reference.selector.clone());
        let mut targets: Vec<_> = offers.iter().map(|o| o.target.clone()).collect();
        targets.push(ScriptBindingTarget::Constant(
            constant.unwrap_or(ScriptBindingConstant::ZERO),
        ));
        targets.extend(kept);
        move |_: &mut EventContext, index: &usize| {
            let target = index
                .checked_sub(1)
                .and_then(|index| targets.get(index).cloned());
            bindings.update(|map| match target {
                Some(target) => {
                    map.insert(selector.clone(), target);
                }
                None => {
                    map.remove(&selector);
                }
            })
        }
    };
    let menu = InlineSelect::new(cx, cx.signal(current), choices)?
        .on_change(chosen)
        .key("target");
    let menu = menu.with_label(format!(
        "Target of {}",
        script::spelling(&reference.selector)
    ));
    let state = match (&reference.target, reference.used, proposal) {
        (None, _, Some(proposal)) => {
            let label = describe(&proposal, offers, names);
            Row::new([
                Label::new("Unbound")
                    .style(TextStyle::Caption)
                    .color_role(ColorRole::Warning)
                    .key("text"),
                Tooltip::new(
                    Button::new(format!("Use {label}"), bind(Some(proposal)))
                        .frameless()
                        .key("button"),
                    "The module of this name and number in the graph.",
                )
                .key("suggest"),
            ])
            .gap(4)
            .key("proposal")
        }
        (None, _, None) => Tooltip::new(
            Label::new("Unbound")
                .style(TextStyle::Caption)
                .color_role(ColorRole::Warning)
                .key("text"),
            "No matching output or readable parameter. Choose a target.",
        )
        .key("unbound"),
        (Some(_), Use::Unread, _) => Tooltip::new(
            Label::new("Not in the source")
                .style(TextStyle::Caption)
                .color_role(ColorRole::Muted)
                .key("text"),
            "The binding is kept. Choose Unbound to remove it.",
        )
        .key("unread"),
        (Some(_), Use::Read | Use::Unknown, _) => Label::new("").key("bound"),
    };
    let value = constant.map(|value| {
        let (bindings, selector) = (bindings.clone(), reference.selector.clone());
        let save = move |_: &mut EventContext, value: f64| {
            // The shortest decimal of the number, read as the f32 that the project keeps.
            let value =
                (value.to_string().parse::<f32>()).map_err(pert_ui::ApplicationError::new)?;
            let value = ScriptBindingConstant::try_from(value);
            let value = value.map_err(pert_ui::ApplicationError::new)?;
            bindings.update(|map| {
                map.insert(selector.clone(), ScriptBindingTarget::Constant(value));
            })
        };
        pert_ui::InlineDecimal::new(cx.signal(f64::from(value.as_f32())))
            .label("Value")
            .on_save(save)
            .key("constant")
    });
    // Each state is its own child, so a row can change state in place.
    let state = pert_ui::Container::new(state).key("state");
    // The state goes beneath the reference and its menu, whose width is that
    // of its longest choice.
    Ok(Column::new(
        [Row::new([
            Label::new(script::spelling(&reference.selector))
                .style(TextStyle::Monospace)
                .key("reference"),
            menu,
        ])
        .gap(8)
        .key("line")]
        .into_iter()
        .chain(value)
        .chain([state]),
    )
    .gap(2)
    .key("row"))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod editor_tests;
