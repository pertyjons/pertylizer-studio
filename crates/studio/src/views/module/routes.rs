//! A Mod Matrix's routes: what each slot may read and modulate within its
//! graph, and the list of routes its card shows.
//!
//! Sources and destinations are the slot fields' own choices, so a card's
//! list and its tree rows edit one value. A route's identity is its slot: the
//! list shows the slots that hold a route and the one that the next route gets.
mod choices;
mod list;
mod slots;
use super::spec::script_parameters;
use super::{
    address::{Shape, addressable},
    binding::{Control, Target},
    build::Part,
    field::{Field, Kind},
};
use crate::{document::Error, views::patch::PatchNames};
pub(super) use choices::Choices;
use list::Route;
pub(super) use list::list;
use pert_ui::{
    Button, ColorRole, Container, Dynamic, Group, Icon, Label, ReadSignal, TextStyle, Tooltip,
    prelude::*,
};
use perty_core::modulation::MacroSource;
use perty_project::voice_signals::is_intrinsic_control_source as is_control_modulation_source;
use perty_project::{
    authoring::parameter_domains::ChoiceOption,
    graph::{GraphDefinition, NodeDefinition},
    identity::NodeId,
    mod_matrix::{ModMatrixDefinition, ModMatrixPosition, ModulationParameter, ModulationSource},
    parameter_reference::ParameterSelector,
    scripts::ScriptDomain,
    values::{ParameterKey, PortKey},
};
use perty_render::owned_patch::Audible;
use serde_json::Value;
use slots::{Slot, slot_field};
use std::{collections::BTreeMap, rc::Rc};

/// The graph a matrix routes within, and the names its cards carry.
pub(crate) struct Scope<'a> {
    pub graph: &'a GraphDefinition,
    pub names: &'a PatchNames,
    /// Shows a slot's route on the canvas.
    pub show: Option<ShowRoute>,
    /// Opens a Script's source in the Script editor.
    pub edit: Option<EditScript>,
}

/// Opens a Script, by node, in the Script editor.
pub(crate) type EditScript = Rc<dyn Fn(NodeId) -> Result<(), pert_ui::RuntimeError>>;

/// Shows a route, by slot, on the canvas: selects its matrix and outlines the
/// cards it joins.
pub(crate) type ShowRoute = Rc<dyn Fn(ModMatrixPosition) -> Result<(), pert_ui::RuntimeError>>;

/// Whether a field is drawn by the route list instead of a card cell.
pub(super) fn hides(key: &str) -> bool {
    slot_field(key).is_some()
}

const NONE_HELP: &str = "No route: the slot has no effect.";

#[derive(Clone, PartialEq)]
struct Status {
    text: &'static str,
    /// Why, for the status's tooltip.
    detail: &'static str,
    role: ColorRole,
}

const HELP: &str = "Each route reads a source and adds its signal, scaled by the amount, \
to a destination. Choose a source and a destination on the last route to add another. \
A route can also compute its signal with a Script.";
