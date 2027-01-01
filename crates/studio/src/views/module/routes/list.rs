//! The list of routes on a Mod Matrix card.
use super::*;
use crate::{components::status::Message, scripting::script::ROW_STARTER};
use perty_project::{
    authoring::operations::{GraphTarget, NodeTarget, ProjectOperation},
    identity::GraphId,
    mod_matrix::ControlScriptNode,
};

/// What a route's fields hold, as its status reads them.
#[derive(Clone, PartialEq)]
pub(super) struct Route {
    pub(super) source: String,
    pub(super) destination: String,
    pub(super) enabled: bool,
    pub(super) amount: f32,
    pub(super) hosted: bool,
}

/// The card's list of routes, or none when a slot lacks a field.
pub(in crate::views::module) fn list(
    parts: &[Part],
    choices: Rc<Choices>,
    matrix: &ModMatrixDefinition,
    scope: &Scope<'_>,
    at: &Target,
) -> Result<Option<Element>, Error> {
    // The canvas builds the card again when a row comes or goes.
    let rows = (matrix.slots().iter()).map(|slot| {
        (
            slot.position,
            true,
            slot.script.as_ref().map(ControlScriptNode::id),
        )
    });
    let next = matrix.free_slot().map(|free| (free, false, None));
    let rows_of = Rows {
        at: at.clone(),
        graph: scope.graph.id,
    };
    let mut routes = Vec::new();
    for (position, used, script) in rows.chain(next) {
        let index = position.as_u16();
        let Some(slot) = Slot::find(parts, position.index()) else {
            return Ok(None);
        };
        let (Some(source), Some(destination)) =
            (Slot::token(slot.source)?, Slot::token(slot.destination)?)
        else {
            return Ok(None);
        };
        let (Control::Dial(amount), Control::Switch(enabled)) =
            (&slot.amount.control, &slot.enabled.control)
        else {
            return Ok(None);
        };
        let amount_state = amount.parameter.snapshot().map(|state| state.base)?;
        let enabled_state = enabled.parameter.snapshot().map(|state| state.base)?;
        let route = ReadSignal::combine(
            (&source, &destination, &enabled_state, &amount_state),
            move |(source, destination, enabled, amount)| Route {
                source: source.clone(),
                destination: destination.clone(),
                enabled: *enabled,
                amount: *amount,
                hosted: script.is_some(),
            },
        )?;
        let judged = choices.clone();
        let status = route.map(move |route| judged.status(route))?;
        let heading = if used {
            format!("Slot {}", index + 1)
        } else {
            "New route".to_owned()
        };
        let arrow = amount_state.map(|amount| if *amount < 0.0 { "↑" } else { "↓" }.to_owned())?;
        let reveal = scope.show.clone().filter(|_| used).map(|show| {
            let button = Button::icon(Icon::Visibility, "Show route", move |_| show(position))
                .frameless()
                .key("button");
            Container::new(Tooltip::new(button, "Outline the route's modules").key("tip"))
                .key("show")
        });
        let remove = used.then(|| {
            let rows = rows_of.clone();
            let button = Button::icon(Icon::Delete, "Remove route", move |_| {
                rows.remove(position, script)
            })
            .frameless()
            .key("button");
            Container::new(Tooltip::new(button, "Remove route").key("tip")).key("remove")
        });
        let compute = (scope.edit.clone())
            .filter(|_| script.is_none())
            .map(|edit| {
                let rows = rows_of.clone();
                let button = Button::icon(Icon::Edit, "Use a Script", move |_| {
                    rows.add_script(position, &edit)
                })
                .frameless()
                .key("button");
                let help = "Compute this route with a Script instead of a source";
                Container::new(Tooltip::new(button, help).key("tip")).key("compute")
            });
        let header = Row::new([
            Row::new([
                Tooltip::new(
                    Label::new(heading).style(TextStyle::Caption).key("text"),
                    HELP,
                )
                .key("heading"),
                Dynamic::new(status, |_, status| {
                    let text = Label::new(status.text)
                        .style(TextStyle::Caption)
                        .color_role(status.role)
                        .key("text");
                    if status.detail.is_empty() {
                        text
                    } else {
                        Tooltip::new(text, status.detail).key("detail")
                    }
                })
                .key("status"),
            ])
            .gap(6)
            .key("title"),
            Row::new(compute.into_iter().chain(reveal).chain(remove))
                .gap(2)
                .key("actions"),
        ])
        .justify(pert_ui::Justify::SpaceBetween)
        .key("header");
        let amount_row = Row::new([
            Label::new(arrow).key("arrow"),
            slot.amount.cell(None),
            slot.enabled.compact("On"),
        ])
        .gap(8)
        .key("amount");
        let from = match (script, &scope.edit) {
            (Some(script), Some(edit)) => {
                let edit = edit.clone();
                crate::components::toolbar::explained(
                    "edit-script",
                    Button::new("Edit source", move |_| edit(script)),
                    "Open the Script of this route in the Script editor",
                )
            }
            (Some(_), None) => Label::new("Script").key("script"),
            (None, _) => slot.source.compact("From"),
        };
        let to = slot.destination.compact("To");
        let content = Column::new([
            header,
            Container::new(from).key("source"),
            amount_row,
            Container::new(to).key("destination"),
        ])
        .gap(4)
        .align(pert_ui::Align::Stretch)
        .key("route");
        routes.push(
            Container::new(Group::new(content).key("frame"))
                .padding(3)
                .key(format!("route-{index}")),
        );
    }
    Ok(Some(
        Column::new(routes)
            .gap(0)
            .align(pert_ui::Align::Stretch)
            .key("route-list"),
    ))
}

/// Changes which rows a Mod Matrix has. The canvas builds the card again afterwards.
#[derive(Clone)]
struct Rows {
    at: Target,
    graph: GraphId,
}

impl Rows {
    fn add_script(
        &self,
        row: ModMatrixPosition,
        edit: &EditScript,
    ) -> Result<(), pert_ui::RuntimeError> {
        let added = self.apply(ProjectOperation::AddRowScript {
            graph: GraphTarget::Existing(self.graph),
            matrix: NodeTarget::Existing(self.at.node),
            row,
            source: ROW_STARTER.to_owned().into(),
            reserve_names: Vec::new(),
        })?;
        let snapshot = self.at.owner.borrow().core.snapshot();
        let graphs = snapshot.document().dsp_graph(self.graph);
        let nodes = graphs.into_iter().flat_map(|graph| &graph.nodes);
        let script = nodes
            .filter(|node| added && node.id == self.at.node)
            .find_map(|node| match &node.definition {
                NodeDefinition::ModMatrix(matrix) => matrix.slot(row)?.script.as_ref(),
                _ => None,
            });
        script.map_or(Ok(()), |script| edit(script.id()))
    }

    fn remove(
        &self,
        row: ModMatrixPosition,
        script: Option<NodeId>,
    ) -> Result<(), pert_ui::RuntimeError> {
        let song = self.at.owner.borrow();
        if let Some(script) = script
            && song.script_unapplied(script)?
        {
            let text = "Apply or revert the text in the Script editor first";
            return self.at.status.set(Message::warning(text));
        }
        drop(song);
        let removed = self.apply(ProjectOperation::RemoveRow {
            graph: GraphTarget::Existing(self.graph),
            matrix: NodeTarget::Existing(self.at.node),
            row,
        })?;
        // The Script editor closes when the card is built again.
        let song = self.at.owner.borrow();
        let mut draft = song.script_draft.borrow_mut();
        if removed && draft.as_ref().map(|draft| draft.node) == script {
            *draft = None;
        }
        Ok(())
    }

    /// Whether the project took the operation. The card says why not.
    fn apply(&self, operation: ProjectOperation) -> Result<bool, pert_ui::RuntimeError> {
        let edited = self.at.owner.borrow_mut().apply(operation);
        let taken = edited.is_ok();
        self.at.status.set(match edited {
            Ok(()) => Message::default(),
            Err(error) => Message::error(error),
        })?;
        Ok(taken)
    }
}
