//! Module controls built from V2's field register.
//!
//! [`field`] describes what a node exposes, [`plan`] decides where each field
//! goes on a card, [`binding`] is the one path from a control to the document
//! and back, and [`build`] turns the three into a card and its tree rows.
mod address;
mod binding;
mod build;
mod cell;
mod editor;
mod field;
pub(crate) use field::automation_units;
mod inspector;
pub(crate) use address::{Addressable, Shape, addressable, in_group, part_key};
pub(crate) use editor::graph as curve_plot;
pub(crate) use inspector::ModuleContext;
mod number;
mod plan;
mod routes;
mod sockets;
mod spec;
pub(in crate::views) use sockets::Socket;
pub(crate) use spec::{ModuleSpec, ModuleType};
pub(crate) mod script_editor;
#[cfg(test)]
mod tests;

pub(crate) use binding::Live;
pub(super) use build::{Links, ModulePanel, panel};
pub(crate) use build::{controls, project_parameters};
#[cfg(test)]
pub(crate) use editor::grid::reference::choices as grid_choices;
pub(crate) use routes::{EditScript, Scope, ShowRoute};
