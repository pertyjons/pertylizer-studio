//! Controls that are cut off and texts that are shortened, which pert-ui's own check
//! does not report.
use pert_ui::{ComponentInspection, InspectValue, SemanticRole};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The most findings of each kind in one answer.
const FOUND: usize = 100;

pub(super) fn describe(components: &[ComponentInspection]) -> Value {
    let all: BTreeMap<_, _> = components.iter().map(|c| (c.id, c)).collect();
    let cut: Vec<_> = components
        .iter()
        .filter(|component| cut_off(component, &all))
        .map(brief)
        .collect();
    let short: Vec<_> = components
        .iter()
        .filter_map(|component| {
            let mut entry = brief(component);
            entry["shown"] = shortened(component)?;
            Some(entry)
        })
        .collect();
    json!({
        "cut_off_count": cut.len(),
        "cut_off": cut.into_iter().take(FOUND).collect::<Vec<_>>(),
        "shortened_count": short.len(),
        "shortened": short.into_iter().take(FOUND).collect::<Vec<_>>(),
    })
}

/// Enough to find the component with `ui_inspect`.
fn brief(component: &ComponentInspection) -> Value {
    let semantics = component.details.semantics.as_ref();
    json!({
        "id": component.id,
        "key": component.key,
        "name": semantics.and_then(|semantics| semantics.name.as_ref()),
        "bounds": (component.details.box_model.border_box)
            .map(|bounds| bounds.map(|side| (f64::from(side) * 100.).round() / 100.)),
    })
}

/// The part of a component that its window and containers leave in view.
fn visible(component: &ComponentInspection) -> Option<[f32; 4]> {
    if !component.visible {
        return None;
    }
    let [x, y, w, h] = component.details.box_model.border_box?;
    let [cx, cy, cw, ch] = component.details.validation.clip?;
    let (left, top) = (x.max(cx), y.max(cy));
    let (right, bottom) = ((x + w).min(cx + cw), (y + h).min(cy + ch));
    (right > left && bottom > top).then_some([left, top, right - left, bottom - top])
}

/// Whether a control people use is partly outside what shows it, for good. What
/// scrolls or pans can bring it back, unless something inside that cuts it off.
fn cut_off(component: &ComponentInspection, all: &BTreeMap<u64, &ComponentInspection>) -> bool {
    let details = &component.details;
    let used = details.validation.interactive;
    let Some([_, _, width, height]) = details.box_model.border_box.filter(|_| used) else {
        return false;
    };
    let seen = visible(component);
    let whole = seen.is_some_and(|[_, _, w, h]| {
        // Fractional layout leaves less than a pixel.
        width - w < 1. && height - h < 1.
    });
    if !component.visible || width * height <= 0. || whole {
        return false;
    }
    let mut below = component;
    while let Some(above) = below.parent.and_then(|id| all.get(&id)) {
        if moves(above) {
            return false;
        }
        // What is out of sight tells nothing about what cut it off.
        if seen.is_some() && clips(above, below) && !holds(above, component) {
            return true;
        }
        below = above;
    }
    true
}

/// Whether a component shows less of its child than is shown of itself.
fn clips(component: &ComponentInspection, child: &ComponentInspection) -> bool {
    let clip = |of: &ComponentInspection| of.details.validation.clip;
    match (clip(component), clip(child)) {
        (Some([x, y, w, h]), Some([cx, cy, cw, ch])) => {
            cx - x >= 1. || cy - y >= 1. || x + w - cx - cw >= 1. || y + h - cy - ch >= 1.
        }
        _ => false,
    }
}

/// Whether the whole of `inner` is within the bounds of `outer`.
fn holds(outer: &ComponentInspection, inner: &ComponentInspection) -> bool {
    let bounds = |of: &ComponentInspection| of.details.box_model.border_box;
    match (bounds(outer), bounds(inner)) {
        (Some([x, y, w, h]), Some([ix, iy, iw, ih])) => {
            x - ix < 1. && y - iy < 1. && ix + iw - x - w < 1. && iy + ih - y - h < 1.
        }
        _ => true,
    }
}

/// Whether content can be moved into view inside a component.
fn moves(component: &ComponentInspection) -> bool {
    let scrolls = ["scroll_x", "scroll_y", "pan_x", "pan", "zoom"];
    let properties = &component.details.properties;
    scrolls.iter().any(|name| properties.contains_key(*name))
        || (component.details.semantics.as_ref())
            .is_some_and(|semantics| semantics.role == SemanticRole::ScrollArea)
}

/// What a visible text shows, if it ends in an ellipsis for lack of room. A control
/// with several texts, such as a list, tells them all.
fn shortened(component: &ComponentInspection) -> Option<Value> {
    let properties = &component.details.properties;
    visible(component)?;
    let is = |name: &str| properties.get(name) == Some(&InspectValue::Bool(true));
    if is("truncated") {
        return match properties.get("shown")? {
            InspectValue::Text(text) => Some(text.clone().into()),
            InspectValue::List(texts) => Some(
                texts
                    .iter()
                    .filter_map(|text| match text {
                        InspectValue::Text(text) => Some(text.clone()),
                        _ => None,
                    })
                    .collect(),
            ),
            _ => None,
        };
    }
    is("label_truncated").then_some(Value::Null)
}

#[cfg(test)]
mod tests;
