//! Native grid ports for canvas projection and control-script admission.
use super::PortDirection;
use crate::{
    authoring::parameter_fields::grid::GridSource, mod_grid::ModGridConfig,
    scripts::ScriptDefinition,
};
#[derive(Clone, Copy)]
pub enum Signal {
    Notes,
    Value,
    Control,
}
pub struct GridPort {
    /// Field whose stored value this input overrides while connected.
    pub parameter: Option<&'static str>,
    pub key: &'static str,
    pub name: &'static str,
    pub direction: PortDirection,
    pub signal: Signal,
    pub description: &'static str,
    pub domain: &'static str,
}

pub fn control_script(script: &ScriptDefinition) -> Vec<GridPort> {
    use perty_script::{SourceInput, ast::OutChannel};
    let source = script.source().as_str();
    let (Some(program), _) = perty_script::compile(
        source,
        &perty_script::CompileOptions {
            control_ports: true,
            ..Default::default()
        },
    ) else {
        return vec![];
    };
    let outputs = perty_script::parse(source).0.outputs;
    let mut ports = Vec::new();
    for (slot, input, output) in [
        (0, "in1", "out1"),
        (1, "in2", "out2"),
        (2, "in3", "out3"),
        (3, "in4", "out4"),
    ] {
        let mut add = |key, direction| {
            ports.push(GridPort {
                parameter: None,
                key,
                name: key,
                direction,
                signal: Signal::Control,
                description: "Control Script signal.",
                domain: "control",
            })
        };
        if program.inputs.contains(&SourceInput::ControlIn(slot)) {
            add(input, PortDirection::Input)
        }
        if outputs.iter().any(|o| {
            o.channel == OutChannel::Out(slot) || (slot == 0 && o.channel == OutChannel::Mono)
        }) {
            add(output, PortDirection::Output)
        }
    }
    ports
}
pub fn grid(source: GridSource<'_>) -> Vec<GridPort> {
    use PortDirection::{Input, Output};
    let mut ports = Vec::new();
    let mut add = |key, name, direction, signal, description, domain| {
        ports.push(GridPort {
            parameter: (matches!(
                source,
                GridSource::Note(crate::note_grid::NoteGridConfig::ProbabilityGate { .. })
            ) && key == "threshold")
                .then_some("/probability"),
            key,
            name,

            direction,
            signal,
            description,
            domain,
        })
    };
    match source {
        GridSource::Note(c) => {
            if c.stream_input() {
                add(
                    "notes",
                    "Notes",
                    Input,
                    Signal::Notes,
                    "Receive notes.",
                    "stream",
                );
            }
            for &key in c.control_inputs() {
                add(
                    key,
                    key,
                    Input,
                    Signal::Value,
                    "Receive a value or gate.",
                    "control",
                );
            }
            if c.stream_output() {
                add(
                    "notes",
                    "Notes",
                    Output,
                    Signal::Notes,
                    "Send notes.",
                    "stream",
                );
            }
            if c.value_output() {
                add(
                    "value",
                    "Value",
                    Output,
                    Signal::Value,
                    "Send a scalar value.",
                    "control",
                );
            }
        }
        GridSource::Mod(ModGridConfig::Target { .. }) => add(
            "in",
            "In",
            Input,
            Signal::Control,
            "Modulate the target.",
            "control",
        ),
        GridSource::Mod(ModGridConfig::Module { .. }) => {}
        GridSource::Mod(_) => add(
            "out",
            "Out",
            Output,
            Signal::Control,
            "Send modulation.",
            "control",
        ),
    }
    ports
}
