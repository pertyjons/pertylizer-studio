//! The curves a painted scene shows, as numbers for inspection.
use super::*;
use pert_ui::{ComponentDetails, InspectValue};

/// The most points to report of one curve.
const POINTS: usize = 64;

/// Each scene's title, curves and texts. Positions go from 0 to 1, to the right
/// and down, and the texts tell what they mean.
pub(super) fn details(scenes: &[&VizScene]) -> ComponentDetails {
    ComponentDetails {
        properties: [(
            "scenes".to_owned(),
            InspectValue::List(scenes.iter().map(|scene| describe(scene)).collect()),
        )]
        .into_iter()
        .collect(),
        ..ComponentDetails::default()
    }
}

fn describe(scene: &VizScene) -> InspectValue {
    let mut curves = Vec::new();
    let mut texts = Vec::new();
    for item in &scene.primitives {
        match item {
            VizPrimitive::Polyline { points, role, .. } => curves.push(curve(
                &format!("{role:?}"),
                points.iter().map(|p| vec![p.x, p.y]),
            )),
            VizPrimitive::MinMaxBand {
                xs,
                y_top,
                y_bottom,
                role,
            } => curves.push(curve(
                &format!("{role:?}"),
                (xs.iter().zip(y_top).zip(y_bottom)).map(|((x, a), b)| vec![*x, *a, *b]),
            )),
            VizPrimitive::Label { at, text, .. } => texts.push(InspectValue::List(vec![
                InspectValue::Text(text.to_string()),
                number(at.x),
                number(at.y),
            ])),
            _ => {}
        }
    }
    let object = [
        ("title", InspectValue::Text(scene.title.clone())),
        ("curves", InspectValue::List(curves)),
        ("texts", InspectValue::List(texts)),
    ];
    InspectValue::Object(object.map(|(key, value)| (key.to_owned(), value)).into())
}

/// Every point of a short curve, and evenly chosen ones of a long curve.
fn curve(role: &str, points: impl ExactSizeIterator<Item = Vec<f32>>) -> InspectValue {
    let every = points.len().div_ceil(POINTS).max(1);
    let last = points.len().saturating_sub(1);
    let chosen = points
        .enumerate()
        .filter(|(at, _)| at % every == 0 || *at == last)
        .map(|(_, point)| InspectValue::List(point.into_iter().map(number).collect()));
    let object = [
        ("role".to_owned(), InspectValue::Text(role.to_owned())),
        ("points".to_owned(), InspectValue::List(chosen.collect())),
    ];
    InspectValue::Object(object.into())
}

fn number(value: f32) -> InspectValue {
    InspectValue::Number((f64::from(value) * 1000.).round() / 1000.)
}

#[cfg(test)]
mod tests;
