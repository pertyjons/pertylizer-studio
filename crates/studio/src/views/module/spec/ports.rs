//! Project the port vocabulary of each graph into Studio's socket layout.
use crate::views::ports::Signal;
use perty_project::authoring::{
    parameter_fields::grid::GridSource,
    presentation::{PortDirection, PortPresentation},
};

#[derive(Clone, Copy)]
pub(in crate::views) struct PortSpec {
    pub key: &'static str,
    pub name: &'static str,
    pub short_name: &'static str,
    pub description: &'static str,
    pub direction: PortDirection,
    pub signal: Signal,
    pub domain: &'static str,
    pub parameter: Option<&'static str>,
}

impl From<&PortPresentation> for PortSpec {
    fn from(p: &PortPresentation) -> Self {
        Self {
            key: p.key,
            name: p.name,
            short_name: p.short_name,
            description: p.description,
            direction: p.direction,
            signal: p.signal.into(),
            domain: super::super::sockets::values(p.domain),
            parameter: p.parameter,
        }
    }
}

pub(super) fn grid(source: GridSource<'_>) -> Vec<PortSpec> {
    use perty_project::{
        authoring::presentation::grid_ports::{self, Signal as Native},
        graph::NodeDefinition,
        mod_grid::ModGridConfig,
    };
    let ports = match source {
        GridSource::Mod(ModGridConfig::Module { definition, .. }) => match definition.as_ref() {
            NodeDefinition::Script(script) => grid_ports::control_script(script),
            _ => vec![],
        },
        _ => grid_ports::grid(source),
    };
    ports
        .into_iter()
        .map(|p| PortSpec {
            key: p.key,
            name: p.name,
            short_name: p.name,
            description: p.description,
            direction: p.direction,
            signal: match p.signal {
                Native::Notes => Signal::Notes,
                Native::Value => Signal::Value,
                Native::Control => Signal::Control,
            },
            domain: p.domain,
            parameter: p.parameter,
        })
        .collect()
}
