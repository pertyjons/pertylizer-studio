//! Compose the same authoritative parameters used by the module Inspector.
use super::Fields;
use crate::document::Error;
use pert_ui::{Align, Dynamic, NumberFormat, NumberInputError, Parameter, TextStyle, prelude::*};
use pert_ui_extras::{Fader, FaderOrigin};
use perty_core::units::Gain;
use perty_project::{authoring::parameter_domains, graph::GraphDefinition, identity::NodeId};

pub(super) const HELP: &str = "Drag up or down. Levels are percentages. Marks show unity (100) and silence (0). An input below silence is inverted. Double-click to reset.";

/// The levels of a mixer's inputs without a cable, apart from the first, which the next
/// cable can take.
pub(in crate::views::module) fn unused_inputs(
    graph: &GraphDefinition,
    node: NodeId,
) -> Vec<String> {
    let wired = |input: &usize| {
        let port = format!("in{input}");
        (graph.edges.iter()).any(|edge| edge.to.node == node && edge.to.port.as_str() == port)
    };
    (1..=8)
        .filter(|input| !wired(input))
        .skip(1)
        .map(|input| format!("input_levels/{}", input - 1))
        .collect()
}

pub(super) fn bank(fields: &Fields<'_>) -> Result<Option<Element>, Error> {
    let mut strips = Vec::new();
    for index in 0..=8 {
        let (key, label) = if index == 8 {
            ("master".to_owned(), "Master".to_owned())
        } else {
            (format!("input_levels/{index}"), (index + 1).to_string())
        };
        let Some(slot) = fields.number(&key) else {
            if index == 8 {
                return Ok(None);
            }
            continue;
        };
        let parameter = slot.bound.parameter;
        // A tree edit can widen the display range. Recompute the reference
        // positions from the replacement spec and keep the parameter binding.
        let revision = parameter.snapshot().map(|state| state.revision)?;
        let control = Dynamic::new(revision, move |_, _| match fader(&parameter) {
            Ok(fader) => fader.key("level"),
            Err(error) => Label::new(error.to_string()).key("error"),
        });
        strips.push(
            Column::new([
                control.key("scale"),
                Label::new(label).style(TextStyle::Caption).key("label"),
            ])
            .align(Align::Center)
            .gap(2)
            .key(format!("strip-{index}")),
        );
    }
    Ok((strips.len() > 1).then(|| Row::new(strips).gap(0).key("editor")))
}

fn fader(parameter: &Parameter<f32>) -> Result<Fader<f32>, Error> {
    let spec = parameter.spec()?;
    let silence = spec.normalize(&Gain::SILENT.as_f32())?;
    let unity = spec.normalize(&Gain::UNITY.as_f32())?;
    let percent = NumberFormat::new(
        "-200",
        |value: f32| format!("{:.0}", f64::from(value) * 100.),
        |text| {
            let token = parameter_domains::parse_percent(text)
                .map_err(|_| NumberInputError::InvalidNumber)?;
            serde_json::from_str(&token).map_err(|_| NumberInputError::InvalidNumber)
        },
    );
    Ok(Fader::new(parameter.clone())
        .fill_origin(FaderOrigin::Position(silence))
        .markers([silence, unity])
        .width(44.into())
        .height(120.into())
        .travel(120.into())
        .show_value(true)
        .style(TextStyle::Caption)
        .format(percent))
}
